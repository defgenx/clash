//! The phone remote's server: the phone page and a token-guarded API, served
//! from this GUI process when `remote.enabled` is on. Reads are always on;
//! acting on a session needs `remote.actions` too. Decisions
//! (token check, status, bind rules) are `clash::application::remote`; the
//! design and the security model are `docs/remote.md`.

use clash::infrastructure::clock::now_ms;
use std::io::Read;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use axum::extract::{Path as AxPath, State as AxState};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use clash::application::conversation_input as input;
use clash::application::pair_guard as guard;
use clash::application::remote as core;
use clash::application::remote_workflow as wf;
use clash::infrastructure::config::Config;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::GuiState;

/// When this process started serving the GUI (epoch ms).
static STARTED_AT: OnceLock<i64> = OnceLock::new();
/// The server currently listening, if any.
static RUNNING: Mutex<Option<Running>> = Mutex::new(None);
/// Why the last start failed, shown in Settings.
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);
/// Why the server listens elsewhere than `remote.bind` (`tunnel::server_addr`).
static BIND_NOTE: Mutex<Option<String>> = Mutex::new(None);
/// The paired devices; every `/api/*` call must present one's token. Empty =
/// nobody. Mirrors `remote-devices.json`.
static DEVICES: Mutex<Vec<core::PairedDevice>> = Mutex::new(Vec::new());
/// The open pairing window, while this machine shows a code.
static PAIRING: Mutex<Option<core::PairingWindow>> = Mutex::new(None);
/// The desktop's current look (theme colours, terminal palette and font), as
/// its frontend last pushed it: the phone page paints itself with it.
static APPEARANCE: Mutex<Option<serde_json::Value>> = Mutex::new(None);
/// The desktop's workspaces (names and the sessions each owns), from the
/// last gui-state.json the frontend saved or loaded: the phone switches
/// between them as the sidebar does.
static WORKSPACES: Mutex<Option<serde_json::Value>> = Mutex::new(None);
/// The keys of the Inbox rows the desktop hides as read, as its frontend
/// last pushed them: every device hides the same cards. The desktop owns
/// the list; a device asks through `/api/inbox/read`.
static INBOX_READ: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The most rows kept as read, and the longest key of one.
const MAX_READ_ROWS: usize = 500;
const MAX_ROW_KEY: usize = 300;

/// The frontend's list of rows hidden as read, pushed whenever it changes.
#[tauri::command]
pub(crate) fn set_remote_inbox_read(keys: Vec<String>) {
    let mut keys: Vec<String> = keys
        .into_iter()
        .filter(|k| !k.is_empty() && k.len() <= MAX_ROW_KEY)
        .take(MAX_READ_ROWS)
        .collect();
    keys.sort();
    keys.dedup();
    *INBOX_READ.lock().unwrap() = keys;
}

/// A device marked `key` read (or not): shown at once to every device, and
/// confirmed by the desktop's next push.
fn note_inbox_read(key: &str, read: bool) -> bool {
    let mut held = INBOX_READ.lock().unwrap();
    held.retain(|k| k != key);
    if read {
        if held.len() >= MAX_READ_ROWS {
            return false;
        }
        held.push(key.to_string());
        held.sort();
    }
    true
}

/// The new Insights suggestions as the frontend last pushed them (`{ runId,
/// finishedAt, items }`): every device's Inbox shows them. The desktop owns
/// them; a device decides on one through `/api/insights/act`.
static INSIGHTS: Mutex<Option<serde_json::Value>> = Mutex::new(None);
/// Every open suggestion, as the desktop's Insights page groups them
/// (`{ runId, finishedAt, summary, groups: [{ id, label, hint, cards }] }`):
/// the phone's Insights tab lists them.
static SUGGESTIONS: Mutex<Option<serde_json::Value>> = Mutex::new(None);
/// The largest pushed list kept, serialized.
const MAX_INSIGHTS_BYTES: usize = 128 * 1024;

/// The frontend's new suggestions and every open one, pushed whenever they
/// change.
#[tauri::command]
pub(crate) fn set_remote_insights(
    news: Option<serde_json::Value>,
    open: Option<serde_json::Value>,
) {
    let fits = |v: &serde_json::Value| v.to_string().len() <= MAX_INSIGHTS_BYTES;
    *INSIGHTS.lock().unwrap() = news.filter(fits);
    *SUGGESTIONS.lock().unwrap() = open.filter(fits);
}

/// May a device do `what` to suggestion `identity`: one of the pushed
/// suggestions (new or open), and to start it, one the desktop marked `remote`.
fn insight_allowed(
    news: Option<&serde_json::Value>,
    open: Option<&serde_json::Value>,
    identity: &str,
    what: &str,
) -> bool {
    let listed = news
        .and_then(|n| n["items"].as_array())
        .into_iter()
        .flatten()
        .chain(
            open.and_then(|o| o["groups"].as_array())
                .into_iter()
                .flatten()
                .filter_map(|g| g["cards"].as_array())
                .flatten(),
        )
        .find(|it| it["identity"] == identity);
    match (listed, what) {
        (Some(_), "done" | "dismiss") => true,
        (Some(it), "act") => it["remote"] == true,
        _ => false,
    }
}

struct Running {
    addr: SocketAddr,
    stop: tokio::sync::oneshot::Sender<()>,
}

/// When a paired device last called the API (epoch ms; 0 = never).
static DEVICE_AT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// Lists older than this are rebuilt for a watching device.
const SESSIONS_STALE_MS: i64 = 2_500;
const WORKFLOWS_STALE_MS: i64 = 10_000;

/// Keep what a watching device reads fresh. The lists are built by the
/// desktop's own refresh, which a hidden, minimised or locked Mac's webview
/// throttles to a crawl — exactly when a phone is used — so while a device
/// calls, the server runs the same refresh itself once it has gone quiet
/// (`core::heartbeat_due`). A device's request never runs it: a burst of
/// polls costs no more than one refresh a tick.
pub(crate) fn spawn_heartbeat(app: AppHandle) {
    use std::sync::atomic::Ordering::Relaxed;
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            if listening().is_none() {
                continue;
            }
            let device_at = DEVICE_AT.load(Relaxed);
            let state = app.state::<GuiState>();
            let now = now_ms();
            let sessions_at = state.sessions_at.load(Relaxed);
            if core::heartbeat_due(now, device_at, sessions_at, SESSIONS_STALE_MS) {
                if let Err(e) = crate::list_sessions(app.clone(), app.state()).await {
                    tracing::warn!("remote: session refresh failed: {e}");
                }
            }
            let workflows_at = state.workflows_at.load(Relaxed);
            if core::heartbeat_due(now, device_at, workflows_at, WORKFLOWS_STALE_MS) {
                if let Err(e) =
                    crate::workflows::list_workflow_items(app.clone(), app.state()).await
                {
                    tracing::warn!("remote: workflow refresh failed: {e}");
                }
            }
        }
    });
}

/// Record the process start; called once from `setup`.
pub(crate) fn mark_started() {
    let _ = STARTED_AT.set(now_ms());
}

/// Where the device and peer lists live. Tests get a folder of their own:
/// they pair made-up devices with tokens written in this file.
pub(crate) fn data_dir() -> PathBuf {
    #[cfg(test)]
    {
        let dir = std::env::temp_dir().join(format!("clash-remote-tests-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }
    #[cfg(not(test))]
    Config::clash_data_dir()
}

/// The one token every pairing shared before each device had its own; adopted
/// once as a device, then removed.
fn legacy_token_path() -> PathBuf {
    data_dir().join("remote-token")
}

fn devices_path() -> PathBuf {
    data_dir().join("remote-devices.json")
}

fn blocks_path() -> PathBuf {
    data_dir().join("remote-blocks.json")
}

/// Callers that typed wrong pairing codes (`pair_guard`); `None` until read.
static BLOCKS: Mutex<Option<Vec<guard::Offender>>> = Mutex::new(None);

/// Change the wrong-code records, on disk and in memory, under one lock.
fn update_blocks<T>(change: impl FnOnce(&[guard::Offender]) -> (Vec<guard::Offender>, T)) -> T {
    let mut held = BLOCKS.lock().unwrap();
    let list = held.get_or_insert_with(|| {
        std::fs::read_to_string(blocks_path())
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    });
    let (next, out) = change(list);
    if next != *list {
        match serde_json::to_vec_pretty(&next) {
            Ok(body) => {
                if let Err(e) = write_private(&blocks_path(), &body) {
                    tracing::warn!("remote: could not save the pairing blocks: {e}");
                }
            }
            Err(e) => tracing::warn!("remote: could not encode the pairing blocks: {e}"),
        }
        *list = next;
    }
    out
}

/// The connection's peer and the local address it reached, put on every
/// request by `serve`.
#[derive(Clone, Copy)]
struct Peer(SocketAddr, Option<SocketAddr>);

/// The MAC this machine's neighbour table holds for `ip`: Linux's
/// `/proc/net/arp` (many distributions ship no `arp`), else `arp -n`.
fn neighbour_mac(ip: std::net::Ipv4Addr) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let table = std::fs::read_to_string("/proc/net/arp").ok()?;
        guard::parse_proc_arp(&table, &ip.to_string())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let mut arp = std::process::Command::new("/usr/sbin/arp");
        arp.args(["-n", &ip.to_string()]);
        let out =
            clash::infrastructure::connections::run_bounded(arp, std::time::Duration::from_secs(2))
                .ok()?;
        guard::parse_arp_mac(&out.stdout)
    }
}

/// A pairing caller's marks: its address (a local proxy's `X-Forwarded-For`
/// counts), the id its page keeps, and the MAC when this machine's ARP table
/// knows the address — only for a device on this network.
async fn pair_caller(peer: Option<Peer>, headers: &HeaderMap, device: &str) -> guard::Caller {
    let forwarded = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok());
    let ip = guard::caller_ip(
        peer.map(|p| p.0.ip()),
        peer.and_then(|p| p.1).map(|l| l.ip()),
        forwarded,
    );
    let mac = match ip.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v4)) if v4.is_private() || v4.is_link_local() => {
            tokio::task::spawn_blocking(move || neighbour_mac(v4))
                .await
                .ok()
                .flatten()
                .unwrap_or_default()
        }
        _ => String::new(),
    };
    guard::Caller {
        ip,
        device_id: guard::clean_device_id(device),
        mac,
    }
}

pub(crate) fn hostname() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: the buffer is valid for its length; gethostname NUL-terminates
    // on success (and we cap at the buffer either way).
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
    if rc != 0 {
        return "this computer".to_string();
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

/// This machine's IPv4 interfaces (name, address), for `bind_choices`.
fn ipv4_interfaces() -> Vec<(String, std::net::Ipv4Addr)> {
    let mut out = Vec::new();
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills `head` with a list we walk read-only and free
    // once with freeifaddrs; every pointer is null-checked before use.
    unsafe {
        if libc::getifaddrs(&mut head) != 0 {
            return out;
        }
        let mut cur = head;
        while !cur.is_null() {
            let ifa = &*cur;
            if !ifa.ifa_addr.is_null() && i32::from((*ifa.ifa_addr).sa_family) == libc::AF_INET {
                let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                let ip = std::net::Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                let name = std::ffi::CStr::from_ptr(ifa.ifa_name)
                    .to_string_lossy()
                    .into_owned();
                out.push((name, ip));
            }
            cur = ifa.ifa_next;
        }
        libc::freeifaddrs(head);
    }
    out
}

/// The pairing link as an SVG QR code, for a phone's camera.
fn qr_svg(url: &str) -> Option<String> {
    let code = qrcode::QrCode::new(url.as_bytes()).ok()?;
    Some(
        code.render::<qrcode::render::svg::Color>()
            .min_dimensions(200, 200)
            .quiet_zone(true)
            .build(),
    )
}

/// 8 bytes from the OS RNG, as a number (a pairing code's draw).
fn random_u64() -> std::io::Result<u64> {
    let mut b = [0u8; 8];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

/// A new device token: 32 bytes from the OS RNG.
fn new_token() -> std::io::Result<String> {
    let mut bytes = [0u8; core::TOKEN_BYTES];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(core::encode_token(&bytes))
}

/// Write `body` owner-only, whole or not at all: these files hold tokens.
pub(crate) fn write_private(path: &Path, body: &[u8]) -> Result<(), String> {
    clash::infrastructure::fs::atomic::write_atomic_private(path, body).map_err(|e| e.to_string())
}

/// The paired devices on disk. A first run with the old single token adopts
/// it as one device, so whatever was paired with it keeps working until it
/// is unlinked.
fn load_devices() -> Vec<core::PairedDevice> {
    let path = devices_path();
    if let Ok(raw) = std::fs::read_to_string(&path) {
        match serde_json::from_str::<Vec<core::PairedDevice>>(&raw) {
            Ok(list) => return list,
            // Set aside, never overwritten by the next pairing: it is the only
            // record of those devices.
            Err(e) => {
                let kept = path.with_extension("json.bad");
                tracing::warn!(
                    "remote: {} does not read ({e}); moved to {}, its devices are unpaired",
                    path.display(),
                    kept.display()
                );
                let _ = std::fs::rename(&path, &kept);
            }
        }
    }
    let legacy = std::fs::read_to_string(legacy_token_path())
        .map(|t| t.trim().to_string())
        .ok()
        .filter(|t| core::valid_token(t));
    let Some(token) = legacy else {
        return Vec::new();
    };
    let devices = core::add_device(
        &[],
        &uuid::Uuid::now_v7().to_string(),
        core::LEGACY_DEVICE_NAME,
        &token,
        now_ms(),
    );
    if save_devices(&devices).is_ok() {
        let _ = std::fs::remove_file(legacy_token_path());
    }
    devices
}

fn save_devices(devices: &[core::PairedDevice]) -> Result<(), String> {
    let body = serde_json::to_vec_pretty(devices).map_err(|e| e.to_string())?;
    write_private(&devices_path(), &body)
}

/// Change the device list, on disk and in memory, under the one lock.
fn update_devices(
    change: impl FnOnce(&[core::PairedDevice]) -> Result<Vec<core::PairedDevice>, String>,
) -> Result<(), String> {
    let mut held = DEVICES.lock().unwrap();
    let next = change(&held)?;
    save_devices(&next)?;
    *held = next;
    Ok(())
}

/// Every device's push subscription, by device id (`push::send_all`).
pub(crate) fn push_subscriptions() -> Vec<(String, clash::application::web_push::Subscription)> {
    DEVICES
        .lock()
        .unwrap()
        .iter()
        .filter_map(|d| d.push.clone().map(|p| (d.id.clone(), p)))
        .collect()
}

/// Set or drop device `id`'s push subscription; false when there is no such
/// device (unlinked meanwhile) or the list could not be saved.
pub(crate) fn set_device_push(
    id: &str,
    push: Option<clash::application::web_push::Subscription>,
) -> bool {
    let done = update_devices(|list| {
        core::set_push(list, id, push).ok_or_else(|| "no such device".to_string())
    });
    if let Err(e) = &done {
        tracing::warn!("push: could not record the subscription: {e}");
    }
    done.is_ok()
}

fn stop_running() {
    if let Some(r) = RUNNING.lock().unwrap().take() {
        let _ = r.stop.send(());
    }
}

/// The address the server listens on, while it runs.
pub(crate) fn listening() -> Option<SocketAddr> {
    RUNNING.lock().unwrap().as_ref().map(|r| r.addr)
}

/// Make the server, and the tunnel in front of it, match the settings.
/// Safe to call from any thread, any number of times.
pub(crate) fn apply(app: &AppHandle) {
    crate::remote_helper::apply(app);
    apply_server(app);
    crate::tunnel::apply(app, listening(), false);
}

/// Start the server, stop it, or move it to a new address.
fn apply_server(app: &AppHandle) {
    let cfg = app.state::<GuiState>().config.get().remote;
    *LAST_ERROR.lock().unwrap() = None;
    if !cfg.enabled {
        stop_running();
        return;
    }
    let addr = match core::parse_bind(&cfg.bind).and_then(resolve_bind) {
        Ok(a) => a,
        Err(e) => return fail(e),
    };
    let (addr, note) = clash::application::tunnel::server_addr(addr, &cfg.tunnel);
    *BIND_NOTE.lock().unwrap() = note;
    // With no device paired, every API call is refused: the page serves, and
    // nothing behind it answers until something pairs.
    *DEVICES.lock().unwrap() = load_devices();
    if RUNNING
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|r| r.addr == addr)
    {
        return;
    }
    stop_running();
    crate::remote_helper::ask_to_yield();
    // Bound synchronously so a taken port is reported now, not lost in a task.
    let listener = match std::net::TcpListener::bind(addr) {
        Ok(l) => l,
        Err(e) => return fail(format!("could not listen on {addr}: {e}")),
    };
    if let Err(e) = listener.set_nonblocking(true) {
        return fail(format!("could not listen on {addr}: {e}"));
    }
    let (stop, stopped) = tokio::sync::oneshot::channel();
    *RUNNING.lock().unwrap() = Some(Running { addr, stop });
    let router = router(gui_source(app.clone()));
    tauri::async_runtime::spawn(async move {
        let listener = match tokio::net::TcpListener::from_std(listener) {
            Ok(l) => l,
            Err(e) => return fail(format!("could not listen on {addr}: {e}")),
        };
        tracing::info!("remote: serving the phone page on {addr}");
        serve(listener, router, stopped).await;
        tracing::info!("remote: stopped listening on {addr}");
    });
}

/// Connections served at once; one past it is closed on accept.
const MAX_CONNECTIONS: usize = 64;
/// A client that has not sent a whole request head by then is dropped.
const HEADER_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// The largest request body any route accepts (`/input` is 16 KB of it).
const MAX_BODY_BYTES: usize = 64 * 1024;
/// A client that has not sent its whole body by then is answered 408: hyper's
/// header timer stops once the head is in, so a body that never comes would
/// hold a connection slot for good.
const BODY_READ_TIMEOUT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_millis(300)
} else {
    std::time::Duration::from_secs(10)
};

/// The largest file a device attaches to a message (`/upload`): a phone's
/// photo, with room. It gets longer to arrive, over a phone's link.
const MAX_UPLOAD_BYTES: usize = 25 * 1024 * 1024;
const UPLOAD_READ_TIMEOUT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_millis(300)
} else {
    std::time::Duration::from_secs(120)
};

/// Read the body within [`BODY_READ_TIMEOUT`] (and [`MAX_BODY_BYTES`]) before
/// any route sees the request.
async fn body_in_time(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    read_in_time(req, next, MAX_BODY_BYTES, BODY_READ_TIMEOUT).await
}

/// [`body_in_time`] for `/upload`, with its own size and time.
async fn upload_in_time(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    read_in_time(req, next, MAX_UPLOAD_BYTES, UPLOAD_READ_TIMEOUT).await
}

async fn read_in_time(
    req: axum::extract::Request,
    next: axum::middleware::Next,
    max: usize,
    within: std::time::Duration,
) -> Response {
    let (parts, body) = req.into_parts();
    let read = axum::body::to_bytes(body, max);
    match tokio::time::timeout(within, read).await {
        Ok(Ok(bytes)) => {
            next.run(axum::extract::Request::from_parts(
                parts,
                axum::body::Body::from(bytes),
            ))
            .await
        }
        Ok(Err(_)) => StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => StatusCode::REQUEST_TIMEOUT.into_response(),
    }
}

/// Held screen watches at once, across every device.
const MAX_WATCHES: usize = 16;

fn watch_slots() -> &'static std::sync::Arc<tokio::sync::Semaphore> {
    static SLOTS: OnceLock<std::sync::Arc<tokio::sync::Semaphore>> = OnceLock::new();
    SLOTS.get_or_init(|| std::sync::Arc::new(tokio::sync::Semaphore::new(MAX_WATCHES)))
}

/// A held watch's slot, kept until it is answered; none for a read answered
/// at once. The refusal when every slot is taken.
fn watch_slot(wait: u64) -> Result<Option<tokio::sync::OwnedSemaphorePermit>, Box<Response>> {
    if wait == 0 {
        return Ok(None);
    }
    watch_slots()
        .clone()
        .try_acquire_owned()
        .map(Some)
        .map_err(|_| {
            Box::new(cors(
                (StatusCode::TOO_MANY_REQUESTS, "too many live screens").into_response(),
            ))
        })
}

fn state_watch_slots() -> &'static std::sync::Arc<tokio::sync::Semaphore> {
    static SLOTS: OnceLock<std::sync::Arc<tokio::sync::Semaphore>> = OnceLock::new();
    SLOTS.get_or_init(|| std::sync::Arc::new(tokio::sync::Semaphore::new(core::MAX_STATE_WATCHES)))
}

/// The accept loop. Not `axum::serve`: that one sets no hyper timer, so a
/// client trickling its headers held a connection forever, and it caps nothing.
/// Stopping drops the `JoinSet`, which aborts every open connection.
pub(crate) async fn serve(
    listener: tokio::net::TcpListener,
    router: Router,
    mut stopped: tokio::sync::oneshot::Receiver<()>,
) {
    use hyper_util::rt::{TokioIo, TokioTimer};
    let slots = std::sync::Arc::new(tokio::sync::Semaphore::new(MAX_CONNECTIONS));
    let mut conns = tokio::task::JoinSet::new();
    loop {
        let (stream, peer) = tokio::select! {
            _ = &mut stopped => return,
            accepted = listener.accept() => match accepted {
                Ok(pair) => pair,
                Err(e) => {
                    tracing::debug!("remote: accept failed: {e}");
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    continue;
                }
            },
            Some(_) = conns.join_next(), if !conns.is_empty() => continue,
        };
        let Ok(slot) = slots.clone().try_acquire_owned() else {
            tracing::warn!("remote: {MAX_CONNECTIONS} connections open — refusing another");
            continue;
        };
        let local = stream.local_addr().ok();
        let service = hyper_util::service::TowerToHyperService::new(
            router.clone().layer(axum::Extension(Peer(peer, local))),
        );
        conns.spawn(async move {
            let _slot = slot;
            let conn = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(HEADER_READ_TIMEOUT)
                .max_buf_size(64 * 1024)
                .serve_connection(TokioIo::new(stream), service);
            if let Err(e) = conn.await {
                tracing::debug!("remote: connection ended: {e}");
            }
        });
    }
}

fn fail(msg: String) {
    tracing::warn!("remote: {msg}");
    *LAST_ERROR.lock().unwrap() = Some(msg);
}

// ── HTTP ────────────────────────────────────────────────────────────────

const PAGE: &str = include_str!("../../dist/remote/index.html");
const PAGE_JS: &str = include_str!("../../dist/remote/remote.js");
const SW_JS: &str = include_str!("../../dist/remote/sw.js");
const MODEL_JS: &str = include_str!("../../dist/remote-model.js");
const ATTENTION_JS: &str = include_str!("../../dist/attention.js");
const BRIEFING_JS: &str = include_str!("../../dist/briefing.js");
const STREAM_JS: &str = include_str!("../../dist/stream.js");
const STREAM_VIEW_JS: &str = include_str!("../../dist/stream-view.js");
// The desktop's own stylesheet, status vocabulary, decision model and terminal:
// the phone page is the desktop's look laid out for a phone, never a copy.
const STYLE_CSS: &str = include_str!("../../dist/style.css");
const STATUS_JS: &str = include_str!("../../dist/status-info.js");
const KEYS_JS: &str = include_str!("../../dist/keys.js");
const AGENTS_JS: &str = include_str!("../../dist/agents.js");
const BACKDROP_JS: &str = include_str!("../../dist/backdrop.js");
const DECISIONS_JS: &str = include_str!("../../dist/wf-decisions.js");
const PIPELINE_JS: &str = include_str!("../../dist/wf-pipeline.js");
const PRS_JS: &str = include_str!("../../dist/wf-prs.js");
const KEEPERS_JS: &str = include_str!("../../dist/keepers.js");
const ICONS_JS: &str = include_str!("../../dist/icons.js");
const CONVERSATION_JS: &str = include_str!("../../dist/conversation.js");
const COMPOSER_JS: &str = include_str!("../../dist/composer.js");
const IMAGE_VIEWER_JS: &str = include_str!("../../dist/image-viewer.js");
const CONV_VIEW_JS: &str = include_str!("../../dist/conv-view.js");
const INSIGHT_CARD_JS: &str = include_str!("../../dist/insight-card.js");
const USAGE_JS: &str = include_str!("../../dist/insights-usage.js");
const USAGE_VIEW_JS: &str = include_str!("../../dist/usage-view.js");
const LOADER_JS: &str = include_str!("../../dist/loader.js");
const MARKED_JS: &str = include_str!("../../dist/vendor/marked.js");
const PURIFY_JS: &str = include_str!("../../dist/vendor/purify.js");
const MERMAID_JS: &str = include_str!("../../dist/vendor/mermaid.min.js");
const HIGHLIGHT_JS: &str = include_str!("../../dist/vendor/highlight.min.js");
const WF_DIFF_JS: &str = include_str!("../../dist/wf-diff.js");
const DIFF_VIEW_JS: &str = include_str!("../../dist/diff-view.js");
const CONV_SEARCH_JS: &str = include_str!("../../dist/conv-search.js");
const WF_SHARE_JS: &str = include_str!("../../dist/wf-share.js");
const REMOTE_WF_JS: &str = include_str!("../../dist/remote-wf.js");
const XTERM_JS: &str = include_str!("../../dist/vendor/xterm.js");
const XTERM_CSS: &str = include_str!("../../dist/vendor/xterm.css");
const LOGO_SVG: &str = include_str!("../../dist/logo.svg");
/// The app's own icon and a web manifest, so the page installs to a phone's
/// home screen as an app of its own (standalone, no browser bars).
const ICON_PNG: &[u8] = include_bytes!("../icons/icon.png");
/// Its shortcuts' `#tab=` must be tabs the page knows (`tabFromHash`, a test).
const MANIFEST: &str = r##"{
  "id": "/remote/",
  "name": "clash remote",
  "short_name": "clash",
  "description": "Your clash sessions, inbox, workflows and usage.",
  "start_url": "/remote/",
  "scope": "/remote/",
  "display": "standalone",
  "orientation": "any",
  "background_color": "#141414",
  "theme_color": "#1b1b1d",
  "icons": [{ "src": "icon.png", "sizes": "1024x1024", "type": "image/png", "purpose": "any" }],
  "shortcuts": [
    { "name": "Inbox", "url": "/remote/#tab=inbox" },
    { "name": "Sessions", "url": "/remote/#tab=sessions" },
    { "name": "Insights", "url": "/remote/#tab=insights" },
    { "name": "New session", "url": "/remote/#tab=new" }
  ]
}"##;

type Fut<T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send>>;
type Act<A, T> = std::sync::Arc<dyn Fn(String, A) -> Fut<Result<T, String>> + Send + Sync>;
type ItemLookup =
    std::sync::Arc<dyn Fn(&str) -> Option<clash::domain::workflow::WorkflowItem> + Send + Sync>;
/// A watched screen: its text rows, its coloured view and its fingerprint.
type Watched = (
    Vec<String>,
    clash::infrastructure::daemon::protocol::ScreenView,
    String,
);

/// The agent of a listed session a device may act on.
type Known =
    std::sync::Arc<dyn Fn(&str) -> Option<clash::domain::entities::AgentKind> + Send + Sync>;

/// What a device may choose for a session it starts.
struct NewSession {
    name: String,
    agent: Option<String>,
    model: Option<String>,
    mode: Option<String>,
    /// The desktop workspace to file it in, by name.
    workspace: Option<String>,
    /// Its first message, sent once it is ready.
    first: Option<String>,
}

/// What the API serves and does — the GUI's caches and commands in the app,
/// fixed values in tests.
#[derive(Clone)]
struct Source {
    status: std::sync::Arc<dyn Fn() -> core::InstanceStatus + Send + Sync>,
    state: std::sync::Arc<dyn Fn() -> serde_json::Value + Send + Sync>,
    /// `remote.actions`, read on every call so a change applies at once.
    actions: std::sync::Arc<dyn Fn() -> bool + Send + Sync>,
    /// The agent of the session the GUI lists under this id, when a device
    /// may act on it (a phone acts only on a session it was shown, never a
    /// wild row).
    known: Known,
    /// Whether the GUI's workflow list holds `<project>/<slug>`.
    item_known: std::sync::Arc<dyn Fn(&str) -> bool + Send + Sync>,
    /// Answer decision `.0` of item `<project>/<slug>` with `.1`.
    decide: Act<(String, String), serde_json::Value>,
    /// The item the GUI last listed as `<project>/<slug>`: what a device op
    /// is checked against (`wf::plan`).
    item: ItemLookup,
    /// Carry out a step `wf::plan` accepted, on item `<project>/<slug>`.
    workflow: Act<wf::Step, serde_json::Value>,
    /// Read one of `wf::DEVICE_DOCS` of item `<project>/<slug>`.
    doc: Act<String, String>,
    /// The changes of a session's folder or of a workflow item.
    diff: Act<DiffAsk, DeviceDiff>,
    /// Every past conversation answering a query (`search_conversations`).
    search: std::sync::Arc<dyn Fn(String) -> Fut<Result<serde_json::Value, String>> + Send + Sync>,
    keys: Act<&'static [u8], ()>,
    /// Size the session for the phone (`Some`), or give the desktop its
    /// size back (`None`).
    fit: Act<Option<(u16, u16)>, ()>,
    followup: Act<String, usize>,
    stash: Act<(), ()>,
    /// `remote.control`, read on every call: may a device type freely.
    control: std::sync::Arc<dyn Fn() -> bool + Send + Sync>,
    /// `remote.push`, read on every call: may a device ask for notifications.
    push: std::sync::Arc<dyn Fn() -> bool + Send + Sync>,
    /// `remote.max_devices`, read on every pairing.
    max_devices: std::sync::Arc<dyn Fn() -> u32 + Send + Sync>,
    /// A caller was just blocked for wrong codes: tell the desktop (its kind).
    pair_blocked: std::sync::Arc<dyn Fn(String) + Send + Sync>,
    /// A device marked Inbox row `.0` read (`.1`) or brought it back: tell
    /// the desktop, which owns the list.
    inbox_read: std::sync::Arc<dyn Fn(String, bool) + Send + Sync>,
    /// A device decided on Insights suggestion `.0` (`.1`: `act`, `done` or
    /// `dismiss`): tell the desktop, which carries it out.
    insight: std::sync::Arc<dyn Fn(String, String) + Send + Sync>,
    /// The screen once its `screen_hash` differs from `.0` (or at once for
    /// `None`), held up to `.1` seconds: `(lines, view, hash)`.
    watch: Act<(Option<String>, u64), Watched>,
    /// The newest `.0` rows of scrollback above the session's screen.
    history: Act<usize, clash::infrastructure::daemon::protocol::HistoryView>,
    /// Type these bytes into the session.
    input: Act<Vec<u8>, ()>,
    /// Start a stashed session in the daemon (resume its conversation).
    start: Act<(), ()>,
    /// Restart a session on the newest agent binary.
    reload: Act<(), ()>,
    /// Kill a session and remove it, as the desktop's ✕.
    kill: Act<(), ()>,
    /// Start a new session in a folder → its id.
    create: Act<NewSession, String>,
    /// The models a new session of an agent can start on (`agent_models`).
    agent_models: Act<(), serde_json::Value>,
    /// A keeper's webhook: `(signature, delivery id, body)`; an error is
    /// `"<status>:<why>"`.
    hook: Act<(String, Option<String>, Vec<u8>), ()>,
    /// The keepers as the phone lists them.
    keepers: std::sync::Arc<dyn Fn() -> Fut<serde_json::Value> + Send + Sync>,
    /// The Usage tab's figures (`insights::usage_report` / `usage_live`).
    usage: std::sync::Arc<dyn Fn(UsageAsk) -> Fut<Result<serde_json::Value, String>> + Send + Sync>,
    /// Call or pause keeper `id`.
    keeper: Act<KeeperOp, ()>,
    /// `{ enabled, presets }`: the team presets a device may start.
    teams: std::sync::Arc<dyn Fn() -> Fut<serde_json::Value> + Send + Sync>,
    /// Start preset `id`'s lead, as the desktop's Start team → its session id.
    team_start: Act<core::TeamStart, String>,
    /// The session's transcript turns and caps (`get_session_turns`).
    turns: Act<core::TurnsQuery, serde_json::Value>,
    /// The session's subagents (`get_subagent_cards`).
    subagents: Act<(), serde_json::Value>,
    /// One picture of the conversation (`get_session_image`).
    image: Act<core::ImageQuery, serde_json::Value>,
    /// A message from the Conversation composer (`conversation_send`).
    say: Act<(String, input::When), serde_json::Value>,
    /// A named key, with the question the card showed (`conversation_key`).
    conv_key: Act<(String, Option<core::ScreenPrompt>), ()>,
    /// The mode to switch to → the one it ends in (`conversation_mode`).
    conv_mode: Act<String, String>,
    /// A typed answer, a confirmation or a step on the dialog the card
    /// showed (`conversation_dialog`).
    conv_dialog: Act<(input::DialogOp, Option<core::ScreenPrompt>), ()>,
    /// The `/` menu (`conversation_commands`).
    commands: Act<(), serde_json::Value>,
    /// The models the session can be switched to (`conversation_models`).
    models: Act<(), serde_json::Value>,
    /// The question on screen (`conversation_screen`).
    question: Act<(Option<String>, u64, bool), serde_json::Value>,
    /// What waits in the session's follow-up queue, oldest first.
    queued: Act<(), Vec<String>>,
    /// Drop one queued follow-up by position (`cancel_queued_prompt`).
    cancel_queued: Act<usize, usize>,
    /// Go on by itself after its usage limit resets (`resume_after_limit`):
    /// when, epoch ms.
    resume_later: Act<(), i64>,
    /// Save or delete a saved prompt (`edit_saved_prompt`).
    prompts: Act<PromptEdit, ()>,
}

/// Whose changes a device reads.
#[derive(Debug, Clone, Copy, PartialEq)]
enum DiffAsk {
    /// A session's folder: what is not committed, or everything since its
    /// branch left the default one.
    Session { branch: bool },
    /// A workflow item, as the desktop's Diff tab shows it.
    Item,
}

#[derive(Debug, Clone, Serialize)]
struct DeviceDiff {
    text: String,
    /// What it was taken against, in words; empty for an item.
    against: String,
    /// Files left out past [`MAX_DIFF_BYTES`].
    more: usize,
}

/// The largest diff a device is sent.
const MAX_DIFF_BYTES: usize = 1024 * 1024;

async fn device_diff(app: &AppHandle, key: &str, ask: DiffAsk) -> Result<DeviceDiff, String> {
    let state = app.state::<GuiState>();
    let (text, against) = match ask {
        DiffAsk::Item => {
            let (project, slug) = key.split_once('/').ok_or("bad item")?;
            let text = crate::workflows::workflow_diff_text(&state, project, slug, None).await?;
            (text, String::new())
        }
        DiffAsk::Session { branch } => {
            let dir = crate::session_dir(&state, key)?;
            let rev = match branch {
                true => Some(crate::origin_default_branch(&dir).await),
                false => None,
            };
            let d = crate::diff_dir(
                dir,
                crate::DiffRequest {
                    target: if branch { "merge-base" } else { "head" }.to_string(),
                    rev,
                    untracked: true,
                    ..Default::default()
                },
            )
            .await?;
            (d.text, d.against)
        }
    };
    let (kept, more) = clash::application::diff::clip_files(&text, MAX_DIFF_BYTES);
    Ok(DeviceDiff {
        text: kept.to_string(),
        against,
        more,
    })
}

/// What a device may do to a keeper.
#[derive(Debug, Clone)]
enum KeeperOp {
    Call(String),
    Pause(clash::application::keeper::Pause),
    /// Drop every waiting call; `true` also stops the run in progress.
    Clear(bool),
    /// Raise a listed call again.
    Recall(String),
    /// Drop one call still waiting.
    Cancel(String),
    /// Mark a result that needs the user as handled.
    Settle(SettleBody),
    /// Accept or decline a standing rule it proposed.
    Rule(RuleBody),
    /// Go on with another installed agent (its run stopped on a usage limit).
    Continue(String),
}

/// A result of a keeper's run, named as the desktop names it.
#[derive(Debug, Clone, serde::Deserialize)]
struct SettleBody {
    call: String,
    kind: String,
    thing: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct RuleBody {
    proposal: String,
    accept: bool,
}

/// The lead's session id out of the desktop command's answer (`sessionId`),
/// read as the webview reads it.
fn started_session_id(started: &impl serde::Serialize) -> Result<String, String> {
    serde_json::to_value(started)
        .ok()
        .and_then(|v| {
            v.get("sessionId")
                .and_then(|id| id.as_str())
                .map(str::to_string)
        })
        .ok_or_else(|| "the team started without a session id".to_string())
}

/// The GUI's own caches: what the frontend was last given, never rebuilt here,
/// so a poll cannot run the session merge or drain the prompt queue. Actions
/// go through the same paths the desktop uses: the control client's input
/// (as queued follow-ups are delivered), the prompt queue, `stash_session`.
fn gui_source(app: AppHandle) -> Source {
    let for_state = app.clone();
    let for_actions = app.clone();
    let for_known = app.clone();
    let for_keys = app.clone();
    let for_fit = app.clone();
    let for_followup = app.clone();
    let for_stash = app.clone();
    let for_items = app.clone();
    let for_decide = app.clone();
    let for_item = app.clone();
    let for_workflow = app.clone();
    let for_doc = app.clone();
    let for_diff = app.clone();
    let for_search = app.clone();
    let for_control = app.clone();
    let for_push = app.clone();
    let for_max = app.clone();
    let for_blocked = app.clone();
    let for_read = app.clone();
    let for_insight = app.clone();
    let for_input = app.clone();
    let for_start = app.clone();
    let for_reload = app.clone();
    let for_kill = app.clone();
    let for_create = app.clone();
    let for_agent_models = app.clone();
    let for_hook = app.clone();
    let for_keepers = app.clone();
    let for_usage = app.clone();
    let for_keeper = app.clone();
    let for_teams = app.clone();
    let for_team_start = app.clone();
    let for_turns = app.clone();
    let for_image = app.clone();
    let for_say = app.clone();
    let for_conv_key = app.clone();
    let for_conv_mode = app.clone();
    let for_conv_dialog = app.clone();
    let for_commands = app.clone();
    let for_models = app.clone();
    let for_question = app.clone();
    let for_subagents = app.clone();
    let for_queued = app.clone();
    let for_cancel = app.clone();
    let for_resume = app.clone();
    let source = Source {
        turns: std::sync::Arc::new(move |id, query| {
            let app = for_turns.clone();
            Box::pin(async move {
                let project = crate::displayed_session(&app.state::<GuiState>(), &id)
                    .map(|(s, _)| s.project)
                    .unwrap_or_default();
                let turns = crate::session_turns(
                    app,
                    project,
                    id,
                    query.agent,
                    query.count,
                    query.stamp,
                    query.wait_ms,
                )
                .await?;
                serde_json::to_value(turns).map_err(|e| e.to_string())
            })
        }),
        subagents: std::sync::Arc::new(move |id, ()| {
            let app = for_subagents.clone();
            Box::pin(async move {
                let project = crate::displayed_session(&app.state::<GuiState>(), &id)
                    .map(|(s, _)| s.project)
                    .unwrap_or_default();
                let cards = crate::subagent_cards(app, project, id).await?;
                serde_json::to_value(cards).map_err(|e| e.to_string())
            })
        }),
        image: std::sync::Arc::new(move |id, query| {
            let app = for_image.clone();
            Box::pin(async move {
                let project = crate::displayed_session(&app.state::<GuiState>(), &id)
                    .map(|(s, _)| s.project)
                    .unwrap_or_default();
                let picture =
                    crate::session_image(app, project, id, query.agent, query.image).await?;
                serde_json::to_value(picture).map_err(|e| e.to_string())
            })
        }),
        say: std::sync::Arc::new(move |id, (text, when)| {
            let app = for_say.clone();
            Box::pin(async move {
                let sent =
                    crate::conversation::send(&app.state::<GuiState>(), &id, &text, when).await?;
                serde_json::to_value(sent).map_err(|e| e.to_string())
            })
        }),
        conv_key: std::sync::Arc::new(move |id, (key, shown)| {
            let app = for_conv_key.clone();
            Box::pin(async move {
                crate::conversation::press(&app.state::<GuiState>(), &id, &key, shown.as_ref())
                    .await
            })
        }),
        conv_mode: std::sync::Arc::new(move |id, mode| {
            let app = for_conv_mode.clone();
            Box::pin(async move {
                crate::conversation::switch_mode(&app.state::<GuiState>(), &id, &mode).await
            })
        }),
        conv_dialog: std::sync::Arc::new(move |id, (op, shown)| {
            let app = for_conv_dialog.clone();
            Box::pin(async move {
                crate::conversation::dialog(&app.state::<GuiState>(), &id, &op, shown.as_ref())
                    .await
            })
        }),
        commands: std::sync::Arc::new(move |id, ()| {
            let app = for_commands.clone();
            Box::pin(async move {
                let list = crate::conversation::commands(app, id).await?;
                serde_json::to_value(list).map_err(|e| e.to_string())
            })
        }),
        models: std::sync::Arc::new(move |id, ()| {
            let app = for_models.clone();
            Box::pin(async move {
                let list = crate::conversation::models(app, id).await?;
                serde_json::to_value(list).map_err(|e| e.to_string())
            })
        }),
        question: std::sync::Arc::new(move |id, (after, wait, above)| {
            let app = for_question.clone();
            Box::pin(async move {
                let screen =
                    crate::conversation::screen(&app.state::<GuiState>(), id, after, wait, above)
                        .await?;
                serde_json::to_value(screen).map_err(|e| e.to_string())
            })
        }),
        queued: std::sync::Arc::new(move |id, ()| {
            let app = for_queued.clone();
            Box::pin(async move {
                let state = app.state::<GuiState>();
                let queue = state.prompt_queue.lock().unwrap();
                Ok(queue.pending(&id).to_vec())
            })
        }),
        cancel_queued: std::sync::Arc::new(move |id, index| {
            let app = for_cancel.clone();
            Box::pin(async move { crate::cancel_queued(&app.state::<GuiState>(), &id, index) })
        }),
        prompts: std::sync::Arc::new(|_, e: PromptEdit| {
            Box::pin(crate::conversation::edit_saved_prompt(e.was, e.prompt))
        }),
        resume_later: std::sync::Arc::new(move |id, ()| {
            let app = for_resume.clone();
            Box::pin(async move { crate::resume_later(&app.state::<GuiState>(), &id) })
        }),
        teams: std::sync::Arc::new(move || {
            let app = for_teams.clone();
            Box::pin(async move {
                let enabled = app.state::<GuiState>().config.get().teams.enabled;
                let presets = if enabled {
                    tauri::async_runtime::spawn_blocking(|| {
                        use clash::infrastructure::teams as store;
                        store::list(&store::root())
                    })
                    .await
                    .unwrap_or_default()
                } else {
                    Vec::new()
                };
                let cards: Vec<core::TeamCard> = presets.iter().map(core::team_card).collect();
                serde_json::json!({ "enabled": enabled, "presets": cards })
            })
        }),
        team_start: std::sync::Arc::new(move |id, start: core::TeamStart| {
            let app = for_team_start.clone();
            Box::pin(async move {
                crate::teams::team_start(
                    app.state::<GuiState>(),
                    id,
                    start.prompt_id,
                    start.text,
                    start.cwd,
                    120,
                    40,
                )
                .await
                .and_then(|started| started_session_id(&started))
                .inspect(|lead| started_here(&app, lead, None))
            })
        }),
        hook: std::sync::Arc::new(move |id, (sig, delivery, body)| {
            let app = for_hook.clone();
            // It reads and locks the keeper's files: the blocking pool.
            Box::pin(async move {
                tokio::task::spawn_blocking(move || {
                    crate::keepers_outside::accept_hook(&app, &id, &sig, delivery.as_deref(), &body)
                        .map_err(|(code, why)| format!("{code}:{why}"))
                })
                .await
                .unwrap_or_else(|e| Err(format!("500:{e}")))
            })
        }),
        keepers: std::sync::Arc::new(move || {
            let app = for_keepers.clone();
            // Every keeper's store and transcripts: the blocking pool.
            Box::pin(async move {
                tokio::task::spawn_blocking(move || crate::keepers::phone_keepers(&app))
                    .await
                    .unwrap_or_default()
            })
        }),
        usage: std::sync::Arc::new(move |ask| {
            let cfg = for_usage.state::<GuiState>().config.get();
            // Every transcript of the window: the blocking pool.
            Box::pin(async move {
                tokio::task::spawn_blocking(move || match ask {
                    UsageAsk::Report { days, day, filter } => {
                        crate::insights::usage_report(&cfg, days, day.as_deref(), &filter)
                            .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string()))
                    }
                    UsageAsk::Live { filter } => {
                        serde_json::to_value(crate::insights::usage_live(&cfg, &filter))
                            .map_err(|e| e.to_string())
                    }
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            })
        }),
        keeper: std::sync::Arc::new(move |id, op| {
            let app = for_keeper.clone();
            Box::pin(async move {
                match op {
                    KeeperOp::Call(text) => {
                        crate::keepers::call_keeper(app.clone(), app.state::<GuiState>(), id, text)
                    }
                    KeeperOp::Pause(pause) => {
                        crate::keepers::set_keeper_pause(app.clone(), id, pause.as_str().into())
                    }
                    KeeperOp::Clear(stop) => crate::keepers::clear_keeper_calls(
                        app.clone(),
                        app.state::<GuiState>(),
                        id,
                        stop,
                    )
                    .await
                    .map(|_| ()),
                    KeeperOp::Recall(call) => crate::keepers::recall_keeper_call(
                        app.clone(),
                        app.state::<GuiState>(),
                        id,
                        call,
                    ),
                    KeeperOp::Cancel(call) => {
                        crate::keepers::cancel_keeper_call(app.clone(), id, call)
                    }
                    KeeperOp::Settle(r) => crate::keepers::settle_keeper_result(
                        app.clone(),
                        id,
                        r.call,
                        r.kind,
                        r.thing,
                    ),
                    KeeperOp::Rule(r) => {
                        crate::keepers::answer_keeper_rule(app.clone(), id, r.proposal, r.accept)
                    }
                    KeeperOp::Continue(agent) => {
                        crate::keepers::continue_keeper_elsewhere(app.clone(), id, agent).await
                    }
                }
            })
        }),
        start: std::sync::Arc::new(move |id, ()| {
            let app = for_start.clone();
            Box::pin(async move {
                crate::start_in_daemon(&app.state::<GuiState>(), &id, 120, 40)
                    .await
                    .map(|_| ())
            })
        }),
        reload: std::sync::Arc::new(move |id, ()| {
            let app = for_reload.clone();
            Box::pin(async move {
                crate::reload_session(app.state::<GuiState>(), id.clone()).await?;
                crate::start_in_daemon(&app.state::<GuiState>(), &id, 120, 40)
                    .await
                    .map(|_| ())
            })
        }),
        kill: std::sync::Arc::new(move |id, ()| {
            let app = for_kill.clone();
            Box::pin(async move { crate::kill_session(app.state::<GuiState>(), id).await })
        }),
        create: std::sync::Arc::new(move |cwd, new| {
            let app = for_create.clone();
            Box::pin(async move {
                let id = crate::create_new_session(
                    app.state::<GuiState>(),
                    new.name,
                    cwd,
                    120,
                    40,
                    new.agent,
                    new.model,
                    new.mode,
                    new.first.map(|text| vec![text]),
                )
                .await?;
                started_here(&app, &id, new.workspace);
                Ok(id)
            })
        }),
        agent_models: std::sync::Arc::new(move |agent, ()| {
            let app = for_agent_models.clone();
            Box::pin(async move {
                let list = crate::conversation::agent_models(app, agent).await?;
                serde_json::to_value(list).map_err(|e| e.to_string())
            })
        }),
        control: std::sync::Arc::new(move || {
            let r = for_control.state::<GuiState>().config.get().remote;
            r.actions && r.control
        }),
        push: std::sync::Arc::new(move || for_push.state::<GuiState>().config.get().remote.push),
        max_devices: std::sync::Arc::new(move || {
            for_max.state::<GuiState>().config.get().remote.max_devices
        }),
        pair_blocked: std::sync::Arc::new(move |kind| {
            let _ = for_blocked.emit("remote-pair-blocked", kind);
        }),
        inbox_read: std::sync::Arc::new(move |key, read| {
            let _ = for_read.emit(
                "remote-inbox-read",
                serde_json::json!({ "key": key, "read": read }),
            );
        }),
        insight: std::sync::Arc::new(move |identity, what| {
            let _ = for_insight.emit(
                "remote-insight",
                serde_json::json!({ "identity": identity, "what": what }),
            );
        }),
        // A connection of its own, so a device watching a screen never
        // queues behind the desktop's use of the control connection.
        watch: std::sync::Arc::new(move |id, (after, wait)| {
            Box::pin(crate::watch_screen(
                id,
                after,
                wait.min(core::MAX_WATCH_SECS),
            ))
        }),
        history: std::sync::Arc::new(move |id, rows| Box::pin(crate::session_history(id, rows))),
        input: std::sync::Arc::new(move |id, bytes| {
            let app = for_input.clone();
            Box::pin(async move {
                crate::write_session_input(&app.state::<GuiState>(), &id, &bytes).await
            })
        }),
        item_known: std::sync::Arc::new(move |key| {
            for_items
                .state::<GuiState>()
                .last_workflows
                .lock()
                .unwrap()
                .iter()
                .any(|i| format!("{}/{}", i.project, i.slug) == key)
        }),
        decide: std::sync::Arc::new(move |key, (id, answer)| {
            let app = for_decide.clone();
            Box::pin(async move {
                let (project, slug) = key.split_once('/').ok_or("bad item")?;
                let records = crate::workflows::answer_workflow_decision(
                    app.state::<GuiState>(),
                    project.to_string(),
                    slug.to_string(),
                    id,
                    answer,
                )?;
                serde_json::to_value(records).map_err(|e| e.to_string())
            })
        }),
        item: std::sync::Arc::new(move |key| {
            for_item
                .state::<GuiState>()
                .last_workflows
                .lock()
                .unwrap()
                .iter()
                .find(|i| format!("{}/{}", i.project, i.slug) == key)
                .cloned()
        }),
        workflow: std::sync::Arc::new(move |key, step| {
            let app = for_workflow.clone();
            Box::pin(async move { run_workflow_step(&app, &key, step).await })
        }),
        doc: std::sync::Arc::new(move |key, doc| {
            let app = for_doc.clone();
            Box::pin(async move {
                let (project, slug) = key.split_once('/').ok_or("bad item")?;
                crate::workflows::get_workflow_doc(
                    app.state::<GuiState>(),
                    project.to_string(),
                    slug.to_string(),
                    doc,
                )
            })
        }),
        diff: std::sync::Arc::new(move |key, ask| {
            let app = for_diff.clone();
            Box::pin(async move { device_diff(&app, &key, ask).await })
        }),
        search: std::sync::Arc::new(move |query| {
            let app = for_search.clone();
            Box::pin(async move {
                let found = crate::search_conversations(app.state::<GuiState>(), query).await?;
                serde_json::to_value(found).map_err(|e| e.to_string())
            })
        }),
        actions: std::sync::Arc::new(move || {
            for_actions.state::<GuiState>().config.get().remote.actions
        }),
        known: std::sync::Arc::new(move |id| {
            crate::actable_session(&for_known.state::<GuiState>(), id)
                .ok()
                .map(|(s, _)| s.agent)
        }),
        keys: std::sync::Arc::new(move |id, bytes| {
            let app = for_keys.clone();
            Box::pin(async move {
                crate::write_session_input(&app.state::<GuiState>(), &id, bytes).await
            })
        }),
        fit: std::sync::Arc::new(move |id, size| {
            let app = for_fit.clone();
            Box::pin(async move {
                let state = app.state::<GuiState>();
                let to = match size {
                    Some(size) => {
                        let desktop = state.desktop_size.lock().unwrap().get(&id).copied();
                        state
                            .phone_fit
                            .lock()
                            .unwrap()
                            .entry(id.clone())
                            .or_insert(desktop);
                        Some(size)
                    }
                    None => state.phone_fit.lock().unwrap().remove(&id).flatten(),
                };
                let Some((cols, rows)) = to else {
                    return Ok(());
                };
                let mut control = state.control.lock().await;
                crate::ensure_connected(&mut control).await;
                control
                    .resize(&id, cols, rows)
                    .await
                    .map_err(|e| e.to_string())
            })
        }),
        followup: std::sync::Arc::new(move |id, text| {
            let app = for_followup.clone();
            Box::pin(async move { crate::queue_prompt(app.state::<GuiState>(), id, text) })
        }),
        stash: std::sync::Arc::new(move |id, ()| {
            let app = for_stash.clone();
            Box::pin(async move { crate::stash_session(app.state::<GuiState>(), id, None).await })
        }),
        status: std::sync::Arc::new(move || status_now(&app)),
        state: std::sync::Arc::new(move || {
            let state = for_state.state::<GuiState>();
            let remote = state.config.get().remote;
            serde_json::json!({
                "status": status_now(&for_state),
                "sessions": *state.previous.lock().unwrap(),
                "workflows": *state.last_workflows.lock().unwrap(),
                "workspaces": WORKSPACES.lock().unwrap().clone(),
                "read": INBOX_READ.lock().unwrap().clone(),
                "insights": INSIGHTS.lock().unwrap().clone(),
                "suggestions": SUGGESTIONS.lock().unwrap().clone(),
                // The period the Usage view opens on, as the desktop's.
                "usageDays": state.config.get().insights.days,
                // The folder a new session starts in, as the desktop's form.
                "defaultCwd": state.config.get().sessions.default_cwd,
                // What this device may do, so the page offers only that.
                "allow": {
                    "actions": remote.actions,
                    "control": remote.actions && remote.control,
                    "teams": remote.actions && state.config.get().teams.enabled,
                },
            })
        }),
    };
    detach_actions(source)
}

/// Tell the desktop a device started session `id`, to file it in
/// `workspace` (a name; the active one when none matches): a session no
/// desktop tab opened belongs to no workspace otherwise.
fn started_here(app: &tauri::AppHandle, id: &str, workspace: Option<String>) {
    let _ = app.emit(
        "remote-session-started",
        serde_json::json!({ "id": id, "workspace": workspace }),
    );
}

/// Runs an action on a task of its own: a device that gives up on a request
/// drops its future, which must not cut a kill, a start or a workflow step
/// off half-way.
fn detached<A: Send + 'static, T: Send + 'static>(act: Act<A, T>) -> Act<A, T> {
    std::sync::Arc::new(move |id, arg| {
        let run = tauri::async_runtime::spawn(act(id, arg));
        Box::pin(async move { run.await.map_err(|e| format!("the action stopped: {e}"))? })
    })
}

/// Every action that changes something runs [`detached`]; reads (`watch`,
/// `doc`) stay on the request, so a device that leaves stops them.
fn detach_actions(mut s: Source) -> Source {
    s.team_start = detached(s.team_start);
    s.hook = detached(s.hook);
    s.keeper = detached(s.keeper);
    s.start = detached(s.start);
    s.reload = detached(s.reload);
    s.kill = detached(s.kill);
    s.create = detached(s.create);
    s.input = detached(s.input);
    s.decide = detached(s.decide);
    s.workflow = detached(s.workflow);
    s.keys = detached(s.keys);
    s.fit = detached(s.fit);
    s.followup = detached(s.followup);
    s.say = detached(s.say);
    s.conv_key = detached(s.conv_key);
    s.conv_mode = detached(s.conv_mode);
    s.conv_dialog = detached(s.conv_dialog);
    s.cancel_queued = detached(s.cancel_queued);
    s.resume_later = detached(s.resume_later);
    s.prompts = detached(s.prompts);
    s.stash = detached(s.stash);
    s
}

/// A step `wf::plan` accepted, through the desktop's own commands — the
/// same launches, moves and change requests its buttons make.
async fn run_workflow_step(
    app: &AppHandle,
    key: &str,
    step: wf::Step,
) -> Result<serde_json::Value, String> {
    use crate::workflows as w;
    let (project, slug) = key.split_once('/').ok_or("bad item")?;
    let (project, slug) = (project.to_string(), slug.to_string());
    let launch = |phase: String| {
        w::start_workflow_agent(
            app.clone(),
            app.state::<GuiState>(),
            project.clone(),
            slug.clone(),
            phase,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            120,
            40,
        )
    };
    let json = |v: Result<serde_json::Value, serde_json::Error>| v.map_err(|e| e.to_string());
    match step {
        wf::Step::Launch { phase } => {
            let sid = launch(phase.to_string()).await?;
            Ok(serde_json::json!({ "session": sid }))
        }
        wf::Step::Move { to, then_launch } => {
            w::update_workflow_status(app.state::<GuiState>(), project.clone(), slug.clone(), to)?;
            let sid = match then_launch {
                Some(phase) => Some(launch(phase.to_string()).await?),
                None => None,
            };
            Ok(serde_json::json!({ "session": sid }))
        }
        wf::Step::RequestChanges { note, launch: go } => {
            let meta = w::workflow_request_changes(
                app.state::<GuiState>(),
                project.clone(),
                slug.clone(),
                Some(note),
                None,
                None,
            )
            .await?;
            // The phase request-changes recorded for the round it queued.
            let sid = if go {
                let phase = if meta.phase.is_empty() {
                    "revise".to_string()
                } else {
                    meta.phase
                };
                Some(launch(phase).await?)
            } else {
                None
            };
            Ok(serde_json::json!({ "session": sid }))
        }
        wf::Step::EndRound => json(serde_json::to_value(w::cancel_workflow_review(
            app.state::<GuiState>(),
            project,
            slug,
        )?)),
        wf::Step::Check {
            passes,
            interactive,
        } => {
            let passes = passes
                .into_iter()
                .map(|target| clash::application::workflow_run::PassSpec {
                    target,
                    ..Default::default()
                })
                .collect();
            let r = w::workflow_run_start(
                app.clone(),
                app.state::<GuiState>(),
                project,
                slug,
                passes,
                interactive,
                false,
                None,
                Some("human".to_string()),
                120,
                40,
            )
            .await?;
            json(serde_json::to_value(r))
        }
        wf::Step::DropDecision { id } => json(serde_json::to_value(w::drop_workflow_decision(
            app.state::<GuiState>(),
            project,
            slug,
            id,
        )?)),
    }
}

/// The page and its assets: public, the same whether clash serves them or
/// the closed-clash helper does (`remote_helper`).
pub(crate) fn pages<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/", get(|| async { redirect_to_page() }))
        .route("/remote", get(|| async { redirect_to_page() }))
        .route(
            "/remote/",
            get(|| async { page(PAGE, "text/html; charset=utf-8") }),
        )
        .route("/remote/remote.js", get(|| async { page(PAGE_JS, JS) }))
        .route(
            "/remote/remote-model.js",
            get(|| async { page(MODEL_JS, JS) }),
        )
        .route(
            "/remote/attention.js",
            get(|| async { page(ATTENTION_JS, JS) }),
        )
        .route(
            "/remote/briefing.js",
            get(|| async { page(BRIEFING_JS, JS) }),
        )
        .route("/remote/stream.js", get(|| async { page(STREAM_JS, JS) }))
        .route(
            "/remote/stream-view.js",
            get(|| async { page(STREAM_VIEW_JS, JS) }),
        )
        .route("/remote/style.css", get(|| async { page(STYLE_CSS, CSS) }))
        .route("/remote/keys.js", get(|| async { page(KEYS_JS, JS) }))
        .route(
            "/remote/status-info.js",
            get(|| async { page(STATUS_JS, JS) }),
        )
        .route("/remote/agents.js", get(|| async { page(AGENTS_JS, JS) }))
        .route(
            "/remote/backdrop.js",
            get(|| async { page(BACKDROP_JS, JS) }),
        )
        .route(
            "/remote/wf-decisions.js",
            get(|| async { page(DECISIONS_JS, JS) }),
        )
        .route(
            "/remote/wf-pipeline.js",
            get(|| async { page(PIPELINE_JS, JS) }),
        )
        .route("/remote/wf-diff.js", get(|| async { page(WF_DIFF_JS, JS) }))
        .route(
            "/remote/diff-view.js",
            get(|| async { page(DIFF_VIEW_JS, JS) }),
        )
        .route(
            "/remote/conv-search.js",
            get(|| async { page(CONV_SEARCH_JS, JS) }),
        )
        .route("/remote/keepers.js", get(|| async { page(KEEPERS_JS, JS) }))
        .route("/remote/wf-prs.js", get(|| async { page(PRS_JS, JS) }))
        .route("/remote/icons.js", get(|| async { page(ICONS_JS, JS) }))
        .route(
            "/remote/conversation.js",
            get(|| async { page(CONVERSATION_JS, JS) }),
        )
        .route(
            "/remote/composer.js",
            get(|| async { page(COMPOSER_JS, JS) }),
        )
        .route(
            "/remote/image-viewer.js",
            get(|| async { page(IMAGE_VIEWER_JS, JS) }),
        )
        .route(
            "/remote/conv-view.js",
            get(|| async { page(CONV_VIEW_JS, JS) }),
        )
        .route(
            "/remote/insight-card.js",
            get(|| async { page(INSIGHT_CARD_JS, JS) }),
        )
        .route(
            "/remote/insights-usage.js",
            get(|| async { page(USAGE_JS, JS) }),
        )
        .route(
            "/remote/usage-view.js",
            get(|| async { page(USAGE_VIEW_JS, JS) }),
        )
        .route("/remote/loader.js", get(|| async { page(LOADER_JS, JS) }))
        .route("/remote/marked.js", get(|| async { page(MARKED_JS, JS) }))
        .route("/remote/purify.js", get(|| async { page(PURIFY_JS, JS) }))
        // Fetched the first time a document holds a diagram or a code fence.
        .route("/remote/mermaid.js", get(|| async { page(MERMAID_JS, JS) }))
        .route(
            "/remote/highlight.js",
            get(|| async { page(HIGHLIGHT_JS, JS) }),
        )
        .route(
            "/remote/wf-share.js",
            get(|| async { page(WF_SHARE_JS, JS) }),
        )
        .route(
            "/remote/remote-wf.js",
            get(|| async { page(REMOTE_WF_JS, JS) }),
        )
        .route("/remote/xterm.js", get(|| async { page(XTERM_JS, JS) }))
        .route("/remote/xterm.css", get(|| async { page(XTERM_CSS, CSS) }))
        .route(
            "/remote/logo.svg",
            get(|| async { page(LOGO_SVG, "image/svg+xml") }),
        )
        .route(
            "/remote/icon.png",
            get(|| async { page(ICON_PNG, "image/png") }),
        )
        .route(
            "/remote/manifest.webmanifest",
            get(|| async { page(MANIFEST, "application/manifest+json") }),
        )
        .route("/remote/sw.js", get(|| async { service_worker() }))
}

fn router(source: Source) -> Router {
    pages()
        .route("/api/push", get(api_push).options(preflight))
        .route(
            "/api/push/subscribe",
            post(api_push_subscribe).options(preflight),
        )
        .route(
            "/api/push/unsubscribe",
            post(api_push_unsubscribe).options(preflight),
        )
        .route("/api/push/test", post(api_push_test).options(preflight))
        .route("/api/appearance", get(api_appearance).options(preflight))
        .route(
            "/api/workflows/{project}/{slug}/decisions/{id}",
            post(api_decide).options(preflight),
        )
        .route(
            "/api/workflows/{project}/{slug}/action",
            post(api_workflow_action).options(preflight),
        )
        .route(
            "/api/workflows/{project}/{slug}/docs/{doc}",
            get(api_workflow_doc).options(preflight),
        )
        .route(
            "/api/workflows/{project}/{slug}/diff",
            get(api_workflow_diff).options(preflight),
        )
        .route(
            "/api/sessions/{id}/diff",
            get(api_session_diff).options(preflight),
        )
        .route("/api/search", get(api_search).options(preflight))
        .route("/api/status", get(api_status).options(preflight))
        .route("/api/state", get(api_state).options(preflight))
        .route("/api/inbox/read", post(api_inbox_read).options(preflight))
        .route(
            "/api/insights/act",
            post(api_insight_act).options(preflight),
        )
        .route(
            "/api/sessions/{id}/screen",
            get(api_screen).options(preflight),
        )
        .route(
            "/api/sessions/{id}/history",
            get(api_history).options(preflight),
        )
        .route(
            "/api/sessions/{id}/turns",
            get(api_turns).options(preflight),
        )
        .route(
            "/api/sessions/{id}/subagents",
            get(api_subagents).options(preflight),
        )
        .route(
            "/api/sessions/{id}/image",
            get(api_image).options(preflight),
        )
        .route("/api/sessions/{id}/say", post(api_say).options(preflight))
        .route(
            "/api/sessions/{id}/conv-key",
            post(api_conv_key).options(preflight),
        )
        .route(
            "/api/sessions/{id}/conv-mode",
            post(api_conv_mode).options(preflight),
        )
        .route(
            "/api/sessions/{id}/conv-dialog",
            post(api_conv_dialog).options(preflight),
        )
        .route(
            "/api/sessions/{id}/commands",
            get(api_commands).options(preflight),
        )
        .route(
            "/api/sessions/{id}/models",
            get(api_models).options(preflight),
        )
        .route(
            "/api/sessions/{id}/question",
            get(api_question).options(preflight),
        )
        .route(
            "/api/sessions/{id}/queued",
            get(api_queued).options(preflight),
        )
        .route(
            "/api/sessions/{id}/queued/cancel",
            post(api_queued_cancel).options(preflight),
        )
        .route(
            "/api/sessions/{id}/resume-later",
            post(api_resume_later).options(preflight),
        )
        .route(
            "/api/sessions/{id}/prompts",
            post(api_prompts).options(preflight),
        )
        .route("/api/sessions/{id}/keys", post(api_keys).options(preflight))
        .route(
            "/api/sessions/{id}/scroll",
            post(api_scroll).options(preflight),
        )
        .route("/api/sessions/{id}/fit", post(api_fit).options(preflight))
        .route(
            "/api/sessions/{id}/input",
            post(api_input).options(preflight),
        )
        .route("/api/sessions", post(api_create).options(preflight))
        .route(
            "/api/models/{agent}",
            get(api_agent_models).options(preflight),
        )
        .route("/api/pair", post(api_pair).options(preflight))
        .route(
            "/api/sessions/{id}/start",
            post(api_start).options(preflight),
        )
        .route(
            "/api/sessions/{id}/reload",
            post(api_reload).options(preflight),
        )
        .route("/api/sessions/{id}/kill", post(api_kill).options(preflight))
        .route("/api/keepers", get(api_keepers).options(preflight))
        .route("/api/usage", get(api_usage).options(preflight))
        .route("/api/usage/live", get(api_usage_live).options(preflight))
        .route(
            "/api/keepers/{id}/call",
            post(api_keeper_call).options(preflight),
        )
        .route(
            "/api/keepers/{id}/pause",
            post(api_keeper_pause).options(preflight),
        )
        .route(
            "/api/keepers/{id}/clear",
            post(api_keeper_clear).options(preflight),
        )
        .route(
            "/api/keepers/{id}/recall",
            post(api_keeper_recall).options(preflight),
        )
        .route(
            "/api/keepers/{id}/cancel",
            post(api_keeper_cancel).options(preflight),
        )
        .route(
            "/api/keepers/{id}/settle",
            post(api_keeper_settle).options(preflight),
        )
        .route(
            "/api/keepers/{id}/rule",
            post(api_keeper_rule).options(preflight),
        )
        .route(
            "/api/keepers/{id}/continue",
            post(api_keeper_continue).options(preflight),
        )
        .route("/api/keepers/{id}/hook", post(api_keeper_hook))
        .route("/api/teams", get(api_teams).options(preflight))
        .route(
            "/api/teams/{id}/start",
            post(api_team_start).options(preflight),
        )
        .route(
            "/api/sessions/{id}/followup",
            post(api_followup).options(preflight),
        )
        .route(
            "/api/sessions/{id}/stash",
            post(api_stash).options(preflight),
        )
        .layer(axum::extract::DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(axum::middleware::from_fn(body_in_time))
        // Added after the layers above, so only its own limits apply.
        .route(
            "/api/sessions/{id}/upload",
            post(api_upload)
                .layer(axum::extract::DefaultBodyLimit::max(MAX_UPLOAD_BYTES))
                .layer(axum::middleware::from_fn(upload_in_time))
                .options(preflight),
        )
        .with_state(source)
}

const JS: &str = "text/javascript; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";

fn redirect_to_page() -> Response {
    (StatusCode::FOUND, [(header::LOCATION, "/remote/")]).into_response()
}

fn page(body: impl IntoResponse, kind: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, "no-cache"),
            // `blob:` images: the composer's thumbnail of a file being attached.
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
                 connect-src *; img-src 'self' data: blob:; frame-ancestors 'none'",
            ),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        body,
    )
        .into_response()
}

/// A paired page polls every machine it knows, so the API answers any origin:
/// the bearer token — never a cookie — is what authorizes a call.
pub(crate) fn cors(mut r: Response) -> Response {
    let h = r.headers_mut();
    h.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    h.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("authorization, content-type, ngrok-skip-browser-warning"),
    );
    h.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    h.insert(
        "access-control-allow-private-network",
        HeaderValue::from_static("true"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

pub(crate) async fn preflight() -> Response {
    cors(StatusCode::NO_CONTENT.into_response())
}

/// Whether the call carries a paired device's token. A recognised device's
/// last-seen time is noted (written at most once a minute).
fn authorized(headers: &HeaderMap) -> bool {
    let presented = core::bearer(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
    )
    .unwrap_or("");
    let mut held = DEVICES.lock().unwrap();
    let Some(i) = core::find_device(&held, presented) else {
        return false;
    };
    let kind = core::device_kind(
        headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .unwrap_or(""),
    );
    DEVICE_AT.store(now_ms(), std::sync::atomic::Ordering::Relaxed);
    if core::touch_device(&mut held, i, &kind, now_ms()) {
        // Off the request: a slow disk must not slow every call. It saves the
        // list as it is when it runs, under the lock, never a copy taken
        // here — that could bring back a device unlinked meanwhile.
        std::thread::spawn(|| {
            let held = DEVICES.lock().unwrap();
            let _ = save_devices(&held);
        });
    }
    true
}

/// Whether `headers` carry a paired device's token, read from the device
/// file — the closed-clash helper's check, which holds no list in memory.
pub(crate) fn paired_on_disk(headers: &HeaderMap) -> bool {
    let presented = core::bearer(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
    )
    .unwrap_or("");
    let devices: Vec<core::PairedDevice> = std::fs::read_to_string(devices_path())
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    core::find_device(&devices, presented).is_some()
}

/// The look the desktop last pushed, as saved for the closed-clash helper.
pub(crate) fn saved_appearance() -> Option<serde_json::Value> {
    let raw = std::fs::read_to_string(data_dir().join("remote-appearance.json")).ok()?;
    serde_json::from_str(&raw).ok()
}

/// The id of the device whose token `headers` carry (after `authorized`).
fn calling_device(headers: &HeaderMap) -> Option<String> {
    let presented = core::bearer(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
    )
    .unwrap_or("");
    let held = DEVICES.lock().unwrap();
    core::find_device(&held, presented).map(|i| held[i].id.clone())
}

pub(crate) fn unauthorized() -> Response {
    cors((StatusCode::UNAUTHORIZED, "pairing token required").into_response())
}

fn status_now(app: &AppHandle) -> core::InstanceStatus {
    let state = app.state::<GuiState>();
    let sessions = state.previous.lock().unwrap().clone();
    let items = state.last_workflows.lock().unwrap().clone();
    let host = hostname();
    core::instance_status(
        core::InstanceFacts {
            hostname: &host,
            version: env!("CARGO_PKG_VERSION"),
            pid: std::process::id(),
            started_at: STARTED_AT.get().copied().unwrap_or(0),
            now: now_ms(),
        },
        &sessions,
        &items,
    )
}

async fn api_status(AxState(src): AxState<Source>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    cors(axum::Json((src.status)()).into_response())
}

/// What the phone page renders: this instance's status plus the session and
/// workflow lists the GUI last built, with their fingerprint. With
/// `?after=<hash>` the answer is held until they change (or `wait` seconds
/// pass), so a device sees a status change as it happens.
async fn api_state(
    AxState(src): AxState<Source>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
    headers: HeaderMap,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let (after, wait) = core::watch_query(query.as_deref().unwrap_or(""));
    // A held watch keeps its connection: bounded, like the screen watches.
    let _slot = if wait > 0 {
        match state_watch_slots().clone().try_acquire_owned() {
            Ok(slot) => Some(slot),
            Err(_) => {
                return cors((StatusCode::TOO_MANY_REQUESTS, "too many live lists").into_response())
            }
        }
    } else {
        None
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(wait);
    loop {
        let mut state = (src.state)();
        let hash = core::state_hash(&state);
        if after.as_deref() != Some(hash.as_str()) || std::time::Instant::now() >= deadline {
            state["hash"] = serde_json::Value::String(hash);
            // The agent CLIs, for the page's badges and pickers (`agents.js`):
            // fixed for the process, so outside the fingerprint.
            state["agents"] = serde_json::to_value(clash::application::harness::descriptors())
                .unwrap_or_default();
            return cors(axum::Json(state).into_response());
        }
        tokio::time::sleep(std::time::Duration::from_millis(core::STATE_WATCH_TICK_MS)).await;
    }
}

/// The desktop's look, as its frontend last pushed it (`{}` before the first).
async fn api_appearance(headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let look = APPEARANCE.lock().unwrap().clone();
    cors(axum::Json(look.unwrap_or_else(|| serde_json::json!({}))).into_response())
}

// ── Notifications (Web Push) ─────────────────────────────────────────
// Read-only to the Mac: a device may only ask for notifications to itself,
// so these need the token and `remote.push`, never `remote.actions`.

/// The service worker that shows a notification; scope `/remote/`.
fn service_worker() -> Response {
    let mut r = page(SW_JS, JS);
    r.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-cache"),
    );
    r
}

/// `{ enabled, key, subscribed }` for the calling device: whether this Mac
/// sends notifications, the key to subscribe with, and whether it has.
async fn api_push(AxState(src): AxState<Source>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let id = calling_device(&headers).unwrap_or_default();
    let subscribed = push_subscriptions().iter().any(|(d, _)| *d == id);
    let key = crate::push::vapid_key().map(|k| clash::application::web_push::public_key(&k));
    cors(
        axum::Json(serde_json::json!({
            "enabled": (src.push)(),
            "key": key.ok(),
            "subscribed": subscribed,
        }))
        .into_response(),
    )
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct PushKeys {
    p256dh: String,
    auth: String,
}

#[derive(serde::Deserialize)]
struct PushBody {
    endpoint: String,
    #[serde(default)]
    keys: PushKeys,
}

/// Why a push route refused (the token, then `remote.push`), or `None`.
fn refuse_push(src: &Source, headers: &HeaderMap) -> Option<Response> {
    if !authorized(headers) {
        return Some(unauthorized());
    }
    if !(src.push)() {
        return Some(cors(
            (
                StatusCode::FORBIDDEN,
                "notifications are off on this clash (Settings → Remote access → Send notifications)",
            )
                .into_response(),
        ));
    }
    None
}

/// Keep the calling device's subscription (the browser's `PushSubscription`).
async fn api_push_subscribe(
    AxState(src): AxState<Source>,
    headers: HeaderMap,
    body: axum::extract::Json<PushBody>,
) -> Response {
    if let Some(r) = refuse_push(&src, &headers) {
        return r;
    }
    let Some(id) = calling_device(&headers) else {
        return unauthorized();
    };
    let sub = match clash::application::web_push::subscription(
        &body.endpoint,
        &body.keys.p256dh,
        &body.keys.auth,
        now_ms(),
    ) {
        Ok(s) => s,
        Err(e) => return cors((StatusCode::BAD_REQUEST, e).into_response()),
    };
    if !set_device_push(&id, Some(sub)) {
        return failed("could not record the subscription".into());
    }
    cors(StatusCode::NO_CONTENT.into_response())
}

/// Drop the calling device's subscription. Allowed with `remote.push` off:
/// turning notifications off must always work.
async fn api_push_unsubscribe(headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    match calling_device(&headers) {
        Some(id) if set_device_push(&id, None) => cors(StatusCode::NO_CONTENT.into_response()),
        _ => failed("could not drop the subscription".into()),
    }
}

/// Send a test notification to the calling device.
async fn api_push_test(AxState(src): AxState<Source>, headers: HeaderMap) -> Response {
    if let Some(r) = refuse_push(&src, &headers) {
        return r;
    }
    let Some(id) = calling_device(&headers) else {
        return unauthorized();
    };
    let Some((_, sub)) = push_subscriptions().into_iter().find(|(d, _)| *d == id) else {
        return cors(
            (
                StatusCode::CONFLICT,
                "this device has not turned notifications on",
            )
                .into_response(),
        );
    };
    let notice = clash::application::web_push::test_notice(&hostname());
    match tokio::task::spawn_blocking(move || crate::push::send_to(&id, &sub, &notice)).await {
        Ok(Ok(())) => cors(StatusCode::NO_CONTENT.into_response()),
        Ok(Err(e)) => failed(e),
        Err(e) => failed(e.to_string()),
    }
}

/// What an action acts on: a session, a workflow item `<project>/<slug>`, or
/// nothing yet (a session it is about to create).
enum Target<'a> {
    Session(&'a str),
    Item(&'a str),
    New,
}

/// Why an action route refused, or `None` to go ahead: the token first, then
/// `remote.actions`, then a session (or item) the GUI actually lists.
fn refuse(src: &Source, headers: &HeaderMap, target: Target) -> Option<Response> {
    if !authorized(headers) {
        return Some(unauthorized());
    }
    if !(src.actions)() {
        return Some(cors(
            (
                StatusCode::FORBIDDEN,
                "actions are off on this clash (Settings → Remote access → Allow actions)",
            )
                .into_response(),
        ));
    }
    let (listed, what) = match target {
        Target::Session(id) => ((src.known)(id).is_some(), "no such session"),
        Target::Item(key) => ((src.item_known)(key), "no such workflow item"),
        Target::New => (true, ""),
    };
    if !listed {
        return Some(cors((StatusCode::NOT_FOUND, what).into_response()));
    }
    None
}

/// 409 with why: the page shows the reason as it is.
fn conflict(reason: String) -> Response {
    cors((StatusCode::CONFLICT, reason).into_response())
}

fn failed(e: String) -> Response {
    cors((StatusCode::BAD_GATEWAY, e).into_response())
}

/// The device list is full: 409, in words the device shows as they are.
fn device_limit(e: String) -> Response {
    let msg = e.trim_start_matches("device-limit:").trim().to_string();
    cors((StatusCode::CONFLICT, msg).into_response())
}

/// A session's visible screen, the numbered prompt on it if any, and its
/// fingerprint. With `?after=<hash>` the answer is held until the screen
/// changes (or `wait` seconds pass), so a device sees output as it comes.
async fn api_screen(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    let (after, wait) = core::watch_query(query.as_deref().unwrap_or(""));
    // A held watch polls the daemon on a connection of its own: bounded.
    let _slot = match watch_slot(wait) {
        Ok(slot) => slot,
        Err(r) => return *r,
    };
    let kind = (src.known)(&id);
    match (src.watch)(id, (after, wait)).await {
        Ok((lines, view, hash)) => {
            let shape = kind.map_or(core::DialogShape::of(&[]), |kind| {
                clash::application::agent_console::console(kind).dialog()
            });
            let prompt = core::screen_prompt(&lines, &shape);
            cors(
                axum::Json(serde_json::json!({ "lines": lines, "prompt": prompt, "view": view, "hash": hash }))
                    .into_response(),
            )
        }
        Err(e) => failed(e),
    }
}

/// The newest rows of scrollback above a session's screen (`?rows=<n>`), so
/// a device shows the session's history above the live screen.
async fn api_history(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    let rows = core::history_query(query.as_deref().unwrap_or(""));
    match (src.history)(id, rows).await {
        Ok(view) => cors(axum::Json(view).into_response()),
        Err(e) => failed(e),
    }
}

#[derive(serde::Deserialize)]
struct PairBody {
    code: String,
    #[serde(default)]
    name: String,
    /// The random id the page keeps for itself (`pair_guard`).
    #[serde(default)]
    device: String,
}

/// Pair a device with the code this machine shows. The one route without a
/// token: a device has none yet. It answers only while a pairing window is
/// open; a wrong code, or one sent while none is open, is slowed down and
/// counted against its caller (five wrong ones close the window).
async fn api_pair(
    AxState(src): AxState<Source>,
    peer: Option<axum::Extension<Peer>>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<PairBody>,
) -> Response {
    // A blocked caller is refused before anything, and costs the window nothing.
    let caller = pair_caller(peer.map(|p| p.0), &headers, &body.device).await;
    let refused = update_blocks(|l| {
        let now = now_ms();
        let pruned = guard::prune(l, now);
        let why = guard::refusal(&pruned, &caller, now);
        (pruned, why)
    });
    if let Some(why) = refused {
        return cors((StatusCode::TOO_MANY_REQUESTS, why).into_response());
    }
    // A full list is said before the code is tried, so it costs no attempt.
    let max = (src.max_devices)();
    if let Err(e) = core::room_to_pair(DEVICES.lock().unwrap().len(), max) {
        return device_limit(e);
    }
    let outcome = core::try_code(&mut PAIRING.lock().unwrap(), &body.code, now_ms());
    match outcome {
        core::PairAttempt::Paired => {
            let kind = core::device_kind(
                headers
                    .get(header::USER_AGENT)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or(""),
            );
            let name = match body.name.trim() {
                "" if !kind.is_empty() => kind.clone(),
                "" => "Device".to_string(),
                n => n.to_string(),
            };
            let token = match new_token() {
                Ok(t) => t,
                Err(e) => return failed(format!("could not make a token: {e}")),
            };
            let id = uuid::Uuid::now_v7().to_string();
            let mut named = String::new();
            let saved = update_devices(|list| {
                core::room_to_pair(list.len(), max)?;
                let mut next = core::add_device(list, &id, &name, &token, now_ms());
                if let Some(d) = next.last_mut() {
                    d.kind = kind.clone();
                    named = d.name.clone();
                }
                Ok(next)
            });
            if let Err(e) = saved {
                return if e.starts_with("device-limit:") {
                    device_limit(e)
                } else {
                    failed(e)
                };
            }
            update_blocks(|l| (guard::record_success(l, &caller), ()));
            tracing::info!("remote: paired a new device ({named})");
            cors(
                axum::Json(
                    serde_json::json!({ "token": token, "name": named, "host": hostname() }),
                )
                .into_response(),
            )
        }
        core::PairAttempt::Wrong { left } => {
            if let Some(blocked) = count_wrong_code(&src, &caller, &headers).await {
                return blocked;
            }
            let msg = if left == 0 {
                "wrong code — pairing is closed now; start it again on the desktop".to_string()
            } else {
                format!("wrong code — {left} tries left")
            };
            cors((StatusCode::FORBIDDEN, msg).into_response())
        }
        core::PairAttempt::Closed => {
            // Counted too: a caller polling for the next window is blocked
            // before it opens, so it cannot spend the window's tries.
            if let Some(blocked) = count_wrong_code(&src, &caller, &headers).await {
                return blocked;
            }
            cors(
                (
                    StatusCode::GONE,
                    "no pairing is open: on the desktop, Settings → Remote access → Pair a new device",
                )
                    .into_response(),
            )
        }
    }
}

/// Count a code that did not pair against its caller, slowed down; the
/// refusal when that blocks it.
async fn count_wrong_code(
    src: &Source,
    caller: &guard::Caller,
    headers: &HeaderMap,
) -> Option<Response> {
    let kind = core::device_kind(
        headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .unwrap_or(""),
    );
    let id = uuid::Uuid::now_v7().to_string();
    let blocked = update_blocks(|l| guard::record_failure(l, caller, &kind, &id, now_ms()));
    // Slow guessing down on top of the attempt count.
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    if !blocked {
        return None;
    }
    tracing::warn!(
        "remote: blocked a device for an hour after {} wrong pairing codes ({})",
        guard::FAILS_TO_BLOCK,
        if caller.ip.is_empty() {
            "unknown address"
        } else {
            caller.ip.as_str()
        }
    );
    (src.pair_blocked)(if kind.is_empty() {
        "A device".into()
    } else {
        kind
    });
    Some(cors(
        (
            StatusCode::TOO_MANY_REQUESTS,
            "too many wrong codes — this device is blocked for an hour; the desktop can unlock it (Settings → Remote access)",
        )
            .into_response(),
    ))
}

/// One session lifecycle action (start, reload, kill) on a listed session.
async fn session_action(src: Source, id: String, headers: HeaderMap, act: Act<(), ()>) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    match act(id, ()).await {
        Ok(()) => cors(StatusCode::NO_CONTENT.into_response()),
        Err(e) => failed(e),
    }
}

/// Start a stashed session: it resumes its latest conversation.
async fn api_start(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
) -> Response {
    let act = src.start.clone();
    session_action(src, id, headers, act).await
}

/// Restart a session on the newest agent binary, as the desktop's ⟳.
async fn api_reload(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
) -> Response {
    let act = src.reload.clone();
    session_action(src, id, headers, act).await
}

/// Kill a session and remove it from the list, as the desktop's ✕.
async fn api_kill(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
) -> Response {
    let act = src.kill.clone();
    session_action(src, id, headers, act).await
}

#[derive(serde::Deserialize)]
struct CreateBody {
    cwd: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    agent: Option<String>,
    #[serde(default)]
    model: Option<String>,
    /// One of the agent's `startModes`, by name.
    #[serde(default)]
    mode: Option<String>,
    /// The desktop workspace the device had picked, by name.
    #[serde(default)]
    workspace: Option<String>,
    #[serde(default)]
    first: Option<String>,
}

/// The models a new session of this agent can start on.
async fn api_agent_models(
    AxState(src): AxState<Source>,
    AxPath(agent): AxPath<String>,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::New) {
        return r;
    }
    conversation_answer((src.agent_models)(agent, ()).await)
}

/// Start a new session in a folder of this machine, as the desktop's +.
async fn api_create(
    AxState(src): AxState<Source>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<CreateBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::New) {
        return r;
    }
    if body.cwd.trim().is_empty()
        || body.name.chars().count() > 200
        || body
            .workspace
            .as_ref()
            .is_some_and(|w| w.chars().count() > 200)
    {
        return cors(
            (
                StatusCode::BAD_REQUEST,
                "a folder, and a name under 200 characters",
            )
                .into_response(),
        );
    }
    let new = NewSession {
        name: body.name,
        agent: body.agent,
        model: body.model,
        mode: body.mode,
        workspace: body.workspace,
        first: body.first,
    };
    let queued = new.first.is_some();
    match (src.create)(body.cwd, new).await {
        Ok(id) => {
            cors(axum::Json(serde_json::json!({ "id": id, "queued": queued })).into_response())
        }
        Err(e) => cors((StatusCode::BAD_REQUEST, e).into_response()),
    }
}

#[derive(serde::Deserialize)]
struct InputBody {
    text: String,
    /// Send the text as a message: a bracketed paste, then Enter.
    #[serde(default)]
    submit: bool,
}

/// Type text into the session, as at the desktop's keyboard. Needs
/// `remote.control` on top of the actions every route needs.
async fn api_input(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<InputBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    if !(src.control)() {
        return cors(
            (
                StatusCode::FORBIDDEN,
                "typing is off on this clash (Settings → Remote access → Let paired devices type into sessions)",
            )
                .into_response(),
        );
    }
    if body.text.len() > core::MAX_INPUT_BYTES {
        return cors((StatusCode::BAD_REQUEST, "1 byte to 16 KB at a time").into_response());
    }
    let Some(bytes) = core::typed_input(&body.text, body.submit) else {
        return cors((StatusCode::BAD_REQUEST, "nothing to send").into_response());
    };
    match (src.input)(id, bytes).await {
        Ok(()) => cors(StatusCode::NO_CONTENT.into_response()),
        Err(e) => failed(e),
    }
}

#[derive(serde::Deserialize)]
struct KeyBody {
    key: String,
}

/// Press one named key (`core::key_bytes` — never raw bytes).
async fn api_keys(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<KeyBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    let Some(bytes) = core::key_bytes(&body.key) else {
        return cors((StatusCode::BAD_REQUEST, "unknown key").into_response());
    };
    match (src.keys)(id, bytes).await {
        Ok(()) => cors(StatusCode::NO_CONTENT.into_response()),
        Err(e) => failed(e),
    }
}

#[derive(serde::Deserialize)]
struct ScrollBody {
    /// Wheel turns: below 0 scrolls up.
    turns: i32,
    /// The 0-based cell under the finger.
    #[serde(default)]
    col: u16,
    #[serde(default)]
    row: u16,
}

/// Turn the mouse wheel over a screen whose app reads the mouse: such an app
/// (Claude Code's full-screen view) keeps its own history and scrolls it, so
/// nothing ever scrolls off for `/history` to show. Reports are built by
/// `core::wheel_bytes`, never taken as bytes. Gated like the keys.
async fn api_scroll(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<ScrollBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    let view = match (src.watch)(id.clone(), (None, 0)).await {
        Ok((_, view, _)) => view,
        Err(e) => return failed(e),
    };
    let col = body.col.min(view.cols.saturating_sub(1));
    let row = body.row.min(view.rows.saturating_sub(1));
    let Some(bytes) = core::wheel_bytes(&view.mouse, body.turns, col, row) else {
        return cors(
            (
                StatusCode::CONFLICT,
                "no-mouse: the screen does not read the wheel",
            )
                .into_response(),
        );
    };
    match (src.input)(id, bytes).await {
        Ok(()) => cors(StatusCode::NO_CONTENT.into_response()),
        Err(e) => failed(e),
    }
}

#[derive(serde::Deserialize)]
struct FitBody {
    #[serde(default)]
    cols: u16,
    #[serde(default)]
    rows: u16,
    /// Give the desktop its size back.
    #[serde(default)]
    release: bool,
}

/// Size the session for the phone's screen, or give the desktop its size
/// back. Gated like the keys: a token, `remote.actions`, a listed session.
async fn api_fit(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<FitBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    let size = if body.release {
        None
    } else {
        match core::fit_size(body.cols, body.rows) {
            Some(size) => Some(size),
            None => return cors((StatusCode::BAD_REQUEST, "no such size").into_response()),
        }
    };
    match (src.fit)(id, size).await {
        Ok(()) => cors(StatusCode::NO_CONTENT.into_response()),
        Err(e) => failed(e),
    }
}

#[derive(serde::Deserialize)]
struct FollowupBody {
    text: String,
}

/// Queue a follow-up, delivered when the session is next idle at its prompt.
async fn api_followup(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<FollowupBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    if let Some(r) = too_long(&body.text) {
        return r;
    }
    match (src.followup)(id, body.text).await {
        Ok(queued) => cors(axum::Json(serde_json::json!({ "queued": queued })).into_response()),
        Err(e) => cors((StatusCode::BAD_REQUEST, e).into_response()),
    }
}

/// The refusal of a message from a device past `MAX_INPUT_BYTES`.
fn too_long(text: &str) -> Option<Response> {
    (text.len() > core::MAX_INPUT_BYTES).then(|| {
        cors(
            (
                StatusCode::BAD_REQUEST,
                format!(
                    "too-long: a message from a device is at most {} KB",
                    core::MAX_INPUT_BYTES / 1024
                ),
            )
                .into_response(),
        )
    })
}

/// The answer of a Conversation route: the desktop command's result as it
/// is, a refusal (`conversation_input::Refusal`) as 409 with its text, any
/// other failure as 502.
fn conversation_answer<T: Serialize>(result: Result<T, String>) -> Response {
    match result {
        Ok(v) => cors(axum::Json(v).into_response()),
        Err(e) if input::is_refusal(&e) => conflict(e),
        Err(e) => failed(e),
    }
}

/// A session's conversation: its newest turns and what its agent can do
/// (`get_session_turns`). `?count=&stamp=&agent=`; with the stamp current,
/// the caps alone.
async fn api_turns(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    let query = match core::turns_query(query.as_deref().unwrap_or("")) {
        Ok(q) => q,
        Err(e) => return cors((StatusCode::BAD_REQUEST, e).into_response()),
    };
    conversation_answer((src.turns)(id, query).await)
}

/// A session's subagents, as cards (`get_subagent_cards`); one is read in
/// full by `api_turns` with its id as `agent`.
async fn api_subagents(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    conversation_answer((src.subagents)(id, ()).await)
}

/// One picture of a session's conversation (`get_session_image`):
/// `?image=<id>&agent=`, gated like the turns that name it.
async fn api_image(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    let query = match core::image_query(query.as_deref().unwrap_or("")) {
        Ok(q) => q,
        Err(e) => return cors((StatusCode::BAD_REQUEST, e).into_response()),
    };
    conversation_answer((src.image)(id, query).await)
}

#[derive(serde::Deserialize)]
struct SayBody {
    text: String,
    /// `auto` (the default): now at an idle prompt, else when it is idle.
    /// `now`: even while the agent works.
    #[serde(default = "say_when_auto")]
    when: String,
}

fn say_when_auto() -> String {
    "auto".to_string()
}

/// Send a message as the desktop's composer does (`conversation_send`).
/// `auto` needs `remote.actions` like the follow-up queue it rides; `now`
/// interjects into a working session and needs `remote.control` too.
#[derive(serde::Deserialize)]
struct UploadQuery {
    #[serde(default)]
    name: String,
}

/// A file a device attaches to a message for session `id` (the body, raw):
/// kept on this Mac with the files dropped on the desktop
/// (`drops::save_dropped_file`), and its path answered, which the composer
/// puts ahead of the message as it does a dropped file's.
async fn api_upload(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    axum::extract::Query(q): axum::extract::Query<UploadQuery>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    if body.is_empty() {
        return cors((StatusCode::BAD_REQUEST, "an empty file").into_response());
    }
    let dir = data_dir().join("drops");
    let saved = tokio::task::spawn_blocking(move || {
        clash::infrastructure::drops::save_dropped_file(&dir, &q.name, &body)
    })
    .await;
    match saved {
        Ok(Ok(path)) => {
            cors(axum::Json(serde_json::json!({ "path": path.to_string_lossy() })).into_response())
        }
        Ok(Err(e)) => cors((StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()),
        Err(e) => cors((StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()),
    }
}

async fn api_say(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<SayBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    let Some(when) = input::When::parse(&body.when) else {
        return cors((StatusCode::BAD_REQUEST, "when is auto or now").into_response());
    };
    if when.needs_control() && !(src.control)() {
        return cors(
            (
                StatusCode::FORBIDDEN,
                "sending now is off on this clash (Settings → Remote access → Let paired devices type into sessions)",
            )
                .into_response(),
        );
    }
    if let Some(r) = too_long(&body.text) {
        return r;
    }
    conversation_answer((src.say)(id, (body.text, when)).await)
}

#[derive(serde::Deserialize)]
struct ConvKeyBody {
    key: String,
    /// The question the card showed: a digit answers only that one.
    #[serde(default)]
    shown: Option<core::ScreenPrompt>,
}

/// Press a named key from the Conversation view (`conversation_key`): stop,
/// the mode key, or an answer to the question on screen.
async fn api_conv_key(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<ConvKeyBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    if core::key_bytes(&body.key).is_none() {
        return cors((StatusCode::BAD_REQUEST, "unknown key").into_response());
    }
    match (src.conv_key)(id, (body.key, body.shown)).await {
        Ok(()) => cors(StatusCode::NO_CONTENT.into_response()),
        Err(e) => conversation_answer::<()>(Err(e)),
    }
}

#[derive(serde::Deserialize)]
struct ConvModeBody {
    mode: String,
}

/// Switch the session's mode from the Conversation view
/// (`conversation_mode`); answers the mode it ends in.
async fn api_conv_mode(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<ConvModeBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    conversation_answer((src.conv_mode)(id, body.mode).await)
}

#[derive(serde::Deserialize)]
struct ConvDialogBody {
    op: input::DialogOp,
    /// The dialog the card showed: an op acts only on that one.
    #[serde(default)]
    shown: Option<core::ScreenPrompt>,
}

/// Act on the dialog on screen from the question card
/// (`conversation_dialog`): a typed answer, a checkbox list's confirmation,
/// the previous or next question.
async fn api_conv_dialog(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<ConvDialogBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    match (src.conv_dialog)(id, (body.op, body.shown)).await {
        Ok(()) => cors(StatusCode::NO_CONTENT.into_response()),
        Err(e) => conversation_answer::<()>(Err(e)),
    }
}

/// The `/` menu of the session's agent (`conversation_commands`).
async fn api_commands(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    conversation_answer((src.commands)(id, ()).await)
}

/// The models the session's agent can be switched to (`conversation_models`).
async fn api_models(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    conversation_answer((src.models)(id, ()).await)
}

/// The numbered question on the session's screen, if any, with the screen's
/// fingerprint (`conversation_screen`). Held like `api_screen`.
async fn api_question(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    let query = query.as_deref().unwrap_or("");
    let (after, wait) = core::watch_query(query);
    let _slot = match watch_slot(wait) {
        Ok(slot) => slot,
        Err(r) => return *r,
    };
    let above = core::above_query(query);
    conversation_answer((src.question)(id, (after, wait, above)).await)
}

/// The follow-ups waiting for this session, oldest first, and no other
/// session's.
async fn api_queued(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    match (src.queued)(id, ()).await {
        Ok(queued) => cors(axum::Json(serde_json::json!({ "queued": queued })).into_response()),
        Err(e) => failed(e),
    }
}

#[derive(serde::Deserialize)]
struct CancelBody {
    index: usize,
}

/// Drop one queued follow-up by its position in the list the device showed;
/// a position a delivery has since moved is 409.
async fn api_queued_cancel(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<CancelBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    match (src.cancel_queued)(id, body.index).await {
        Ok(queued) => cors(axum::Json(serde_json::json!({ "queued": queued })).into_response()),
        Err(e) => conflict(e),
    }
}

/// *Continue when it resets*, for a session stopped on its usage limit; one
/// that is not is 409.
async fn api_resume_later(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    match (src.resume_later)(id, ()).await {
        Ok(at) => cors(axum::Json(serde_json::json!({ "at": at })).into_response()),
        Err(e) => conflict(e),
    }
}

/// `edit_saved_prompt`'s arguments.
#[derive(Debug, serde::Deserialize)]
struct PromptEdit {
    #[serde(default)]
    was: String,
    #[serde(default)]
    prompt: Option<clash::application::saved_prompts::SavedPrompt>,
}

/// Save or delete one of the `/` menu's saved prompts; a refused one is 409
/// with the reason.
async fn api_prompts(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<PromptEdit>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    match (src.prompts)(id, body).await {
        Ok(()) => cors(StatusCode::NO_CONTENT.into_response()),
        Err(e) => conflict(e),
    }
}

/// The keepers, for a paired device.
async fn api_keepers(AxState(src): AxState<Source>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    cors(axum::Json((src.keepers)().await).into_response())
}

/// What a device asks of the Usage tab.
enum UsageAsk {
    Report {
        days: Option<u32>,
        day: Option<String>,
        filter: clash::application::usage::Filter,
    },
    Live {
        filter: clash::application::usage::Filter,
    },
}

#[derive(serde::Deserialize)]
struct UsageQuery {
    days: Option<u32>,
    day: Option<String>,
    /// The `Filter` as JSON; absent fields keep everything.
    filter: Option<String>,
}

/// One usage read at a time across every device: a 90-day read takes
/// seconds of disk and CPU, and a device asks again on its next poll.
fn usage_slot() -> &'static std::sync::Arc<tokio::sync::Semaphore> {
    static SLOT: OnceLock<std::sync::Arc<tokio::sync::Semaphore>> = OnceLock::new();
    SLOT.get_or_init(|| std::sync::Arc::new(tokio::sync::Semaphore::new(1)))
}

/// The filter of a usage query (none is no filter), or `None` when it does not parse.
fn usage_filter(raw: Option<&str>) -> Option<clash::application::usage::Filter> {
    match raw.map(str::trim).filter(|r| !r.is_empty()) {
        None => Some(Default::default()),
        Some(r) => serde_json::from_str(r).ok(),
    }
}

fn not_a_usage_filter() -> Response {
    cors((StatusCode::BAD_REQUEST, "not a usage filter").into_response())
}

/// Run one usage read, or 429 while another is running.
async fn usage_answer(src: &Source, ask: UsageAsk) -> Response {
    let Ok(_slot) = usage_slot().clone().try_acquire_owned() else {
        return cors((StatusCode::TOO_MANY_REQUESTS, "a usage read is running").into_response());
    };
    match (src.usage)(ask).await {
        Ok(v) => cors(axum::Json(v).into_response()),
        Err(e) => cors((StatusCode::BAD_REQUEST, e).into_response()),
    }
}

/// The Usage tab's report: `days` (1–90) or one `day`, under `filter`.
/// Read-only, so the token is enough.
async fn api_usage(
    AxState(src): AxState<Source>,
    headers: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<UsageQuery>,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let Some(filter) = usage_filter(q.filter.as_deref()) else {
        return not_a_usage_filter();
    };
    let days = q
        .days
        .map(|d| d.clamp(1, clash::application::usage::MAX_DAYS));
    usage_answer(
        &src,
        UsageAsk::Report {
            days,
            day: q.day,
            filter,
        },
    )
    .await
}

/// The Usage tab's live view: the last hour, minute by minute.
async fn api_usage_live(
    AxState(src): AxState<Source>,
    headers: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<UsageQuery>,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let Some(filter) = usage_filter(q.filter.as_deref()) else {
        return not_a_usage_filter();
    };
    usage_answer(&src, UsageAsk::Live { filter }).await
}

/// Run `op` on keeper `id`: 204, or 400 with why not. The caller has passed
/// `refuse`.
async fn keeper_op(src: &Source, id: String, op: KeeperOp) -> Response {
    match (src.keeper)(id, op).await {
        Ok(()) => cors(StatusCode::NO_CONTENT.into_response()),
        Err(e) => cors((StatusCode::BAD_REQUEST, e).into_response()),
    }
}

async fn api_keeper_call(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<FollowupBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::New) {
        return r;
    }
    keeper_op(&src, id, KeeperOp::Call(body.text)).await
}

#[derive(serde::Deserialize)]
struct PauseBody {
    /// `full` | `hold` | `off` (`keeper::Pause`).
    mode: String,
}

async fn api_keeper_pause(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<PauseBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::New) {
        return r;
    }
    let Some(pause) = clash::application::keeper::Pause::parse(&body.mode) else {
        return cors((StatusCode::BAD_REQUEST, "unknown pause").into_response());
    };
    keeper_op(&src, id, KeeperOp::Pause(pause)).await
}

#[derive(serde::Deserialize)]
struct ClearBody {
    #[serde(default)]
    stop: bool,
}

/// Drop a keeper's waiting calls, and with `stop` its run in progress.
async fn api_keeper_clear(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<ClearBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::New) {
        return r;
    }
    keeper_op(&src, id, KeeperOp::Clear(body.stop)).await
}

#[derive(serde::Deserialize)]
struct KeeperCallBody {
    /// A call's id, as `GET /api/keepers` lists it.
    call: String,
}

/// Call it again with the request of one of its calls.
async fn api_keeper_recall(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<KeeperCallBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::New) {
        return r;
    }
    keeper_op(&src, id, KeeperOp::Recall(body.call)).await
}

/// Drop one call still waiting for delivery.
async fn api_keeper_cancel(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<KeeperCallBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::New) {
        return r;
    }
    keeper_op(&src, id, KeeperOp::Cancel(body.call)).await
}

/// Mark a result that needs the user as handled.
async fn api_keeper_settle(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<SettleBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::New) {
        return r;
    }
    keeper_op(&src, id, KeeperOp::Settle(body)).await
}

/// Answer a standing rule the keeper proposed.
async fn api_keeper_rule(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<RuleBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::New) {
        return r;
    }
    keeper_op(&src, id, KeeperOp::Rule(body)).await
}

#[derive(serde::Deserialize)]
struct ContinueBody {
    agent: String,
}

/// Go on with another agent CLI, its interrupted call delivered again there.
async fn api_keeper_continue(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<ContinueBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::New) {
        return r;
    }
    keeper_op(&src, id, KeeperOp::Continue(body.agent)).await
}

/// A keeper's webhook. Public (no device token): the HMAC signature over the
/// body is what authorizes it — `X-Clash-Signature`, or GitHub's own
/// `X-Hub-Signature-256` so a repository webhook can point straight here.
async fn api_keeper_hook(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let get = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let sig = get("x-clash-signature")
        .or_else(|| get("x-hub-signature-256"))
        .unwrap_or_default();
    let delivery = get("x-clash-delivery").or_else(|| get("x-github-delivery"));
    match (src.hook)(id, (sig, delivery, body.to_vec())).await {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(e) => {
            let (code, why) = e.split_once(':').unwrap_or(("400", e.as_str()));
            let code = code
                .parse::<u16>()
                .ok()
                .and_then(|c| StatusCode::from_u16(c).ok())
                .unwrap_or(StatusCode::BAD_REQUEST);
            (code, why.to_string()).into_response()
        }
    }
}

/// The team presets, for a paired device (`enabled: false` and none while
/// teams are off).
async fn api_teams(AxState(src): AxState<Source>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    cors(axum::Json((src.teams)().await).into_response())
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TeamStartBody {
    #[serde(default)]
    prompt_id: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
}

/// Start a team preset's lead, as the desktop's Start team.
async fn api_team_start(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<TeamStartBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::New) {
        return r;
    }
    let start = core::team_start(
        body.prompt_id.as_deref(),
        body.text.as_deref(),
        body.cwd.as_deref(),
    );
    let start = match start {
        Ok(start) if id.len() <= 100 => start,
        Ok(_) => return cors((StatusCode::BAD_REQUEST, "no such team preset").into_response()),
        Err(e) => return cors((StatusCode::BAD_REQUEST, e).into_response()),
    };
    match (src.team_start)(id, start).await {
        Ok(id) => cors(axum::Json(serde_json::json!({ "id": id })).into_response()),
        Err(e) => cors((StatusCode::BAD_REQUEST, e).into_response()),
    }
}

/// Stash the session: stop it, keep it resumable.
async fn api_stash(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    match (src.stash)(id, ()).await {
        Ok(()) => cors(StatusCode::NO_CONTENT.into_response()),
        Err(e) => failed(e),
    }
}

#[derive(serde::Deserialize)]
struct ReadBody {
    key: String,
    read: bool,
}

/// Mark an Inbox row read, or bring it back, on the desktop and so on every
/// device. Nothing is sent to a session; the row returns when it changes.
async fn api_inbox_read(
    AxState(src): AxState<Source>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<ReadBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::New) {
        return r;
    }
    let key = body.key.trim();
    if key.is_empty() || key.len() > MAX_ROW_KEY {
        return cors((StatusCode::BAD_REQUEST, "not an inbox row").into_response());
    }
    if !note_inbox_read(key, body.read) {
        return cors((StatusCode::BAD_REQUEST, "too many rows marked as read").into_response());
    }
    tracing::info!("remote: a device marked {key} read={}", body.read);
    (src.inbox_read)(key.to_string(), body.read);
    cors(StatusCode::NO_CONTENT.into_response())
}

#[derive(serde::Deserialize)]
struct InsightBody {
    identity: String,
    what: String,
}

/// Decide on an Insights suggestion from its card: mark it done, dismiss it,
/// or start it where the desktop said a device may. The desktop carries it
/// out, as a click on its own card would.
async fn api_insight_act(
    AxState(src): AxState<Source>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<InsightBody>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::New) {
        return r;
    }
    let allowed = insight_allowed(
        INSIGHTS.lock().unwrap().as_ref(),
        SUGGESTIONS.lock().unwrap().as_ref(),
        &body.identity,
        &body.what,
    );
    if !allowed {
        return cors(
            (
                StatusCode::BAD_REQUEST,
                "not a suggestion a device can decide",
            )
                .into_response(),
        );
    }
    tracing::info!(
        "remote: a device chose {} on suggestion {}",
        body.what,
        body.identity
    );
    (src.insight)(body.identity, body.what);
    cors(StatusCode::NO_CONTENT.into_response())
}

#[derive(serde::Deserialize)]
struct DecideBody {
    answer: String,
}

/// Answer a workflow decision, as its Decisions tab does: the answer reaches
/// the item's next round. Free text is capped; an option's answer is
/// `<key>) <text>`.
async fn api_decide(
    AxState(src): AxState<Source>,
    AxPath((project, slug, id)): AxPath<(String, String, String)>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<DecideBody>,
) -> Response {
    let key = format!("{project}/{slug}");
    if let Some(r) = refuse(&src, &headers, Target::Item(&key)) {
        return r;
    }
    let answer = body.answer.trim().to_string();
    if answer.is_empty() || answer.chars().count() > core::MAX_DECISION_ANSWER {
        return cors((StatusCode::BAD_REQUEST, "an answer of 1–4000 characters").into_response());
    }
    match (src.decide)(key, (id, answer)).await {
        Ok(records) => cors(axum::Json(records).into_response()),
        Err(e) => cors((StatusCode::BAD_REQUEST, e).into_response()),
    }
}

/// A workflow action: the token, `remote.actions` and a listed item first,
/// then the op as `wf::plan` reads it against that item — a refusal is a 409
/// in words the phone shows.
async fn api_workflow_action(
    AxState(src): AxState<Source>,
    AxPath((project, slug)): AxPath<(String, String)>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<serde_json::Value>,
) -> Response {
    let key = format!("{project}/{slug}");
    if let Some(r) = refuse(&src, &headers, Target::Item(&key)) {
        return r;
    }
    let op = match wf::parse_op(&body) {
        Ok(op) => op,
        Err(e) => return cors((StatusCode::BAD_REQUEST, e).into_response()),
    };
    let Some(item) = (src.item)(&key) else {
        return cors((StatusCode::NOT_FOUND, "no such workflow item").into_response());
    };
    let step = match wf::plan(op, &item) {
        Ok(step) => step,
        Err(e) => return conflict(e),
    };
    match (src.workflow)(key, step).await {
        Ok(v) => cors(axum::Json(v).into_response()),
        Err(e) => cors((StatusCode::BAD_REQUEST, e).into_response()),
    }
}

/// An item document, read-only: like `/api/state`, it needs the token but
/// not `remote.actions`; the name must be one of `wf::DEVICE_DOCS`.
async fn api_workflow_diff(
    AxState(src): AxState<Source>,
    AxPath((project, slug)): AxPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let key = format!("{project}/{slug}");
    if let Some(r) = refuse(&src, &headers, Target::Item(&key)) {
        return r;
    }
    diff_answer((src.diff)(key, DiffAsk::Item).await)
}

#[derive(serde::Deserialize)]
struct DiffQuery {
    /// `branch`: since it left the default branch; else what is uncommitted.
    #[serde(default)]
    since: String,
}

/// The changes in a session's folder.
async fn api_session_diff(
    AxState(src): AxState<Source>,
    AxPath(id): AxPath<String>,
    axum::extract::Query(q): axum::extract::Query<DiffQuery>,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::Session(&id)) {
        return r;
    }
    let branch = q.since == "branch";
    diff_answer((src.diff)(id, DiffAsk::Session { branch }).await)
}

/// A folder with nothing to compare (`not-a-repo:` and its like) is 409 with
/// its reason, which the page words as the desktop does.
fn diff_answer(result: Result<DeviceDiff, String>) -> Response {
    match result {
        Ok(d) => cors(axum::Json(d).into_response()),
        Err(e) => conflict(e),
    }
}

#[derive(serde::Deserialize)]
struct SearchQuery {
    #[serde(default)]
    q: String,
}

/// Search every past conversation: gated like the conversations themselves.
async fn api_search(
    AxState(src): AxState<Source>,
    headers: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<SearchQuery>,
) -> Response {
    if let Some(r) = refuse(&src, &headers, Target::New) {
        return r;
    }
    match (src.search)(q.q.chars().take(200).collect()).await {
        Ok(v) => cors(axum::Json(v).into_response()),
        Err(e) => failed(e),
    }
}

async fn api_workflow_doc(
    AxState(src): AxState<Source>,
    AxPath((project, slug, doc)): AxPath<(String, String, String)>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let key = format!("{project}/{slug}");
    if !wf::doc_allowed(&doc) || !(src.item_known)(&key) {
        return cors((StatusCode::NOT_FOUND, "no such document").into_response());
    }
    match (src.doc)(key, doc.clone()).await {
        // A drawn page leaves as plain text: opened as a URL it is not run here.
        Ok(text) => cors(
            (
                [
                    (
                        header::CONTENT_TYPE,
                        if doc.ends_with(".html") {
                            "text/plain; charset=utf-8"
                        } else {
                            "text/markdown; charset=utf-8"
                        },
                    ),
                    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                ],
                text,
            )
                .into_response(),
        ),
        Err(e) => failed(e),
    }
}

// ── Settings commands ───────────────────────────────────────────────────

/// A paired device as the Settings panel sees it: no token.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeviceRow {
    id: String,
    name: String,
    kind: String,
    created_at: i64,
    last_seen_at: i64,
    /// Whether it turned notifications on.
    push: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteInfo {
    enabled: bool,
    bind: String,
    actions: bool,
    control: bool,
    /// `remote.push`: notifications to the devices that turned them on.
    push: bool,
    /// `remote.helper`: the closed-clash helper; `helper_supported` is false
    /// where it cannot run (anything but macOS), `helper_error` its last failure.
    helper: bool,
    helper_supported: bool,
    helper_error: Option<String>,
    max_devices: u32,
    /// `remote.public_url` as typed; `page_url` is what the QR code shows.
    public_url: String,
    /// The page's address a device opens (`device_url`), from the connection
    /// that runs; `unreachable` says why there is none.
    page_url: Option<String>,
    unreachable: Option<String>,
    /// While a pairing window is open: the QR code of `page_url`.
    pairing_qr: Option<String>,
    /// The address actually listening, when the server runs.
    listening: Option<String>,
    /// Why that is not `bind`, when it is not.
    bind_note: Option<String>,
    tunnel: TunnelInfo,
    error: Option<String>,
    /// Addresses `bind` could take on this machine, for one-click picking.
    choices: Vec<core::BindChoice>,
    devices: Vec<DeviceRow>,
    /// The open pairing window, if any (its code is only in `open_remote_pairing`'s answer).
    pairing: Option<PairingState>,
    /// Callers that typed wrong codes: blocked, banned, or counting.
    blocked: Vec<BlockRow>,
}

/// A caller that typed wrong pairing codes, as Settings lists it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BlockRow {
    id: String,
    kind: String,
    ip: String,
    mac: String,
    failures: u32,
    last_failure_at: i64,
    blocked_until: i64,
    banned: bool,
}

/// `remote.tunnel` and what it is doing. The authtoken never crosses: only
/// whether one is set.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TunnelInfo {
    /// `off` | `ngrok` | `ssh` | `tailscale` | `cloudflare`, as set.
    mode: String,
    status: crate::tunnel::TunnelStatus,
    domain: String,
    authtoken_set: bool,
    /// Where ngrok finds its authtoken when none is set here
    /// (`NGROK_AUTHTOKEN`, `ngrok.yml`).
    authtoken_source: Option<&'static str>,
    /// The address ngrok last gave this clash, i.e. what an empty domain means.
    last_url: Option<String>,
    /// `remote.ngrok_path` as typed.
    path_setting: String,
    /// The ngrok clash would run, and its version, when one is found.
    found: Option<String>,
    version: Option<String>,
    /// `remote.tailscale_funnel`: the page public, not tailnet-only.
    tailscale_funnel: bool,
    tailscale_path: String,
    /// The tailscale CLI clash would run, when one is found.
    tailscale_found: Option<String>,
    /// Whether a named tunnel's token is set (never the token).
    cloudflare_token_set: bool,
    cloudflare_path: String,
    cloudflared_found: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PairingState {
    expires_at: i64,
    attempts_left: u32,
}

/// The address devices and webhooks reach this clash at (no trailing
/// slash), while the server is up.
pub(crate) fn origin(app: &AppHandle) -> Option<String> {
    let cfg = app.state::<GuiState>().config.get().remote;
    let listening = RUNNING.lock().unwrap().as_ref().map(|r| r.addr)?;
    let page = device_url(&cfg, &listening).ok()?;
    Some(
        page.trim_end_matches('/')
            .trim_end_matches("/remote")
            .to_string(),
    )
}

/// The address a parsed bind listens on; a host name is looked up here.
pub(crate) fn resolve_bind(bind: core::Bind) -> Result<SocketAddr, String> {
    use std::net::ToSocketAddrs;
    match bind {
        core::Bind::Addr(a) => Ok(a),
        core::Bind::Host { host, port } => (host.as_str(), port)
            .to_socket_addrs()
            .ok()
            .and_then(|mut it| it.next())
            .ok_or_else(|| format!("`{host}` does not resolve to an address")),
    }
}

fn info(app: &AppHandle) -> RemoteInfo {
    let cfg = app.state::<GuiState>().config.get().remote;
    let listening = RUNNING.lock().unwrap().as_ref().map(|r| r.addr);
    let port = core::parse_bind(&cfg.bind)
        .map(|a| a.port())
        .unwrap_or(7878);
    let devices = DEVICES
        .lock()
        .unwrap()
        .iter()
        .map(|d| DeviceRow {
            id: d.id.clone(),
            name: d.name.clone(),
            kind: d.kind.clone(),
            created_at: d.created_at,
            last_seen_at: d.last_seen_at,
            push: d.push.is_some(),
        })
        .collect();
    let reach = listening.map(|a| device_url(&cfg, &a));
    let page_url = reach.clone().and_then(Result::ok);
    let unreachable = reach.and_then(Result::err);
    // The open pairing window's address follows the connection: its QR
    // code is redrawn when the address moves.
    let pairing_qr = page_url
        .as_ref()
        .filter(|_| PAIRING.lock().unwrap().is_some())
        .and_then(|u| qr_svg(u));
    let found = crate::tunnel::detect(&cfg.ngrok_path);
    let tunnel = TunnelInfo {
        mode: cfg.tunnel.clone(),
        status: crate::tunnel::status(),
        domain: cfg.ngrok_domain.clone(),
        authtoken_set: !cfg.ngrok_authtoken.trim().is_empty(),
        authtoken_source: clash::infrastructure::ngrok::authtoken_source(),
        last_url: crate::tunnel::last_url(),
        path_setting: cfg.ngrok_path.clone(),
        version: found.as_ref().and_then(|(_, v)| v.clone()),
        found: found.map(|(p, _)| p.to_string_lossy().into_owned()),
        tailscale_funnel: cfg.tailscale_funnel,
        tailscale_path: cfg.tailscale_path.clone(),
        tailscale_found: clash::infrastructure::tailscale::find(&cfg.tailscale_path)
            .map(|p| p.to_string_lossy().into_owned()),
        cloudflare_token_set: !cfg.cloudflare_token.trim().is_empty(),
        cloudflare_path: cfg.cloudflare_path.clone(),
        cloudflared_found: clash::infrastructure::cloudflared::find(&cfg.cloudflare_path)
            .map(|p| p.to_string_lossy().into_owned()),
    };
    RemoteInfo {
        tunnel,
        page_url,
        unreachable,
        pairing_qr,
        enabled: cfg.enabled,
        max_devices: cfg.max_devices,
        public_url: cfg.public_url.clone(),
        bind: cfg.bind,
        actions: cfg.actions,
        control: cfg.control,
        push: cfg.push,
        helper: cfg.helper,
        helper_supported: cfg!(target_os = "macos"),
        helper_error: crate::remote_helper::last_error(),
        listening: listening.map(|a| a.to_string()),
        bind_note: listening.and(BIND_NOTE.lock().unwrap().clone()),
        error: LAST_ERROR.lock().unwrap().clone(),
        choices: core::bind_choices(&ipv4_interfaces(), port),
        devices,
        pairing: PAIRING
            .lock()
            .unwrap()
            .as_ref()
            .filter(|w| w.expires_at >= now_ms())
            .map(|w| PairingState {
                expires_at: w.expires_at,
                attempts_left: w.attempts_left,
            }),
        blocked: update_blocks(|l| {
            let pruned = guard::prune(l, now_ms());
            let rows = pruned
                .iter()
                .map(|o| BlockRow {
                    id: o.id.clone(),
                    kind: o.kind.clone(),
                    ip: o.ip.clone(),
                    mac: o.mac.clone(),
                    failures: o.failures,
                    last_failure_at: o.last_failure_at,
                    blocked_until: o.blocked_until,
                    banned: o.banned,
                })
                .collect();
            (pruned, rows)
        }),
    }
}

#[tauri::command]
pub(crate) fn get_remote_info(app: AppHandle) -> RemoteInfo {
    if DEVICES.lock().unwrap().is_empty() {
        *DEVICES.lock().unwrap() = load_devices();
    }
    info(&app)
}

/// The page's address a device opens: the tunnel's while it is up,
/// else `remote.public_url` when it is set (a tunnel or proxy in front of
/// this clash), else the listening address.
/// The page's address for a device, from the connection that runs
/// (`remote::device_address`); `Err` says why none reaches it yet.
fn device_url(
    cfg: &clash::infrastructure::config::Remote,
    listening: &std::net::SocketAddr,
) -> Result<String, String> {
    core::device_address(
        &cfg.tunnel,
        crate::tunnel::online_url().as_deref(),
        &cfg.public_url,
        listening,
        &ipv4_interfaces(),
        &hostname(),
    )
}

/// The `[remote]` settings a Settings change names; the rest stay as they are.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemotePatch {
    enabled: Option<bool>,
    bind: Option<String>,
    actions: Option<bool>,
    control: Option<bool>,
    push: Option<bool>,
    helper: Option<bool>,
    max_devices: Option<u32>,
    public_url: Option<String>,
    tunnel: Option<String>,
    ngrok_domain: Option<String>,
    /// Write-only: an empty string clears it.
    ngrok_authtoken: Option<String>,
    ngrok_path: Option<String>,
    tailscale_funnel: Option<bool>,
    tailscale_path: Option<String>,
    /// Write-only: an empty string clears it.
    cloudflare_token: Option<String>,
    cloudflare_path: Option<String>,
}

/// Patch the `[remote]` settings in config.toml and apply at once.
#[tauri::command]
pub(crate) fn set_remote_settings(
    app: AppHandle,
    state: State<'_, GuiState>,
    change: RemotePatch,
) -> Result<RemoteInfo, String> {
    let RemotePatch {
        enabled,
        bind,
        actions,
        control,
        push,
        helper,
        max_devices,
        public_url,
        tunnel,
        ngrok_domain,
        ngrok_authtoken,
        ngrok_path,
        tailscale_funnel,
        tailscale_path,
        cloudflare_token,
        cloudflare_path,
    } = change;
    let mut patch = Vec::new();
    if let Some(t) = tunnel {
        patch.push(("remote.tunnel", serde_json::Value::String(t)));
    }
    if let Some(d) = ngrok_domain {
        // Stored as typed (trimmed); refused when ngrok could not take it.
        clash::application::tunnel::ngrok_domain(&d)?;
        patch.push((
            "remote.ngrok_domain",
            serde_json::Value::String(d.trim().to_string()),
        ));
    }
    if let Some(t) = ngrok_authtoken {
        if t.chars().any(char::is_control) {
            return Err("an authtoken is one line".into());
        }
        patch.push((
            "remote.ngrok_authtoken",
            serde_json::Value::String(t.trim().to_string()),
        ));
    }
    if let Some(p) = ngrok_path {
        patch.push((
            "remote.ngrok_path",
            serde_json::Value::String(p.trim().to_string()),
        ));
    }
    if let Some(f) = tailscale_funnel {
        patch.push(("remote.tailscale_funnel", serde_json::Value::Bool(f)));
    }
    if let Some(p) = tailscale_path {
        patch.push((
            "remote.tailscale_path",
            serde_json::Value::String(p.trim().to_string()),
        ));
    }
    if let Some(t) = cloudflare_token {
        // Refused unless it reads as a tunnel token (or is empty: cleared).
        let t = clash::application::tunnel_services::cloudflare_token(&t)?;
        patch.push(("remote.cloudflare_token", serde_json::Value::String(t)));
    }
    if let Some(p) = cloudflare_path {
        patch.push((
            "remote.cloudflare_path",
            serde_json::Value::String(p.trim().to_string()),
        ));
    }
    if let Some(m) = max_devices {
        patch.push(("remote.max_devices", serde_json::Value::from(m)));
    }
    if let Some(u) = public_url {
        // Stored as typed (trimmed); refused when no phone could open it.
        core::public_page_url(&u)?;
        patch.push((
            "remote.public_url",
            serde_json::Value::String(u.trim().to_string()),
        ));
    }
    if let Some(a) = actions {
        patch.push(("remote.actions", serde_json::Value::Bool(a)));
    }
    if let Some(c) = control {
        patch.push(("remote.control", serde_json::Value::Bool(c)));
    }
    if let Some(p) = push {
        patch.push(("remote.push", serde_json::Value::Bool(p)));
    }
    if let Some(h) = helper {
        if h && !cfg!(target_os = "macos") {
            return Err("the closed-clash helper runs on macOS only".into());
        }
        patch.push(("remote.helper", serde_json::Value::Bool(h)));
    }
    if let Some(b) = bind {
        let b = b.trim().to_string();
        core::parse_bind(&b)?;
        patch.push(("remote.bind", serde_json::Value::String(b)));
    }
    if let Some(e) = enabled {
        patch.push(("remote.enabled", serde_json::Value::Bool(e)));
    }
    state.config.set_json(&patch).map_err(|e| e.to_string())?;
    apply(&app);
    Ok(info(&app))
}

/// Note the workspaces of a gui-state.json blob as it is saved or loaded.
pub(crate) fn note_gui_state(blob: &str) {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(blob) {
        *WORKSPACES.lock().unwrap() = Some(workspaces_of(&v));
    }
}

/// `{ list: [{ name, sessions }], active }` from a gui-state.json blob: the
/// names and owned session ids only — never panes, tabs or settings.
fn workspaces_of(blob: &serde_json::Value) -> serde_json::Value {
    let list: Vec<serde_json::Value> = blob
        .get("workspaces")
        .and_then(|w| w.as_array())
        .map(|ws| {
            ws.iter()
                .map(|w| {
                    let name = w.get("name").and_then(|n| n.as_str()).unwrap_or("");
                    let sessions: Vec<&str> = w
                        .get("sessions")
                        .and_then(|s| s.as_array())
                        .map(|ids| ids.iter().filter_map(|i| i.as_str()).collect())
                        .unwrap_or_default();
                    serde_json::json!({ "name": name, "sessions": sessions })
                })
                .collect()
        })
        .unwrap_or_default();
    let active = blob
        .get("active")
        .and_then(|a| a.as_u64())
        .filter(|a| (*a as usize) < list.len())
        .unwrap_or(0);
    serde_json::json!({ "list": list, "active": active })
}

/// The frontend's current look, pushed on every theme or terminal-font change
/// so the phone page always matches this window.
#[tauri::command]
pub(crate) fn set_remote_appearance(appearance: serde_json::Value) {
    let mut held = APPEARANCE.lock().unwrap();
    if held.as_ref() == Some(&appearance) {
        return;
    }
    // Kept for the closed-clash helper, which paints the page with it.
    if let Ok(body) = serde_json::to_vec(&appearance) {
        let path = data_dir().join("remote-appearance.json");
        if let Err(e) = clash::infrastructure::fs::atomic::write_atomic(&path, &body) {
            tracing::warn!("remote: could not save the look: {e}");
        }
    }
    *held = Some(appearance);
}

/// An open pairing window, as the Settings panel shows it: the code to type
/// on the device, and the page's address (no secret) as a link and a QR code.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PairingView {
    info: RemoteInfo,
    code: String,
    expires_at: i64,
    url: String,
    qr: Option<String>,
}

/// Open a pairing window: this machine shows a 6-digit code for two
/// minutes, and a device that types it gets its own token. Replaces any
/// window already open.
#[tauri::command]
pub(crate) fn open_remote_pairing(app: AppHandle) -> Result<PairingView, String> {
    let addr = RUNNING.lock().unwrap().as_ref().map(|r| r.addr).ok_or(
        "Turn on “Serve the remote page” first: the device reaches this computer through it.",
    )?;
    if DEVICES.lock().unwrap().is_empty() {
        *DEVICES.lock().unwrap() = load_devices();
    }
    let cfg = app.state::<GuiState>().config.get().remote;
    core::room_to_pair(DEVICES.lock().unwrap().len(), cfg.max_devices)?;
    // Before a code exists: a window no device can reach is no window.
    let url = device_url(&cfg, &addr)
        .map_err(|why| format!("No device can reach this page yet: {why}."))?;
    let random = random_u64().map_err(|e| format!("could not draw a code: {e}"))?;
    let window = core::open_pairing(random, now_ms());
    let (code, expires_at) = (window.code.clone(), window.expires_at);
    *PAIRING.lock().unwrap() = Some(window);
    Ok(PairingView {
        info: info(&app),
        code,
        expires_at,
        qr: qr_svg(&url),
        url,
    })
}

/// Close the pairing window: the code stops working.
#[tauri::command]
pub(crate) fn close_remote_pairing(app: AppHandle) -> RemoteInfo {
    *PAIRING.lock().unwrap() = None;
    info(&app)
}

/// Unlink one device: its token stops working at once, the others keep theirs.
#[tauri::command]
pub(crate) fn unlink_remote_device(app: AppHandle, id: String) -> Result<RemoteInfo, String> {
    update_devices(|list| Ok(core::remove_device(list, &id)))?;
    Ok(info(&app))
}

/// Lift a wrong-code block or a ban: the caller may try a code again.
#[tauri::command]
pub(crate) fn unlock_remote_caller(app: AppHandle, id: String) -> RemoteInfo {
    update_blocks(|l| (guard::unlock(l, &id), ()));
    info(&app)
}

/// Block a caller that typed wrong codes until it is unlocked here.
#[tauri::command]
pub(crate) fn ban_remote_caller(app: AppHandle, id: String) -> RemoteInfo {
    update_blocks(|l| (guard::ban(l, &id), ()));
    info(&app)
}

/// Unlink every device.
#[tauri::command]
pub(crate) fn unlink_all_remote_devices(app: AppHandle) -> Result<RemoteInfo, String> {
    update_devices(|_| Ok(Vec::new()))?;
    let _ = std::fs::remove_file(legacy_token_path());
    Ok(info(&app))
}

#[tauri::command]
pub(crate) fn rename_remote_device(
    app: AppHandle,
    id: String,
    name: String,
) -> Result<RemoteInfo, String> {
    update_devices(|list| {
        core::rename_device(list, &id, &name)
            .ok_or_else(|| "No such device, or an empty name".to_string())
    })?;
    Ok(info(&app))
}

// ── Instances (the Machines view) ───────────────────────────────────────

fn peers_path() -> PathBuf {
    data_dir().join("remote-peers.json")
}

fn load_peers() -> Vec<core::RemotePeer> {
    std::fs::read_to_string(peers_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Written 0600 like the token: it holds other machines' tokens.
fn save_peers(peers: &[core::RemotePeer]) -> Result<(), String> {
    let body = serde_json::to_vec_pretty(peers).map_err(|e| e.to_string())?;
    write_private(&peers_path(), &body)
}

/// A paired instance as the webview sees it: no token.
#[derive(Serialize)]
pub(crate) struct PeerRow {
    name: String,
    url: String,
}

fn peer_rows(peers: &[core::RemotePeer]) -> Vec<PeerRow> {
    peers
        .iter()
        .map(|p| PeerRow {
            name: p.name.clone(),
            url: p.url.clone(),
        })
        .collect()
}

/// This instance's status, built from the GUI's own state — no HTTP, no token.
#[tauri::command]
pub(crate) fn local_instance_status(app: AppHandle) -> core::InstanceStatus {
    status_now(&app)
}

#[tauri::command]
pub(crate) async fn list_remote_peers() -> Vec<PeerRow> {
    tauri::async_runtime::spawn_blocking(|| peer_rows(&load_peers()))
        .await
        .unwrap_or_default()
}

/// Pair with another clash by its address and the code it shows: ask it
/// for a token with the code, keep the token here (never in the webview).
#[tauri::command]
pub(crate) async fn pair_remote_peer(
    address: String,
    code: String,
) -> Result<Vec<PeerRow>, String> {
    let url = core::parse_origin(&address).ok_or(
        "That is not an address — type it as shown on the other machine (100.64.1.2:7878).",
    )?;
    let body = serde_json::json!({ "code": core::normalize_code(&code), "name": format!("clash on {}", hostname()) });
    let (status, bytes) =
        http_request(&url, "POST", "/api/pair", "", Some(body.to_string())).await?;
    if status != 200 {
        let why = String::from_utf8_lossy(&bytes)
            .chars()
            .take(200)
            .collect::<String>();
        return Err(if why.trim().is_empty() {
            format!("That clash answered HTTP {status}.")
        } else {
            why
        });
    }
    let answer: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| "not a clash answer".to_string())?;
    let token = answer["token"].as_str().unwrap_or("").to_ascii_lowercase();
    if !core::valid_token(&token) {
        return Err("That clash answered without a token.".into());
    }
    let name = answer["host"].as_str().map(str::to_string);
    tauri::async_runtime::spawn_blocking(move || {
        let peers = core::add_peer(&load_peers(), &url, &token, name.as_deref());
        save_peers(&peers)?;
        Ok(peer_rows(&peers))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn remove_remote_peer(url: String) -> Result<Vec<PeerRow>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let peers: Vec<_> = load_peers().into_iter().filter(|p| p.url != url).collect();
        save_peers(&peers)?;
        Ok(peer_rows(&peers))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// One poll of a paired instance — the shape `recordPoll` in remote-model.js
/// folds: `{ ok, status }`, `{ unauthorized }` or `{ error }`.
#[derive(Serialize, Default)]
pub(crate) struct PeerPoll {
    ok: bool,
    status: Option<serde_json::Value>,
    unauthorized: bool,
    error: Option<String>,
}

#[tauri::command]
pub(crate) async fn poll_remote_peer(url: String) -> PeerPoll {
    let peer = tauri::async_runtime::spawn_blocking(move || {
        load_peers().into_iter().find(|p| p.url == url)
    })
    .await
    .ok()
    .flatten();
    let Some(peer) = peer else {
        return PeerPoll {
            error: Some("not paired".into()),
            ..Default::default()
        };
    };
    match http_get(&peer.url, "/api/status", &peer.token).await {
        Ok((200, body)) => match serde_json::from_slice(&body) {
            Ok(status) => PeerPoll {
                ok: true,
                status: Some(status),
                ..Default::default()
            },
            Err(_) => PeerPoll {
                error: Some("not a clash answer".into()),
                ..Default::default()
            },
        },
        Ok((401, _)) => PeerPoll {
            unauthorized: true,
            ..Default::default()
        },
        Ok((code, _)) => PeerPoll {
            error: Some(format!("HTTP {code}")),
            ..Default::default()
        },
        Err(e) => PeerPoll {
            error: Some(e),
            ..Default::default()
        },
    }
}

/// An action on a paired clash from the Machines view: the call is named,
/// never a path (`core::peer_route`), and the token stays here. Answers the
/// peer's JSON (`null` for an empty 204), or what its refusal means.
#[tauri::command]
pub(crate) async fn peer_call(
    url: String,
    call: core::PeerCall,
) -> Result<serde_json::Value, String> {
    let (method, path, body) = core::peer_route(&call)?;
    let peer = tauri::async_runtime::spawn_blocking(move || {
        load_peers().into_iter().find(|p| p.url == url)
    })
    .await
    .map_err(|e| e.to_string())?
    .ok_or("That clash is not paired any more.")?;
    let (code, bytes) = http_request(&peer.url, method, &path, &peer.token, body).await?;
    if !(200..300).contains(&code) {
        return Err(core::peer_call_error(code));
    }
    if bytes.is_empty() {
        return Ok(serde_json::Value::Null);
    }
    serde_json::from_slice(&bytes).map_err(|_| "not a clash answer".to_string())
}

/// A plain-HTTP GET with a bearer token — [`http_request`] without a body.
async fn http_get(base: &str, path: &str, token: &str) -> Result<(u16, Vec<u8>), String> {
    http_request(base, "GET", path, token, None).await
}

/// A plain-HTTP request with a bearer token and an optional JSON body,
/// bounded in time and size. HTTPS is not spoken here: peers are reached over
/// the tailnet, which encrypts.
async fn http_request(
    base: &str,
    method: &str,
    path: &str,
    token: &str,
    json: Option<String>,
) -> Result<(u16, Vec<u8>), String> {
    use http_body_util::{BodyExt, Full, Limited};
    use hyper::body::Bytes;
    const WAIT: std::time::Duration = std::time::Duration::from_secs(4);

    let authority = base
        .strip_prefix("http://")
        .ok_or("only http:// instances can be polled")?
        .trim_end_matches('/');
    let addr = if authority
        .rsplit_once(':')
        .is_some_and(|(_, p)| p.parse::<u16>().is_ok())
        && !authority.ends_with(']')
    {
        authority.to_string()
    } else {
        format!("{authority}:80")
    };
    let stream = tokio::time::timeout(WAIT, tokio::net::TcpStream::connect(addr))
        .await
        .map_err(|_| "timed out".to_string())?
        .map_err(|_| "no answer".to_string())?;
    let (mut sender, conn) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
            .await
            .map_err(|e| e.to_string())?;
    // On the caller's runtime: the stream is registered with its reactor.
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut req = hyper::Request::builder()
        .method(method)
        .uri(path)
        .header(hyper::header::HOST, authority)
        .header(hyper::header::AUTHORIZATION, format!("Bearer {token}"))
        // So the device list of the clash it reaches says "clash".
        .header(
            hyper::header::USER_AGENT,
            concat!("clash/", env!("CARGO_PKG_VERSION")),
        );
    if json.is_some() {
        req = req.header(hyper::header::CONTENT_TYPE, "application/json");
    }
    let req = req
        .body(Full::new(Bytes::from(json.unwrap_or_default())))
        .map_err(|e| e.to_string())?;
    let res = tokio::time::timeout(WAIT, sender.send_request(req))
        .await
        .map_err(|_| "timed out".to_string())?
        .map_err(|e| e.to_string())?;
    let code = res.status().as_u16();
    let body = tokio::time::timeout(WAIT, Limited::new(res.into_body(), 8 << 20).collect())
        .await
        .map_err(|_| "timed out".to_string())?
        .map_err(|e| e.to_string())?
        .to_bytes()
        .to_vec();
    Ok((code, body))
}

#[cfg(test)]
pub(crate) mod tests {
    /// The page installs as an app: its manifest parses, stays inside the
    /// page's own scope, and names the icon the server serves.
    #[test]
    fn the_page_installs_as_an_app() {
        let m: serde_json::Value = serde_json::from_str(super::MANIFEST).unwrap();
        assert_eq!(m["start_url"], "/remote/");
        assert_eq!(m["scope"], "/remote/");
        assert_eq!(m["display"], "standalone");
        assert_eq!(m["icons"][0]["src"], "icon.png");
        for sc in m["shortcuts"].as_array().unwrap() {
            assert!(
                sc["url"].as_str().unwrap().starts_with("/remote/#tab="),
                "{sc}"
            );
        }
        assert!(super::ICON_PNG.starts_with(b"\x89PNG"));
        let html = super::PAGE;
        assert!(html.contains(r#"rel="manifest" href="manifest.webmanifest""#));
        assert!(html.contains(r#"rel="apple-touch-icon" href="icon.png""#));
    }

    #[test]
    fn workspaces_carry_names_and_owned_sessions_only() {
        let blob = serde_json::json!({
            "workspaces": [
                { "name": "main", "panes": ["a"], "sessions": ["a", "b", 3], "layout": {} },
                { "name": "review", "sessions": [] },
            ],
            "active": 1,
            "settings": { "fontSize": 13 },
        });
        assert_eq!(
            super::workspaces_of(&blob),
            serde_json::json!({
                "list": [
                    { "name": "main", "sessions": ["a", "b"] },
                    { "name": "review", "sessions": [] },
                ],
                "active": 1,
            })
        );
        let stray = serde_json::json!({ "workspaces": [{ "name": "x" }], "active": 9 });
        assert_eq!(super::workspaces_of(&stray)["active"], 0);
        assert_eq!(
            super::workspaces_of(&serde_json::json!({}))["list"],
            serde_json::json!([])
        );
    }

    use super::*;

    #[test]
    fn the_settings_read_this_machines_addresses_and_draw_the_link() {
        let ifaces = ipv4_interfaces();
        assert!(ifaces.iter().any(|(_, ip)| ip.is_loopback()), "{ifaces:?}");
        let svg = qr_svg(&format!(
            "http://10.0.0.2:7878/remote/#token={}",
            "ab".repeat(32)
        ))
        .unwrap();
        assert!(svg.contains("<svg") && svg.contains("</svg>"));
    }

    /// A device asks for notifications to itself only: the token, then
    /// `remote.push`, then a subscription to a push service clash knows.
    /// Turning them off works with `remote.push` off. Nothing here posts.
    #[tokio::test]
    async fn notifications_need_the_token_remote_push_and_a_known_push_service() {
        let token = core::encode_token(&[3; core::TOKEN_BYTES]);
        pair_for_tests(&token);
        let on = serve(test_actions(true)).await;
        let off = serve(test_actions(false)).await;
        assert_eq!(raw(&on, "GET", "/api/push", "", "").await.0, 401);
        let (code, body) = raw(&on, "GET", "/api/push", &token, "").await;
        assert_eq!(code, 200);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["enabled"], true);
        assert!(v["key"].as_str().is_some_and(|k| k.len() == 87), "{v}");
        let sub = |endpoint: &str| {
            format!(
                r#"{{"endpoint":"{endpoint}","keys":{{"p256dh":"BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4","auth":"BTBZMqHH6r4Tts7J_aSIgg"}}}}"#
            )
        };
        let apple = sub("https://web.push.apple.com/QF1test");
        assert_eq!(
            raw(&off, "POST", "/api/push/subscribe", &token, &apple)
                .await
                .0,
            403
        );
        let evil = sub("https://evil.example/x");
        assert_eq!(
            raw(&on, "POST", "/api/push/subscribe", &token, &evil)
                .await
                .0,
            400
        );
        assert_eq!(
            raw(&on, "POST", "/api/push/subscribe", &token, &apple)
                .await
                .0,
            204
        );
        assert!(push_subscriptions()
            .iter()
            .any(|(_, s)| s.endpoint == "https://web.push.apple.com/QF1test"));
        assert_eq!(
            raw(&off, "POST", "/api/push/unsubscribe", &token, "{}")
                .await
                .0,
            204
        );
        assert!(!push_subscriptions()
            .iter()
            .any(|(_, s)| s.endpoint == "https://web.push.apple.com/QF1test"));
        assert_eq!(raw(&on, "POST", "/api/push/test", "", "{}").await.0, 401);
        assert_eq!(http_get(&on, "/remote/sw.js", "").await.unwrap().0, 200);
    }

    /// The server and the peer client against each other over a real socket:
    /// the token is required on every API route and the page is public.
    #[tokio::test]
    async fn the_api_answers_only_the_paired_token() {
        let token = core::encode_token(&[7; core::TOKEN_BYTES]);
        pair_for_tests(&token);
        let source = Source {
            status: std::sync::Arc::new(|| {
                core::instance_status(
                    core::InstanceFacts {
                        hostname: "test-mac",
                        version: "9.9.9",
                        pid: 1,
                        started_at: 1,
                        now: 2,
                    },
                    &[],
                    &[],
                )
            }),
            state: std::sync::Arc::new(|| serde_json::json!({ "sessions": [], "workflows": [] })),
            ..test_actions(false)
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (keep, stopped) = tokio::sync::oneshot::channel::<()>();
            super::serve(listener, router(source), stopped).await;
            drop(keep);
        });

        let (code, body) = http_get(&base, "/api/status", &token).await.unwrap();
        assert_eq!(code, 200);
        let st: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(st["app"], "clash");
        assert_eq!(st["hostname"], "test-mac");
        assert_eq!(st["needsYou"], 0);

        let wrong = core::encode_token(&[8; core::TOKEN_BYTES]);
        assert_eq!(http_get(&base, "/api/status", &wrong).await.unwrap().0, 401);
        assert_eq!(http_get(&base, "/api/state", "").await.unwrap().0, 401);
        let (code, body) = http_get(&base, "/api/state", &token).await.unwrap();
        assert_eq!(code, 200);
        assert!(String::from_utf8_lossy(&body).contains("\"workflows\""));

        let (code, page) = http_get(&base, "/remote/", "").await.unwrap();
        assert_eq!(code, 200);
        assert!(String::from_utf8_lossy(&page).contains("src=\"remote.js\""));
        assert_eq!(
            http_get(&base, "/remote/remote.js", "").await.unwrap().0,
            200
        );
        assert_eq!(
            http_get(&base, "/remote/attention.js", "").await.unwrap().0,
            200
        );
        // Every script the page loads is served: a missing one fails at load,
        // where nothing on the phone says why.
        let html = String::from_utf8_lossy(&page).to_string();
        let scripts: Vec<&str> = html
            .split("<script src=\"")
            .skip(1)
            .filter_map(|s| s.split('"').next())
            .collect();
        assert!(scripts.contains(&"remote-wf.js"), "{scripts:?}");
        // The last two are fetched on demand, so the page names neither.
        for asset in ["style.css", "xterm.css", "mermaid.js", "highlight.js"]
            .into_iter()
            .chain(scripts)
        {
            let (code, _) = http_get(&base, &format!("/remote/{asset}"), "")
                .await
                .unwrap();
            assert_eq!(code, 200, "{asset}");
        }
        assert_eq!(http_get(&base, "/api/appearance", "").await.unwrap().0, 401);
        assert_eq!(
            http_get(&base, "/api/appearance", &token).await.unwrap().0,
            200
        );
        assert_eq!(http_get(&base, "/remote", "").await.unwrap().0, 302);
        assert_eq!(http_get(&base, "/nope", "").await.unwrap().0, 404);
        // Nothing listens there: an error, not a hang.
        assert!(http_get("http://127.0.0.1:1", "/api/status", &token)
            .await
            .is_err());
        assert!(http_get("https://h", "/api/status", &token).await.is_err());
    }

    /// What the test actions typed into a session, newest last.
    static TYPED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

    /// Every action the test server ran, oldest first.
    static LOG: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

    /// Actions that record what they were asked, for a session called "s1".
    fn test_actions(on: bool) -> Source {
        use std::sync::Arc;
        Source {
            status: Arc::new(|| {
                core::instance_status(
                    core::InstanceFacts {
                        hostname: "h",
                        version: "0",
                        pid: 1,
                        started_at: 1,
                        now: 2,
                    },
                    &[],
                    &[],
                )
            }),
            state: Arc::new(|| serde_json::json!({})),
            actions: Arc::new(move || on),
            max_devices: Arc::new(|| 50),
            pair_blocked: Arc::new(|_| {}),
            inbox_read: Arc::new(|key, read| {
                LOG.lock().unwrap().push(format!("read {key} {read}"));
            }),
            insight: Arc::new(|identity, what| {
                LOG.lock()
                    .unwrap()
                    .push(format!("insight {identity} {what}"));
            }),
            known: Arc::new(|id| {
                (id == "s1").then_some(clash::domain::entities::AgentKind::Claude)
            }),
            watch: Arc::new(|_, (after, _)| {
                Box::pin(async move {
                    let view = clash::infrastructure::daemon::protocol::ScreenView {
                        ansi: "G1tI".into(),
                        cols: 80,
                        rows: 24,
                        mouse: "sgr".into(),
                        ..Default::default()
                    };
                    let hash = core::screen_hash(&view.ansi, view.cursor, view.cursor_hidden);
                    // A device that already shows this screen sees the change
                    // the test makes up: the cursor moved.
                    let view = if after.as_deref() == Some(hash.as_str()) {
                        clash::infrastructure::daemon::protocol::ScreenView {
                            cursor: (1, 0),
                            ..view
                        }
                    } else {
                        view
                    };
                    let hash = core::screen_hash(&view.ansi, view.cursor, view.cursor_hidden);
                    Ok((
                        vec![
                            "Do you want to proceed?".to_string(),
                            "❯ 1. Yes".to_string(),
                            "  2. No".to_string(),
                        ],
                        view,
                        hash,
                    ))
                })
            }),
            history: Arc::new(|_, rows| {
                Box::pin(async move {
                    Ok(clash::infrastructure::daemon::protocol::HistoryView {
                        ansi: "b2xk".into(),
                        rows: rows.min(3),
                        total: 3,
                        cols: 80,
                    })
                })
            }),
            control: Arc::new(move || on),
            push: Arc::new(move || on),
            start: Arc::new(|id, ()| {
                LOG.lock().unwrap().push(format!("start {id}"));
                Box::pin(async { Ok(()) })
            }),
            reload: Arc::new(|id, ()| {
                LOG.lock().unwrap().push(format!("reload {id}"));
                Box::pin(async { Ok(()) })
            }),
            kill: Arc::new(|id, ()| {
                LOG.lock().unwrap().push(format!("kill {id}"));
                Box::pin(async { Ok(()) })
            }),
            hook: Arc::new(|id, (sig, _, body)| {
                LOG.lock()
                    .unwrap()
                    .push(format!("hook {id} {}", body.len()));
                Box::pin(async move {
                    if sig == "sha256=good" {
                        Ok(())
                    } else {
                        Err("401:bad signature".into())
                    }
                })
            }),
            keepers: Arc::new(|| Box::pin(async { serde_json::json!([{ "id": "ci" }]) })),
            usage: Arc::new(|ask| {
                Box::pin(async move {
                    match ask {
                        UsageAsk::Report { days, day, filter } => Ok(serde_json::json!({
                            "days": days, "day": day, "billing": filter.billing,
                        })),
                        UsageAsk::Live { filter } => {
                            Ok(serde_json::json!({ "live": true, "agent": filter.agent }))
                        }
                    }
                })
            }),
            keeper: Arc::new(|id, op| {
                LOG.lock().unwrap().push(format!("keeper {id} {op:?}"));
                Box::pin(async { Ok(()) })
            }),
            teams: Arc::new(|| {
                Box::pin(async {
                    serde_json::json!({ "enabled": true, "presets": [{ "id": "review" }] })
                })
            }),
            team_start: Arc::new(|id, start| {
                LOG.lock().unwrap().push(format!("team {id} {start:?}"));
                Box::pin(async move {
                    if id == "review" {
                        Ok("lead-1".to_string())
                    } else {
                        Err(format!("no team preset {id}"))
                    }
                })
            }),
            agent_models: Arc::new(|agent, ()| {
                Box::pin(async move { Ok(serde_json::json!([{ "value": agent }])) })
            }),
            create: Arc::new(|cwd, new| {
                let name =
                    [Some(new.name), new.model, new.mode, new.first].map(Option::unwrap_or_default);
                let name = name.join("");
                Box::pin(async move {
                    if cwd == "/nope" {
                        Err(format!("Not a directory: {cwd}"))
                    } else {
                        Ok(format!("new-{name}"))
                    }
                })
            }),
            input: Arc::new(|id, bytes| {
                TYPED
                    .lock()
                    .unwrap()
                    .push(format!("{id} {}", String::from_utf8_lossy(&bytes)));
                LOG.lock()
                    .unwrap()
                    .push(format!("input {id} {}", String::from_utf8_lossy(&bytes)));
                Box::pin(async { Ok(()) })
            }),
            item_known: Arc::new(|key| key == "proj/item"),
            item: Arc::new(|key| {
                (key == "proj/item").then(|| {
                    let mut i = clash::domain::workflow::WorkflowItem::default();
                    i.meta.status = clash::domain::workflow::WorkflowStatus::DiffReview;
                    i
                })
            }),
            workflow: Arc::new(|key, step| {
                LOG.lock().unwrap().push(format!("workflow {key} {step:?}"));
                Box::pin(async { Ok(serde_json::json!({ "session": null })) })
            }),
            doc: Arc::new(|_, doc| Box::pin(async move { Ok(format!("# {doc}")) })),
            diff: Arc::new(|key, ask| {
                Box::pin(async move {
                    match ask {
                        DiffAsk::Session { branch: true } => Err("not-a-repo: /x".into()),
                        _ => Ok(DeviceDiff {
                            text: format!("diff of {key}"),
                            against: "HEAD".into(),
                            more: 0,
                        }),
                    }
                })
            }),
            search: Arc::new(|q| {
                Box::pin(async move { Ok(serde_json::json!({ "found": [{ "snippet": q }] })) })
            }),
            decide: Arc::new(|key, (id, answer)| {
                LOG.lock()
                    .unwrap()
                    .push(format!("decide {key} {id} {answer}"));
                Box::pin(async { Ok(serde_json::json!([{ "id": "D1", "status": "answered" }])) })
            }),
            keys: Arc::new(|id, bytes| {
                LOG.lock().unwrap().push(format!("keys {id} {bytes:?}"));
                Box::pin(async { Ok(()) })
            }),
            fit: Arc::new(|id, size| {
                LOG.lock().unwrap().push(format!("fit {id} {size:?}"));
                Box::pin(async { Ok(()) })
            }),
            followup: Arc::new(|id, text| {
                LOG.lock().unwrap().push(format!("followup {id} {text}"));
                Box::pin(async { Ok(1) })
            }),
            stash: Arc::new(|id, ()| {
                LOG.lock().unwrap().push(format!("stash {id}"));
                Box::pin(async { Ok(()) })
            }),
            turns: Arc::new(|id, q| {
                Box::pin(async move {
                    Ok(serde_json::json!({
                        "session": id, "count": q.count, "stamp": q.stamp, "agent": q.agent,
                        "caps": { "blocked": null },
                    }))
                })
            }),
            subagents: Arc::new(|_, ()| {
                Box::pin(async { Ok(serde_json::json!([{ "id": "agent-a1" }])) })
            }),
            image: Arc::new(|_, q| {
                Box::pin(
                    async move { Ok(serde_json::json!({ "mime": "image/png", "data": q.image })) },
                )
            }),
            say: Arc::new(|_, (text, when)| {
                Box::pin(async move {
                    match text.as_str() {
                        "question" => Err("prompting: the session is asking a question".into()),
                        "daemon" => Err("connection reset".into()),
                        _ => Ok(serde_json::json!({
                            "outcome": if when == input::When::Now { "sent" } else { "queued" },
                            "queued": 0,
                        })),
                    }
                })
            }),
            conv_mode: Arc::new(|_, mode| Box::pin(async move { Ok(mode) })),
            conv_key: Arc::new(|_, (key, shown)| {
                Box::pin(async move {
                    match (key.as_str(), shown) {
                        ("1", None) => Err("screen-changed: not that question".into()),
                        ("esc", _) => Err("stop-again: wait a moment".into()),
                        ("tab", _) => Err("lost the daemon".into()),
                        _ => Ok(()),
                    }
                })
            }),
            conv_dialog: Arc::new(|_, (op, shown)| {
                Box::pin(async move {
                    match (op, shown) {
                        (input::DialogOp::Submit, None) => {
                            Err("screen-changed: not that question".into())
                        }
                        _ => Ok(()),
                    }
                })
            }),
            commands: Arc::new(|_, ()| {
                Box::pin(async { Ok(serde_json::json!([{ "name": "/help" }])) })
            }),
            models: Arc::new(|_, ()| {
                Box::pin(async { Ok(serde_json::json!([{ "value": "opus" }])) })
            }),
            question: Arc::new(|id, _| {
                Box::pin(async move {
                    if id == "s1" {
                        Ok(serde_json::json!({ "prompt": null, "hash": "ab" }))
                    } else {
                        Err("foreign: this session runs outside clash".into())
                    }
                })
            }),
            queued: Arc::new(|id, ()| {
                Box::pin(async move { Ok(vec![format!("one for {id}"), "two".to_string()]) })
            }),
            cancel_queued: Arc::new(|_, index| {
                Box::pin(async move {
                    if index == 0 {
                        Ok(1)
                    } else {
                        Err("that follow-up is no longer queued".into())
                    }
                })
            }),
            prompts: Arc::new(|_, e| {
                Box::pin(async move {
                    match e.prompt {
                        Some(p) if p.text.is_empty() => Err("Write the prompt to save.".into()),
                        _ => Ok(()),
                    }
                })
            }),
            resume_later: Arc::new(|_, ()| Box::pin(async { Ok(1_796_414_460_000) })),
        }
    }

    /// The Conversation routes: the token, then `remote.actions`, then a
    /// listed session; sending into a working session also needs
    /// `remote.control`; refusals are 409 and bodies are bounded.
    #[tokio::test]
    async fn the_conversation_routes_are_gated_and_bounded() {
        let token = core::encode_token(&[7; core::TOKEN_BYTES]);
        pair_for_tests(&token);
        let on = serve(test_actions(true)).await;
        let off = serve(test_actions(false)).await;
        let no_control = serve(Source {
            control: std::sync::Arc::new(|| false),
            ..test_actions(true)
        })
        .await;
        let routes = [
            ("GET", "/api/sessions/s1/turns", ""),
            ("GET", "/api/sessions/s1/subagents", ""),
            ("GET", "/api/sessions/s1/image?image=u-1:0", ""),
            ("POST", "/api/sessions/s1/say", r#"{"text":"hi"}"#),
            ("POST", "/api/sessions/s1/conv-key", r#"{"key":"esc"}"#),
            (
                "POST",
                "/api/sessions/s1/conv-dialog",
                r#"{"op":{"kind":"submit"}}"#,
            ),
            ("GET", "/api/sessions/s1/commands", ""),
            ("GET", "/api/sessions/s1/models", ""),
            ("GET", "/api/sessions/s1/question", ""),
            ("GET", "/api/sessions/s1/queued", ""),
            ("GET", "/api/sessions/s1/diff", ""),
            ("POST", "/api/sessions/s1/queued/cancel", r#"{"index":0}"#),
            ("POST", "/api/sessions/s1/resume-later", "{}"),
        ];
        // The scripts the phone's Conversation view shares with the desktop.
        for script in [
            "icons.js",
            "conversation.js",
            "composer.js",
            "image-viewer.js",
            "conv-view.js",
        ] {
            let (code, _) = http_get(&on, &format!("/remote/{script}"), "")
                .await
                .unwrap();
            assert_eq!(code, 200, "{script}");
        }
        for (method, path, body) in routes {
            assert_eq!(raw(&on, method, path, "nope", body).await.0, 401, "{path}");
            assert_eq!(raw(&off, method, path, &token, body).await.0, 403, "{path}");
            let unlisted = path.replace("/s1/", "/zz/");
            assert_eq!(
                raw(&on, method, &unlisted, &token, body).await.0,
                404,
                "{unlisted}"
            );
        }

        // Turns: the query reaches the read bounded, a bad one is 400.
        let (code, body) = raw(
            &on,
            "GET",
            "/api/sessions/s1/turns?count=99999&stamp=1:2&agent=agent-a1",
            &token,
            "",
        )
        .await;
        assert_eq!(code, 200, "{body}");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            (
                v["count"].as_u64(),
                v["stamp"].as_str(),
                v["agent"].as_str()
            ),
            (Some(core::MAX_TURNS as u64), Some("1:2"), Some("agent-a1"))
        );
        for bad in ["count=x", "agent=../x", "agent=a%2Fb"] {
            let path = format!("/api/sessions/s1/turns?{bad}");
            assert_eq!(raw(&on, "GET", &path, &token, "").await.0, 400, "{bad}");
        }
        let (code, body) = raw(
            &on,
            "GET",
            "/api/sessions/s1/image?image=u-1%3A0",
            &token,
            "",
        )
        .await;
        assert_eq!((code, body.contains("u-1:0")), (200, true), "{body}");
        for bad in ["", "image=../x:0", "image=u-1:0&agent=../x"] {
            let path = format!("/api/sessions/s1/image?{bad}");
            assert_eq!(raw(&on, "GET", &path, &token, "").await.0, 400, "{bad}");
        }

        // Say: `auto` needs actions, `now` needs control as well.
        let say = |base: &str, body: &str| {
            let (base, body, token) = (base.to_string(), body.to_string(), token.clone());
            async move { raw(&base, "POST", "/api/sessions/s1/say", &token, &body).await }
        };
        let (code, body) = say(&no_control, r#"{"text":"hi"}"#).await;
        assert_eq!((code, body.contains("queued")), (200, true), "{body}");
        assert_eq!(
            say(&no_control, r#"{"text":"hi","when":"now"}"#).await.0,
            403
        );
        let (code, body) = say(&on, r#"{"text":"hi","when":"now"}"#).await;
        assert_eq!((code, body.contains("sent")), (200, true), "{body}");
        assert_eq!(say(&on, r#"{"text":"hi","when":"soon"}"#).await.0, 400);
        let (code, body) = say(&on, r#"{"text":"question"}"#).await;
        assert_eq!((code, body.starts_with("prompting:")), (409, true));
        assert_eq!(say(&on, r#"{"text":"daemon"}"#).await.0, 502);
        let big = format!(r#"{{"text":"{}"}}"#, "x".repeat(core::MAX_INPUT_BYTES + 1));
        let (code, body) = say(&on, &big).await;
        assert_eq!((code, body.starts_with("too-long:")), (400, true));

        // Keys: only named ones; a refusal is 409 with its prefix.
        let key = |body: &'static str| {
            let (on, token) = (on.clone(), token.clone());
            async move { raw(&on, "POST", "/api/sessions/s1/conv-key", &token, body).await }
        };
        assert_eq!(key(r#"{"key":"rm -rf"}"#).await.0, 400);
        // A dialog op: a refusal is 409, a typed answer goes through.
        let op = |body: &'static str| {
            let (on, token) = (on.clone(), token.clone());
            async move { raw(&on, "POST", "/api/sessions/s1/conv-dialog", &token, body).await }
        };
        let (code, body) = op(r#"{"op":{"kind":"submit"}}"#).await;
        assert_eq!((code, body.starts_with("screen-changed:")), (409, true));
        let typed = r#"{"op":{"kind":"type","key":"3","text":"Kiwi"},"shown":{"choices":[]}}"#;
        assert_eq!(op(typed).await.0, 204);
        let (code, body) = key(r#"{"key":"1"}"#).await;
        assert_eq!((code, body.starts_with("screen-changed:")), (409, true));
        let shown =
            r#"{"key":"1","shown":{"question":"Proceed?","choices":[{"key":"1","label":"Yes"}]}}"#;
        assert_eq!(key(shown).await.0, 204);
        assert_eq!(key(r#"{"key":"esc"}"#).await.0, 409);
        assert_eq!(key(r#"{"key":"tab"}"#).await.0, 502);

        // Reads and the queue.
        let (code, body) = raw(&on, "GET", "/api/sessions/s1/commands", &token, "").await;
        assert_eq!((code, body.contains("/help")), (200, true));
        let (code, body) = raw(&on, "GET", "/api/sessions/s1/models", &token, "").await;
        assert_eq!((code, body.contains("opus")), (200, true));
        let (code, body) = raw(&on, "GET", "/api/sessions/s1/question", &token, "").await;
        assert_eq!((code, body.contains("\"hash\"")), (200, true));
        let (code, body) = raw(&on, "GET", "/api/sessions/s1/queued", &token, "").await;
        assert_eq!(code, 200);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&body).unwrap(),
            serde_json::json!({ "queued": ["one for s1", "two"] })
        );
        let cancel = |body: &'static str| {
            let (on, token) = (on.clone(), token.clone());
            async move { raw(&on, "POST", "/api/sessions/s1/queued/cancel", &token, body).await }
        };
        let (code, body) = cancel(r#"{"index":0}"#).await;
        assert_eq!((code, body.contains("\"queued\":1")), (200, true));
        assert_eq!(cancel(r#"{"index":7}"#).await.0, 409);
        assert_eq!(cancel(r#"{"index":-1}"#).await.0, 422);
        let prompts = "/api/sessions/s1/prompts";
        let save = r#"{"was":"","prompt":{"name":"tests","text":"run them"}}"#;
        assert_eq!(raw(&on, "POST", prompts, &token, save).await.0, 204);
        let empty = r#"{"prompt":{"name":"tests","text":""}}"#;
        let (code, body) = raw(&on, "POST", prompts, &token, empty).await;
        assert_eq!((code, body.as_str()), (409, "Write the prompt to save."));
        // The changes, and the search over every conversation.
        let (code, body) = raw(&on, "GET", "/api/sessions/s1/diff", &token, "").await;
        assert_eq!((code, body.contains("diff of s1")), (200, true));
        let (code, body) = raw(&on, "GET", "/api/sessions/s1/diff?since=branch", &token, "").await;
        assert_eq!((code, body.as_str()), (409, "not-a-repo: /x"));
        assert_eq!(
            raw(&on, "GET", "/api/search?q=kafka", "nope", "").await.0,
            401
        );
        assert_eq!(
            raw(&off, "GET", "/api/search?q=kafka", &token, "").await.0,
            403
        );
        let (code, body) = raw(&on, "GET", "/api/search?q=kafka%20lag", &token, "").await;
        assert_eq!((code, body.contains("kafka lag")), (200, true));
        let (code, body) = raw(&on, "POST", "/api/sessions/s1/resume-later", &token, "{}").await;
        assert_eq!((code, body.contains("1796414460000")), (200, true));
    }

    /// A keeper's webhook needs no device token but a signature; the keeper
    /// routes need the token, and calling one needs actions on.
    #[tokio::test]
    async fn keeper_routes_are_gated_by_signature_and_token() {
        let token = core::encode_token(&[7; core::TOKEN_BYTES]);
        pair_for_tests(&token);
        let on = serve(test_actions(true)).await;
        let off = serve(test_actions(false)).await;
        let (code, body) = http_request(&on, "POST", "/api/keepers/ci/hook", "", Some("{}".into()))
            .await
            .unwrap();
        assert_eq!(
            (code, String::from_utf8_lossy(&body).as_ref()),
            (401, "bad signature")
        );
        assert_eq!(http_get(&on, "/api/keepers", "").await.unwrap().0, 401);
        let (code, body) = http_get(&on, "/api/keepers", &token).await.unwrap();
        assert_eq!(code, 200);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()[0]["id"],
            "ci"
        );
        // Usage is a read: the token alone, with actions off too.
        assert_eq!(http_get(&off, "/api/usage", "").await.unwrap().0, 401);
        let json = |b: &[u8]| serde_json::from_slice::<serde_json::Value>(b).unwrap();
        let (code, body) = http_get(
            &off,
            "/api/usage?days=500&filter=%7B%22billing%22%3A%5B%22api%22%5D%7D",
            &token,
        )
        .await
        .unwrap();
        assert_eq!(code, 200);
        assert_eq!(json(&body)["days"], 90, "the window is capped");
        assert_eq!(json(&body)["billing"][0], "api");
        let (_, body) = http_get(&off, "/api/usage?day=2026-12-17", &token)
            .await
            .unwrap();
        assert_eq!(json(&body)["day"], "2026-12-17");
        let (code, body) = http_get(
            &off,
            "/api/usage/live?filter=%7B%22agent%22%3A%5B%22omp%22%5D%7D",
            &token,
        )
        .await
        .unwrap();
        assert_eq!(
            (code, json(&body)["agent"][0].clone()),
            (200, serde_json::json!("omp"))
        );
        assert_eq!(
            http_get(&off, "/api/usage?filter=nope", &token)
                .await
                .unwrap()
                .0,
            400
        );
        let call = Some(r#"{"text":"look"}"#.to_string());
        assert_eq!(
            http_request(&on, "POST", "/api/keepers/ci/call", &token, call.clone())
                .await
                .unwrap()
                .0,
            204
        );
        assert_eq!(
            http_request(&off, "POST", "/api/keepers/ci/call", &token, call)
                .await
                .unwrap()
                .0,
            403
        );
        for (op, body, seen) in [
            ("recall", r#"{"call":"c1"}"#, r#"Recall("c1")"#),
            ("cancel", r#"{"call":"c1"}"#, r#"Cancel("c1")"#),
            (
                "settle",
                r#"{"call":"c1","kind":"pr","thing":"x#1"}"#,
                r#"Settle(SettleBody { call: "c1", kind: "pr", thing: "x#1" })"#,
            ),
            (
                "rule",
                r#"{"proposal":"p1","accept":true}"#,
                r#"Rule(RuleBody { proposal: "p1", accept: true })"#,
            ),
            ("continue", r#"{"agent":"omp"}"#, r#"Continue("omp")"#),
        ] {
            let path = format!("/api/keepers/ops-{op}/{op}");
            assert_eq!(raw(&on, "POST", &path, "nope", body).await.0, 401, "{op}");
            assert_eq!(raw(&off, "POST", &path, &token, body).await.0, 403, "{op}");
            let line = format!("keeper ops-{op} {seen}");
            assert!(!LOG.lock().unwrap().contains(&line), "{op} ran refused");
            assert_eq!(raw(&on, "POST", &path, &token, body).await.0, 204, "{op}");
            assert!(LOG.lock().unwrap().contains(&line), "{line}");
        }
    }

    /// The Machines view's calls, as the backend sends them, against the real
    /// router: each named call reaches its route and the token rides along.
    #[tokio::test]
    async fn the_machines_views_calls_reach_the_peers_action_routes() {
        let token = core::encode_token(&[7; core::TOKEN_BYTES]);
        pair_for_tests(&token);
        let on = serve(test_actions(true)).await;
        let send = |call: core::PeerCall| {
            let (on, token) = (on.clone(), token.clone());
            async move {
                let (m, p, b) = core::peer_route(&call).unwrap();
                http_request(&on, m, &p, &token, b).await.unwrap()
            }
        };
        let keys = core::PeerCall::Keys {
            session: "s1".into(),
            key: "1".into(),
        };
        assert_eq!(send(keys).await.0, 204);
        let (code, body) = send(core::PeerCall::Followup {
            session: "s1".into(),
            text: "next".into(),
        })
        .await;
        assert_eq!(code, 200);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["queued"],
            1
        );
        let (code, body) = send(core::PeerCall::Screen {
            session: "s1".into(),
        })
        .await;
        assert_eq!(code, 200);
        let screen: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(screen["prompt"]["choices"][0]["key"], "1");
        assert_eq!(
            send(core::PeerCall::Stash {
                session: "zz".into()
            })
            .await
            .0,
            404
        );
    }

    /// Unlinking a device locks out its token at once, over the real server,
    /// while another device's token keeps working.
    #[tokio::test]
    async fn an_unlinked_device_is_refused_and_the_others_are_not() {
        let kept = core::encode_token(&[9; core::TOKEN_BYTES]);
        let lost = core::encode_token(&[10; core::TOKEN_BYTES]);
        {
            let mut held = DEVICES.lock().unwrap();
            *held = core::add_device(&held, "kept", "kept", &kept, 0);
            *held = core::add_device(&held, "lost", "lost", &lost, 0);
        }
        let base = serve(test_actions(false)).await;
        assert_eq!(http_get(&base, "/api/status", &lost).await.unwrap().0, 200);
        {
            let mut held = DEVICES.lock().unwrap();
            *held = core::remove_device(&held, "lost");
        }
        assert_eq!(http_get(&base, "/api/status", &lost).await.unwrap().0, 401);
        assert_eq!(http_get(&base, "/api/status", &kept).await.unwrap().0, 200);
    }

    /// Typing needs `remote.control` on top of actions; a watch that already
    /// shows the screen gets the changed one, with a new fingerprint.
    #[tokio::test]
    async fn typing_needs_its_own_switch_and_a_watch_returns_what_changed() {
        let token = core::encode_token(&[7; core::TOKEN_BYTES]);
        pair_for_tests(&token);
        let off = serve(test_actions(false)).await;
        let body = r#"{"text":"ls\r"}"#;
        assert_eq!(
            raw(&off, "POST", "/api/sessions/s1/input", &token, body)
                .await
                .0,
            403
        );
        let on = serve(test_actions(true)).await;
        assert_eq!(
            raw(&on, "POST", "/api/sessions/s1/input", &token, body)
                .await
                .0,
            204
        );
        assert_eq!(
            raw(
                &on,
                "POST",
                "/api/sessions/s1/input",
                &token,
                r#"{"text":""}"#
            )
            .await
            .0,
            400
        );
        assert_eq!(
            raw(&on, "POST", "/api/sessions/zz/input", &token, body)
                .await
                .0,
            404
        );

        let (code, first) = raw(&on, "GET", "/api/sessions/s1/screen", &token, "").await;
        assert_eq!(code, 200);
        let first: serde_json::Value =
            serde_json::from_str(first.split("\r\n\r\n").last().unwrap()).unwrap();
        let hash = first["hash"].as_str().unwrap().to_string();
        let path = format!("/api/sessions/s1/screen?after={hash}&wait=1");
        let (code, next) = raw(&on, "GET", &path, &token, "").await;
        assert_eq!(code, 200);
        let next: serde_json::Value =
            serde_json::from_str(next.split("\r\n\r\n").last().unwrap()).unwrap();
        assert_ne!(next["hash"], first["hash"]);
    }

    /// Start, reload, kill and create go through the same gate as every
    /// action, and only on sessions the GUI lists.
    #[tokio::test]
    async fn a_device_runs_sessions_through_the_same_gate() {
        let token = core::encode_token(&[7; core::TOKEN_BYTES]);
        pair_for_tests(&token);
        let off = serve(test_actions(false)).await;
        assert_eq!(
            raw(&off, "POST", "/api/sessions/s1/start", &token, "{}")
                .await
                .0,
            403
        );
        assert_eq!(
            raw(&off, "POST", "/api/sessions", &token, r#"{"cwd":"/tmp"}"#)
                .await
                .0,
            403
        );
        let on = serve(test_actions(true)).await;
        for what in ["start", "reload", "kill"] {
            let path = format!("/api/sessions/s1/{what}");
            assert_eq!(raw(&on, "POST", &path, &token, "{}").await.0, 204, "{what}");
            let gone = format!("/api/sessions/zz/{what}");
            assert_eq!(raw(&on, "POST", &gone, &token, "{}").await.0, 404, "{what}");
        }
        let (code, body) = raw(
            &on,
            "POST",
            "/api/sessions",
            &token,
            r#"{"cwd":"/tmp","name":"x"}"#,
        )
        .await;
        assert_eq!(code, 200);
        assert!(body.contains(r#""id":"new-x""#), "{body}");
        let (_, body) = raw(
            &on,
            "POST",
            "/api/sessions",
            &token,
            r#"{"cwd":"/tmp","name":"x","model":"@m","mode":"+plan","first":"!go"}"#,
        )
        .await;
        assert!(body.contains(r#""id":"new-x@m+plan!go""#), "{body}");
        let (code, body) = raw(&on, "GET", "/api/models/omp", &token, "").await;
        assert_eq!((code, body.contains("omp")), (200, true));
        assert_eq!(raw(&off, "GET", "/api/models/omp", &token, "").await.0, 403);
        assert_eq!(
            raw(&on, "POST", "/api/sessions", &token, r#"{"cwd":"/nope"}"#)
                .await
                .0,
            400
        );
        assert_eq!(
            raw(&on, "POST", "/api/sessions", &token, r#"{"cwd":" "}"#)
                .await
                .0,
            400
        );
        assert_eq!(
            raw(&on, "POST", "/api/sessions", "nope", r#"{"cwd":"/tmp"}"#)
                .await
                .0,
            401
        );
    }

    /// Team presets are read with the token; starting one is an action, with
    /// what the device sends checked first.
    #[tokio::test]
    async fn a_device_starts_a_team_through_the_same_gate() {
        let token = core::encode_token(&[7; core::TOKEN_BYTES]);
        pair_for_tests(&token);
        let off = serve(test_actions(false)).await;
        let on = serve(test_actions(true)).await;
        let json = |body: String| serde_json::from_str::<serde_json::Value>(&body).unwrap();

        // The presets are read with the token alone; starting one is an action.
        assert_eq!(raw(&off, "GET", "/api/teams", "", "").await.0, 401);
        let (code, body) = raw(&off, "GET", "/api/teams", &token, "").await;
        assert_eq!(
            (code, json(body)["presets"][0]["id"] == "review"),
            (200, true)
        );
        let start = "/api/teams/review/start";
        let ask = r#"{"promptId":"p1","text":"ship it","cwd":"/code/app"}"#;
        assert_eq!(raw(&off, "POST", start, &token, ask).await.0, 403);
        assert_eq!(raw(&on, "POST", start, "", ask).await.0, 401);
        let (code, body) = raw(&on, "POST", start, &token, ask).await;
        assert_eq!((code, json(body)["id"] == "lead-1"), (200, true));
        assert_eq!(raw(&on, "POST", start, &token, "{}").await.0, 200);
        let (code, why) = raw(&on, "POST", start, &token, r#"{"cwd":"code"}"#).await;
        assert_eq!(code, 400);
        assert!(why.contains("absolute path"), "{why}");
        let long = format!(r#"{{"text":"{}"}}"#, "x".repeat(core::MAX_TEAM_PROMPT + 1));
        assert_eq!(raw(&on, "POST", start, &token, &long).await.0, 400);
        let (code, why) = raw(&on, "POST", "/api/teams/nope/start", &token, "{}").await;
        assert_eq!((code, why.as_str()), (400, "no team preset nope"));
    }

    #[test]
    fn a_started_team_is_read_by_the_id_the_desktop_answers() {
        let id = started_session_id(&serde_json::json!({ "sessionId": "lead-1" }));
        assert_eq!(id.as_deref(), Ok("lead-1"));
        assert!(started_session_id(&serde_json::json!({})).is_err());
    }

    /// `/api/state` carries its fingerprint, holds an answer the device
    /// already shows, and holds only so many at once.
    #[tokio::test]
    async fn a_state_watch_is_held_until_it_changes_and_bounded() {
        let token = core::encode_token(&[7; core::TOKEN_BYTES]);
        pair_for_tests(&token);
        let base = serve(test_actions(false)).await;
        let (code, body) = raw(&base, "GET", "/api/state", &token, "").await;
        assert_eq!(code, 200);
        let state: serde_json::Value = serde_json::from_str(&body).unwrap();
        let hash = state["hash"].as_str().unwrap().to_string();
        assert_eq!(hash, core::state_hash(&serde_json::json!({})));
        let agents = state["agents"]
            .as_array()
            .expect("the agent registry rides every answer");
        assert_eq!(agents.len(), clash::application::harness::ALL.len());
        // Another fingerprint is answered at once; the same one is held.
        let t0 = std::time::Instant::now();
        let other = "/api/state?after=00ff&wait=5";
        assert_eq!(raw(&base, "GET", other, &token, "").await.0, 200);
        assert!(t0.elapsed() < std::time::Duration::from_secs(2));
        let same = format!("/api/state?after={hash}&wait=1");
        let t0 = std::time::Instant::now();
        assert_eq!(raw(&base, "GET", &same, &token, "").await.0, 200);
        assert!(t0.elapsed() >= std::time::Duration::from_millis(900));
        // Every slot taken: a held watch is refused, a plain read is not.
        let held: Vec<_> = (0..core::MAX_STATE_WATCHES)
            .map(|_| state_watch_slots().clone().try_acquire_owned().unwrap())
            .collect();
        assert_eq!(raw(&base, "GET", &same, &token, "").await.0, 429);
        assert_eq!(raw(&base, "GET", "/api/state", &token, "").await.0, 200);
        drop(held);
    }

    /// Three wrong codes block the caller, even for the right code, until the
    /// Mac unlocks it; a ban outlasts a right code.
    #[tokio::test]
    async fn three_wrong_codes_block_a_device_until_the_mac_unlocks_it() {
        let _one_window = PAIRING_TESTS.lock().await;
        *BLOCKS.lock().unwrap() = Some(Vec::new());
        let base = serve(test_actions(false)).await;
        *PAIRING.lock().unwrap() = Some(core::open_pairing(246_810, now_ms()));
        let wrong = r#"{"code":"111111","device":"dev-test-0001"}"#;
        assert_eq!(raw(&base, "POST", "/api/pair", "", wrong).await.0, 403);
        assert_eq!(raw(&base, "POST", "/api/pair", "", wrong).await.0, 403);
        let (code, body) = raw(&base, "POST", "/api/pair", "", wrong).await;
        assert_eq!(code, 429, "{body}");
        let right = r#"{"code":"246810","device":"dev-test-0001"}"#;
        let (code, body) = raw(&base, "POST", "/api/pair", "", right).await;
        assert_eq!(code, 429, "{body}");
        assert!(body.contains("min"), "{body}");
        let left = PAIRING.lock().unwrap().as_ref().map(|w| w.attempts_left);
        assert_eq!(
            left,
            Some(core::PAIR_ATTEMPTS - 3),
            "a refused caller spends no attempt"
        );
        let id = BLOCKS.lock().unwrap().as_ref().unwrap()[0].id.clone();
        update_blocks(|l| (guard::ban(l, &id), ()));
        assert!(raw(&base, "POST", "/api/pair", "", right)
            .await
            .1
            .contains("blocked on the desktop"));
        update_blocks(|l| (guard::unlock(l, &id), ()));
        let (code, body) = raw(&base, "POST", "/api/pair", "", right).await;
        assert_eq!(code, 200, "{body}");
        let token: serde_json::Value = serde_json::from_str(&body).unwrap();
        let mut held = DEVICES.lock().unwrap();
        let i = core::find_device(&held, token["token"].as_str().unwrap()).unwrap();
        let id = held[i].id.clone();
        *held = core::remove_device(&held, &id);
        *BLOCKS.lock().unwrap() = Some(Vec::new());
    }

    /// A caller polling for the next window is blocked before it opens, so
    /// the window keeps every try for the real device.
    #[tokio::test]
    async fn a_device_polling_a_closed_window_cannot_spend_the_next_one() {
        let _one_window = PAIRING_TESTS.lock().await;
        *BLOCKS.lock().unwrap() = Some(Vec::new());
        let base = serve(test_actions(false)).await;
        *PAIRING.lock().unwrap() = None;
        let poll = r#"{"code":"111111","device":"dev-test-0002"}"#;
        assert_eq!(raw(&base, "POST", "/api/pair", "", poll).await.0, 410);
        assert_eq!(raw(&base, "POST", "/api/pair", "", poll).await.0, 410);
        assert_eq!(raw(&base, "POST", "/api/pair", "", poll).await.0, 429);
        *PAIRING.lock().unwrap() = Some(core::open_pairing(135_791, now_ms()));
        assert_eq!(raw(&base, "POST", "/api/pair", "", poll).await.0, 429);
        let left = PAIRING.lock().unwrap().as_ref().map(|w| w.attempts_left);
        assert_eq!(left, Some(core::PAIR_ATTEMPTS));
        *PAIRING.lock().unwrap() = None;
        *BLOCKS.lock().unwrap() = Some(Vec::new());
    }

    /// Pairing like a TV: no window, no pairing; a wrong code is refused; the
    /// code shown on this machine gets a working token, once.
    #[tokio::test]
    async fn a_device_pairs_only_with_the_code_this_machine_shows() {
        let _one_window = PAIRING_TESTS.lock().await;
        let base = serve(test_actions(false)).await;
        *PAIRING.lock().unwrap() = None;
        assert_eq!(
            raw(&base, "POST", "/api/pair", "", r#"{"code":"123456"}"#)
                .await
                .0,
            410
        );
        *PAIRING.lock().unwrap() = Some(core::open_pairing(424_242, now_ms()));
        let (code, body) = raw(&base, "POST", "/api/pair", "", r#"{"code":"000000"}"#).await;
        assert_eq!(code, 403);
        assert!(body.contains("tries left"), "{body}");
        let (code, body) = raw(
            &base,
            "POST",
            "/api/pair",
            "",
            r#"{"code":"424 242","name":"Test phone"}"#,
        )
        .await;
        assert_eq!(code, 200, "{body}");
        let answer: serde_json::Value = serde_json::from_str(&body).unwrap();
        let token = answer["token"].as_str().unwrap().to_string();
        assert!(core::valid_token(&token));
        assert_eq!(http_get(&base, "/api/status", &token).await.unwrap().0, 200);
        // Used once: the same code pairs nothing more.
        assert_eq!(
            raw(&base, "POST", "/api/pair", "", r#"{"code":"424242"}"#)
                .await
                .0,
            410
        );
        let mut held = DEVICES.lock().unwrap();
        let i = core::find_device(&held, &token).unwrap();
        assert_eq!(held[i].name, "Test phone");
        let id = held[i].id.clone();
        *held = core::remove_device(&held, &id);
    }

    /// The pairing window is process-wide: its tests take turns.
    static PAIRING_TESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// A full device list refuses the pair route before the code is tried,
    /// so the open window keeps its code and every attempt.
    #[tokio::test]
    async fn a_full_device_list_pairs_nothing_and_spends_no_attempt() {
        let _one_window = PAIRING_TESTS.lock().await;
        let full = Source {
            max_devices: std::sync::Arc::new(|| 1),
            ..test_actions(false)
        };
        pair_for_tests(&core::encode_token(&[9; core::TOKEN_BYTES]));
        let base = serve(full).await;
        *PAIRING.lock().unwrap() = Some(core::open_pairing(135_790, now_ms()));
        let (code, body) = raw(&base, "POST", "/api/pair", "", r#"{"code":"135790"}"#).await;
        assert_eq!(code, 409, "{body}");
        assert!(body.contains("unlink one"), "{body}");
        assert!(!body.contains("device-limit:"), "{body}");
        let left = PAIRING.lock().unwrap().as_ref().map(|w| w.attempts_left);
        assert_eq!(left, Some(core::PAIR_ATTEMPTS));
        *PAIRING.lock().unwrap() = None;
    }

    /// Tests pair made-up devices whose tokens are in this file: they must
    /// never be written where the real clash reads its device list.
    #[test]
    fn tests_keep_their_device_list_out_of_the_real_data_dir() {
        let real = Config::clash_data_dir();
        for p in [
            devices_path(),
            peers_path(),
            legacy_token_path(),
            blocks_path(),
        ] {
            assert!(
                !p.starts_with(&real),
                "{} is in the real data dir",
                p.display()
            );
        }
    }

    /// A body past `MAX_BODY_BYTES` is refused before any handler reads it.
    #[tokio::test]
    async fn an_oversized_body_is_refused() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let base = serve(test_actions(false)).await;
        let addr = base.strip_prefix("http://").unwrap().to_string();
        let mut s = tokio::net::TcpStream::connect(&addr).await.unwrap();
        let body = format!(r#"{{"code":"{}"}}"#, "1".repeat(MAX_BODY_BYTES));
        let head = format!(
            "POST /api/pair HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        // The server may answer and close before reading it all.
        let _ = s.write_all(head.as_bytes()).await;
        let _ = s.write_all(body.as_bytes()).await;
        let mut out = vec![0u8; 12];
        let _ = s.read_exact(&mut out).await;
        assert_eq!(&out[9..12], b"413", "{}", String::from_utf8_lossy(&out));
    }

    /// A device attaches a file through `/upload`: gated like the other
    /// session routes, past the 64 KB every other body gets, kept under
    /// `drops/` with a safe name, and its path answered.
    #[tokio::test]
    async fn an_upload_is_gated_kept_and_answered_with_its_path() {
        let token = core::encode_token(&[21; core::TOKEN_BYTES]);
        pair_for_tests(&token);
        let on = serve(test_actions(true)).await;
        let off = serve(test_actions(false)).await;
        let photo = "x".repeat(MAX_BODY_BYTES * 2);
        let path = "/api/sessions/s1/upload?name=my%20photo.png";
        assert_eq!(raw(&on, "POST", path, "nope", &photo).await.0, 401);
        assert_eq!(raw(&off, "POST", path, &token, &photo).await.0, 403);
        let gone = path.replace("/s1/", "/zz/");
        assert_eq!(raw(&on, "POST", &gone, &token, &photo).await.0, 404);
        assert_eq!(raw(&on, "POST", path, &token, "").await.0, 400);

        let (code, body) = raw(&on, "POST", path, &token, &photo).await;
        assert_eq!(code, 200, "{body}");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        let saved = std::path::PathBuf::from(v["path"].as_str().unwrap());
        assert!(
            saved.starts_with(data_dir().join("drops")),
            "{}",
            saved.display()
        );
        let name = saved.file_name().unwrap().to_string_lossy().to_string();
        assert!(name.ends_with(".png") && !name.contains(' '), "{name}");
        assert_eq!(std::fs::read(&saved).unwrap().len(), photo.len());
        let _ = std::fs::remove_file(saved);
    }

    /// A detached action finishes even when the request that started it is
    /// dropped, as a device giving up drops it.
    #[tokio::test]
    async fn a_detached_action_outlives_its_request() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let done = std::sync::Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        let act: Act<(), ()> = std::sync::Arc::new(move |_, ()| {
            let flag = flag.clone();
            Box::pin(async move {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                flag.store(true, Ordering::SeqCst);
                Ok(())
            })
        });
        let request = detached(act)("s".into(), ());
        let gave_up = tokio::time::timeout(std::time::Duration::from_millis(10), request).await;
        assert!(
            gave_up.is_err(),
            "the request was meant to be dropped first"
        );
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(done.load(Ordering::SeqCst));
    }

    /// A body announced and never sent is answered 408 instead of holding a
    /// connection slot for good.
    #[tokio::test]
    async fn a_body_that_never_comes_times_out() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let base = serve(test_actions(false)).await;
        let addr = base.strip_prefix("http://").unwrap().to_string();
        let mut s = tokio::net::TcpStream::connect(&addr).await.unwrap();
        let head = format!(
            "POST /api/pair HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n\
             Content-Length: 40\r\nConnection: close\r\n\r\n{{"
        );
        s.write_all(head.as_bytes()).await.unwrap();
        let mut out = vec![0u8; 12];
        s.read_exact(&mut out).await.unwrap();
        assert_eq!(&out[9..12], b"408", "{}", String::from_utf8_lossy(&out));
    }

    /// Pair one device holding `token` (the device list is process-wide, so
    /// every server test pairs the same one).
    /// A device paired on disk, as the closed-clash helper reads them.
    pub(crate) fn pair_on_disk() -> String {
        let token = core::encode_token(&[5; core::TOKEN_BYTES]);
        update_devices(|list| {
            Ok(if core::find_device(list, &token).is_some() {
                list.to_vec()
            } else {
                core::add_device(list, "helper-test", "helper", &token, 0)
            })
        })
        .unwrap();
        token
    }

    fn pair_for_tests(token: &str) {
        let mut held = DEVICES.lock().unwrap();
        if core::find_device(&held, token).is_none() {
            *held = core::add_device(&held, "test", "test", token, 0);
        }
    }

    /// One raw HTTP/1.1 request; returns the status code and the body.
    pub(crate) async fn raw(
        base: &str,
        method: &str,
        path: &str,
        token: &str,
        body: &str,
    ) -> (u16, String) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let addr = base.strip_prefix("http://").unwrap();
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).await.unwrap();
        let code = out[9..12].parse().unwrap();
        let body = out
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.to_string())
            .unwrap_or_default();
        (code, body)
    }

    async fn serve(source: Source) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (keep, stopped) = tokio::sync::oneshot::channel::<()>();
            super::serve(listener, router(source), stopped).await;
            drop(keep);
        });
        base
    }

    /// Acting needs the token, then `remote.actions`, then a session the GUI
    /// lists; and only named keys reach the session.
    #[tokio::test]
    async fn actions_need_the_token_the_setting_and_a_listed_session() {
        // The same token as the other server tests: the device list is
        // process-wide and the tests run in parallel.
        let token = core::encode_token(&[7; core::TOKEN_BYTES]);
        pair_for_tests(&token);
        let off = serve(test_actions(false)).await;
        assert_eq!(
            raw(&off, "GET", "/api/sessions/s1/screen", &token, "")
                .await
                .0,
            403
        );
        assert_eq!(
            raw(
                &off,
                "POST",
                "/api/sessions/s1/keys",
                &token,
                r#"{"key":"1"}"#
            )
            .await
            .0,
            403
        );

        assert_eq!(
            raw(&off, "GET", "/api/sessions/s1/history", &token, "")
                .await
                .0,
            403
        );

        let on = serve(test_actions(true)).await;
        assert_eq!(
            raw(&on, "GET", "/api/sessions/s1/screen", "nope", "")
                .await
                .0,
            401
        );
        // The scrollback above the screen: as many of its newest rows as asked.
        assert_eq!(
            raw(&on, "GET", "/api/sessions/s1/history", "nope", "")
                .await
                .0,
            401
        );
        assert_eq!(
            raw(&on, "GET", "/api/sessions/zz/history", &token, "")
                .await
                .0,
            404
        );
        let (code, body) = raw(&on, "GET", "/api/sessions/s1/history?rows=2", &token, "").await;
        assert_eq!(code, 200);
        let history: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            (&history["rows"], &history["total"], &history["ansi"]),
            (
                &serde_json::json!(2),
                &serde_json::json!(3),
                &serde_json::json!("b2xk")
            )
        );
        assert_eq!(
            raw(&on, "GET", "/api/sessions/zz/screen", &token, "")
                .await
                .0,
            404
        );
        let (code, body) = raw(&on, "GET", "/api/sessions/s1/screen", &token, "").await;
        assert_eq!(code, 200);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["prompt"]["question"], "Do you want to proceed?");
        assert_eq!(v["prompt"]["choices"][1]["key"], "2");
        assert_eq!(
            (v["view"]["cols"].as_u64(), v["view"]["ansi"].as_str()),
            (Some(80), Some("G1tI"))
        );

        assert_eq!(
            raw(
                &on,
                "POST",
                "/api/sessions/s1/keys",
                &token,
                r#"{"key":"rm -rf"}"#
            )
            .await
            .0,
            400
        );
        assert_eq!(
            raw(
                &on,
                "POST",
                "/api/sessions/s1/keys",
                &token,
                r#"{"key":"1"}"#
            )
            .await
            .0,
            204
        );
        // The wheel, for a screen that scrolls itself: reports built here,
        // the cell kept on the screen.
        let scroll = |body: &'static str| {
            let (on, token) = (on.clone(), token.clone());
            async move {
                raw(&on, "POST", "/api/sessions/s1/scroll", &token, body)
                    .await
                    .0
            }
        };
        assert_eq!(scroll(r#"{"turns":-2,"col":500,"row":3}"#).await, 204);
        assert!(TYPED
            .lock()
            .unwrap()
            .contains(&"s1 \u{1b}[<64;80;4M\u{1b}[<64;80;4M".to_string()));
        assert_eq!(scroll(r#"{"turns":0}"#).await, 409);
        assert_eq!(
            raw(
                &on,
                "POST",
                "/api/sessions/zz/scroll",
                &token,
                r#"{"turns":1}"#
            )
            .await
            .0,
            404
        );
        let (code, body) = raw(
            &on,
            "POST",
            "/api/sessions/s1/followup",
            &token,
            r#"{"text":"go on"}"#,
        )
        .await;
        assert_eq!((code, body.contains("\"queued\":1")), (200, true));
        let big = format!(r#"{{"text":"{}"}}"#, "x".repeat(core::MAX_INPUT_BYTES + 1));
        let (code, body) = raw(&on, "POST", "/api/sessions/s1/followup", &token, &big).await;
        assert_eq!((code, body.starts_with("too-long:")), (400, true));
        assert_eq!(
            raw(&on, "POST", "/api/sessions/s1/stash", &token, "")
                .await
                .0,
            204
        );
        // A row marked as read is in the list every device reads; bringing
        // it back takes it out.
        let read = |body: &'static str| {
            let (on, token) = (on.clone(), token.clone());
            async move { raw(&on, "POST", "/api/inbox/read", &token, body).await.0 }
        };
        assert_eq!(read(r#"{"key":"session:t-read","read":true}"#).await, 204);
        assert!(INBOX_READ
            .lock()
            .unwrap()
            .contains(&"session:t-read".to_string()));
        assert_eq!(read(r#"{"key":"session:t-read","read":false}"#).await, 204);
        assert!(!INBOX_READ
            .lock()
            .unwrap()
            .contains(&"session:t-read".to_string()));
        assert_eq!(read(r#"{"key":" ","read":true}"#).await, 400);
        // A suggestion: only one the desktop pushed, started only where it
        // said a device may.
        set_remote_insights(
            Some(serde_json::json!({ "items": [
                { "identity": "workflow:t-go", "remote": true },
                { "identity": "keeper:t-ask", "remote": false },
            ] })),
            Some(serde_json::json!({ "groups": [{ "cards": [
                { "identity": "skill:t-old", "remote": false },
            ] }] })),
        );
        let insight = |body: &'static str| {
            let (on, token) = (on.clone(), token.clone());
            async move { raw(&on, "POST", "/api/insights/act", &token, body).await.0 }
        };
        assert_eq!(
            insight(r#"{"identity":"workflow:t-go","what":"act"}"#).await,
            204
        );
        assert_eq!(
            insight(r#"{"identity":"keeper:t-ask","what":"dismiss"}"#).await,
            204
        );
        assert_eq!(
            insight(r#"{"identity":"keeper:t-ask","what":"act"}"#).await,
            400
        );
        assert_eq!(
            insight(r#"{"identity":"keeper:nope","what":"done"}"#).await,
            400
        );
        assert_eq!(
            insight(r#"{"identity":"skill:t-old","what":"done"}"#).await,
            204,
            "an open suggestion of an earlier run"
        );
        assert_eq!(
            insight(r#"{"identity":"skill:t-old","what":"act"}"#).await,
            400
        );
        assert_eq!(
            insight(r#"{"identity":"workflow:t-go","what":"delete"}"#).await,
            400
        );
        set_remote_insights(None, None);
        // A decision: only on an item the GUI lists, never an empty answer.
        let decide = |path: &'static str, body: &'static str| {
            let (on, token) = (on.clone(), token.clone());
            async move { raw(&on, "POST", path, &token, body).await }
        };
        assert_eq!(
            decide(
                "/api/workflows/proj/other/decisions/D1",
                r#"{"answer":"a) yes"}"#
            )
            .await
            .0,
            404
        );
        assert_eq!(
            decide(
                "/api/workflows/proj/item/decisions/D1",
                r#"{"answer":"  "}"#
            )
            .await
            .0,
            400
        );
        let (code, body) = decide(
            "/api/workflows/proj/item/decisions/D1",
            r#"{"answer":"a) yes"}"#,
        )
        .await;
        assert_eq!((code, body.contains("answered")), (200, true));
        assert_eq!(
            raw(
                &off,
                "POST",
                "/api/workflows/proj/item/decisions/D1",
                &token,
                r#"{"answer":"a"}"#
            )
            .await
            .0,
            403
        );
        // A workflow action: the stage decides, the device cannot widen it.
        let act = |body: &'static str| {
            let (on, token) = (on.clone(), token.clone());
            async move { raw(&on, "POST", "/api/workflows/proj/item/action", &token, body).await }
        };
        assert_eq!(act(r#"{"op":"approve-done"}"#).await.0, 200);
        assert_eq!(
            act(r#"{"op":"approve-plan"}"#).await.0,
            409,
            "not at plan review"
        );
        assert_eq!(act(r#"{"op":"launch","phase":"pr"}"#).await.0, 400);
        assert_eq!(
            act(r#"{"op":"check","passes":["self-review"]}"#).await.0,
            409
        );
        assert_eq!(
            raw(
                &on,
                "POST",
                "/api/workflows/proj/other/action",
                &token,
                r#"{"op":"approve-done"}"#
            )
            .await
            .0,
            404
        );
        assert_eq!(
            raw(
                &off,
                "POST",
                "/api/workflows/proj/item/action",
                &token,
                r#"{"op":"approve-done"}"#
            )
            .await
            .0,
            403
        );
        assert_eq!(
            raw(
                &on,
                "POST",
                "/api/workflows/proj/item/action",
                "",
                r#"{"op":"approve-done"}"#
            )
            .await
            .0,
            401
        );
        // Documents: a fixed list, token only.
        let (code, body) = raw(
            &off,
            "GET",
            "/api/workflows/proj/item/docs/plan.md",
            &token,
            "",
        )
        .await;
        assert_eq!((code, body.as_str()), (200, "# plan.md"));
        for bad in ["meta.json", "..%2Fplan.md", "drift.html"] {
            let path = format!("/api/workflows/proj/item/docs/{bad}");
            assert_eq!(raw(&on, "GET", &path, &token, "").await.0, 404, "{bad}");
        }
        assert_eq!(
            raw(&on, "GET", "/api/workflows/proj/item/docs/plan.md", "", "")
                .await
                .0,
            401
        );
        // The preflight lets a page on another instance POST with a JSON body.
        let (code, _) = raw(&on, "OPTIONS", "/api/sessions/s1/keys", "", "").await;
        assert_eq!(code, 204);
    }

    /// The API reads the GUI's caches; rebuilding a list here would run the
    /// session merge or drain the prompt queue from a phone poll.
    #[test]
    fn the_api_never_rebuilds_the_lists_it_serves() {
        const SRC: &str = include_str!("remote.rs");
        let http = SRC
            .split_once("// ── HTTP")
            .unwrap()
            .1
            .split_once("// ── Settings commands")
            .unwrap()
            .0;
        for forbidden in [
            "list_sessions(",
            "list_workflow_items(",
            "load_workflow_items(",
        ] {
            assert!(!http.contains(forbidden), "{forbidden}");
        }
        // Every API route checks the token first; every action route goes
        // through `refuse` (token, then remote.actions, then a listed session).
        for handler in [
            "async fn api_status(",
            "async fn api_state(",
            "async fn api_appearance(",
            "async fn api_teams(",
            "async fn api_usage(",
            "async fn api_usage_live(",
        ] {
            let body = http.split_once(handler).unwrap().1;
            let first = body.split_once('}').unwrap().0;
            assert!(first.contains("if !authorized(&headers)"), "{handler}");
        }
        for handler in [
            "async fn api_screen(",
            "async fn api_history(",
            "async fn api_keys(",
            "async fn api_scroll(",
            "async fn api_fit(",
            "async fn api_followup(",
            "async fn api_resume_later(",
            "async fn api_prompts(",
            "async fn api_session_diff(",
            "async fn api_workflow_diff(",
            "async fn api_search(",
            "async fn api_keeper_call(",
            "async fn api_keeper_pause(",
            "async fn api_keeper_clear(",
            "async fn api_keeper_recall(",
            "async fn api_keeper_cancel(",
            "async fn api_keeper_settle(",
            "async fn api_keeper_rule(",
            "async fn api_keeper_continue(",
            "async fn api_stash(",
            "async fn api_inbox_read(",
            "async fn api_insight_act(",
            "async fn api_decide(",
            "async fn api_workflow_action(",
            "async fn api_team_start(",
            "async fn api_input(",
            "async fn api_start(",
            "async fn api_turns(",
            "async fn api_subagents(",
            "async fn api_say(",
            "async fn api_conv_key(",
            "async fn api_conv_mode(",
            "async fn api_conv_dialog(",
            "async fn api_commands(",
            "async fn api_models(",
            "async fn api_agent_models(",
            "async fn api_question(",
            "async fn api_queued(",
            "async fn api_queued_cancel(",
        ] {
            let body = http.split_once(handler).unwrap().1;
            let first = body.split_once("if let Some(r) = refuse(").map(|(a, _)| a);
            assert!(
                first.is_some_and(|a| !a.contains("(src.")),
                "{handler} must refuse before it reads or acts"
            );
        }
    }
}
