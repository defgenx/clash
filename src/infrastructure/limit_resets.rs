//! When a usage limit whose error gave no reset time ends, asked of the
//! provider (`docs/sessions.md` → *Usage limits*). OpenRouter alone answers
//! that, for the key the agent CLI itself holds.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::application::usage_limit::openrouter_reset;
use crate::domain::entities::{AgentKind, Session};
use crate::infrastructure::clock::now_ms;
use crate::infrastructure::secure_post;

const PROVIDER: &str = "openrouter";

/// A key whose workspace is bound to the EU region may be refused by the first.
const KEY_URLS: [&str; 2] = [
    "https://openrouter.ai/api/v1/key",
    "https://eu.openrouter.ai/api/v1/key",
];

/// A question that failed (offline) is asked again after this.
const ASK_AGAIN: Duration = Duration::from_secs(300);

/// The longest window a budget has is a month: an older limit is over.
const TOO_OLD_MS: i64 = 31 * 86_400_000;

/// What is known of one limit, by its session and when it was hit.
enum Reset {
    /// Asked then, and not answered yet.
    Asked(Instant),
    /// Epoch ms; 0 when it has none.
    Known(i64),
}

static RESETS: LazyLock<Mutex<HashMap<(String, i64), Reset>>> = LazyLock::new(Mutex::default);

/// Give each OpenRouter limit of `sessions` its reset time once it is known,
/// asking on a thread of its own: a refresh never waits for the network.
pub fn fill(kind: AgentKind, home: &Path, sessions: &mut [Session]) {
    for session in sessions {
        let Some(limit) = session.limit.as_mut() else {
            continue;
        };
        if limit.resets_at > 0 || limit.provider != PROVIDER || now_ms() - limit.at > TOO_OLD_MS {
            continue;
        }
        let hit = (session.id.clone(), limit.at);
        let mut resets = RESETS.lock().unwrap_or_else(|e| e.into_inner());
        match resets.get(&hit) {
            Some(Reset::Known(at)) => limit.resets_at = *at,
            Some(Reset::Asked(since)) if since.elapsed() < ASK_AGAIN => {}
            _ => {
                resets.insert(hit.clone(), Reset::Asked(Instant::now()));
                let home = home.to_path_buf();
                std::thread::spawn(move || ask(kind, home, hit));
            }
        }
    }
}

fn ask(kind: AgentKind, home: PathBuf, hit: (String, i64)) {
    let key = crate::infrastructure::harness::of(kind).provider_key(&home, PROVIDER);
    let reset = match key.map(|key| get_key(&key)) {
        Some(Ok(answer)) => openrouter_reset(&answer).unwrap_or(0),
        Some(Err(e)) => {
            tracing::warn!("OpenRouter: limit reset not read: {e}");
            return;
        }
        None => 0,
    };
    let mut resets = RESETS.lock().unwrap_or_else(|e| e.into_inner());
    resets.insert(hit, Reset::Known(reset));
}

fn get_key(key: &str) -> Result<serde_json::Value, String> {
    let auth_file = secure_post::private_temp(PROVIDER, "curl");
    let header = secure_post::curl_config_string(&format!("Authorization: Bearer {key}"));
    let answer =
        secure_post::write_private(&auth_file, &format!("header = {header}\n")).and_then(|()| {
            let get = |url| secure_post::get_json(url, &auth_file, "OpenRouter");
            get(KEY_URLS[0]).or_else(|_| get(KEY_URLS[1]))
        });
    let _ = std::fs::remove_file(&auth_file);
    serde_json::from_str(&answer?).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::entities::UsageLimit;

    fn limited(id: &str, provider: &str, at: i64) -> Session {
        Session {
            id: id.into(),
            limit: Some(UsageLimit {
                message: "Key limit exceeded".into(),
                at,
                provider: provider.into(),
                ..UsageLimit::default()
            }),
            ..Session::default()
        }
    }

    fn asked(id: &str) -> bool {
        RESETS.lock().unwrap().keys().any(|(asked, _)| asked == id)
    }

    /// No key in the home: nothing leaves the machine.
    #[test]
    fn only_a_recent_openrouter_limit_is_asked_about() {
        let home = tempfile::TempDir::new().unwrap();
        let now = now_ms();
        let mut rows = [
            limited("reset-other", "anthropic", now),
            limited("reset-old", PROVIDER, now - TOO_OLD_MS - 1),
            limited("reset-new", PROVIDER, now),
        ];
        fill(AgentKind::Hermes, home.path(), &mut rows);
        assert!(!asked("reset-other") && !asked("reset-old") && asked("reset-new"));
    }

    #[test]
    fn a_known_reset_is_given_to_its_own_limit_only() {
        let at = now_ms();
        let hit = ("reset-known".to_string(), at);
        RESETS.lock().unwrap().insert(hit, Reset::Known(at + 5));
        let home = tempfile::TempDir::new().unwrap();
        let mut rows = [
            limited("reset-known", PROVIDER, at),
            limited("reset-known", PROVIDER, at - 1),
        ];
        fill(AgentKind::Hermes, home.path(), &mut rows);
        let resets = rows.map(|r| r.limit.unwrap().resets_at);
        assert_eq!(resets, [at + 5, 0]);
    }
}
