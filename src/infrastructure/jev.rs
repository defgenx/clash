//! Jev's transport: one hardened HTTPS POST to the Decisions endpoint
//! (`secure_post`: curl, a hard timeout, the key in a 0600 curl config file,
//! never argv). Blocking — the GUI runs it on the blocking pool. What is
//! asked and what an answer means is `application::jev`.

use crate::application::jev::{self, Ask, JevSettings};
use crate::domain::workflow::{JevAnswer, JevCache};
use std::collections::BTreeMap;

/// The key requests carry: `jev.api_key`, else the provider's usual
/// environment variable. A key that could break out of the curl config line
/// is refused rather than written there.
pub fn api_key(configured: &str, provider: &str) -> Result<String, String> {
    let from_env = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
    let key = match configured.trim() {
        "" if provider == "openrouter" => {
            from_env("OPENROUTER_API_KEY").or_else(|| from_env("JEV_API_KEY"))
        }
        "" => from_env("JEV_API_KEY"),
        k => Some(k.to_string()),
    }
    .ok_or("No Jev API key: set it in Settings → Workflows → Jev, or OPENROUTER_API_KEY")?;
    let key = key.trim().to_string();
    if key.chars().any(|c| c == '"' || c == '\\' || c.is_control()) {
        return Err("The Jev API key contains characters a key never has".into());
    }
    Ok(key)
}

/// Ask `asks` about `state` and return the answers by question name.
pub fn ask(
    s: &JevSettings,
    key: &str,
    state: &serde_json::Value,
    asks: &[Ask],
) -> Result<BTreeMap<String, JevAnswer>, String> {
    let url = jev::endpoint(s)?;
    let body = jev::request_body(&s.model, state, asks);
    let tag = uuid::Uuid::now_v7();
    let tmp = std::env::temp_dir();
    let body_file = tmp.join(format!("clash-jev-{tag}.json"));
    let auth_file = tmp.join(format!("clash-jev-{tag}.curl"));
    let result = (|| {
        crate::infrastructure::secure_post::write_private(&body_file, &body.to_string())?;
        crate::infrastructure::secure_post::write_private(
            &auth_file,
            &format!("header = \"Authorization: Bearer {key}\"\n"),
        )?;
        let out =
            crate::infrastructure::secure_post::post_json(&url, &body_file, &auth_file, "Jev")?;
        jev::parse_answers(&out)
    })();
    let _ = std::fs::remove_file(&body_file);
    let _ = std::fs::remove_file(&auth_file);
    result
}

/// Ask what `cache` cannot answer and fold the answers in. `Ok(false)` when
/// there was nothing to ask.
pub fn refresh(
    s: &JevSettings,
    key: &str,
    state: &serde_json::Value,
    asks: &[Ask],
    cache: &mut JevCache,
    now: i64,
) -> Result<bool, String> {
    if asks.is_empty() {
        return Ok(false);
    }
    let answers = ask(s, key, state, asks)?;
    jev::record(cache, asks, &answers, &s.model, now);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real curl request against a stand-in endpoint: the key rides the
    /// Authorization header, the body names the model and every question,
    /// and the answers come back by question name.
    #[test]
    fn a_request_reaches_the_endpoint_with_its_key_and_reads_the_answers() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut req = Vec::new();
            let mut buf = [0u8; 8192];
            // Headers, then the body Content-Length announces.
            loop {
                let n = conn.read(&mut buf).unwrap();
                req.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&req).to_string();
                if let Some(head_end) = text.find("\r\n\r\n") {
                    let len: usize = text
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse().unwrap())
                        })
                        .unwrap_or(0);
                    if req.len() >= head_end + 4 + len {
                        break;
                    }
                }
            }
            let body = r#"{"answers":{"apply_diff_1":{"type":"noul","noul":0.03}}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            conn.write_all(resp.as_bytes()).unwrap();
            String::from_utf8_lossy(&req).to_string()
        });
        let s = JevSettings {
            enabled: true,
            provider: "custom".into(),
            model: "typesafe/jev-1.14".into(),
            base_url: format!("http://127.0.0.1:{port}/api/alpha/decisions"),
            threshold: 0.9,
            next_step: false,
            apply_veto: true,
            decisions: false,
            review_depth: false,
        };
        let asks = jev::apply_asks(&s, &JevCache::default(), &["diff:1".into()]);
        let answers = ask(
            &s,
            "sk-test-123",
            &serde_json::json!({ "item": "x" }),
            &asks,
        )
        .unwrap();
        assert_eq!(answers["apply_diff_1"].noul, Some(0.03));
        let req = server.join().unwrap();
        assert!(req.starts_with("POST /api/alpha/decisions"), "{req}");
        assert!(req.contains("Authorization: Bearer sk-test-123"), "{req}");
        assert!(req.contains(r#""model":"typesafe/jev-1.14""#), "{req}");
        assert!(req.contains(r#""apply_diff_1""#), "{req}");
    }

    #[test]
    fn a_configured_key_wins_and_a_hostile_one_is_refused() {
        assert_eq!(api_key(" sk-or-1 ", "openrouter").unwrap(), "sk-or-1");
        assert!(api_key("sk\"\nheader = x", "openrouter").is_err());
        assert!(api_key("a\\b", "custom").is_err());
    }
}
