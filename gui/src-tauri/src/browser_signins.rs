//! The embedded browser's sign-ins: one persistent data store every browser
//! tab shares, and your default browser's cookies brought into it — at the
//! first tab of a launch (the `browser.signins` setting, `auto`) or on
//! *Import now*. Reading them is `infrastructure::browser_signins`.
//! Contract: `docs/gui.md` → *Browser sign-ins*.

use clash::infrastructure::browser_signins as signins;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::webview::cookie::{self, time::OffsetDateTime, Cookie, SameSite};

/// The data store every browser tab shares. A named store persists on its
/// own (macOS 14+), where the default store had stopped keeping cookies.
const SUPPORTED: bool = cfg!(target_os = "macos");

#[cfg(target_os = "macos")]
pub(crate) const STORE: [u8; 16] = *b"clash.browser.v1";

/// Whether this launch already brought the sign-ins in.
static IMPORTED: AtomicBool = AtomicBool::new(false);

fn last_path() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("clash").join("browser-signins.json"))
}

/// When the last import ran (Unix seconds); the next one reads only what
/// changed since.
fn last_import() -> i64 {
    last_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("lastImport").and_then(|x| x.as_i64()))
        .unwrap_or(0)
}

fn record_import(at: i64) {
    if let Some(p) = last_path() {
        let _ = clash::infrastructure::fs::atomic::write_atomic(
            &p,
            serde_json::json!({ "lastImport": at })
                .to_string()
                .as_bytes(),
        );
    }
}

fn now() -> i64 {
    clash::infrastructure::keepers::now_ms() / 1000
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SigninsInfo {
    /// Reading a browser's sign-ins needs macOS (its Keychain and a named data store).
    supported: bool,
    /// The default browser's name, when clash can read it.
    browser: Option<&'static str>,
    last_import: i64,
}

#[tauri::command]
pub(crate) async fn browser_signins_info() -> SigninsInfo {
    tauri::async_runtime::spawn_blocking(|| SigninsInfo {
        supported: SUPPORTED,
        browser: SUPPORTED
            .then(signins::default_browser)
            .flatten()
            .map(|b| b.label),
        last_import: last_import(),
    })
    .await
    .unwrap_or(SigninsInfo {
        supported: SUPPORTED,
        browser: None,
        last_import: 0,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Imported {
    browser: &'static str,
    imported: usize,
    undecryptable: usize,
}

/// Read the default browser's cookies changed since the last import (all of
/// them when `full`), on the blocking pool: the Keychain may prompt.
async fn read(full: bool) -> Result<(&'static str, signins::Read), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let b = signins::default_browser().ok_or(
            "your default browser is not one clash can read sign-ins from (Chrome, Brave, Edge, Arc, Vivaldi or Chromium)",
        )?;
        let since = if full { 0 } else { (last_import() - 60).max(0) };
        signins::read(b, since, now()).map(|r| (b.label, r))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn to_cookie(c: &signins::Cookie) -> Cookie<'static> {
    let mut b = Cookie::build((c.name.clone(), c.value.clone()))
        .domain(c.domain.clone())
        .path(c.path.clone())
        .secure(c.secure)
        .http_only(c.http_only);
    b = match c.same_site.as_str() {
        "none" => b.same_site(SameSite::None),
        "lax" => b.same_site(SameSite::Lax),
        "strict" => b.same_site(SameSite::Strict),
        _ => b,
    };
    if let Some(at) = c
        .expires
        .and_then(|e| OffsetDateTime::from_unix_timestamp(e).ok())
    {
        b = b.expires(cookie::Expiration::DateTime(at));
    }
    b.build()
}

/// Bring the sign-ins into the shared store through `wv`. Set before any
/// later navigation of it, since the webview runs its messages in order.
pub(crate) async fn import_into(wv: &tauri::Webview, full: bool) -> Result<Imported, String> {
    let (browser, read) = read(full).await?;
    let started = now();
    for c in &read.cookies {
        if let Err(e) = wv.set_cookie(to_cookie(c)) {
            tracing::warn!(error = %e, "browser sign-ins: a cookie was not set");
        }
    }
    record_import(started);
    IMPORTED.store(true, Ordering::SeqCst);
    tracing::info!(
        browser,
        imported = read.cookies.len(),
        undecryptable = read.undecryptable,
        "browser sign-ins imported"
    );
    Ok(Imported {
        browser,
        imported: read.cookies.len(),
        undecryptable: read.undecryptable,
    })
}

/// Whether the first tab of this launch should bring the sign-ins in first.
pub(crate) fn due(auto: bool) -> bool {
    SUPPORTED && auto && !IMPORTED.load(Ordering::SeqCst)
}

/// *Import now*: everything, through an open browser tab — or a hidden
/// one made for it when none is open (every tab shares the store).
#[tauri::command]
pub(crate) async fn browser_import_signins(app: tauri::AppHandle) -> Result<Imported, String> {
    if !SUPPORTED {
        return Err("bringing in sign-ins works on macOS only".into());
    }
    if let Some(wv) = crate::any_browser_tab(&app) {
        return import_into(&wv, true).await;
    }
    let wv = crate::hidden_browser_webview(&app).await?;
    let r = import_into(&wv, true).await;
    let _ = wv.close();
    r
}
