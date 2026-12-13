//! The closed-clash helper: `clash-gui --remote-helper`, kept running by a
//! launch agent while `remote.helper` is on. While clash is closed it serves
//! the phone page at the page's address, answers that clash is closed, and
//! can start it; clash takes the port back by asking it to yield (a line on
//! `remote-helper.sock`) before it binds. Pure half:
//! `clash::application::remote_helper`; contract: `docs/remote.md` →
//! *When clash is closed*.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use axum::extract::State as AxState;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use clash::application::remote as rcore;
use clash::application::remote_helper as core;
use clash::infrastructure::clock::now_ms;
use clash::infrastructure::config::ConfigHandle;
use tauri::{AppHandle, Manager};

use crate::remote;
use crate::GuiState;

fn socket_path() -> PathBuf {
    remote::data_dir().join("remote-helper.sock")
}

// ── The GUI's side ───────────────────────────────────────────────────

/// Ask a running helper to let go of the port, before this clash binds it.
/// Silent when there is none.
pub(crate) fn ask_to_yield() {
    use std::io::{BufRead, Write};
    let Ok(mut s) = std::os::unix::net::UnixStream::connect(socket_path()) else {
        return;
    };
    let wait = Some(std::time::Duration::from_secs(3));
    let _ = s.set_read_timeout(wait);
    let _ = s.set_write_timeout(wait);
    if s.write_all(core::yield_line(std::process::id()).as_bytes())
        .is_ok()
    {
        let mut ok = String::new();
        let _ = std::io::BufReader::new(s).read_line(&mut ok);
    }
}

/// What was last applied (wanted, executable), so a settings change that
/// leaves the helper alone runs no `launchctl`.
static APPLIED: Mutex<Option<(bool, String)>> = Mutex::new(None);
/// Why the last install or removal failed, shown in Settings.
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);

pub(crate) fn last_error() -> Option<String> {
    LAST_ERROR.lock().unwrap().clone()
}

/// Install or remove the launch agent to match `remote.helper`, off the
/// caller's thread.
pub(crate) fn apply(app: &AppHandle) {
    let want = app.state::<GuiState>().config.get().remote.helper;
    let exe = std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    {
        let mut held = APPLIED.lock().unwrap();
        if held.as_ref() == Some(&(want, exe.clone())) {
            return;
        }
        *held = Some((want, exe.clone()));
    }
    std::thread::spawn(move || {
        use clash::infrastructure::launch_agent;
        let done = if want {
            launch_agent::install(core::LABEL, &core::plist(&exe))
        } else {
            launch_agent::uninstall(core::LABEL)
        };
        if let Err(e) = &done {
            tracing::warn!("remote helper: {e}");
            // Tried again at the next change rather than every refresh.
            *APPLIED.lock().unwrap() = None;
        }
        *LAST_ERROR.lock().unwrap() = done.err();
    });
}

// ── The helper process ───────────────────────────────────────────────

struct Helper {
    /// The clash that asked for the port; off while it lives.
    yielded_to: Mutex<Option<u32>>,
    listening: Mutex<Option<Listening>>,
    last_launch: AtomicI64,
    config: ConfigHandle,
}

struct Listening {
    addr: SocketAddr,
    stop: tokio::sync::oneshot::Sender<()>,
    done: tokio::sync::oneshot::Receiver<()>,
}

impl Helper {
    /// Close the listener and wait (briefly) until the port is free.
    async fn stop(&self) {
        let held = self.listening.lock().unwrap().take();
        if let Some(l) = held {
            let _ = l.stop.send(());
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), l.done).await;
            tracing::info!("remote helper: let go of {}", l.addr);
        }
    }
}

fn pid_alive(pid: u32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    let r = unsafe { libc::kill(pid as libc::pid_t, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Run as the helper until killed. Called from `main` before anything of
/// the app starts.
pub(crate) fn run() {
    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            tracing::error!("remote helper: no runtime: {e}");
            return;
        }
    };
    rt.block_on(async {
        let helper = Arc::new(Helper {
            yielded_to: Mutex::new(None),
            listening: Mutex::new(None),
            last_launch: AtomicI64::new(0),
            config: ConfigHandle::load(),
        });
        tracing::info!("remote helper: started");
        tokio::spawn(control(helper.clone()));
        loop {
            tick(&helper).await;
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    });
}

/// Hold the port, or not, as the settings and the running clash say.
async fn tick(h: &Arc<Helper>) {
    h.config.reload();
    let cfg = h.config.get().remote;
    let alive = {
        let mut held = h.yielded_to.lock().unwrap();
        if held.is_some_and(|p| !pid_alive(p)) {
            *held = None;
        }
        held.is_some()
    };
    let addr = rcore::parse_bind(&cfg.bind)
        .ok()
        .and_then(|b| remote::resolve_bind(b).ok());
    let want = core::should_listen(cfg.enabled, cfg.helper, alive) && addr.is_some();
    let current = h.listening.lock().unwrap().as_ref().map(|l| l.addr);
    if !want || (current.is_some() && current != addr) {
        h.stop().await;
    }
    let Some(addr) = addr.filter(|_| want) else {
        return;
    };
    if h.listening.lock().unwrap().is_some() {
        return;
    }
    // Taken: clash (or something else) has it; tried again next tick.
    let Ok(std_listener) = std::net::TcpListener::bind(addr) else {
        return;
    };
    let _ = std_listener.set_nonblocking(true);
    let Ok(listener) = tokio::net::TcpListener::from_std(std_listener) else {
        return;
    };
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let (finished, done) = tokio::sync::oneshot::channel();
    {
        // A yield that came while this tick bound wins; checked and kept under
        // its lock, so a yield after this sees the listener and stops it.
        let yielded = h.yielded_to.lock().unwrap();
        if yielded.is_some() {
            return;
        }
        *h.listening.lock().unwrap() = Some(Listening { addr, stop, done });
    }
    tracing::info!("remote helper: answering on {addr} while clash is closed");
    let router = router(h.clone());
    tokio::spawn(async move {
        remote::serve(listener, router, stopped).await;
        let _ = finished.send(());
    });
}

/// The yield socket: one line from a starting clash, answered once the port
/// is free.
async fn control(h: Arc<Helper>) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
    let path = socket_path();
    let _ = std::fs::remove_file(&path);
    let listener = match tokio::net::UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            tracing::error!("remote helper: no control socket: {e}");
            return;
        }
    };
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            continue;
        };
        let h = h.clone();
        tokio::spawn(async move {
            let (read, mut write) = stream.into_split();
            let mut line = String::new();
            let mut reader = tokio::io::BufReader::new(read).take(64);
            if reader.read_line(&mut line).await.is_err() {
                return;
            }
            if let Some(pid) = core::parse_yield(&line) {
                *h.yielded_to.lock().unwrap() = Some(pid);
                h.stop().await;
                let _ = write.write_all(b"ok\n").await;
            }
        });
    }
}

fn router(h: Arc<Helper>) -> Router {
    remote::pages()
        .route("/api/status", get(api_status).options(remote::preflight))
        .route("/api/state", get(api_state).options(remote::preflight))
        .route(
            "/api/appearance",
            get(api_appearance).options(remote::preflight),
        )
        .route("/api/launch", post(api_launch).options(remote::preflight))
        .fallback(closed)
        .with_state(h)
}

fn status() -> rcore::InstanceStatus {
    rcore::closed_status(
        &remote::hostname(),
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        now_ms(),
    )
}

async fn api_status(headers: HeaderMap) -> Response {
    if !remote::paired_on_disk(&headers) {
        return remote::unauthorized();
    }
    remote::cors(axum::Json(status()).into_response())
}

/// The closed state; a device watching it (`?after=0`) is held for its
/// `wait`, as clash holds an unchanged state.
async fn api_state(
    AxState(h): AxState<Arc<Helper>>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
    headers: HeaderMap,
) -> Response {
    if !remote::paired_on_disk(&headers) {
        return remote::unauthorized();
    }
    let (after, wait) = rcore::watch_query(query.as_deref().unwrap_or(""));
    if after.as_deref() == Some(core::CLOSED_HASH) && wait > 0 {
        tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
    }
    let actions = h.config.get().remote.actions;
    remote::cors(axum::Json(core::closed_state(&status(), actions)).into_response())
}

/// The look clash last pushed, as it saved it.
async fn api_appearance(headers: HeaderMap) -> Response {
    if !remote::paired_on_disk(&headers) {
        return remote::unauthorized();
    }
    let look = remote::saved_appearance().unwrap_or_else(|| serde_json::json!({}));
    remote::cors(axum::Json(look).into_response())
}

/// Start clash: `remote.actions` on, at most once every `LAUNCH_EVERY_MS`.
async fn api_launch(AxState(h): AxState<Arc<Helper>>, headers: HeaderMap) -> Response {
    if !remote::paired_on_disk(&headers) {
        return remote::unauthorized();
    }
    if !h.config.get().remote.actions {
        return remote::cors(
            (
                StatusCode::FORBIDDEN,
                "actions are off on this clash (Settings → Remote access → Allow actions)",
            )
                .into_response(),
        );
    }
    let now = now_ms();
    let last = h.last_launch.load(Relaxed);
    if !core::launch_due(last, now) {
        return remote::cors((StatusCode::ACCEPTED, "clash is starting").into_response());
    }
    h.last_launch.store(now, Relaxed);
    match launch() {
        Ok(()) => {
            tracing::info!("remote helper: a paired device started clash");
            remote::cors((StatusCode::ACCEPTED, "clash is starting").into_response())
        }
        Err(e) => {
            h.last_launch.store(last, Relaxed);
            remote::cors((StatusCode::BAD_GATEWAY, e).into_response())
        }
    }
}

/// Start clash as a click in the Dock would: its app bundle through `open`,
/// else the binary itself.
fn launch() -> Result<(), String> {
    let exe = std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .map_err(|e| e.to_string())?;
    let mut cmd = match core::bundle_of(&exe) {
        Some(app) => {
            let mut c = std::process::Command::new("/usr/bin/open");
            c.arg("-n").arg(app);
            c
        }
        None => std::process::Command::new(&exe),
    };
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    clash::infrastructure::detached::spawn_reaped(&mut cmd)
        .map(|_| ())
        .map_err(|e| format!("could not start clash: {e}"))
}

/// Every other API route: clash is not there to answer it.
async fn closed(uri: axum::http::Uri) -> Response {
    if uri.path().starts_with("/api/") {
        remote::cors(
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "clash is closed on this Mac",
            )
                .into_response(),
        )
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn serve_helper(actions: bool) -> (String, Arc<Helper>) {
        let dir = remote::data_dir().join(format!("helper-cfg-{actions}"));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("config.toml");
        std::fs::write(&file, format!("[remote]\nactions = {actions}\n")).unwrap();
        let h = Arc::new(Helper {
            yielded_to: Mutex::new(None),
            listening: Mutex::new(None),
            last_launch: AtomicI64::new(now_ms()),
            config: ConfigHandle::load_from(file, None),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (_keep, stopped) = tokio::sync::oneshot::channel::<()>();
        let r = router(h.clone());
        tokio::spawn(async move {
            let _keep = _keep;
            remote::serve(listener, r, stopped).await;
        });
        (base, h)
    }

    /// While clash is closed the helper serves the page, answers paired
    /// devices that clash is closed, and refuses the rest. The start is
    /// spaced, so this test never starts anything.
    #[tokio::test]
    async fn the_helper_says_closed_to_paired_devices_only() {
        let token = remote::tests::pair_on_disk();
        let (base, _) = serve_helper(true).await;
        assert_eq!(
            remote::tests::raw(&base, "GET", "/remote/", "", "").await.0,
            200
        );
        assert_eq!(
            remote::tests::raw(&base, "GET", "/api/status", "", "")
                .await
                .0,
            401
        );
        let (code, body) = remote::tests::raw(&base, "GET", "/api/status", &token, "").await;
        assert_eq!(code, 200);
        assert!(body.contains("\"closed\":true"), "{body}");
        let (code, body) = remote::tests::raw(&base, "GET", "/api/state", &token, "").await;
        assert_eq!(code, 200);
        assert!(body.contains("\"actions\":true"), "{body}");
        assert_eq!(
            remote::tests::raw(&base, "GET", "/api/keepers", &token, "")
                .await
                .0,
            503
        );
        // A start ran a moment ago (`last_launch`): spaced, nothing runs.
        assert_eq!(
            remote::tests::raw(&base, "POST", "/api/launch", &token, "{}")
                .await
                .0,
            202
        );
        assert_eq!(
            remote::tests::raw(&base, "POST", "/api/launch", "", "{}")
                .await
                .0,
            401
        );
        let (off, _) = serve_helper(false).await;
        assert_eq!(
            remote::tests::raw(&off, "POST", "/api/launch", &token, "{}")
                .await
                .0,
            403
        );
    }
}
