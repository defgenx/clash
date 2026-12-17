//! Agents in the browser, desktop side: the socket `clash browser` talks to,
//! the permission dialog, and each command run on a tab of clash's (asked of
//! the frontend, `gui/dist/app/browser-agent.js`) or of your Chrome
//! (`chrome.rs`). Pure rules `application::browser_agent`; `docs/gui.md` →
//! *Agents in the browser*.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use clash::application::browser_agent::{
    self as ba, Answer, Decision, History, Item, Op, Outline, Request, TabInfo,
};
use serde_json::{json, Value};
use tauri::{Emitter, Manager};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use clash::application::browser_chrome::{Engine, Profile};

use crate::page_js::{self, Shot, World};

const TOOLS: &str = include_str!("browser_agent.js");
pub(crate) const CONSOLE: &str = include_str!("browser_console.js");

/// How long the human has to answer the permission dialog.
const ASK_SECS: u64 = 120;
/// A session the human refused is not asked again for this long.
const DENIED_FOR: Duration = Duration::from_secs(120);
/// Longest a page load is waited for after an action.
const LOAD_SECS: u64 = 15;

#[derive(Default)]
pub(crate) struct Agents {
    mode: Mutex<ba::Mode>,
    engine: Mutex<(Engine, Profile)>,
    granted: Mutex<HashSet<String>>,
    denied: Mutex<HashMap<String, Instant>>,
    last_tab: Mutex<HashMap<String, String>>,
    pending: Mutex<HashMap<u64, tokio::sync::oneshot::Sender<Value>>>,
    next: AtomicU64,
    /// One permission dialog at a time.
    asking: tokio::sync::Mutex<()>,
}

/// The frontend tells the backend the `browser.agents`, `browser.engine`
/// and `browser.chrome_profile` settings at boot and on every change.
#[tauri::command]
pub(crate) fn browser_agent_settings(
    app: tauri::AppHandle,
    mode: String,
    engine: String,
    profile: String,
) {
    let agents = app.state::<Agents>();
    let mode = ba::Mode::parse(&mode);
    *agents.mode.lock().unwrap() = mode;
    *agents.engine.lock().unwrap() = (Engine::parse(&engine), Profile::parse(&profile));
    if mode == ba::Mode::Off {
        agents.granted.lock().unwrap().clear();
    }
}

/// The frontend's answer to a `browser-agent` request.
#[tauri::command]
pub(crate) fn browser_agent_reply(app: tauri::AppHandle, id: u64, value: Value) {
    if let Some(tx) = app.state::<Agents>().pending.lock().unwrap().remove(&id) {
        let _ = tx.send(value);
    }
}

/// Asks the frontend (`kind`: tabs, open, ensure, close, ask) and waits.
async fn ask_frontend(
    app: &tauri::AppHandle,
    kind: &str,
    payload: Value,
    secs: u64,
) -> Result<Value, String> {
    let agents = app.state::<Agents>();
    let id = agents.next.fetch_add(1, Ordering::Relaxed) + 1;
    let (tx, rx) = tokio::sync::oneshot::channel();
    agents.pending.lock().unwrap().insert(id, tx);
    let mut msg = json!({ "id": id, "kind": kind });
    if let (Some(m), Value::Object(p)) = (msg.as_object_mut(), payload) {
        m.extend(p);
    }
    app.emit("browser-agent", msg).map_err(|e| e.to_string())?;
    let answer = tokio::time::timeout(Duration::from_secs(secs), rx).await;
    agents.pending.lock().unwrap().remove(&id);
    match answer {
        Ok(Ok(v)) => match v.get("error").and_then(Value::as_str) {
            Some(e) => Err(e.to_string()),
            None => Ok(v),
        },
        _ => Err("the desktop app did not answer (is its window open?)".into()),
    }
}

/// Binds the socket and serves it for the app's lifetime.
pub(crate) fn start(app: tauri::AppHandle) {
    app.manage(Agents::default());
    let path = clash::infrastructure::browser_agent::socket_path();
    tauri::async_runtime::spawn(async move {
        let _ = std::fs::remove_file(&path);
        let listener = match tokio::net::UnixListener::bind(&path) {
            Ok(l) => l,
            Err(e) => {
                tracing::warn!(error = %e, path = %path.display(), "browser agents: no socket");
                return;
            }
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            let app = app.clone();
            tauri::async_runtime::spawn(async move { serve(app, stream).await });
        }
    });
}

/// Removes the socket on the way out (a dead app's socket is skipped anyway).
pub(crate) fn stop() {
    let _ = std::fs::remove_file(clash::infrastructure::browser_agent::socket_path());
}

async fn serve(app: tauri::AppHandle, stream: tokio::net::UnixStream) {
    let (read, mut write) = stream.into_split();
    let mut line = String::new();
    let mut reader = BufReader::new(read.take(ba::MAX_REQUEST as u64));
    let reply = match reader.read_line(&mut line).await {
        Ok(_) => match serde_json::from_str::<Request>(&line) {
            Ok(mut req) => match req.validate() {
                Ok(()) => handle(&app, req).await,
                Err(e) => Err(e),
            },
            Err(e) => Err(format!("unreadable request ({e})")),
        },
        Err(e) => Err(e.to_string()),
    };
    let body = match reply {
        Ok((text, data)) => json!({ "ok": true, "text": text, "data": data }),
        Err(error) => json!({ "ok": false, "error": error }),
    };
    let mut out = body.to_string();
    out.push('\n');
    let _ = write.write_all(out.as_bytes()).await;
}

/// Allowed, refused, or asked of the human.
async fn permit(app: &tauri::AppHandle, session: &str) -> Result<(), String> {
    let agents = app.state::<Agents>();
    let mode = || *agents.mode.lock().unwrap();
    let granted = || agents.granted.lock().unwrap().contains(session);
    match ba::decide(mode(), granted()) {
        Decision::Allow => return Ok(()),
        Decision::Deny => return Err(ba::DENIED_OFF.into()),
        Decision::Ask => {}
    }
    let refused_lately = |agents: &Agents| {
        agents
            .denied
            .lock()
            .unwrap()
            .get(session)
            .is_some_and(|at| at.elapsed() < DENIED_FOR)
    };
    if refused_lately(&agents) {
        return Err(ba::DENIED_NO.into());
    }
    let _one = agents.asking.lock().await;
    // Answered while this request waited for the dialog.
    match ba::decide(mode(), granted()) {
        Decision::Allow => return Ok(()),
        Decision::Deny => return Err(ba::DENIED_OFF.into()),
        Decision::Ask if refused_lately(&agents) => return Err(ba::DENIED_NO.into()),
        Decision::Ask => {}
    }
    let answer = ask_frontend(app, "ask", json!({ "session": session }), ASK_SECS)
        .await
        .ok()
        .and_then(|v| v.get("answer").and_then(Value::as_str).map(Answer::parse))
        .unwrap_or(Answer::Deny);
    match answer {
        Answer::Session | Answer::Always => {
            agents.granted.lock().unwrap().insert(session.to_string());
            if answer == Answer::Always {
                *agents.mode.lock().unwrap() = ba::Mode::On;
            }
            Ok(())
        }
        Answer::Deny => {
            agents
                .denied
                .lock()
                .unwrap()
                .insert(session.to_string(), Instant::now());
            Err(ba::DENIED_NO.into())
        }
    }
}

async fn list_tabs(app: &tauri::AppHandle) -> Result<Vec<TabInfo>, String> {
    let v = ask_frontend(app, "tabs", json!({}), 10).await?;
    serde_json::from_value(v.get("tabs").cloned().unwrap_or_default())
        .map_err(|e| format!("unreadable tab list ({e})"))
}

/// The tab's webview, created (out of sight) when the frontend had not
/// shown it yet.
async fn webview(app: &tauri::AppHandle, tab: &str) -> Result<tauri::Webview, String> {
    if let Some(wv) = crate::browser_tab(app, tab) {
        return Ok(wv);
    }
    ask_frontend(app, "ensure", json!({ "tab": tab }), 15).await?;
    crate::browser_tab(app, tab).ok_or_else(|| format!("tab {tab} did not load"))
}

/// A tab `clash browser` acts on: one of clash's own, or one of your browser's.
enum Page {
    Kit(tauri::Webview),
    Chrome(crate::chrome::Tab),
}

impl Page {
    async fn call(&self, body: &str, world: World, secs: u64) -> Result<Option<String>, String> {
        match self {
            Page::Kit(wv) => {
                page_js::call(wv, body.to_string(), world, Duration::from_secs(secs)).await
            }
            Page::Chrome(t) => t.call(body, world, secs).await,
        }
    }

    async fn navigate(&self, url: &str) -> Result<(), String> {
        match self {
            Page::Kit(wv) => {
                let parsed: tauri::Url = url.parse().map_err(|e| format!("bad url: {e}"))?;
                wv.navigate(parsed).map_err(|e| e.to_string())
            }
            Page::Chrome(t) => t.navigate(url).await,
        }
    }

    /// Runs `js` without waiting for what it does (history, reload).
    async fn run(&self, js: &str) -> Result<(), String> {
        match self {
            Page::Kit(wv) => wv.eval(js).map_err(|e| e.to_string()),
            Page::Chrome(t) => t.run(js).await,
        }
    }

    async fn snapshot(&self, css_width: f64) -> Result<Shot, String> {
        match self {
            Page::Kit(wv) => page_js::snapshot(wv, css_width).await,
            Page::Chrome(t) => t.snapshot().await,
        }
    }
}

/// The browser profile when `clash browser` drives Chrome, `None` for
/// clash's own tabs.
fn chrome_profile(app: &tauri::AppHandle) -> Option<Profile> {
    let (engine, profile) = *app.state::<Agents>().engine.lock().unwrap();
    engine
        .uses_chrome(crate::chrome::installed())
        .then_some(profile)
}

/// The tabs of the engine in use: your Chrome's, or clash's.
async fn tabs_of(app: &tauri::AppHandle, chrome: Option<Profile>) -> Result<Vec<TabInfo>, String> {
    match chrome {
        Some(profile) => crate::chrome::tabs(app, profile).await,
        None => list_tabs(app).await,
    }
}

/// Runs one page tool in an isolated world; its `{error}` is an `Err`.
async fn tool(page: &Page, op: &str, args: Value, secs: u64) -> Result<Value, String> {
    let body = format!(
        "{TOOLS}\nreturn JSON.stringify(await window.__clashAgent.run({}, {}));",
        json!(op),
        args
    );
    let out = page
        .call(&body, World::Client, secs)
        .await?
        .ok_or("the page gave no answer")?;
    let v: Value = serde_json::from_str(&out).map_err(|_| "the page gave an unreadable answer")?;
    match v.get("error").and_then(Value::as_str) {
        Some(e) => Err(ba::clean_line(e, 400)),
        None => Ok(v),
    }
}

/// Where the tab is: its URL, title and load state.
async fn where_is(page: &Page) -> Option<(String, String, bool)> {
    let v = tool(page, "where", json!({}), 5).await.ok()?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    Some((s("url"), s("title"), s("ready") == "complete"))
}

/// Waits for the tab to finish loading; its URL and title then.
async fn loaded(page: &Page) -> Option<(String, String)> {
    let until = Instant::now() + Duration::from_secs(LOAD_SECS);
    tokio::time::sleep(Duration::from_millis(250)).await;
    loop {
        // A navigation in flight answers nothing until the new page exists.
        if let Some((url, title, done)) = where_is(page).await {
            if done || Instant::now() > until {
                return Some((url, title));
            }
        } else if Instant::now() > until {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// A new tab starts on `about:blank` before it loads what it was opened
/// with: wait until it has left it, so the first command reads the page.
async fn left_blank(page: &Page, asked: &str) {
    if asked == "about:blank" {
        return;
    }
    let until = Instant::now() + Duration::from_secs(LOAD_SECS);
    while Instant::now() < until {
        match where_is(page).await {
            Some((url, _, _)) if url != "about:blank" && !url.is_empty() => return,
            _ => tokio::time::sleep(Duration::from_millis(200)).await,
        }
    }
}

/// After an action: where the tab went, when it went somewhere.
async fn after_action(page: &Page, before: Option<String>) -> Option<(String, String)> {
    tokio::time::sleep(Duration::from_millis(400)).await;
    let (url, title, done) = where_is(page).await.unwrap_or_default();
    if done && before.as_deref() == Some(url.as_str()) {
        return None;
    }
    let (url, title) = if done {
        (url, title)
    } else {
        loaded(page).await?
    };
    (before.as_deref() != Some(url.as_str())).then_some((url, title))
}

const EVAL: &str = r#"try {
  const __clashValue = await (async () => {
{{BODY}}
  })();
  const seen = new WeakSet();
  return JSON.stringify({ value: __clashValue === undefined ? null : __clashValue }, (k, v) => {
    if (typeof v === "bigint") return v.toString();
    if (typeof v === "function") return "[function]";
    if (typeof Node !== "undefined" && v instanceof Node) return "<" + v.nodeName.toLowerCase() + ">";
    if (v && typeof v === "object") {
      if (seen.has(v)) return "[circular]";
      seen.add(v);
    }
    return v;
  });
} catch (e) {
  // WebKit's stack leaves the message out.
  return JSON.stringify({ error: e instanceof Error ? `${e.name}: ${e.message}` : String(e) });
}"#;

const CONSOLE_READ: &str = r#"const r = window.__clashConsole;
if (!r) return JSON.stringify({ missing: true });
const out = { entries: r.entries.slice(), dropped: r.dropped };
if ({{CLEAR}}) { r.entries.length = 0; r.dropped = 0; }
return JSON.stringify(out);"#;

async fn handle(app: &tauri::AppHandle, req: Request) -> Result<(String, Value), String> {
    permit(app, &req.session).await?;
    let agents = app.state::<Agents>();
    let session = req.session.clone();
    let chrome = chrome_profile(app);
    match &req.op {
        Op::Tabs => {
            let mut tabs = tabs_of(app, chrome).await?;
            // clash's tabs list the title they started with: read the current one.
            if chrome.is_none() {
                for t in tabs.iter_mut() {
                    if let Some(wv) = crate::browser_tab(app, &t.tab) {
                        if let Ok(v) = tool(&Page::Kit(wv), "where", json!({}), 2).await {
                            if let Some(title) = v.get("title").and_then(Value::as_str) {
                                t.title = title.to_string();
                            }
                        }
                    }
                }
            }
            return Ok((ba::render_tabs(&tabs, &session), json!(tabs)));
        }
        Op::Open { url } => {
            let tab = match chrome {
                Some(profile) => crate::chrome::open(app, profile, url, &session).await?,
                None => {
                    let v =
                        ask_frontend(app, "open", json!({ "url": url, "session": session }), 15)
                            .await?;
                    v.get("tab")
                        .and_then(Value::as_str)
                        .ok_or("the tab did not open")?
                        .to_string()
                }
            };
            agents
                .last_tab
                .lock()
                .unwrap()
                .insert(session.clone(), tab.clone());
            activity(app, &tab, &session, "open");
            let at = match page_of(app, chrome, &tab).await {
                Ok(page) => {
                    left_blank(&page, url).await;
                    loaded(&page).await
                }
                Err(_) => None,
            };
            let text = format!(
                "Opened tab {tab}: {}\n",
                match &at {
                    Some((u, t)) => ba::page_head(u, t),
                    None => ba::page_head(url, ""),
                }
            );
            return Ok((text, json!({ "tab": tab, "url": at.map(|a| a.0) })));
        }
        _ => {}
    }
    let tabs = tabs_of(app, chrome).await?;
    let last = agents.last_tab.lock().unwrap().get(&session).cloned();
    let tab = ba::pick_tab(&tabs, req.tab.as_deref(), last.as_deref(), &session)?;
    if let Op::Close = req.op {
        let info = tabs
            .iter()
            .find(|t| t.tab == tab)
            .cloned()
            .unwrap_or_default();
        if !ba::may_close(&info, &session) {
            return Err(format!(
                "tab {tab} is not one this session opened: only the human closes it"
            ));
        }
        match chrome {
            Some(profile) => crate::chrome::close(app, profile, &tab).await?,
            None => {
                ask_frontend(app, "close", json!({ "tab": tab }), 10).await?;
            }
        }
        agents.last_tab.lock().unwrap().remove(&session);
        return Ok((format!("Closed tab {tab}\n"), json!({ "tab": tab })));
    }
    agents
        .last_tab
        .lock()
        .unwrap()
        .insert(session.clone(), tab.clone());
    activity(app, &tab, &session, req.op.name());
    let page = page_of(app, chrome, &tab).await?;
    let data_tab = json!(tab);
    match req.op {
        Op::Goto { url } => {
            page.navigate(&url).await?;
            Ok(moved(&page, &tab, &url).await)
        }
        Op::History { go } => {
            let script = match go {
                History::Back => "history.back()",
                History::Forward => "history.forward()",
                History::Reload => "location.reload()",
            };
            page.run(script).await?;
            Ok(moved(&page, &tab, "").await)
        }
        Op::Read { viewport } => {
            let v = tool(&page, "outline", json!({ "viewport": viewport }), 15).await?;
            let o: Outline =
                serde_json::from_value(v).map_err(|e| format!("unreadable outline ({e})"))?;
            Ok((ba::render_outline(&o), json!(o)))
        }
        Op::Text { target } => {
            let v = tool(&page, "text", json!({ "target": target }), 15).await?;
            let text = ba::clean_text(
                v.get("text").and_then(Value::as_str).unwrap_or(""),
                ba::MAX_TEXT,
            );
            let cut = v.get("cut").and_then(Value::as_bool).unwrap_or(false);
            let mut out = text.clone();
            if !out.ends_with('\n') {
                out.push('\n');
            }
            if cut {
                out.push_str("… (cut: `text <selector>` reads one part)\n");
            }
            Ok((out, json!({ "text": text, "cut": cut })))
        }
        Op::Find { query } => {
            let v = tool(&page, "find", json!({ "query": query }), 15).await?;
            let items: Vec<Item> =
                serde_json::from_value(v.get("items").cloned().unwrap_or_default())
                    .unwrap_or_default();
            let more = v.get("more").and_then(Value::as_u64).unwrap_or(0) as u32;
            Ok((
                ba::render_found(&query, &items, more),
                json!({ "items": items, "more": more }),
            ))
        }
        Op::Click { .. }
        | Op::Fill { .. }
        | Op::Type { .. }
        | Op::Key { .. }
        | Op::Scroll { .. } => {
            let before = where_is(&page).await.map(|w| w.0);
            let (name, args) = action_args(&req.op);
            let v = tool(&page, name, args, 15).await?;
            let to = after_action(&page, before).await;
            let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            let did = s("did");
            let note = s("note");
            let text = ba::render_action(
                &did,
                Some(&note),
                to.as_ref().map(|(u, t)| (u.as_str(), t.as_str())),
            );
            Ok((
                text,
                json!({ "did": did, "note": note, "url": to.map(|t| t.0) }),
            ))
        }
        Op::Wait {
            text,
            gone,
            selector,
            url,
            secs,
        } => {
            let args = json!({ "text": text, "gone": gone, "selector": selector, "url": url, "secs": secs });
            let v = tool(&page, "wait", args, secs + 5).await?;
            let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            Ok((
                ba::render_action("Done waiting", None, Some((&s("url"), &s("title")))),
                json!({ "url": s("url"), "title": s("title") }),
            ))
        }
        Op::Eval { code } => {
            let body = EVAL.replace("{{BODY}}", &ba::eval_body(&code));
            let out = page
                .call(&body, World::Page, 30)
                .await?
                .ok_or("the script gave no answer")?;
            let v: Value =
                serde_json::from_str(&out).map_err(|_| "unreadable answer from the script")?;
            if let Some(e) = v.get("error").and_then(Value::as_str) {
                return Err(ba::clean_text(e, 2000));
            }
            let value = v.get("value").cloned().unwrap_or(Value::Null);
            let text = match &value {
                Value::String(s) => ba::clean_text(s, ba::MAX_TEXT),
                other => ba::clean_text(
                    &serde_json::to_string_pretty(other).unwrap_or_default(),
                    ba::MAX_TEXT,
                ),
            };
            Ok((format!("{text}\n"), json!({ "value": value })))
        }
        Op::Console { errors, clear } => {
            let body = CONSOLE_READ.replace("{{CLEAR}}", if clear { "true" } else { "false" });
            let out = page.call(&body, World::Page, 5).await?.unwrap_or_default();
            let v: Value = serde_json::from_str(&out).unwrap_or_default();
            if v.get("missing").is_some() {
                return Ok((
                    "This page loaded before clash listened to its console: `reload` it, then read again.\n".into(),
                    json!({ "entries": [] }),
                ));
            }
            let entries: Vec<ba::ConsoleEntry> =
                serde_json::from_value(v.get("entries").cloned().unwrap_or_default())
                    .unwrap_or_default();
            let dropped = v.get("dropped").and_then(Value::as_u64).unwrap_or(0) as u32;
            Ok((
                ba::render_console(&entries, dropped, errors),
                json!({ "entries": entries, "dropped": dropped }),
            ))
        }
        Op::Screenshot => {
            use base64::Engine as _;
            let width = tool(&page, "where", json!({}), 5)
                .await
                .ok()
                .and_then(|v| v.get("width").and_then(Value::as_f64))
                .unwrap_or(1280.0);
            let shot = page.snapshot(width).await?;
            Ok((
                String::new(),
                json!({
                    "tab": data_tab,
                    "width": shot.width,
                    "height": shot.height,
                    "png": base64::engine::general_purpose::STANDARD.encode(&shot.png),
                }),
            ))
        }
        Op::Tabs | Op::Open { .. } | Op::Close => unreachable!("answered above"),
    }
}

/// The tab to act on, in whichever browser `clash browser` drives.
async fn page_of(
    app: &tauri::AppHandle,
    chrome: Option<Profile>,
    tab: &str,
) -> Result<Page, String> {
    Ok(match chrome {
        Some(profile) => Page::Chrome(crate::chrome::tab(app, profile, tab).await?),
        None => Page::Kit(webview(app, tab).await?),
    })
}

/// The page tool and its arguments for an action op.
fn action_args(op: &Op) -> (&'static str, Value) {
    match op {
        Op::Click { target, double } => ("click", json!({ "target": target, "double": double })),
        Op::Fill { target, value } => ("fill", json!({ "target": target, "value": value })),
        Op::Type { text } => ("type", json!({ "text": text })),
        Op::Key { key } => ("key", json!({ "key": key })),
        Op::Scroll { to } => ("scroll", json!({ "to": to })),
        _ => ("where", json!({})),
    }
}

/// After a navigation: the page it landed on.
async fn moved(page: &Page, tab: &str, asked: &str) -> (String, Value) {
    match loaded(page).await {
        Some((url, title)) => (
            ba::render_action(&format!("Tab {tab} loaded"), None, Some((&url, &title))),
            json!({ "tab": tab, "url": url, "title": title }),
        ),
        None => (
            format!("Tab {tab} is loading {asked}\n"),
            json!({ "tab": tab, "url": asked }),
        ),
    }
}

/// Tells the frontend an agent is acting on a tab (its chrome says so).
fn activity(app: &tauri::AppHandle, tab: &str, session: &str, op: &str) {
    let _ = app.emit(
        "browser-agent-activity",
        json!({ "tab": tab, "session": session, "op": op }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scripts_are_filled_in() {
        let body = EVAL.replace("{{BODY}}", &ba::eval_body("1 + 1"));
        assert!(body.contains("return (\n1 + 1\n);"));
        assert!(!body.contains("{{"));
        assert!(CONSOLE_READ
            .replace("{{CLEAR}}", "true")
            .contains("if (true)"));
        // The tools install once and answer through one entry point.
        assert!(TOOLS.contains("if (!window.__clashAgent)"));
        assert!(TOOLS.contains("async run(op, args)"));
        for tool in [
            "outline", "text", "find", "click", "fill", "type", "key", "scroll", "wait", "where",
        ] {
            assert!(
                TOOLS.contains(&format!("    {tool}("))
                    || TOOLS.contains(&format!("    async {tool}(")),
                "no tool {tool}"
            );
        }
        assert!(CONSOLE.contains("__clashConsole"));
    }

    #[test]
    fn every_action_op_names_a_page_tool() {
        use ba::{ScrollTo, Target};
        for op in [
            Op::Click {
                target: Target::Ref(1),
                double: false,
            },
            Op::Fill {
                target: Target::Ref(1),
                value: "x".into(),
            },
            Op::Type { text: "x".into() },
            Op::Key {
                key: "Enter".into(),
            },
            Op::Scroll { to: ScrollTo::Down },
        ] {
            let (name, _) = action_args(&op);
            assert_ne!(name, "where", "{op:?}");
            assert!(TOOLS.contains(&format!("    {name}(")), "{name}");
        }
    }
}

/// Each installed agent CLI and which browser tools its sessions have
/// (Settings → General). Blocking: some CLIs answer through their own commands.
#[tauri::command]
pub(crate) async fn agent_browser_list(
    app: tauri::AppHandle,
) -> Result<Vec<clash::infrastructure::agent_browser::AgentBrowser>, String> {
    let cfg = app.state::<crate::GuiState>().config.get();
    tauri::async_runtime::spawn_blocking(move || clash::infrastructure::agent_browser::list(&cfg))
        .await
        .map_err(|e| e.to_string())
}

/// Gives `agent`'s sessions `choice`: `off`, `clash` or `claude-in-chrome`.
#[tauri::command]
pub(crate) async fn agent_browser_set(
    app: tauri::AppHandle,
    agent: String,
    choice: String,
) -> Result<(), String> {
    let cfg = app.state::<crate::GuiState>().config.get();
    tauri::async_runtime::spawn_blocking(move || {
        clash::infrastructure::agent_browser::set(&cfg, &agent, &choice)
    })
    .await
    .map_err(|e| e.to_string())?
}
