//! Agents in your own browser, desktop side: one DevTools connection to a
//! Chrome-family browser — your running one (its remote debugging turned on
//! by you), or one clash starts on a separate profile — and a tab of it as a
//! page `browser_agent` acts on. Pure rules: `application::browser_chrome`.
//! Contract: `docs/gui.md` → *Agents in the browser* → *In your Chrome*.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use clash::application::browser_agent::TabInfo;
use clash::application::browser_chrome::{self as bc, Profile, TabIds, Target};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tauri::Manager;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

use crate::page_js::{Shot, World};

/// Your browser asks you to allow the connection: give the human time.
const CONNECT_SECS: u64 = 90;
/// A separate profile's browser has this long to come up.
const LAUNCH_SECS: u64 = 25;
/// The isolated world the page tools run in.
const WORLD: &str = "clash";

type Waiters = Arc<std::sync::Mutex<HashMap<u64, oneshot::Sender<Value>>>>;

/// One DevTools websocket: commands out, answers matched back by id.
pub(crate) struct Conn {
    out: mpsc::UnboundedSender<String>,
    waiters: Waiters,
    next: AtomicU64,
}

impl Conn {
    async fn open(url: &str) -> Result<Arc<Conn>, String> {
        let (ws, _) = tokio::time::timeout(
            Duration::from_secs(CONNECT_SECS),
            tokio_tungstenite::connect_async(url),
        )
        .await
        .map_err(|_| {
            "the browser did not accept the connection in time (did it ask you to allow it?)"
        })?
        .map_err(|e| format!("could not connect to the browser ({e})"))?;
        let (mut sink, mut stream) = ws.split();
        let (out, mut rx) = mpsc::unbounded_channel::<String>();
        let waiters: Waiters = Arc::default();
        tauri::async_runtime::spawn(async move {
            while let Some(text) = rx.recv().await {
                if sink.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
        });
        let w = waiters.clone();
        tauri::async_runtime::spawn(async move {
            while let Some(Ok(msg)) = stream.next().await {
                let Message::Text(text) = msg else { continue };
                let Ok(v) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                if let Some(id) = v.get("id").and_then(Value::as_u64) {
                    if let Some(tx) = w.lock().unwrap().remove(&id) {
                        let _ = tx.send(v);
                    }
                }
            }
            // The browser went away: every caller still waiting hears so.
            w.lock().unwrap().clear();
        });
        Ok(Arc::new(Conn {
            out,
            waiters,
            next: AtomicU64::new(1),
        }))
    }

    fn alive(&self) -> bool {
        !self.out.is_closed()
    }

    /// One DevTools command; its `error` is an `Err`.
    async fn call(
        &self,
        method: &str,
        params: Value,
        session: Option<&str>,
        secs: u64,
    ) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut msg = json!({ "id": id, "method": method, "params": params });
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        let (tx, rx) = oneshot::channel();
        self.waiters.lock().unwrap().insert(id, tx);
        if self.out.send(msg.to_string()).is_err() {
            self.waiters.lock().unwrap().remove(&id);
            return Err("the browser closed the connection".into());
        }
        let answer = tokio::time::timeout(Duration::from_secs(secs), rx).await;
        self.waiters.lock().unwrap().remove(&id);
        let v = match answer {
            Ok(Ok(v)) => v,
            Ok(Err(_)) => return Err("the browser closed the connection".into()),
            Err(_) => return Err(format!("the browser did not answer {method} in time")),
        };
        if let Some(e) = v.get("error") {
            return Err(e
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("the browser refused")
                .to_string());
        }
        Ok(v.get("result").cloned().unwrap_or(Value::Null))
    }
}

/// What clash knows of the browser it drives.
#[derive(Default)]
pub(crate) struct Chrome {
    conn: Option<Arc<Conn>>,
    browser: String,
    ids: TabIds,
    sessions: HashMap<String, String>,
    worlds: HashMap<String, (String, i64)>,
    opened_by: HashMap<String, String>,
}

pub(crate) struct State(tokio::sync::Mutex<Chrome>);

pub(crate) fn manage(app: &tauri::AppHandle) {
    app.manage(State(tokio::sync::Mutex::new(Chrome::default())));
}

fn home() -> std::path::PathBuf {
    dirs::home_dir().unwrap_or_default()
}

/// Whether a Chrome-family browser is on this machine.
pub(crate) fn installed() -> bool {
    bc::browsers(cfg!(target_os = "macos"))
        .iter()
        .any(|b| b.binaries.iter().any(|p| std::path::Path::new(p).exists()))
}

/// The connection, opened (and the browser started, for a separate
/// profile) when there is none yet.
async fn conn(app: &tauri::AppHandle, profile: Profile) -> Result<(Arc<Conn>, String), String> {
    let state = app.state::<State>();
    let mut c = state.0.lock().await;
    if let Some(conn) = c.conn.as_ref().filter(|c| c.alive()) {
        return Ok((conn.clone(), c.browser.clone()));
    }
    // A new connection: the old sessions and worlds belong to the old one.
    c.sessions.clear();
    c.worlds.clear();
    let (conn, browser) = match profile {
        Profile::Yours => connect_yours().await?,
        Profile::Separate => connect_separate().await?,
    };
    c.conn = Some(conn.clone());
    c.browser = browser.clone();
    Ok((conn, browser))
}

async fn connect_yours() -> Result<(Arc<Conn>, String), String> {
    let mut first_installed = None;
    for b in bc::browsers(cfg!(target_os = "macos")) {
        if b.binaries.iter().any(|p| std::path::Path::new(p).exists()) {
            first_installed.get_or_insert(b.name);
        }
        let file = home().join(b.data_dir).join(bc::PORT_FILE);
        let Some(url) = std::fs::read_to_string(&file)
            .ok()
            .as_deref()
            .and_then(bc::endpoint)
        else {
            continue;
        };
        match Conn::open(&url).await {
            Ok(conn) => return Ok((conn, b.name.to_string())),
            Err(e) => tracing::info!(browser = b.name, error = %e, "chrome: not reachable"),
        }
    }
    Err(match first_installed {
        Some(name) => bc::not_reachable(name),
        None => {
            "no Chrome-family browser (Chrome, Brave, Edge, Chromium, Vivaldi) is installed".into()
        }
    })
}

async fn connect_separate() -> Result<(Arc<Conn>, String), String> {
    let profile = bc::separate_profile(&clash::infrastructure::config::Config::clash_data_dir());
    let file = profile.join(bc::PORT_FILE);
    let b = bc::browsers(cfg!(target_os = "macos"))
        .iter()
        .find_map(|b| {
            b.binaries
                .iter()
                .find(|p| std::path::Path::new(p).exists())
                .map(|p| (b.name, *p))
        })
        .ok_or("no Chrome-family browser (Chrome, Brave, Edge, Chromium, Vivaldi) is installed")?;
    // Already running on that profile.
    if let Some(url) = std::fs::read_to_string(&file)
        .ok()
        .as_deref()
        .and_then(bc::endpoint)
    {
        if let Ok(conn) = Conn::open(&url).await {
            return Ok((conn, b.0.to_string()));
        }
    }
    std::fs::create_dir_all(&profile).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&file);
    // The browser outlives clash: it is the human's window too.
    clash::infrastructure::detached::spawn_reaped(
        std::process::Command::new(b.1)
            .args(bc::launch_args(&profile))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    )
    .map_err(|e| format!("could not start {} ({e})", b.0))?;
    for _ in 0..(LAUNCH_SECS * 4) {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if let Some(url) = std::fs::read_to_string(&file)
            .ok()
            .as_deref()
            .and_then(bc::endpoint)
        {
            return Ok((Conn::open(&url).await?, b.0.to_string()));
        }
    }
    Err(format!("{} did not open its debugging port in time", b.0))
}

async fn targets(conn: &Conn) -> Result<Vec<Target>, String> {
    let v = conn.call("Target.getTargets", json!({}), None, 10).await?;
    Ok(
        serde_json::from_value(v.get("targetInfos").cloned().unwrap_or_default())
            .unwrap_or_default(),
    )
}

/// The browser's tabs, the one on screen first among the visible ones.
pub(crate) async fn tabs(app: &tauri::AppHandle, profile: Profile) -> Result<Vec<TabInfo>, String> {
    let (conn, browser) = conn(app, profile).await?;
    let all = targets(&conn).await?;
    let mut visible = Vec::new();
    for t in all.iter().filter(|t| bc::is_tab(t)) {
        if let Ok(tab) = attach(app, &conn, &t.target_id).await {
            let seen = evaluate(&conn, &tab, "document.visibilityState", None, 3).await;
            if seen.ok().flatten().as_deref() == Some("visible") {
                visible.push(t.target_id.clone());
            }
        }
    }
    let state = app.state::<State>();
    let mut c = state.0.lock().await;
    let opened = c.opened_by.clone();
    Ok(bc::tab_list(&all, &mut c.ids, &browser, &visible, |id| {
        opened.get(id).cloned()
    }))
}

/// A DevTools session on the target, made once per connection, with the
/// console ring installed in its page world.
async fn attach(app: &tauri::AppHandle, conn: &Conn, target: &str) -> Result<String, String> {
    let state = app.state::<State>();
    if let Some(s) = state.0.lock().await.sessions.get(target) {
        return Ok(s.clone());
    }
    let v = conn
        .call(
            "Target.attachToTarget",
            json!({ "targetId": target, "flatten": true }),
            None,
            10,
        )
        .await?;
    let session = v
        .get("sessionId")
        .and_then(Value::as_str)
        .ok_or("the browser gave no session")?
        .to_string();
    let console = crate::browser_agent::CONSOLE;
    let _ = conn
        .call(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": console }),
            Some(&session),
            5,
        )
        .await;
    let _ = evaluate(conn, &session, console, None, 5).await;
    state
        .0
        .lock()
        .await
        .sessions
        .insert(target.to_string(), session.clone());
    Ok(session)
}

/// `Runtime.evaluate`, awaited, by value; a thrown error is an `Err`.
async fn evaluate(
    conn: &Conn,
    session: &str,
    expression: &str,
    context: Option<i64>,
    secs: u64,
) -> Result<Option<String>, String> {
    let mut params = json!({
        "expression": expression,
        "awaitPromise": true,
        "returnByValue": true,
    });
    if let Some(ctx) = context {
        params["contextId"] = json!(ctx);
    }
    let v = conn
        .call("Runtime.evaluate", params, Some(session), secs)
        .await?;
    if let Some(ex) = v.get("exceptionDetails") {
        let msg = ex
            .pointer("/exception/description")
            .or_else(|| ex.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("the script failed");
        return Err(msg.lines().next().unwrap_or(msg).to_string());
    }
    Ok(v.pointer("/result/value")
        .and_then(Value::as_str)
        .map(str::to_string))
}

/// One tab of the browser, as `browser_agent` acts on it.
pub(crate) struct Tab {
    app: tauri::AppHandle,
    conn: Arc<Conn>,
    target: String,
    session: String,
}

/// The tab behind a short id.
pub(crate) async fn tab(
    app: &tauri::AppHandle,
    profile: Profile,
    short: &str,
) -> Result<Tab, String> {
    let (conn, _) = conn(app, profile).await?;
    let target = app
        .state::<State>()
        .0
        .lock()
        .await
        .ids
        .target(short)
        .map(str::to_string)
        .ok_or_else(|| format!("no browser tab {short}"))?;
    let session = attach(app, &conn, &target).await?;
    Ok(Tab {
        app: app.clone(),
        conn,
        target,
        session,
    })
}

/// A new tab in the background; it is `session`'s.
pub(crate) async fn open(
    app: &tauri::AppHandle,
    profile: Profile,
    url: &str,
    session: &str,
) -> Result<String, String> {
    let (conn, _) = conn(app, profile).await?;
    let v = conn
        .call(
            "Target.createTarget",
            json!({ "url": url, "background": true }),
            None,
            15,
        )
        .await?;
    let target = v
        .get("targetId")
        .and_then(Value::as_str)
        .ok_or("the tab did not open")?
        .to_string();
    let state = app.state::<State>();
    let mut c = state.0.lock().await;
    if !session.is_empty() {
        c.opened_by.insert(target.clone(), session.to_string());
    }
    Ok(c.ids.short(&target))
}

pub(crate) async fn close(
    app: &tauri::AppHandle,
    profile: Profile,
    short: &str,
) -> Result<(), String> {
    let t = tab(app, profile, short).await?;
    t.conn
        .call(
            "Target.closeTarget",
            json!({ "targetId": t.target }),
            None,
            10,
        )
        .await?;
    let state = app.state::<State>();
    let mut c = state.0.lock().await;
    c.sessions.remove(&t.target);
    c.worlds.remove(&t.target);
    c.opened_by.remove(&t.target);
    Ok(())
}

impl Tab {
    /// The isolated world of the tab's current document, made once per
    /// document so the page tools keep their refs between commands.
    async fn world(&self) -> Result<i64, String> {
        let tree = self
            .conn
            .call("Page.getFrameTree", json!({}), Some(&self.session), 5)
            .await?;
        let frame = tree
            .pointer("/frameTree/frame")
            .ok_or("the tab has no page")?;
        let id = frame.get("id").and_then(Value::as_str).unwrap_or_default();
        let loader = frame
            .get("loaderId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let state = self.app.state::<State>();
        if let Some((l, ctx)) = state.0.lock().await.worlds.get(&self.target) {
            if l == loader {
                return Ok(*ctx);
            }
        }
        let v = self
            .conn
            .call(
                "Page.createIsolatedWorld",
                json!({ "frameId": id, "worldName": WORLD }),
                Some(&self.session),
                5,
            )
            .await?;
        let ctx = v
            .get("executionContextId")
            .and_then(Value::as_i64)
            .ok_or("the browser made no script world")?;
        state
            .0
            .lock()
            .await
            .worlds
            .insert(self.target.clone(), (loader.to_string(), ctx));
        Ok(ctx)
    }

    /// `body` as an async function body, in `world`; the string it returns.
    pub(crate) async fn call(
        &self,
        body: &str,
        world: World,
        secs: u64,
    ) -> Result<Option<String>, String> {
        let expr = format!("(async () => {{\n{body}\n}})()");
        match world {
            World::Page => evaluate(&self.conn, &self.session, &expr, None, secs).await,
            World::Client => {
                let ctx = self.world().await?;
                match evaluate(&self.conn, &self.session, &expr, Some(ctx), secs).await {
                    Err(e) if e.contains("context") => {
                        // The document changed under the cached world.
                        self.app
                            .state::<State>()
                            .0
                            .lock()
                            .await
                            .worlds
                            .remove(&self.target);
                        let ctx = self.world().await?;
                        evaluate(&self.conn, &self.session, &expr, Some(ctx), secs).await
                    }
                    other => other,
                }
            }
        }
    }

    pub(crate) async fn navigate(&self, url: &str) -> Result<(), String> {
        let v = self
            .conn
            .call(
                "Page.navigate",
                json!({ "url": url }),
                Some(&self.session),
                15,
            )
            .await?;
        match v.get("errorText").and_then(Value::as_str) {
            Some(e) if !e.is_empty() => Err(format!("the page did not load ({e})")),
            _ => Ok(()),
        }
    }

    /// Runs `js` in the page without waiting for what it does.
    pub(crate) async fn run(&self, js: &str) -> Result<(), String> {
        self.conn
            .call(
                "Runtime.evaluate",
                json!({ "expression": js }),
                Some(&self.session),
                5,
            )
            .await
            .map(|_| ())
    }

    /// The viewport as a PNG, one pixel per CSS pixel. A tab in the
    /// background draws nothing, so it is brought to the front when the
    /// first try gets no picture.
    pub(crate) async fn snapshot(&self) -> Result<Shot, String> {
        use base64::Engine as _;
        let size = evaluate(
            &self.conn,
            &self.session,
            "JSON.stringify({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio || 1 })",
            None,
            5,
        )
        .await?
        .unwrap_or_default();
        let size: Value = serde_json::from_str(&size).unwrap_or_default();
        let w = size
            .get("w")
            .and_then(Value::as_f64)
            .unwrap_or(1280.0)
            .max(1.0);
        let h = size
            .get("h")
            .and_then(Value::as_f64)
            .unwrap_or(800.0)
            .max(1.0);
        let dpr = size
            .get("dpr")
            .and_then(Value::as_f64)
            .unwrap_or(1.0)
            .max(0.1);
        let params = json!({
            "format": "png",
            "clip": { "x": 0, "y": 0, "width": w, "height": h, "scale": 1.0 / dpr },
        });
        let shot = match self
            .conn
            .call(
                "Page.captureScreenshot",
                params.clone(),
                Some(&self.session),
                8,
            )
            .await
        {
            Ok(v) => v,
            Err(_) => {
                let _ = self
                    .conn
                    .call("Page.bringToFront", json!({}), Some(&self.session), 5)
                    .await;
                self.conn
                    .call("Page.captureScreenshot", params, Some(&self.session), 10)
                    .await?
            }
        };
        let png = base64::engine::general_purpose::STANDARD
            .decode(shot.get("data").and_then(Value::as_str).unwrap_or(""))
            .map_err(|_| "the browser gave an unreadable picture")?;
        Ok(Shot {
            png,
            width: w.round() as u64,
            height: h.round() as u64,
        })
    }
}

/// Opens Chrome's remote-debugging switch (`chrome://inspect`) in the
/// first Chrome-family browser installed, for the human to turn it on.
#[tauri::command]
pub(crate) fn browser_chrome_setup() -> Result<String, String> {
    let (name, bin) = bc::browsers(cfg!(target_os = "macos"))
        .iter()
        .find_map(|b| {
            b.binaries
                .iter()
                .find(|p| std::path::Path::new(p).exists())
                .map(|p| (b.name, *p))
        })
        .ok_or("no Chrome-family browser is installed")?;
    let url = "chrome://inspect/#remote-debugging";
    // On macOS the running browser takes the URL through its app bundle.
    let app = bin
        .split("/Contents/MacOS/")
        .next()
        .filter(|_| cfg!(target_os = "macos"));
    let spawned = clash::infrastructure::detached::spawn_reaped(&mut match app {
        Some(app) => {
            let mut c = std::process::Command::new("open");
            c.args(["-a", app, url]);
            c
        }
        None => {
            let mut c = std::process::Command::new(bin);
            c.arg(url);
            c
        }
    });
    spawned.map_err(|e| format!("could not open {name} ({e})"))?;
    Ok(name.to_string())
}

/// Each installed agent CLI and which browser tools its sessions have
/// (Settings → General). Blocking: some CLIs answer through their own CLI.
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
