//! The GUI-only half of keepers and the outside world: the signed webhook
//! (served by the remote server) and the commands that tie a keeper to a
//! workflow item. Polls, Slack checks and the outbox are the shared engine's
//! (`clash::infrastructure::keeper_driver`). Contract:
//! `docs/keepers.md` → *From outside* and *Keepers and workflows*.

use clash::application::keeper as rules;
use clash::application::keeper_ingress as ingress;
use clash::domain::keeper::{Call, Keeper, SignalKind, Wake, WakeOn};
use clash::infrastructure::keeper_driver::raise;
use clash::infrastructure::keepers as store;
use tauri::{Manager, State};

use crate::keepers::changed;
use crate::GuiState;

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
    if !cfg.keepers.enabled || !cfg.keepers.webhooks || !store::valid_id(id) {
        return Err(NOT_FOUND);
    }
    let root = store::root();
    let k = store::load(&root, id).ok_or(NOT_FOUND)?;
    if k.paused {
        return Err((409, "paused"));
    }
    let w = k
        .wakes
        .iter()
        .find(|w| w.enabled && w.on == WakeOn::Webhook)
        .ok_or(NOT_FOUND)?;
    // Checked and recorded under the keeper's lock, so a delivery sent twice
    // at once is accepted once.
    let accepted = store::update_private(&root, id, |pv| {
        if !ingress::verify(&pv.hook_secret, body, signature) {
            return Err((401, "bad signature"));
        }
        if !ingress::accept_delivery(
            &mut pv.deliveries,
            ingress::delivery_key(delivery, signature),
        ) {
            return Err((409, "already delivered"));
        }
        Ok(())
    })
    .map_err(|_| (500, "could not record the delivery"))?;
    accepted?;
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
    let fresh = random_secret()?;
    let secret = store::update_private(&root, &id, |pv| {
        if pv.hook_secret.is_empty() || rotate {
            pv.hook_secret = fresh;
            pv.deliveries.clear();
        }
        pv.hook_secret.clone()
    })
    .map_err(|e| e.to_string())?;
    if clash::infrastructure::clipboard::copy(&secret) {
        Ok(())
    } else {
        Err("the clipboard is not available".into())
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
    let watched = store::update(&root, &id, |k| {
        let mut next = k.clone();
        next.wakes
            .retain(|w| !matches!(&w.on, WakeOn::Signal { item: i, .. } if *i == item));
        for signal in signals {
            if signal == SignalKind::SessionErrored || signal == SignalKind::Unknown {
                continue;
            }
            next.wakes.push(Wake {
                on: WakeOn::Signal {
                    signal,
                    project: String::new(),
                    item: item.clone(),
                },
                ..Default::default()
            });
        }
        rules::normalize(next).map(|n| *k = n)
    })
    .map_err(|e| e.to_string())?;
    watched.ok_or("That keeper no longer exists")??;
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
