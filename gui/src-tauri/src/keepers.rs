//! Keepers in the GUI: the tick that raises calls (schedules, clash's own
//! signals), delivers them into the keeper's session and stashes an idle
//! one, plus the Tauri commands behind the ◉ Keepers view. Pure rules live
//! in `clash::application::keeper`, the store in `clash::infrastructure::
//! keepers`; the contract is `docs/keepers.md`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use clash::application::keeper::{self as rules, ItemDigest, SignalEvent, Tick};
use clash::domain::entities::{AgentKind, Session, SessionSource, SessionStatus};
use clash::domain::keeper::{Call, CallState, Keeper};
use clash::infrastructure::hooks::registry;
use clash::infrastructure::keepers as store;
use tauri::{Emitter, State};

use crate::GuiState;

/// Schedules are read at most this often (the session poll runs every few
/// seconds; a minute-resolution schedule needs nothing finer).
const SCHEDULE_EVERY_MS: i64 = 15_000;
/// A keeper being started is not started again while its row has not shown
/// up yet.
const WAKE_GRACE_MS: i64 = 30_000;
/// A keeper's terminal size before anyone attaches.
const COLS: u16 = 120;
const ROWS: u16 = 40;

/// In-memory keeper bookkeeping (per process, like the prompt queue).
#[derive(Default)]
pub(crate) struct Runtime {
    items: Option<BTreeMap<String, ItemDigest>>,
    sessions: Option<BTreeMap<String, SessionStatus>>,
    /// Keeper id → since when its session sits idle.
    idle_since: HashMap<String, i64>,
    /// Keeper id → when its session was last started.
    woken_at: HashMap<String, i64>,
    last_schedule: i64,
    pub(crate) last_poll: i64,
    owner_logged: bool,
}

use store::{day_start, local, now_ms};

pub(crate) fn changed(app: &tauri::AppHandle) {
    let _ = app.emit("keepers-changed", ());
}

/// Record a call for `k`: pending when it may be delivered, skipped (with
/// the reason) when the keeper is paused or out of calls for the day. A
/// call nothing outside asked for replies where the keeper reports to.
pub(crate) fn raise(root: &Path, k: &Keeper, mut call: Call, limit: u32) -> Call {
    let mut calls = store::load_calls(root, &k.id);
    call.id = uuid::Uuid::now_v7().to_string();
    call.at = now_ms();
    if call.reply_to.is_empty() {
        call.reply_to = rules::report_label(&k.report);
    }
    if let Err(why) = rules::admit(k, &calls, limit, day_start(call.at)) {
        call.state = CallState::Skipped;
        call.note = why;
    }
    rules::push_call(&mut calls, call.clone());
    if let Err(e) = store::save_calls(root, &k.id, &calls) {
        tracing::warn!("keeper {}: calls not saved: {}", k.id, e);
    }
    call
}

/// Record a request that was refused before it became a call (a sender not
/// on the list): never dropped silently.
pub(crate) fn refuse(root: &Path, k: &Keeper, mut call: Call, why: &str) {
    let mut calls = store::load_calls(root, &k.id);
    call.id = uuid::Uuid::now_v7().to_string();
    call.at = now_ms();
    call.state = CallState::Skipped;
    call.note = why.to_string();
    rules::push_call(&mut calls, call);
    let _ = store::save_calls(root, &k.id, &calls);
}

fn settle(root: &Path, id: &str, call_id: &str, state: CallState, note: &str) {
    let mut calls = store::load_calls(root, id);
    if let Some(c) = calls.iter_mut().find(|c| c.id == call_id) {
        c.state = state;
        c.note = note.to_string();
        if state == CallState::Sent {
            c.sent_at = now_ms();
        }
    }
    if let Err(e) = store::save_calls(root, id, &calls) {
        tracing::warn!("keeper {}: calls not saved: {}", id, e);
    }
}

fn raise_for_signals(root: &Path, keepers: &[Keeper], events: &[SignalEvent], limit: u32) -> bool {
    let mut any = false;
    for ev in events {
        for k in keepers {
            for w in rules::matching_wakes(k, ev) {
                raise(
                    root,
                    k,
                    Call {
                        wake: w.id.clone(),
                        source: "signal".into(),
                        reason: ev.reason(),
                        text: rules::signal_text(&w.prompt, ev),
                        ..Default::default()
                    },
                    limit,
                );
                any = true;
            }
        }
    }
    any
}

/// Workflow signals, from `list_workflow_items`: a hand-back the attention
/// ledger reported (agent-driven only), and rises in failing checks, open
/// threads and open decisions since the last list. The digest is kept up to
/// date while keepers are off, so turning them on reports nothing stale.
pub(crate) fn observe_workflows(
    app: &tauri::AppHandle,
    state: &GuiState,
    items: &[clash::domain::workflow::WorkflowItem],
    handbacks: &[(String, String, String)],
) {
    let cur = rules::item_digests(items);
    let prev = state.keepers.lock().unwrap().items.replace(cur.clone());
    let cfg = state.config.get();
    if !cfg.keepers.enabled {
        return;
    }
    let mut events = prev
        .map(|p| rules::item_signals(&p, &cur))
        .unwrap_or_default();
    events.extend(
        handbacks
            .iter()
            .map(|(key, title, stage)| rules::handback_signal(cur.get(key), key, title, stage)),
    );
    if events.is_empty() {
        return;
    }
    let root = store::root();
    let keepers = store::list(&root);
    if raise_for_signals(&root, &keepers, &events, cfg.keepers.daily_calls) {
        changed(app);
    }
}

/// The running row of keeper `id`, if any.
fn keeper_row<'a>(sessions: &'a [Session], id: &str) -> Option<&'a Session> {
    sessions
        .iter()
        .filter(|s| s.keeper.as_deref() == Some(id))
        .find(|s| s.is_running && matches!(s.source, SessionSource::Daemon))
}

/// Run from every `list_sessions`, after the follow-up queue's own
/// deliveries (`delivered_now`): session signals, schedules, delivery of the
/// oldest pending call per keeper, and sleep.
pub(crate) async fn tick(
    app: &tauri::AppHandle,
    state: &GuiState,
    sessions: &[Session],
    prev_status: &HashMap<String, SessionStatus>,
    delivered_now: &HashSet<String>,
) {
    let cur: BTreeMap<String, SessionStatus> =
        sessions.iter().map(|s| (s.id.clone(), s.status)).collect();
    let prev = state.keepers.lock().unwrap().sessions.replace(cur);
    let cfg = state.config.get();
    if !cfg.keepers.enabled {
        return;
    }
    let root = store::root();
    let keepers = store::list(&root);
    if keepers.is_empty() {
        return;
    }
    if !store::claim_owner(&root) {
        let mut rt = state.keepers.lock().unwrap();
        if !rt.owner_logged {
            rt.owner_logged = true;
            tracing::info!("keepers: another clash runs them; this one leaves them be");
        }
        return;
    }
    let now = now_ms();
    let limit = cfg.keepers.daily_calls;
    let mut dirty = false;
    crate::keepers_outside::maybe_poll(app, state, &keepers, now);

    if let Some(prev) = prev {
        let events = rules::session_signals(&prev, sessions);
        dirty |= raise_for_signals(&root, &keepers, &events, limit);
    }

    let schedule_due = {
        let mut rt = state.keepers.lock().unwrap();
        let due = now - rt.last_schedule >= SCHEDULE_EVERY_MS;
        if due {
            rt.last_schedule = now;
        }
        due
    };
    if schedule_due {
        for k in &keepers {
            dirty |= run_schedule(&root, k, now, limit);
        }
    }

    for k in &keepers {
        let calls = store::load_calls(&root, &k.id);
        let row = keeper_row(sessions, &k.id);
        if let Some(call) = rules::next_pending(&calls) {
            let call = call.clone();
            match row {
                Some(row) => {
                    let busy = delivered_now.contains(&row.id)
                        || state.prompt_queue.lock().unwrap().count(&row.id) > 0;
                    let ready = clash::application::prompt_queue::is_ready(
                        prev_status.get(&row.id).copied(),
                        row,
                    );
                    if ready && !busy {
                        let text = prompt_for(&root, k, &call);
                        let sent = {
                            let mut control = state.control.lock().await;
                            crate::ensure_connected(&mut control).await;
                            control
                                .send_input(
                                    &row.id,
                                    &clash::application::prompt_queue::pty_paste(&text),
                                )
                                .await
                        };
                        match sent {
                            Ok(()) => settle(&root, &k.id, &call.id, CallState::Sent, ""),
                            Err(e) => settle(
                                &root,
                                &k.id,
                                &call.id,
                                CallState::Skipped,
                                &format!("not delivered: {e}"),
                            ),
                        }
                        dirty = true;
                    }
                }
                None => {
                    let recently = state
                        .keepers
                        .lock()
                        .unwrap()
                        .woken_at
                        .get(&k.id)
                        .is_some_and(|t| now - t < WAKE_GRACE_MS);
                    if !recently {
                        state
                            .keepers
                            .lock()
                            .unwrap()
                            .woken_at
                            .insert(k.id.clone(), now);
                        let text = prompt_for(&root, k, &call);
                        match wake(state, k, &text).await {
                            Ok(()) => settle(&root, &k.id, &call.id, CallState::Sent, ""),
                            Err(e) => {
                                tracing::warn!("keeper {}: not woken: {}", k.id, e);
                                settle(&root, &k.id, &call.id, CallState::Skipped, &e)
                            }
                        }
                        dirty = true;
                    }
                }
            }
        }
        dirty |= crate::keepers_outside::drain_outbox(app, &cfg, k, &root, now).await;
        dirty |= maybe_sleep(state, k, row, &calls, now, cfg.keepers.sleep_after).await;
    }
    if dirty {
        changed(app);
    }
}

/// Fire, miss or seed `k`'s scheduled wakes. Paused keepers advance their
/// clocks without recording anything, so resuming one fires nothing stale.
fn run_schedule(root: &Path, k: &Keeper, now: i64, limit: u32) -> bool {
    let mut st = store::load_state(root, &k.id);
    let before = st.clone();
    let mut raised = false;
    for w in k.wakes.iter().filter(|w| w.enabled) {
        let last = st.last_fired.get(&w.id).map(|t| local(*t));
        match rules::wake_tick(&w.on, last, local(now)) {
            Tick::Wait => {}
            Tick::Seed => {
                st.last_fired.insert(w.id.clone(), now);
            }
            Tick::Fire => {
                st.last_fired.insert(w.id.clone(), now);
                if !k.paused {
                    raise(
                        root,
                        k,
                        Call {
                            wake: w.id.clone(),
                            source: "schedule".into(),
                            reason: rules::describe_wake(&w.on),
                            text: w.prompt.clone(),
                            ..Default::default()
                        },
                        limit,
                    );
                    raised = true;
                }
            }
            Tick::Missed { due } => {
                st.last_fired.insert(w.id.clone(), now);
                if !k.paused {
                    let mut calls = store::load_calls(root, &k.id);
                    rules::push_call(
                        &mut calls,
                        Call {
                            id: uuid::Uuid::now_v7().to_string(),
                            at: now,
                            wake: w.id.clone(),
                            source: "schedule".into(),
                            reason: rules::describe_wake(&w.on),
                            state: CallState::Missed,
                            note: format!(
                                "due {} while clash was not running",
                                due.format("%a %H:%M")
                            ),
                            ..Default::default()
                        },
                    );
                    let _ = store::save_calls(root, &k.id, &calls);
                    raised = true;
                }
            }
        }
    }
    if st != before {
        if let Err(e) = store::save_state(root, &k.id, &st) {
            tracing::warn!("keeper {}: state not saved: {}", k.id, e);
        }
    }
    raised
}

fn prompt_for(root: &Path, k: &Keeper, call: &Call) -> String {
    let home = store::home(root, &k.id);
    rules::call_prompt(
        k,
        &home.to_string_lossy(),
        &store::charter_stamp(root, &k.id),
        call,
        &local(now_ms()).format("%a %H:%M").to_string(),
    )
}

/// Start `k`'s session with `prompt` as its first input: resume its
/// conversation when the registry still knows it, otherwise a new one under
/// a fresh id (a keeper whose session was killed starts over).
async fn wake(state: &GuiState, k: &Keeper, prompt: &str) -> Result<(), String> {
    let root = store::root();
    let agent = AgentKind::parse(&k.agent);
    let agents = state.agents();
    let bin = agents.bin(agent);
    if !crate::bin_available(&bin) {
        return Err(format!("{} not found ({bin})", agent.as_str()));
    }
    if !Path::new(&k.cwd).is_dir() {
        return Err(format!("{} is not a folder", k.cwd));
    }
    let reg = registry::load();
    let known = !k.session_id.is_empty()
        && registry::registered_keeper(&reg, &k.session_id).as_deref() == Some(k.id.as_str());
    let (sid, launch) = if known {
        let sid = k.session_id.clone();
        let launch = agents.relaunch_with(&reg, &sid, Some(&k.cwd), |conv| {
            crate::has_resumable_conversation(state, conv, &k.cwd)
        });
        (sid, launch)
    } else {
        let sid = uuid::Uuid::now_v7().to_string();
        let mut saved = k.clone();
        saved.session_id = sid.clone();
        store::save(&root, &saved).map_err(|e| e.to_string())?;
        registry::register_keeper(&sid, &k.name, &k.cwd, agent, &k.id);
        clash::infrastructure::hooks::save_session_name(
            state.backend.base_dir(),
            &sid,
            &k.name,
            Some(&k.cwd),
        );
        let launch = clash::infrastructure::agent::with_keeper(
            agent,
            agents.fresh(agent, &sid, &k.cwd),
            k,
            &root,
        );
        (sid, launch)
    };
    clash::infrastructure::hooks::write_session_status(state.backend.base_dir(), &sid, "starting");
    let args = clash::infrastructure::agent::with_prompt(agent, launch.args, prompt);
    let mut control = state.control.lock().await;
    crate::ensure_connected(&mut control).await;
    control
        .create_session(
            &sid,
            &launch.bin,
            &args,
            Some(&k.cwd),
            Some(k.name.clone()),
            COLS,
            ROWS,
            launch.env,
            launch.raw_startup,
        )
        .await
        .map_err(|e| format!("Failed to spawn session: {e}"))
}

/// Stash `k`'s session once it has sat idle long enough with nothing to
/// deliver and no terminal open on it (`rules::should_sleep`).
async fn maybe_sleep(
    state: &GuiState,
    k: &Keeper,
    row: Option<&Session>,
    calls: &[Call],
    now: i64,
    minutes: u32,
) -> bool {
    let Some(row) = row else {
        state.keepers.lock().unwrap().idle_since.remove(&k.id);
        return false;
    };
    let idle_since = {
        let mut rt = state.keepers.lock().unwrap();
        if row.status == SessionStatus::Waiting {
            Some(*rt.idle_since.entry(k.id.clone()).or_insert(now))
        } else {
            rt.idle_since.remove(&k.id);
            None
        }
    };
    let pending = rules::next_pending(calls).is_some()
        || state.prompt_queue.lock().unwrap().count(&row.id) > 0;
    let attached = state.attached.lock().await.contains_key(&row.id);
    if !rules::should_sleep(row.status, idle_since, now, minutes, pending, attached) {
        return false;
    }
    {
        let mut control = state.control.lock().await;
        crate::ensure_connected(&mut control).await;
        let _ = control.kill_session(&row.id).await;
    }
    clash::infrastructure::hooks::write_session_status(state.backend.base_dir(), &row.id, "idle");
    state.keepers.lock().unwrap().idle_since.remove(&k.id);
    tracing::info!("keeper {}: idle, stashed", k.id);
    true
}

// ── Commands ─────────────────────────────────────────────────────────

/// One keeper as the ◉ Keepers view shows it.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KeeperView {
    keeper: Keeper,
    home: String,
    /// Newest first, at most 40.
    calls: Vec<Call>,
    calls_today: usize,
    /// `HH:MM` per scheduled wake id, local time.
    next: BTreeMap<String, String>,
    wakes: Vec<String>,
}

#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KeeperSettingsView {
    enabled: bool,
    daily_calls: u32,
    sleep_after: u32,
    /// Whether each Slack token is set — the tokens never leave the backend.
    slack_app_set: bool,
    slack_bot_set: bool,
    /// The Socket Mode connection, in words.
    slack_status: String,
    /// Whether the remote server is on (a webhook needs it).
    remote_on: bool,
}

fn settings_view(state: &GuiState) -> KeeperSettingsView {
    let cfg = state.config.get();
    let k = cfg.keepers.clone();
    KeeperSettingsView {
        enabled: k.enabled,
        daily_calls: k.daily_calls,
        sleep_after: k.sleep_after,
        slack_app_set: !k.slack_app_token.trim().is_empty(),
        slack_bot_set: !k.slack_bot_token.trim().is_empty(),
        slack_status: crate::keepers_outside::slack_status(),
        remote_on: cfg.remote.enabled,
    }
}

fn checked_id(id: &str) -> Result<(), String> {
    if store::valid_id(id) {
        Ok(())
    } else {
        Err(format!("invalid keeper id '{id}'"))
    }
}

fn next_label(k: &Keeper, root: &Path, now: i64) -> BTreeMap<String, String> {
    let st = store::load_state(root, &k.id);
    let now = local(now);
    k.wakes
        .iter()
        .filter_map(|w| {
            let last = st.last_fired.get(&w.id).map(|t| local(*t));
            rules::next_fire(&w.on, last, now).map(|t| (w.id.clone(), rules::when_label(t, now)))
        })
        .collect()
}

#[tauri::command]
pub(crate) fn list_keepers() -> Vec<KeeperView> {
    let root = store::root();
    let now = now_ms();
    store::list(&root)
        .into_iter()
        .map(|k| {
            let mut calls = store::load_calls(&root, &k.id);
            let calls_today = rules::calls_today(&calls, day_start(now));
            calls.reverse();
            calls.truncate(40);
            KeeperView {
                home: store::home(&root, &k.id).to_string_lossy().into_owned(),
                next: next_label(&k, &root, now),
                wakes: k
                    .wakes
                    .iter()
                    .map(|w| rules::describe_wake(&w.on))
                    .collect(),
                calls,
                calls_today,
                keeper: k,
            }
        })
        .collect()
}

/// The keepers as a paired phone lists them: what the desktop's cards show,
/// minus anything only the desktop edits.
pub(crate) fn phone_keepers(app: &tauri::AppHandle) -> serde_json::Value {
    use tauri::Manager;
    let settings = settings_view(&app.state::<GuiState>());
    let views: Vec<serde_json::Value> = list_keepers()
        .into_iter()
        .map(|mut v| {
            v.calls.truncate(10);
            let mut j = serde_json::to_value(&v).unwrap_or_default();
            j["keeper"]["cwd"] = serde_json::Value::Null;
            j["home"] = serde_json::Value::Null;
            j
        })
        .collect();
    serde_json::json!({ "settings": settings, "keepers": views })
}

/// Create (empty id) or update a keeper. Its session id and creation time
/// are clash's, never the caller's.
#[tauri::command]
pub(crate) fn save_keeper(app: tauri::AppHandle, keeper: Keeper) -> Result<Keeper, String> {
    let root = store::root();
    let mut k = rules::normalize(keeper)?;
    if k.id.is_empty() {
        k.id = store::new_id(&root, &k.name);
        k.session_id = String::new();
        k.created_at = now_ms();
    } else {
        checked_id(&k.id)?;
        let old = store::load(&root, &k.id).ok_or("That keeper no longer exists")?;
        k.session_id = old.session_id;
        k.created_at = old.created_at;
    }
    store::save(&root, &k).map_err(|e| e.to_string())?;
    changed(&app);
    Ok(k)
}

/// Delete a keeper's folder. Its session, if any, is the caller's to kill
/// first (the ordinary kill path, so it is unregistered like any other).
#[tauri::command]
pub(crate) fn remove_keeper(app: tauri::AppHandle, id: String) -> Result<(), String> {
    checked_id(&id)?;
    store::remove(&store::root(), &id).map_err(|e| e.to_string())?;
    changed(&app);
    Ok(())
}

#[tauri::command]
pub(crate) fn set_keeper_paused(
    app: tauri::AppHandle,
    id: String,
    paused: bool,
) -> Result<(), String> {
    checked_id(&id)?;
    let root = store::root();
    let mut k = store::load(&root, &id).ok_or("That keeper no longer exists")?;
    k.paused = paused;
    store::save(&root, &k).map_err(|e| e.to_string())?;
    changed(&app);
    Ok(())
}

/// Call a keeper yourself: delivered like any other call, at its next idle
/// prompt, waking it first when it sleeps.
#[tauri::command]
pub(crate) fn call_keeper(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    id: String,
    text: String,
) -> Result<(), String> {
    checked_id(&id)?;
    let text = text.trim();
    if text.is_empty() {
        return Err("Say what you want the keeper to do".into());
    }
    if text.chars().count() > rules::MAX_PROMPT {
        return Err(format!(
            "A call is at most {} characters",
            rules::MAX_PROMPT
        ));
    }
    if !state.config.get().keepers.enabled {
        return Err("Keepers are off — turn them on in the Keepers view".into());
    }
    let root = store::root();
    let k = store::load(&root, &id).ok_or("That keeper no longer exists")?;
    let mut calls = store::load_calls(&root, &id);
    // A call you make is never held back by the day's limit or a pause.
    rules::push_call(
        &mut calls,
        Call {
            id: uuid::Uuid::now_v7().to_string(),
            at: now_ms(),
            source: "you".into(),
            text: text.to_string(),
            ..Default::default()
        },
    );
    store::save_calls(&root, &k.id, &calls).map_err(|e| e.to_string())?;
    changed(&app);
    Ok(())
}

/// Drop a call still waiting for delivery.
#[tauri::command]
pub(crate) fn cancel_keeper_call(
    app: tauri::AppHandle,
    id: String,
    call: String,
) -> Result<(), String> {
    checked_id(&id)?;
    let root = store::root();
    let mut calls = store::load_calls(&root, &id);
    let Some(c) = calls
        .iter_mut()
        .find(|c| c.id == call && c.state == CallState::Pending)
    else {
        return Err("That call is no longer waiting".into());
    };
    c.state = CallState::Skipped;
    c.note = "cancelled".into();
    store::save_calls(&root, &id, &calls).map_err(|e| e.to_string())?;
    changed(&app);
    Ok(())
}

const FILES: [&str; 2] = ["charter.md", "notebook.md"];

#[tauri::command]
pub(crate) fn read_keeper_file(id: String, file: String) -> Result<String, String> {
    checked_id(&id)?;
    if !FILES.contains(&file.as_str()) {
        return Err(format!("'{file}' is not a keeper file"));
    }
    Ok(std::fs::read_to_string(store::home(&store::root(), &id).join(&file)).unwrap_or_default())
}

#[tauri::command]
pub(crate) fn write_keeper_file(id: String, file: String, text: String) -> Result<(), String> {
    checked_id(&id)?;
    if !FILES.contains(&file.as_str()) {
        return Err(format!("'{file}' is not a keeper file"));
    }
    let dir = store::home(&store::root(), &id);
    if !dir.is_dir() {
        return Err("That keeper no longer exists".into());
    }
    clash::infrastructure::fs::atomic::write_atomic(&dir.join(&file), text.as_bytes())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn get_keeper_settings(state: State<'_, GuiState>) -> KeeperSettingsView {
    settings_view(&state)
}

/// Patch `[keepers]`; `None` leaves a value as it is.
#[tauri::command]
pub(crate) fn set_keeper_settings(
    state: State<'_, GuiState>,
    enabled: Option<bool>,
    daily_calls: Option<u32>,
    sleep_after: Option<u32>,
    slack_app_token: Option<String>,
    slack_bot_token: Option<String>,
) -> Result<KeeperSettingsView, String> {
    let mut sets: Vec<(&str, serde_json::Value)> = Vec::new();
    if let Some(v) = slack_app_token {
        sets.push((
            "keepers.slack_app_token",
            serde_json::Value::String(v.trim().into()),
        ));
    }
    if let Some(v) = slack_bot_token {
        sets.push((
            "keepers.slack_bot_token",
            serde_json::Value::String(v.trim().into()),
        ));
    }
    if let Some(v) = enabled {
        sets.push(("keepers.enabled", serde_json::Value::Bool(v)));
    }
    if let Some(v) = daily_calls {
        sets.push(("keepers.daily_calls", serde_json::Value::from(v)));
    }
    if let Some(v) = sleep_after {
        sets.push(("keepers.sleep_after", serde_json::Value::from(v)));
    }
    if !sets.is_empty() {
        state.config.set_json(&sets).map_err(|e| e.to_string())?;
    }
    Ok(settings_view(&state))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clash::domain::keeper::{SignalKind, Wake, WakeOn};

    /// A folder of its own per test, removed on drop.
    struct TempRoot(std::path::PathBuf);
    impl TempRoot {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("clash-keepers-{tag}-{}", uuid::Uuid::now_v7()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn keeper(root: &Path, wakes: Vec<Wake>) -> Keeper {
        let k = rules::normalize(Keeper {
            id: "ci".into(),
            name: "CI".into(),
            cwd: "/w".into(),
            wakes,
            ..Default::default()
        })
        .unwrap();
        store::save(root, &k).unwrap();
        k
    }

    #[test]
    fn a_schedule_seeds_then_fires_and_a_pause_stays_silent() {
        let tmp = TempRoot::new("schedule");
        let root = tmp.0.as_path();
        let mut k = keeper(
            root,
            vec![Wake {
                on: WakeOn::Every { minutes: 60 },
                prompt: "look".into(),
                ..Default::default()
            }],
        );
        let t0 = now_ms();
        assert!(
            !run_schedule(root, &k, t0, 24),
            "the first sight only seeds"
        );
        assert!(!run_schedule(root, &k, t0 + 59 * 60_000, 24));
        assert!(run_schedule(root, &k, t0 + 61 * 60_000, 24));
        let calls = store::load_calls(root, "ci");
        assert_eq!(calls.len(), 1);
        assert_eq!(
            (calls[0].state, calls[0].text.as_str()),
            (CallState::Pending, "look")
        );
        assert_eq!(calls[0].reason, "every hour");
        k.paused = true;
        assert!(!run_schedule(root, &k, t0 + 130 * 60_000, 24));
        assert_eq!(store::load_calls(root, "ci").len(), 1);
    }

    #[test]
    fn signals_raise_calls_until_the_day_is_used_up() {
        let tmp = TempRoot::new("signals");
        let root = tmp.0.as_path();
        let k = keeper(
            root,
            vec![Wake {
                on: WakeOn::Signal {
                    signal: SignalKind::Handback,
                    project: String::new(),
                    item: String::new(),
                },
                ..Default::default()
            }],
        );
        let ev = rules::handback_signal(None, "p/auth", "Auth", "diff-review");
        for _ in 0..3 {
            assert!(raise_for_signals(
                root,
                std::slice::from_ref(&k),
                std::slice::from_ref(&ev),
                2
            ));
        }
        let states: Vec<CallState> = store::load_calls(root, "ci")
            .iter()
            .map(|c| c.state)
            .collect();
        assert_eq!(
            states,
            [CallState::Pending, CallState::Pending, CallState::Skipped]
        );
        let other = rules::SignalEvent {
            kind: SignalKind::CiFailing,
            ..ev
        };
        assert!(!raise_for_signals(root, &[k], &[other], 2));
    }
}
