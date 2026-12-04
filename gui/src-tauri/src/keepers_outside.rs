//! Keepers and the world outside this machine, plus workflows: the outbox
//! (replies clash posts, workflow items a keeper proposes), the polls
//! (GitHub `/keeper` comments, Linear/Jira labels), the signed webhook, the
//! Slack Socket Mode connection, and the commands that tie a keeper to a
//! workflow item. Pure rules: `clash::application::keeper{,_ingress}`;
//! contract: `docs/keepers.md` → *From outside* and *Keepers and workflows*.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use clash::application::keeper as rules;
use clash::application::keeper_ingress as ingress;
use clash::domain::keeper::{
    Call, CallState, Keeper, KeeperPrivate, Route, SignalKind, Wake, WakeOn,
};
use clash::domain::ports::WorkflowRepository;
use clash::infrastructure::config::Config;
use clash::infrastructure::keepers as store;
use tauri::{Manager, State};

use crate::keepers::{changed, raise, refuse};
use crate::GuiState;
use store::{day_start, now_ms};

/// Outside polls run at most this often (GitHub's and the trackers' rate
/// limits are per hour; a keeper is not a chat).
const POLL_EVERY_MS: i64 = 60_000;
/// A poll asks for what changed since its last run, with this much overlap.
const POLL_OVERLAP_MS: i64 = 10 * 60_000;

static POLLING: AtomicBool = AtomicBool::new(false);

// ── Outbox ───────────────────────────────────────────────────────────

/// Post the keeper's settled replies and file its proposed items.
pub(crate) async fn drain_outbox(
    app: &tauri::AppHandle,
    cfg: &Config,
    k: &Keeper,
    root: &Path,
    now: i64,
) -> bool {
    let replies = store::outbox_replies(root, &k.id, now);
    let items = store::outbox_items(root, &k.id, now);
    if replies.is_empty() && items.is_empty() {
        return false;
    }
    for entry in replies {
        post_one(cfg, k, root, entry).await;
    }
    for entry in items {
        file_proposal(app, k, root, entry, now);
    }
    true
}

async fn post_one(cfg: &Config, k: &Keeper, root: &Path, entry: store::OutboxEntry) {
    let mut calls = store::load_calls(root, &k.id);
    let Some(i) = calls.iter().position(|c| c.id == entry.name) else {
        tracing::warn!("keeper {}: outbox/{}.md names no call", k.id, entry.name);
        store::archive(root, &k.id, &entry, "failed");
        return;
    };
    if calls[i].replied == "posted" {
        store::archive(root, &k.id, &entry, "sent");
        return;
    }
    let route = store::load_private(root, &k.id)
        .routes
        .get(&entry.name)
        .cloned();
    let (cfg2, k2, text) = (cfg.clone(), k.clone(), entry.text.clone());
    let result = tauri::async_runtime::spawn_blocking(move || post_reply(&cfg2, &k2, route, &text))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
    let c = &mut calls[i];
    c.replied_at = now_ms();
    let folder = match result {
        Ok(()) => {
            c.replied = "posted".into();
            "sent"
        }
        Err(e) => {
            tracing::warn!("keeper {}: reply not posted: {}", k.id, e);
            c.replied = format!("not posted: {e}");
            "failed"
        }
    };
    let _ = store::save_calls(root, &k.id, &calls);
    store::archive(root, &k.id, &entry, folder);
}

/// The repositories `k`'s GitHub wakes watch — the only ones a reply may
/// reach.
fn github_repos(k: &Keeper) -> Vec<String> {
    k.wakes
        .iter()
        .filter_map(|w| match &w.on {
            WakeOn::Github { repos, .. } => Some(repos.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn plain_reply(text: &str, name: &str) -> String {
    format!("{}\n\n— 🤖 {name}, a clash keeper", text.trim())
}

/// Blocking: post `text` where the call's route (or, for calls nothing
/// outside asked, the keeper's `report`) says.
fn post_reply(cfg: &Config, k: &Keeper, route: Option<Route>, text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("the reply is empty".into());
    }
    match route {
        Some(Route::Github { api }) => {
            if !ingress::valid_github_api(&api, &github_repos(k)) {
                return Err(format!("{api} is not a repository this keeper watches"));
            }
            clash::infrastructure::gh::api_post_comment(
                &api,
                &ingress::reply_markdown(text, &k.name, &k.id),
            )
            .map_err(|e| e.to_string())
        }
        Some(Route::Linear { key }) => clash::infrastructure::linear::post_comment(
            &cfg.trackers.linear.api_key,
            &key,
            &plain_reply(text, &k.name),
        )
        .map(|_| ()),
        Some(Route::Jira { key }) => {
            let (base, email, token) = jira_auth(cfg).ok_or("Jira is not configured")?;
            clash::infrastructure::jira::post_comment(
                &base,
                &email,
                &token,
                &key,
                &plain_reply(text, &k.name),
            )
            .map(|_| ())
        }
        Some(Route::Slack { channel, thread }) => clash::infrastructure::slack::post_message(
            &cfg.keepers.slack_bot_token,
            &channel,
            &thread,
            &ingress::reply_slack(text, &k.name),
        ),
        None => match k.report.split_once(':') {
            Some(("slack", channel)) => clash::infrastructure::slack::post_message(
                &cfg.keepers.slack_bot_token,
                channel,
                "",
                &ingress::reply_slack(text, &k.name),
            ),
            _ if k.report == "chat" => {
                use clash::infrastructure::webhook::{self, WebhookKind};
                let w = &cfg.workflows;
                let (kind, url) = if !w.slack_webhook.trim().is_empty() {
                    (WebhookKind::Slack, w.slack_webhook.clone())
                } else if !w.discord_webhook.trim().is_empty() {
                    (WebhookKind::Discord, w.discord_webhook.clone())
                } else {
                    return Err("no chat webhook is configured".into());
                };
                webhook::send(kind, &url, &plain_reply(text, &k.name)).map(|_| ())
            }
            _ => Err("this call has nowhere to reply to".into()),
        },
    }
}

fn jira_auth(cfg: &Config) -> Option<(String, String, String)> {
    let t = &cfg.trackers.jira;
    let base = clash::application::trackers::jira_template(&t.site)
        .map(|tpl| tpl.trim_end_matches("/browse/{key}").to_string())?;
    (!base.is_empty() && !t.email.trim().is_empty() && !t.api_token.trim().is_empty())
        .then(|| (base, t.email.clone(), t.api_token.clone()))
}

/// A proposed workflow item becomes a draft — nothing starts until the
/// human does.
fn file_proposal(
    app: &tauri::AppHandle,
    k: &Keeper,
    root: &Path,
    entry: store::OutboxEntry,
    now: i64,
) {
    let mut pv = store::load_private(root, &k.id);
    let outcome = (|| {
        if !k.propose {
            return Err("this keeper may not propose workflow items".to_string());
        }
        if !rules::may_propose(&pv.proposed, day_start(now)) {
            return Err(format!(
                "{} proposals a day at most",
                rules::MAX_PROPOSALS_A_DAY
            ));
        }
        let p = rules::parse_proposal(&entry.text)?;
        if !p.repo.is_empty() && !Path::new(&p.repo).is_dir() {
            return Err(format!("{} is not a folder", p.repo));
        }
        let state = app.state::<GuiState>();
        let item = crate::workflows::create_workflow_item(
            app.state::<GuiState>(),
            p.project.clone(),
            p.title.clone(),
            p.repo.clone(),
            None,
            None,
            None,
            Some(rules::proposal_description(&k.name, &p)),
        )?;
        let mut meta = state
            .backend
            .load_workflow_meta(&item.project, &item.slug)
            .map_err(|e| e.to_string())?;
        meta.proposed_by = format!("keeper:{}", k.id);
        if !p.ticket.is_empty() {
            meta.ticket = p.ticket.clone();
        }
        state
            .backend
            .write_workflow_meta(&item.project, &item.slug, &meta)
            .map_err(|e| e.to_string())?;
        Ok(format!("{}/{}", item.project, item.slug))
    })();
    match outcome {
        Ok(key) => {
            tracing::info!("keeper {}: proposed workflow item {}", k.id, key);
            pv.proposed.push(now);
            pv.proposed.retain(|t| now - t < 7 * 86_400_000);
            let _ = store::save_private(root, &k.id, &pv);
            store::archive(root, &k.id, &entry, "sent");
        }
        Err(e) => {
            tracing::warn!("keeper {}: proposal {} refused: {}", k.id, entry.name, e);
            let _ = std::fs::write(
                store::outbox(root, &k.id).join(format!("items/{}.refused.txt", entry.name)),
                &e,
            );
            store::archive(root, &k.id, &entry, "failed");
        }
    }
}

// ── Polls ────────────────────────────────────────────────────────────

/// Start the GitHub and tracker polls when they are due and none is running.
pub(crate) fn maybe_poll(app: &tauri::AppHandle, state: &GuiState, keepers: &[Keeper], now: i64) {
    let wanted: Vec<Keeper> = keepers
        .iter()
        .filter(|k| {
            k.wakes.iter().any(|w| {
                w.enabled && matches!(w.on, WakeOn::Github { .. } | WakeOn::Tracker { .. })
            })
        })
        .cloned()
        .collect();
    if wanted.is_empty() {
        return;
    }
    {
        let mut rt = state.keepers.lock().unwrap();
        if now - rt.last_poll < POLL_EVERY_MS {
            return;
        }
        rt.last_poll = now;
    }
    if POLLING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    let cfg = state.config.get();
    tauri::async_runtime::spawn_blocking(move || {
        let root = store::root();
        let mut any = false;
        for k in &wanted {
            any |= poll_keeper(&root, k, &cfg, now_ms());
        }
        POLLING.store(false, Ordering::SeqCst);
        if any {
            changed(&app);
        }
    });
}

/// Blocking: one keeper's outside polls. Paused keepers poll too — their
/// requests are recorded as skipped, and nothing old fires on resume.
fn poll_keeper(root: &Path, k: &Keeper, cfg: &Config, now: i64) -> bool {
    let mut pv = store::load_private(root, &k.id);
    let before = pv.clone();
    let mut raised = false;
    let limit = cfg.keepers.daily_calls;
    for w in k.wakes.iter().filter(|w| w.enabled) {
        match &w.on {
            WakeOn::Github { repos, from } => {
                for repo in repos {
                    for review in [false, true] {
                        raised |= poll_github(root, k, w, repo, from, review, &mut pv, limit, now);
                    }
                }
            }
            WakeOn::Tracker { tracker, label } => {
                raised |= poll_tracker(root, k, w, tracker, label, cfg, &mut pv, limit, now);
            }
            _ => {}
        }
    }
    if pv != before {
        if let Err(e) = store::save_private(root, &k.id, &pv) {
            tracing::warn!("keeper {}: private state not saved: {}", k.id, e);
        }
    }
    raised
}

#[allow(clippy::too_many_arguments)]
fn poll_github(
    root: &Path,
    k: &Keeper,
    w: &Wake,
    repo: &str,
    from: &[String],
    review: bool,
    pv: &mut KeeperPrivate,
    limit: u32,
    now: i64,
) -> bool {
    let key = format!(
        "{}:{repo}:{}",
        w.id,
        if review { "review" } else { "issue" }
    );
    let first = !pv.polled.contains_key(&key);
    let since = pv.polled.get(&key).copied().unwrap_or(now) - POLL_OVERLAP_MS;
    let path = format!(
        "repos/{repo}/{}/comments?since={}&sort=updated&direction=desc&per_page=100",
        if review { "pulls" } else { "issues" },
        ingress::iso_utc(since)
    );
    let json = match clash::infrastructure::gh::api_get(&path) {
        Ok(j) => j,
        Err(e) => {
            tracing::warn!("keeper {}: polling {repo} failed: {}", k.id, e);
            return false;
        }
    };
    pv.polled.insert(key.clone(), now);
    let asks = ingress::github_asks(&json, repo, &k.id, review);
    let ids: Vec<String> = asks.iter().map(|a| a.id.clone()).collect();
    let new = ingress::fresh(pv.seen.entry(key).or_default(), &ids, first);
    let home = dirs::home_dir().unwrap_or_default();
    let viewer = clash::infrastructure::gh::viewer_login(&home);
    let mut raised = false;
    for a in asks.into_iter().filter(|a| new.contains(&a.id)) {
        let call = Call {
            wake: w.id.clone(),
            source: "github".into(),
            from: a.login.clone(),
            reason: format!("/keeper on {}", a.place),
            text: ingress::request_text(
                &w.prompt,
                &format!("from @{} on GitHub, {}", a.login, a.url),
                &a.text,
            ),
            reply_to: a.place.clone(),
            ..Default::default()
        };
        raised = true;
        if !ingress::github_allowed(from, viewer.as_deref(), &a.login) {
            refuse(root, k, call, &format!("@{} may not call it", a.login));
            continue;
        }
        let call = raise(root, k, call, limit);
        if call.state == CallState::Pending {
            pv.routes.insert(call.id, Route::Github { api: a.api });
        }
    }
    trim_routes(pv);
    raised
}

#[allow(clippy::too_many_arguments)]
fn poll_tracker(
    root: &Path,
    k: &Keeper,
    w: &Wake,
    tracker: &str,
    label: &str,
    cfg: &Config,
    pv: &mut KeeperPrivate,
    limit: u32,
    now: i64,
) -> bool {
    let key = format!("{}:{tracker}:{label}", w.id);
    let first = !pv.polled.contains_key(&key);
    let issues = match tracker {
        "linear" => {
            clash::infrastructure::linear::search_label(&cfg.trackers.linear.api_key, label)
                .and_then(|r| ingress::parse_linear_issues(&r))
        }
        "jira" => match jira_auth(cfg) {
            Some((base, email, token)) => {
                clash::infrastructure::jira::search_label(&base, &email, &token, label)
                    .and_then(|r| ingress::parse_jira_issues(&r, &base))
            }
            None => Err("Jira is not configured".into()),
        },
        _ => return false,
    };
    let issues = match issues {
        Ok(i) => i,
        Err(e) => {
            tracing::warn!("keeper {}: {tracker} poll failed: {}", k.id, e);
            return false;
        }
    };
    pv.polled.insert(key.clone(), now);
    let ids: Vec<String> = issues.iter().map(|i| i.key.clone()).collect();
    let new = ingress::fresh(pv.seen.entry(key).or_default(), &ids, first);
    let name = if tracker == "jira" { "Jira" } else { "Linear" };
    let mut raised = false;
    for issue in issues.into_iter().filter(|i| new.contains(&i.key)) {
        let call = raise(
            root,
            k,
            Call {
                wake: w.id.clone(),
                source: tracker.to_string(),
                reason: format!("{} labelled {label}", issue.key),
                text: ingress::tracker_text(&w.prompt, tracker, label, &issue),
                reply_to: format!("{name} {}", issue.key),
                ..Default::default()
            },
            limit,
        );
        if call.state == CallState::Pending {
            let route = if tracker == "jira" {
                Route::Jira { key: issue.key }
            } else {
                Route::Linear { key: issue.key }
            };
            pv.routes.insert(call.id, route);
        }
        raised = true;
    }
    trim_routes(pv);
    raised
}

/// Routes outlive their calls only so long: calls keep 200, so do routes.
fn trim_routes(pv: &mut KeeperPrivate) {
    while pv.routes.len() > rules::MAX_CALLS {
        // Call ids are uuid v7: the smallest is the oldest.
        let Some(oldest) = pv.routes.keys().next().cloned() else {
            break;
        };
        pv.routes.remove(&oldest);
    }
}

// ── Webhook ──────────────────────────────────────────────────────────

/// A `POST /api/keepers/<id>/hook` the remote server received. `Err` is the
/// status to answer and why. Nothing tells a caller without the secret
/// whether the keeper exists.
pub(crate) fn accept_hook(
    app: &tauri::AppHandle,
    id: &str,
    signature: &str,
    delivery: Option<&str>,
    body: &[u8],
) -> Result<(), (u16, &'static str)> {
    const NOT_FOUND: (u16, &str) = (404, "no such webhook");
    let state = app.state::<GuiState>();
    let cfg = state.config.get();
    if !cfg.keepers.enabled || !store::valid_id(id) {
        return Err(NOT_FOUND);
    }
    let root = store::root();
    let k = store::load(&root, id).ok_or(NOT_FOUND)?;
    let w = k
        .wakes
        .iter()
        .find(|w| w.enabled && w.on == WakeOn::Webhook)
        .ok_or(NOT_FOUND)?;
    let mut pv = store::load_private(&root, id);
    if !ingress::verify(&pv.hook_secret, body, signature) {
        return Err((401, "bad signature"));
    }
    if !ingress::accept_delivery(
        &mut pv.deliveries,
        ingress::delivery_key(delivery, signature),
    ) {
        return Err((409, "already delivered"));
    }
    let _ = store::save_private(&root, id, &pv);
    raise(
        &root,
        &k,
        Call {
            wake: w.id.clone(),
            source: "webhook".into(),
            reason: "webhook".into(),
            text: ingress::request_text(
                &w.prompt,
                "through its webhook",
                &String::from_utf8_lossy(body),
            ),
            ..Default::default()
        },
        cfg.keepers.daily_calls,
    );
    changed(app);
    Ok(())
}

fn random_secret() -> Result<String, String> {
    use std::io::Read;
    let mut b = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .map_err(|e| e.to_string())?;
    Ok(ingress::new_secret(&b))
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HookInfo {
    /// Where to send it, when the remote server is on.
    url: Option<String>,
    has_secret: bool,
}

#[tauri::command]
pub(crate) fn keeper_hook_info(app: tauri::AppHandle, id: String) -> Result<HookInfo, String> {
    if !store::valid_id(&id) {
        return Err(format!("invalid keeper id '{id}'"));
    }
    let pv = store::load_private(&store::root(), &id);
    Ok(HookInfo {
        url: crate::remote::origin(&app).map(|o| format!("{o}/api/keepers/{id}/hook")),
        has_secret: !pv.hook_secret.is_empty(),
    })
}

/// Copy the webhook secret to the clipboard (making one first, or a new one
/// with `rotate`). It never crosses into the webview.
#[tauri::command]
pub(crate) fn copy_keeper_hook_secret(id: String, rotate: bool) -> Result<(), String> {
    if !store::valid_id(&id) {
        return Err(format!("invalid keeper id '{id}'"));
    }
    let root = store::root();
    store::load(&root, &id).ok_or("That keeper no longer exists")?;
    let mut pv = store::load_private(&root, &id);
    if pv.hook_secret.is_empty() || rotate {
        pv.hook_secret = random_secret()?;
        pv.deliveries.clear();
        store::save_private(&root, &id, &pv).map_err(|e| e.to_string())?;
    }
    if clash::infrastructure::clipboard::copy(&pv.hook_secret) {
        Ok(())
    } else {
        Err("the clipboard is not available".into())
    }
}

// ── Slack ────────────────────────────────────────────────────────────

static SLACK_STATUS: Mutex<String> = Mutex::new(String::new());

pub(crate) fn slack_status() -> String {
    let s = SLACK_STATUS.lock().unwrap().clone();
    if s.is_empty() {
        "off".into()
    } else {
        s
    }
}

fn set_slack_status(s: &str) {
    *SLACK_STATUS.lock().unwrap() = s.to_string();
}

/// Whether the Socket Mode connection should be up now.
fn slack_wanted(app: &tauri::AppHandle) -> Option<String> {
    let cfg = app.state::<GuiState>().config.get();
    let token = cfg.keepers.slack_app_token.trim().to_string();
    if !cfg.keepers.enabled || token.is_empty() {
        return None;
    }
    let root = store::root();
    let any = store::list(&root).iter().any(|k| {
        k.wakes
            .iter()
            .any(|w| w.enabled && matches!(w.on, WakeOn::Slack { .. }))
    });
    (any && store::claim_owner(&root)).then_some(token)
}

/// The Socket Mode loop, for the life of the app: connected while keepers
/// are on, a token is set and some keeper listens on Slack; reconnects with
/// a growing backoff, never in a burst.
pub(crate) fn start_slack(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut backoff = Duration::from_secs(5);
        loop {
            let Some(token) = slack_wanted(&app) else {
                set_slack_status("off");
                tokio::time::sleep(Duration::from_secs(20)).await;
                continue;
            };
            match slack_session(&app, token).await {
                Ok(()) => backoff = Duration::from_secs(5),
                Err(e) => {
                    tracing::warn!("keepers: Slack: {}", e);
                    set_slack_status(&format!("not connected: {e}"));
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(Duration::from_secs(300));
                }
            }
        }
    });
}

/// One connection, until Slack asks to reconnect or it is no longer wanted.
async fn slack_session(app: &tauri::AppHandle, token: String) -> Result<(), String> {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let url = tauri::async_runtime::spawn_blocking(move || {
        clash::infrastructure::slack::open_socket(&token)
    })
    .await
    .map_err(|e| e.to_string())??;
    let (mut ws, _) = tokio_tungstenite::connect_async(url.as_str())
        .await
        .map_err(|e| e.to_string())?;
    set_slack_status("connected");
    loop {
        let frame = match tokio::time::timeout(Duration::from_secs(20), ws.next()).await {
            Err(_) => {
                if slack_wanted(app).is_none() {
                    let _ = ws.close(None).await;
                    return Ok(());
                }
                continue;
            }
            Ok(None) => return Err("Slack closed the connection".into()),
            Ok(Some(Err(e))) => return Err(e.to_string()),
            Ok(Some(Ok(f))) => f,
        };
        let text = match frame {
            Message::Text(t) => t.to_string(),
            Message::Close(_) => return Ok(()),
            _ => continue,
        };
        match ingress::parse_envelope(&text) {
            Some(ingress::Envelope::Disconnect) => return Ok(()),
            Some(ingress::Envelope::Event { ack, event }) => {
                if let Some(id) = ack {
                    ws.send(Message::Text(ingress::ack_frame(&id).into()))
                        .await
                        .map_err(|e| e.to_string())?;
                }
                if let Some(ev) = event {
                    on_slack(app, &ev);
                }
            }
            _ => {}
        }
    }
}

/// A Slack message: the keeper whose id it opens with gets it as a call,
/// if its Slack wake takes the sender and the channel.
fn on_slack(app: &tauri::AppHandle, ev: &ingress::SlackEvent) {
    let cfg = app.state::<GuiState>().config.get();
    let root = store::root();
    for k in store::list(&root) {
        let Some(text) = ingress::slack_command(&ev.text, &k.id) else {
            continue;
        };
        let Some((w, channels, from)) = k.wakes.iter().filter(|w| w.enabled).find_map(|w| match &w
            .on
        {
            WakeOn::Slack { channels, from } => Some((w, channels, from)),
            _ => None,
        }) else {
            continue;
        };
        let call = Call {
            wake: w.id.clone(),
            source: "slack".into(),
            from: ev.user.clone(),
            reason: if ev.direct {
                "Slack direct message".into()
            } else {
                format!("Slack message in {}", ev.channel)
            },
            text: ingress::request_text(&w.prompt, &format!("from {} on Slack", ev.user), &text),
            reply_to: format!("Slack {}", ev.channel),
            ..Default::default()
        };
        match ingress::slack_allowed(channels, from, ev) {
            Err(why) => refuse(&root, &k, call, &why),
            Ok(()) => {
                let call = raise(&root, &k, call, cfg.keepers.daily_calls);
                if call.state == CallState::Pending {
                    let mut pv = store::load_private(&root, &k.id);
                    pv.routes.insert(
                        call.id,
                        Route::Slack {
                            channel: ev.channel.clone(),
                            thread: if ev.thread.is_empty() {
                                ev.ts.clone()
                            } else {
                                ev.thread.clone()
                            },
                        },
                    );
                    trim_routes(&mut pv);
                    let _ = store::save_private(&root, &k.id, &pv);
                }
            }
        }
        changed(app);
        return;
    }
}

// ── Workflows ────────────────────────────────────────────────────────

/// One keeper as a workflow item's view offers it.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ItemKeeper {
    id: String,
    name: String,
    /// The signals it watches this item for.
    watching: Vec<SignalKind>,
}

fn watched(k: &Keeper, item: &str) -> Vec<SignalKind> {
    k.wakes
        .iter()
        .filter_map(|w| match &w.on {
            WakeOn::Signal {
                signal, item: i, ..
            } if i == item => Some(*signal),
            _ => None,
        })
        .collect()
}

#[tauri::command]
pub(crate) fn keepers_for_item(item: String) -> Vec<ItemKeeper> {
    store::list(&store::root())
        .into_iter()
        .map(|k| ItemKeeper {
            watching: watched(&k, &item),
            id: k.id,
            name: k.name,
        })
        .collect()
}

/// Make keeper `id` watch item `<project>/<slug>` for exactly `signals`
/// (an empty list stops it watching).
#[tauri::command]
pub(crate) fn watch_item_with_keeper(
    app: tauri::AppHandle,
    id: String,
    item: String,
    signals: Vec<SignalKind>,
) -> Result<(), String> {
    if !store::valid_id(&id) {
        return Err(format!("invalid keeper id '{id}'"));
    }
    let root = store::root();
    let mut k = store::load(&root, &id).ok_or("That keeper no longer exists")?;
    k.wakes
        .retain(|w| !matches!(&w.on, WakeOn::Signal { item: i, .. } if *i == item));
    for signal in signals {
        if signal == SignalKind::SessionErrored || signal == SignalKind::Unknown {
            continue;
        }
        k.wakes.push(Wake {
            on: WakeOn::Signal {
                signal,
                project: String::new(),
                item: item.clone(),
            },
            ..Default::default()
        });
    }
    let k = rules::normalize(k)?;
    store::save(&root, &k).map_err(|e| e.to_string())?;
    changed(&app);
    Ok(())
}

/// Ask keeper `id` about a workflow item: your call, with the item's facts.
#[tauri::command]
pub(crate) fn ask_keeper_about_item(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    id: String,
    item: String,
    text: String,
) -> Result<(), String> {
    let found = state
        .last_workflows
        .lock()
        .unwrap()
        .iter()
        .find(|i| format!("{}/{}", i.project, i.slug) == item)
        .map(|i| (i.meta.title.clone(), i.path.clone(), i.meta.status));
    let (title, path, status) = found.ok_or("That workflow item is not listed")?;
    let text = format!(
        "{}\n\nAbout the workflow item {title} ({item}, at {}): its folder is {path} \
         (meta.json, plan.md, handoff.md, agent-review.md). Read it; change nothing in it.",
        text.trim(),
        status.as_str()
    );
    crate::keepers::call_keeper(app, state, id, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_only_reach_watched_repositories() {
        let k = Keeper {
            name: "CI".into(),
            wakes: vec![Wake {
                on: WakeOn::Github {
                    repos: vec!["o/r".into()],
                    from: vec![],
                },
                ..Default::default()
            }],
            ..Default::default()
        };
        let cfg = Config::default();
        let err = post_reply(
            &cfg,
            &k,
            Some(Route::Github {
                api: "repos/x/y/issues/1/comments".into(),
            }),
            "hi",
        )
        .unwrap_err();
        assert!(err.contains("not a repository this keeper watches"));
        assert!(post_reply(&cfg, &k, None, "hi")
            .unwrap_err()
            .contains("nowhere"));
        assert!(post_reply(&cfg, &k, None, "  ")
            .unwrap_err()
            .contains("empty"));
    }

    #[test]
    fn routes_are_kept_as_long_as_calls() {
        let mut pv = KeeperPrivate::default();
        for i in 0..(rules::MAX_CALLS + 3) {
            pv.routes.insert(
                format!("{i:05}"),
                Route::Linear {
                    key: "ENG-1".into(),
                },
            );
        }
        trim_routes(&mut pv);
        assert_eq!(pv.routes.len(), rules::MAX_CALLS);
        assert!(!pv.routes.contains_key("00000"));
    }

    #[test]
    fn an_item_watch_lists_its_signals() {
        let k = Keeper {
            wakes: vec![
                Wake {
                    on: WakeOn::Signal {
                        signal: SignalKind::CiFailing,
                        project: "p".into(),
                        item: "p/a".into(),
                    },
                    ..Default::default()
                },
                Wake {
                    on: WakeOn::Signal {
                        signal: SignalKind::Handback,
                        project: String::new(),
                        item: String::new(),
                    },
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(watched(&k, "p/a"), [SignalKind::CiFailing]);
        assert!(watched(&k, "p/b").is_empty());
    }
}
