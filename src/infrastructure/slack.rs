//! Slack's Web API for keepers, over `secure_post` (hardened curl, token in a
//! 0600 curl config, never argv): the Socket Mode address and replies. The
//! socket itself is the GUI's (`gui/src-tauri/src/keepers.rs`); payloads are
//! the pure `application::keeper_ingress`. Contract: `docs/keepers.md` → Slack.

use crate::application::keeper_ingress as ingress;
use crate::infrastructure::secure_post;

const API: &str = "https://slack.com/api";

fn checked(token: &str, prefix: &str, what: &str) -> Result<String, String> {
    let token = token.trim();
    if token.is_empty() {
        return Err(format!("Slack {what} not configured"));
    }
    if !token.starts_with(prefix) || token.contains('"') || token.chars().any(char::is_control) {
        return Err(format!("the Slack {what} should start with {prefix}"));
    }
    Ok(token.to_string())
}

fn call(method: &str, token: &str, body: &str) -> Result<serde_json::Value, String> {
    let tmp_body = secure_post::private_temp("slack", "json");
    let tmp_auth = secure_post::private_temp("slack", "curl");
    let result = secure_post::write_private(&tmp_body, body)
        .and_then(|_| {
            secure_post::write_private(
                &tmp_auth,
                &format!("header = \"Authorization: Bearer {token}\"\n"),
            )
        })
        .and_then(|_| {
            secure_post::post_json(&format!("{API}/{method}"), &tmp_body, &tmp_auth, "Slack")
        });
    let _ = std::fs::remove_file(&tmp_body);
    let _ = std::fs::remove_file(&tmp_auth);
    ingress::slack_ok(&result?)
}

/// A fresh Socket Mode address (`apps.connections.open`, app-level token
/// `xapp-…`). Blocking.
pub fn open_socket(app_token: &str) -> Result<String, String> {
    let token = checked(app_token, "xapp-", "app token")?;
    let v = call("apps.connections.open", &token, "{}")?;
    ingress::socket_url(&v.to_string())
}

/// Post `text` to `channel`, in `thread` when one is given (bot token
/// `xoxb-…`). Blocking.
pub fn post_message(
    bot_token: &str,
    channel: &str,
    thread: &str,
    text: &str,
) -> Result<(), String> {
    let token = checked(bot_token, "xoxb-", "bot token")?;
    if !crate::application::keeper::valid_slack_id(channel) {
        return Err(format!("'{channel}' is not a Slack channel id"));
    }
    call(
        "chat.postMessage",
        &token,
        &ingress::post_message_payload(channel, thread, text),
    )
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_checked_before_any_call() {
        assert!(open_socket("").is_err());
        assert!(open_socket("xoxb-wrong-kind")
            .unwrap_err()
            .contains("xapp-"));
        assert!(post_message("xoxb-a\"b", "C1", "", "x").is_err());
        assert!(post_message("xoxb-ok", "#general", "", "x")
            .unwrap_err()
            .contains("channel id"));
    }
}
