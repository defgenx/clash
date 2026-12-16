//! Design mode: pick an element in an embedded browser tab and hand it to a
//! session. The picker (`design_pick.js`) runs in the page; its answer is
//! read back through `page_js::call`, and the pure
//! `application::design_pick` decides what of it reaches an agent.
//! Behaviour: `docs/gui.md` → *Design mode*.

use clash::application::design_pick::{self, Pick};
use serde::Serialize;

const PICKER: &str = include_str!("design_pick.js");

/// A picker key: the page's answer waits under `__clashPick_<key>`.
fn valid_key(key: &str) -> bool {
    (8..=40).contains(&key.len()) && key.chars().all(|c| c.is_ascii_alphanumeric())
}

/// The picker script for one pick.
fn picker_script(key: &str) -> String {
    let props = serde_json::to_string(design_pick::STYLE_PROPS).unwrap_or_else(|_| "[]".into());
    PICKER.replace("{{KEY}}", key).replace("{{PROPS}}", &props)
}

/// Reads (and clears) the page's answer: `pending`, `gone` (the page
/// navigated away, so the picker is no more) or the answer's JSON.
fn poll_script(key: &str) -> String {
    format!(
        "(() => {{ const k = '__clashPick_{key}'; const v = window[k]; \
         if (v === undefined) return typeof window.__clashPickStop === 'function' ? 'pending' : 'gone'; \
         try {{ delete window[k]; }} catch (e) {{}} return JSON.stringify(v); }})()"
    )
}

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub(crate) enum PickPoll {
    Pending,
    Gone,
    Cancelled,
    Picked { pick: Pick },
}

/// Start picking in `tab`; returns the key to poll with.
#[tauri::command]
pub(crate) async fn browser_pick_start(
    app: tauri::AppHandle,
    tab: String,
) -> Result<String, String> {
    let wv = crate::browser_tab(&app, &tab).ok_or("no such tab")?;
    if !cfg!(target_os = "macos") {
        return Err("Design mode needs macOS (WKWebView)".into());
    }
    let key = uuid::Uuid::now_v7().simple().to_string();
    wv.eval(picker_script(&key)).map_err(|e| e.to_string())?;
    Ok(key)
}

/// The pick's state; `picked` once, then `gone`.
#[tauri::command]
pub(crate) async fn browser_pick_poll(
    app: tauri::AppHandle,
    tab: String,
    key: String,
) -> Result<PickPoll, String> {
    if !valid_key(&key) {
        return Err("bad pick key".into());
    }
    let wv = crate::browser_tab(&app, &tab).ok_or("no such tab")?;
    let answer = eval_string(&wv, poll_script(&key))
        .await?
        .unwrap_or_default();
    Ok(match answer.as_str() {
        "pending" => PickPoll::Pending,
        "gone" | "" => PickPoll::Gone,
        json => match design_pick::parse_pick(json)? {
            Some(pick) => PickPoll::Picked { pick },
            None => PickPoll::Cancelled,
        },
    })
}

/// Stop picking in `tab` (the ◎ button pressed again, the tab closing).
#[tauri::command]
pub(crate) fn browser_pick_cancel(app: tauri::AppHandle, tab: String) -> Result<(), String> {
    if let Some(wv) = crate::browser_tab(&app, &tab) {
        let _ =
            wv.eval("typeof window.__clashPickStop === 'function' && window.__clashPickStop(true)");
    }
    Ok(())
}

/// The message a pick becomes, with the user's note first.
#[tauri::command]
pub(crate) fn design_pick_message(pick: Pick, note: String) -> String {
    design_pick::pick_prompt(&pick, &note)
}

/// Runs `script` (an expression) in the page and returns its result when it
/// is a string.
async fn eval_string(wv: &tauri::Webview, script: String) -> Result<Option<String>, String> {
    crate::page_js::call(
        wv,
        format!("return {script};"),
        crate::page_js::World::Page,
        std::time::Duration::from_secs(5),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picker_is_filled_in_and_keys_are_plain() {
        let s = picker_script("abc123def456");
        assert!(s.contains("__clashPick_abc123def456"));
        assert!(!s.contains("{{"), "every placeholder is filled");
        assert!(s.contains("\"font-size\""));
        assert!(valid_key(&uuid::Uuid::now_v7().simple().to_string()));
        assert!(!valid_key("abc'; alert(1); '"));
        assert!(!valid_key("short"));
        assert!(poll_script("abc123def456").contains("'__clashPick_abc123def456'"));
    }
}
