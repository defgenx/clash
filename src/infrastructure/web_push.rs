//! One Web Push POST (`application::web_push` seals it). `curl` as in
//! `secure_post`: the endpoint and the VAPID token ride a 0600 config file and
//! the sealed body a file, never argv.

use std::process::{Command, Stdio};

use p256::SecretKey;

use crate::application::web_push::{self as push, Notice, Outcome, Subscription};
use crate::infrastructure::secure_post::{private_temp, write_private, write_private_bytes};

/// Seconds a push service keeps an undelivered notice: a question an hour
/// old has usually been answered at the desk.
const TTL_SECS: u32 = 3600;
const SEND_TIMEOUT_SECS: u32 = 10;

/// A fresh P-256 key.
pub fn new_key() -> SecretKey {
    SecretKey::random(&mut rand_core::OsRng)
}

/// Seal `notice` for `sub` and post it. `Gone` means the subscription is
/// dead and should be dropped.
pub fn send(
    sub: &Subscription,
    vapid: &SecretKey,
    notice: &Notice,
    now_secs: i64,
) -> Result<Outcome, String> {
    let local = new_key();
    let mut salt = [0u8; 16];
    rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut salt);
    let body = push::encrypt(&push::payload(notice), sub, &local, &salt)?;

    let quote = crate::infrastructure::secure_post::curl_config_string;
    let config = format!(
        "url = {}\nheader = {}\n",
        quote(&sub.endpoint),
        quote(&format!(
            "Authorization: {}",
            push::vapid_authorization(&sub.endpoint, vapid, now_secs)
        )),
    );
    let body_file = private_temp("push", "bin");
    let config_file = private_temp("push", "curl");
    let run = || -> Result<Outcome, String> {
        write_private_bytes(&body_file, &body)?;
        write_private(&config_file, &config)?;
        let out = Command::new("curl")
            .args(["-sS", "-o", "/dev/null", "-w", "%{http_code}", "--max-time"])
            .arg(SEND_TIMEOUT_SECS.to_string())
            .arg("-K")
            .arg(&config_file)
            .args(["-X", "POST"])
            .args(["-H", "Content-Type: application/octet-stream"])
            .args(["-H", "Content-Encoding: aes128gcm"])
            .args(["-H", "Urgency: high"])
            .arg("-H")
            .arg(format!("TTL: {TTL_SECS}"))
            .arg("--data-binary")
            .arg(format!("@{}", body_file.display()))
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("could not run curl: {e}"))?;
        let code: u16 = String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse()
            .unwrap_or(0);
        if code == 0 {
            let why: String = String::from_utf8_lossy(&out.stderr)
                .chars()
                .take(200)
                .collect();
            return Err(format!("push: no answer ({})", why.trim()));
        }
        Ok(push::outcome(code))
    };
    let result = run();
    let _ = std::fs::remove_file(&body_file);
    let _ = std::fs::remove_file(&config_file);
    result
}
