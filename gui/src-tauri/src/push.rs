//! Phone notifications (Web Push): this clash's VAPID key and the sending to
//! the paired devices that subscribed. The pure half is
//! `clash::application::web_push`; contract: `docs/remote.md` → *Notifications*.

use std::sync::Mutex;

use clash::application::web_push::{self as core, Notice, Outcome, SecretKey, Subscription};
use tauri::{AppHandle, Manager};

use crate::remote;
use crate::GuiState;

/// The key, once read or made (`remote-push.json`, 0600).
static KEY: Mutex<Option<SecretKey>> = Mutex::new(None);

#[derive(serde::Serialize, serde::Deserialize)]
struct Stored {
    key: String,
}

/// This clash's VAPID key, made on first use. A new key invalidates every
/// subscription, so it is never replaced while the file reads.
pub(crate) fn vapid_key() -> Result<SecretKey, String> {
    let mut held = KEY.lock().unwrap();
    if let Some(k) = held.as_ref() {
        return Ok(k.clone());
    }
    let path = remote::data_dir().join("remote-push.json");
    let key = match std::fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str::<Stored>(&raw)
            .ok()
            .and_then(|s| core::key_from(&s.key))
            .ok_or_else(|| {
                format!(
                    "{} is unreadable: remove it to make a new key",
                    path.display()
                )
            })?,
        // Only a missing file makes a key: any other failure is passed on.
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(format!("{} could not be read: {e}", path.display()));
        }
        Err(_) => {
            let k = clash::infrastructure::web_push::new_key();
            let body = serde_json::to_vec(&Stored {
                key: core::key_to(&k),
            })
            .map_err(|e| e.to_string())?;
            remote::write_private(&path, &body)?;
            k
        }
    };
    *held = Some(key.clone());
    Ok(key)
}

/// Whether notifications go out at all: the server and `remote.push` on.
pub(crate) fn wanted(app: &AppHandle) -> bool {
    let cfg = app.state::<GuiState>().config.get().remote;
    cfg.enabled && cfg.push
}

/// Post one notice to one subscription (blocking). A dead subscription is
/// dropped from its device.
pub(crate) fn send_to(device: &str, sub: &Subscription, notice: &Notice) -> Result<(), String> {
    let key = vapid_key()?;
    let now = clash::infrastructure::clock::now_ms() / 1000;
    match clash::infrastructure::web_push::send(sub, &key, notice, now)? {
        Outcome::Sent => Ok(()),
        Outcome::Gone => {
            remote::set_device_push(device, None);
            Err("the device's subscription has expired: turn notifications on again there".into())
        }
        Outcome::Failed => Err("the push service refused the notification".into()),
    }
}

/// Send `notices` to every subscribed device, off the caller's thread.
pub(crate) fn send_all(app: &AppHandle, notices: Vec<Notice>) {
    if notices.is_empty() || !wanted(app) {
        return;
    }
    let subs = remote::push_subscriptions();
    if subs.is_empty() {
        return;
    }
    tauri::async_runtime::spawn_blocking(move || {
        for (device, sub) in &subs {
            for n in &notices {
                if let Err(e) = send_to(device, sub, n) {
                    tracing::warn!("push: {e}");
                    break;
                }
            }
        }
    });
}
