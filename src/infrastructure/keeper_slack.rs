//! Keepers' Slack listener: one Socket Mode connection (clash dials out, so
//! nothing has to reach this machine), up while keepers are on, an app
//! token is set, some keeper listens on Slack and this process owns the
//! keepers. Pure envelope/command rules: `application::keeper_ingress`;
//! contract: `docs/keepers.md` → Slack.

use std::sync::Mutex;
use std::time::Duration;

use crate::application::keeper_ingress as ingress;
use crate::domain::keeper::{Call, CallState, Route, WakeOn};
use crate::infrastructure::config::ConfigHandle;
use crate::infrastructure::keeper_driver::{raise, refuse, trim_routes, Notify};
use crate::infrastructure::keepers as store;

static STATUS: Mutex<String> = Mutex::new(String::new());

/// The connection, in words (`off`, `connected`, `not connected: …`).
pub fn status() -> String {
    let s = STATUS.lock().unwrap().clone();
    if s.is_empty() {
        "off".into()
    } else {
        s
    }
}

fn set_status(s: &str) {
    *STATUS.lock().unwrap() = s.to_string();
}

/// The app token, when the connection should be up now.
fn wanted(config: &ConfigHandle) -> Option<String> {
    let cfg = config.get();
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

/// The listener, for the life of the process, on the current tokio runtime:
/// reconnects with a growing backoff, never in a burst.
pub fn start(config: ConfigHandle, notify: Notify) {
    tokio::spawn(async move {
        let mut backoff = Duration::from_secs(5);
        loop {
            let Some(token) = wanted(&config) else {
                set_status("off");
                tokio::time::sleep(Duration::from_secs(20)).await;
                continue;
            };
            match session(&config, &notify, token).await {
                Ok(()) => backoff = Duration::from_secs(5),
                Err(e) => {
                    tracing::warn!("keepers: Slack: {}", e);
                    set_status(&format!("not connected: {e}"));
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(Duration::from_secs(300));
                }
            }
        }
    });
}

/// One connection, until Slack asks to reconnect or it is no longer wanted.
async fn session(config: &ConfigHandle, notify: &Notify, token: String) -> Result<(), String> {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let url =
        tokio::task::spawn_blocking(move || crate::infrastructure::slack::open_socket(&token))
            .await
            .map_err(|e| e.to_string())??;
    let (mut ws, _) = tokio_tungstenite::connect_async(url.as_str())
        .await
        .map_err(|e| e.to_string())?;
    set_status("connected");
    loop {
        let frame = match tokio::time::timeout(Duration::from_secs(20), ws.next()).await {
            Err(_) => {
                if wanted(config).is_none() {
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
                    if on_message(config, &ev) {
                        notify();
                    }
                }
            }
            _ => {}
        }
    }
}

/// A Slack message: the keeper whose id it opens with gets it as a call,
/// if its Slack wake takes the sender and the channel. Whether one did.
fn on_message(config: &ConfigHandle, ev: &ingress::SlackEvent) -> bool {
    let limit = config.get().keepers.daily_calls;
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
                let call = raise(&root, &k, call, limit);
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
        return true;
    }
    false
}
