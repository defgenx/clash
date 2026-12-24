//! Web Push, pure: which status change is worth a phone notification and its
//! words, the payload encryption (RFC 8291, `aes128gcm`), the VAPID
//! authorization (RFC 8292), and the push services a subscription may name.
//! Keys, subscriptions and the POST are the GUI's (`gui/src-tauri/src/push.rs`).
//! Contract: `docs/remote.md` → *Notifications*.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes128Gcm, Nonce};
use base64::Engine;
use hkdf::Hkdf;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::PublicKey;
pub use p256::SecretKey;
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use crate::domain::activity::{Outcome as RunOutcome, RunResult};
use crate::domain::entities::SessionStatus;

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// The push services clash posts to: an endpoint anywhere else is refused,
/// so a device's token cannot make clash POST to an address of its choice.
const PUSH_HOSTS: &[&str] = &[
    "push.apple.com",
    "fcm.googleapis.com",
    "push.services.mozilla.com",
    "notify.windows.com",
];

/// The record size announced in the header; one record carries the payload.
const RECORD_SIZE: u32 = 4096;
/// Clips that keep a payload well inside one record.
const TITLE_MAX: usize = 120;
const BODY_MAX: usize = 600;
/// How long a VAPID token is good for (RFC 8292 caps it at 24 h).
const VAPID_TTL_SECS: i64 = 12 * 3600;
/// Who runs this sender, for the push service (RFC 8292 `sub`).
pub const CONTACT: &str = "https://github.com/defgenx/clash";

/// One device's subscription, as its browser gave it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Subscription {
    pub endpoint: String,
    /// The browser's P-256 key, uncompressed, base64url.
    pub p256dh: String,
    /// Its 16-byte auth secret, base64url.
    pub auth: String,
    /// When the device subscribed (epoch ms).
    pub since: i64,
}

/// What a notification says, and where a tap on it opens the phone page.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Notice {
    pub title: String,
    pub body: String,
    /// A later notice with the same tag replaces the earlier one.
    pub tag: String,
    pub url: String,
}

/// Whether `endpoint` is an https address of a known push service.
pub fn endpoint_allowed(endpoint: &str) -> bool {
    if endpoint.len() > 2048 || endpoint.chars().any(|c| c.is_control() || c == ' ') {
        return false;
    }
    let Some(rest) = endpoint.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || host.contains('@') || host.contains(':') {
        return false;
    }
    let host = host.to_ascii_lowercase();
    PUSH_HOSTS
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")))
}

/// The subscription a device sent, checked: a known push service, a P-256
/// key that is a point of the curve, a 16-byte auth secret.
pub fn subscription(
    endpoint: &str,
    p256dh: &str,
    auth: &str,
    now: i64,
) -> Result<Subscription, String> {
    if !endpoint_allowed(endpoint) {
        return Err("not a push service clash knows".into());
    }
    let key = B64
        .decode(p256dh.trim_end_matches('='))
        .map_err(|_| "the key is not base64url")?;
    PublicKey::from_sec1_bytes(&key).map_err(|_| "the key is not a P-256 point")?;
    let secret = B64
        .decode(auth.trim_end_matches('='))
        .map_err(|_| "the auth secret is not base64url")?;
    if secret.len() != 16 {
        return Err("the auth secret is not 16 bytes".into());
    }
    Ok(Subscription {
        endpoint: endpoint.to_string(),
        p256dh: B64.encode(key),
        auth: B64.encode(secret),
        since: now,
    })
}

/// The notice for a session that just reached `status`, if it is worth one:
/// a question or approval waiting, an error, or a turn of yours that ended.
/// `quiet`: its turns' ends reach you another way (a keeper's and the sessions
/// it started, through [`keeper_notice`]; a workflow agent handing its item
/// back, through [`item_notice`]), so only its questions and errors notify.
pub fn session_notice(id: &str, name: &str, status: &SessionStatus, quiet: bool) -> Option<Notice> {
    let body = match status {
        SessionStatus::Prompting => "is waiting for your answer",
        SessionStatus::Errored => "stopped with an error",
        SessionStatus::Waiting if !quiet => "finished its turn",
        _ => return None,
    };
    Some(Notice {
        title: clip(name, TITLE_MAX),
        body: body.to_string(),
        tag: format!("session:{id}"),
        url: format!("/remote/#open={id}"),
    })
}

/// The notice a device's *Send a test* asks for.
pub fn test_notice(host: &str) -> Notice {
    Notice {
        title: clip(&format!("clash on {host}"), TITLE_MAX),
        body: "Notifications work. You'll hear from clash when a session needs you.".into(),
        tag: "test".into(),
        url: "/remote/".into(),
    }
}

/// The notice for a keeper whose latest run left results that need you: what
/// the first one is about, or how many. A tap opens the keeper on them.
pub fn keeper_notice(id: &str, name: &str, run: &RunOutcome) -> Option<Notice> {
    let needs: Vec<&RunResult> = run
        .results
        .iter()
        .filter(|r| matches!(r.outcome.as_str(), "attention" | "failed"))
        .collect();
    let body = match needs.as_slice() {
        [] => return None,
        [r] => {
            let thing = [&r.reference, &r.title, &r.kind]
                .into_iter()
                .find(|t| !t.is_empty())?;
            let said = if r.summary.is_empty() {
                String::new()
            } else {
                format!(": {}", r.summary)
            };
            format!("needs you on {thing}{said}")
        }
        more => format!("{} results need you", more.len()),
    };
    Some(Notice {
        title: clip(name, TITLE_MAX),
        body: clip(&body, BODY_MAX),
        tag: format!("keeper:{id}"),
        url: format!("/remote/#keeper={}", in_hash(id)),
    })
}

/// The notice for a workflow item an agent handed back: `what` is waiting.
pub fn item_notice(project: &str, slug: &str, title: &str, what: &str) -> Notice {
    let (p, s) = (in_hash(project), in_hash(slug));
    Notice {
        title: clip(title, TITLE_MAX),
        body: what.to_string(),
        tag: clip(&format!("item:{project}/{slug}"), TITLE_MAX),
        url: format!("/remote/#item={p}/{s}"),
    }
}

/// The notice for a day whose usage passed the amount you set (`spent` and
/// `amount` in dollars at list prices). A tap opens the usage.
pub fn spending_notice(spent: f64, amount: u32) -> Notice {
    Notice {
        title: format!("Today's usage passed ${amount}"),
        body: format!(
            "{} so far, at list prices. Nothing was stopped.",
            crate::application::usage::money(spent)
        ),
        tag: "spending".into(),
        url: "/remote/#tab=insights".into(),
    }
}

/// `s` percent-encoded for the page's hash (`remote-model.js` `openFromHash`).
fn in_hash(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A notice as the service worker reads it, clipped to fit one record.
pub fn payload(notice: &Notice) -> Vec<u8> {
    let n = Notice {
        title: clip(&notice.title, TITLE_MAX),
        body: clip(&notice.body, BODY_MAX),
        ..notice.clone()
    };
    serde_json::to_vec(&n).unwrap_or_default()
}

fn clip(s: &str, max: usize) -> String {
    let clean: String = s.chars().filter(|c| !c.is_control()).collect();
    if clean.chars().count() <= max {
        return clean;
    }
    let mut out: String = clean.chars().take(max - 1).collect();
    out.push('…');
    out
}

/// A key's public half, uncompressed and base64url: the page's
/// `applicationServerKey` and the `k=` of the authorization.
pub fn public_key(key: &SecretKey) -> String {
    B64.encode(key.public_key().to_encoded_point(false).as_bytes())
}

/// A key from its stored form (base64url of the 32-byte scalar).
pub fn key_from(stored: &str) -> Option<SecretKey> {
    let raw = B64.decode(stored.trim()).ok()?;
    SecretKey::from_slice(&raw).ok()
}

/// A key's stored form.
pub fn key_to(key: &SecretKey) -> String {
    B64.encode(key.to_bytes())
}

/// The scheme and host of an endpoint: the token's audience.
fn audience(endpoint: &str) -> String {
    let rest = endpoint.strip_prefix("https://").unwrap_or(endpoint);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    format!("https://{host}")
}

/// The `Authorization` header for one POST to `endpoint` (RFC 8292).
pub fn vapid_authorization(endpoint: &str, key: &SecretKey, now_secs: i64) -> String {
    let header = B64.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
    let claims = serde_json::json!({
        "aud": audience(endpoint),
        "exp": now_secs + VAPID_TTL_SECS,
        "sub": CONTACT,
    });
    let claims = B64.encode(claims.to_string());
    let signing = format!("{header}.{claims}");
    let sig: Signature = SigningKey::from(key).sign(signing.as_bytes());
    let jwt = format!("{signing}.{}", B64.encode(sig.to_bytes()));
    format!("vapid t={jwt}, k={}", public_key(key))
}

/// Encrypt `plain` for one subscription (RFC 8291). `local` is a fresh key
/// and `salt` 16 fresh random bytes per message; the caller makes both.
pub fn encrypt(
    plain: &[u8],
    sub: &Subscription,
    local: &SecretKey,
    salt: &[u8; 16],
) -> Result<Vec<u8>, String> {
    let ua_raw = B64
        .decode(&sub.p256dh)
        .map_err(|_| "bad subscription key")?;
    let ua = PublicKey::from_sec1_bytes(&ua_raw).map_err(|_| "bad subscription key")?;
    let auth = B64.decode(&sub.auth).map_err(|_| "bad auth secret")?;
    let as_public = local.public_key().to_encoded_point(false);
    let shared = p256::ecdh::diffie_hellman(local.to_nonzero_scalar(), ua.as_affine());

    let mut key_info = b"WebPush: info\0".to_vec();
    key_info.extend_from_slice(&ua_raw);
    key_info.extend_from_slice(as_public.as_bytes());
    let mut ikm = [0u8; 32];
    Hkdf::<Sha256>::new(Some(&auth), shared.raw_secret_bytes())
        .expand(&key_info, &mut ikm)
        .map_err(|_| "hkdf")?;

    let prk = Hkdf::<Sha256>::new(Some(salt), &ikm);
    let mut cek = [0u8; 16];
    let mut nonce = [0u8; 12];
    prk.expand(b"Content-Encoding: aes128gcm\0", &mut cek)
        .map_err(|_| "hkdf")?;
    prk.expand(b"Content-Encoding: nonce\0", &mut nonce)
        .map_err(|_| "hkdf")?;

    // One record: the payload, then the last-record delimiter.
    let mut record = plain.to_vec();
    record.push(2);
    let sealed = Aes128Gcm::new_from_slice(&cek)
        .map_err(|_| "aes")?
        .encrypt(Nonce::from_slice(&nonce), record.as_slice())
        .map_err(|_| "aes")?;
    if sealed.len() + 86 > RECORD_SIZE as usize {
        return Err("the notification is too long".into());
    }

    let mut out = Vec::with_capacity(86 + sealed.len());
    out.extend_from_slice(salt);
    out.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    out.push(as_public.as_bytes().len() as u8);
    out.extend_from_slice(as_public.as_bytes());
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// What a push service's answer means for the subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    /// The subscription is gone (unsubscribed, expired): drop it.
    Gone,
    Failed,
}

pub fn outcome(http_status: u16) -> Outcome {
    match http_status {
        200..=299 => Outcome::Sent,
        404 | 410 => Outcome::Gone,
        _ => Outcome::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(s: &str) -> Vec<u8> {
        B64.decode(s).unwrap()
    }

    // RFC 8291, Appendix A.
    const AS_PRIVATE: &str = "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw";
    const UA_PUBLIC: &str =
        "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const UA_PRIVATE: &str = "q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94";
    const SALT: &str = "DGv6ra1nlYgDCS1FRnbzlw";
    const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";
    const PLAIN: &str = "When I grow up, I want to be a watermelon";
    const SENT: &str = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN";

    fn rfc_sub() -> Subscription {
        Subscription {
            endpoint: "https://web.push.apple.com/x".into(),
            p256dh: UA_PUBLIC.into(),
            auth: AUTH.into(),
            since: 0,
        }
    }

    #[test]
    fn encryption_matches_rfc_8291_appendix_a() {
        let local = key_from(AS_PRIVATE).unwrap();
        let salt: [u8; 16] = b64(SALT).try_into().unwrap();
        let body = encrypt(PLAIN.as_bytes(), &rfc_sub(), &local, &salt).unwrap();
        assert_eq!(B64.encode(body), SENT);
    }

    /// The browser's side of RFC 8291, to read back what `encrypt` sealed.
    fn decrypt(body: &[u8], ua_private: &SecretKey, auth: &[u8]) -> Vec<u8> {
        let salt = &body[..16];
        let idlen = body[20] as usize;
        let as_public = PublicKey::from_sec1_bytes(&body[21..21 + idlen]).unwrap();
        let shared =
            p256::ecdh::diffie_hellman(ua_private.to_nonzero_scalar(), as_public.as_affine());
        let mut key_info = b"WebPush: info\0".to_vec();
        key_info.extend_from_slice(ua_private.public_key().to_encoded_point(false).as_bytes());
        key_info.extend_from_slice(&body[21..21 + idlen]);
        let mut ikm = [0u8; 32];
        Hkdf::<Sha256>::new(Some(auth), shared.raw_secret_bytes())
            .expand(&key_info, &mut ikm)
            .unwrap();
        let prk = Hkdf::<Sha256>::new(Some(salt), &ikm);
        let (mut cek, mut nonce) = ([0u8; 16], [0u8; 12]);
        prk.expand(b"Content-Encoding: aes128gcm\0", &mut cek)
            .unwrap();
        prk.expand(b"Content-Encoding: nonce\0", &mut nonce)
            .unwrap();
        let mut plain = Aes128Gcm::new_from_slice(&cek)
            .unwrap()
            .decrypt(Nonce::from_slice(&nonce), &body[21 + idlen..])
            .unwrap();
        assert_eq!(plain.pop(), Some(2), "the last record ends with 0x02");
        plain
    }

    #[test]
    fn a_browser_reads_what_was_sealed_for_it() {
        let local = SecretKey::random(&mut rand_core::OsRng);
        let salt = [7u8; 16];
        let notice =
            session_notice("abc", "api refactor", &SessionStatus::Prompting, false).unwrap();
        let body = encrypt(&payload(&notice), &rfc_sub(), &local, &salt).unwrap();
        let plain = decrypt(&body, &key_from(UA_PRIVATE).unwrap(), &b64(AUTH));
        let read: serde_json::Value = serde_json::from_slice(&plain).unwrap();
        assert_eq!(read["title"], "api refactor");
        assert_eq!(read["url"], "/remote/#open=abc");
    }

    #[test]
    fn the_authorization_is_an_es256_token_for_the_endpoint_origin() {
        use p256::ecdsa::signature::Verifier;
        let key = key_from(AS_PRIVATE).unwrap();
        let auth = vapid_authorization("https://web.push.apple.com/QF1/abc?x=1", &key, 1_000);
        let (t, k) = auth
            .strip_prefix("vapid t=")
            .unwrap()
            .split_once(", k=")
            .unwrap();
        assert_eq!(k, public_key(&key));
        let parts: Vec<&str> = t.split('.').collect();
        assert_eq!(parts.len(), 3);
        let claims: serde_json::Value = serde_json::from_slice(&b64(parts[1])).unwrap();
        assert_eq!(claims["aud"], "https://web.push.apple.com");
        assert_eq!(claims["exp"], 1_000 + VAPID_TTL_SECS);
        assert_eq!(claims["sub"], CONTACT);
        let sig = Signature::from_slice(&b64(parts[2])).unwrap();
        p256::ecdsa::VerifyingKey::from(key.public_key())
            .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
            .unwrap();
    }

    #[test]
    fn only_known_push_services_are_posted_to() {
        for ok in [
            "https://web.push.apple.com/QF1",
            "https://fcm.googleapis.com/fcm/send/x",
            "https://updates.push.services.mozilla.com/wpush/v2/x",
            "https://wns2-par02p.notify.windows.com/w/?token=x",
        ] {
            assert!(endpoint_allowed(ok), "{ok}");
        }
        for bad in [
            "http://web.push.apple.com/x",
            "https://evil.example/x",
            "https://push.apple.com.evil.example/x",
            "https://user@web.push.apple.com/x",
            "https://web.push.apple.com:8443/x",
            "https://notpush.apple.com/x",
            "https://web.push.apple.com/a b",
            "",
        ] {
            assert!(!endpoint_allowed(bad), "{bad}");
        }
    }

    #[test]
    fn a_subscription_is_checked_before_it_is_kept() {
        let ok = subscription("https://web.push.apple.com/x", UA_PUBLIC, AUTH, 5).unwrap();
        assert_eq!(ok.since, 5);
        assert!(subscription("https://evil.example/x", UA_PUBLIC, AUTH, 5).is_err());
        assert!(subscription("https://web.push.apple.com/x", "AAAA", AUTH, 5).is_err());
        assert!(subscription("https://web.push.apple.com/x", UA_PUBLIC, "AAAA", 5).is_err());
    }

    #[test]
    fn questions_and_errors_notify_and_keeper_turns_do_not() {
        let n = |s, k| session_notice("id", "name", &s, k).map(|n| n.body);
        assert_eq!(
            n(SessionStatus::Prompting, false).as_deref(),
            Some("is waiting for your answer")
        );
        assert_eq!(
            n(SessionStatus::Prompting, true).as_deref(),
            Some("is waiting for your answer")
        );
        assert_eq!(
            n(SessionStatus::Errored, true).as_deref(),
            Some("stopped with an error")
        );
        assert_eq!(
            n(SessionStatus::Waiting, false).as_deref(),
            Some("finished its turn")
        );
        assert_eq!(n(SessionStatus::Waiting, true), None);
        assert_eq!(n(SessionStatus::Thinking, false), None);
    }

    #[test]
    fn a_keeper_run_notifies_only_for_what_needs_you() {
        let result = |outcome: &str, reference: &str, summary: &str| RunResult {
            reference: reference.into(),
            outcome: outcome.into(),
            summary: summary.into(),
            ..Default::default()
        };
        let notice = |results: Vec<RunResult>| {
            let run = RunOutcome {
                results,
                ..Default::default()
            };
            keeper_notice("ci", "CI watcher", &run)
        };
        assert_eq!(notice(vec![]), None);
        assert_eq!(notice(vec![result("ok", "o/r#1", "")]), None);
        let one = notice(vec![
            result("ok", "o/r#1", ""),
            result("attention", "o/r#2", "2 findings"),
        ])
        .unwrap();
        assert_eq!(one.title, "CI watcher");
        assert_eq!(one.body, "needs you on o/r#2: 2 findings");
        assert_eq!(one.url, "/remote/#keeper=ci");
        let two = notice(vec![
            result("failed", "a", ""),
            result("attention", "b", ""),
        ]);
        assert_eq!(two.unwrap().body, "2 results need you");
    }

    #[test]
    fn an_item_notice_opens_the_item() {
        let n = item_notice("my app", "fix-é", "Fix it", "plan ready for review");
        assert_eq!(n.url, "/remote/#item=my%20app/fix-%C3%A9");
        assert_eq!((&*n.title, &*n.body), ("Fix it", "plan ready for review"));
    }

    #[test]
    fn a_long_name_is_clipped_and_control_bytes_dropped() {
        let n = session_notice(
            "id",
            &format!("a\u{1b}[31m{}", "x".repeat(300)),
            &SessionStatus::Errored,
            false,
        )
        .unwrap();
        assert!(!n.title.contains('\u{1b}'));
        assert_eq!(n.title.chars().count(), TITLE_MAX);
        assert!(n.title.ends_with('…'));
    }

    #[test]
    fn push_service_answers() {
        assert_eq!(outcome(201), Outcome::Sent);
        assert_eq!(outcome(410), Outcome::Gone);
        assert_eq!(outcome(404), Outcome::Gone);
        assert_eq!(outcome(429), Outcome::Failed);
    }

    #[test]
    fn keys_round_trip_through_their_stored_form() {
        let k = SecretKey::random(&mut rand_core::OsRng);
        assert_eq!(key_from(&key_to(&k)).unwrap(), k);
        assert!(key_from("nope").is_none());
    }
}
