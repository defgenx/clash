//! Sign-ins for clash's embedded browser, from the browser you already use:
//! the cookies of a Chromium-family browser (Chrome, Brave, Edge, Arc,
//! Vivaldi, Chromium), decrypted with the key macOS keeps for it in your
//! Keychain — macOS asks you the first time. Pure parts (key, decryption,
//! times, default-browser lookup) are tested here; the IO is thin.
//! Contract: `docs/gui.md` → *Browser sign-ins*.

use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// A Chromium-family browser clash can read sign-ins from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Browser {
    pub label: &'static str,
    /// Its bundle id, lower case (as LaunchServices records the handler).
    bundle: &'static str,
    /// Its profiles' folder under `~/Library/Application Support`.
    dir: &'static str,
    /// The Keychain item holding its cookie key: service, account.
    service: &'static str,
    account: &'static str,
}

pub const BROWSERS: &[Browser] = &[
    Browser {
        label: "Google Chrome",
        bundle: "com.google.chrome",
        dir: "Google/Chrome",
        service: "Chrome Safe Storage",
        account: "Chrome",
    },
    Browser {
        label: "Brave",
        bundle: "com.brave.browser",
        dir: "BraveSoftware/Brave-Browser",
        service: "Brave Safe Storage",
        account: "Brave",
    },
    Browser {
        label: "Microsoft Edge",
        bundle: "com.microsoft.edgemac",
        dir: "Microsoft Edge",
        service: "Microsoft Edge Safe Storage",
        account: "Microsoft Edge",
    },
    Browser {
        label: "Arc",
        bundle: "company.thebrowser.browser",
        dir: "Arc/User Data",
        service: "Arc Safe Storage",
        account: "Arc",
    },
    Browser {
        label: "Vivaldi",
        bundle: "com.vivaldi.vivaldi",
        dir: "Vivaldi",
        service: "Vivaldi Safe Storage",
        account: "Vivaldi",
    },
    Browser {
        label: "Chromium",
        bundle: "org.chromium.chromium",
        dir: "Chromium",
        service: "Chromium Safe Storage",
        account: "Chromium",
    },
];

/// One cookie as clash's browser takes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Cookie {
    pub domain: String,
    pub name: String,
    pub value: String,
    pub path: String,
    /// Unix seconds; `None` for a session cookie.
    pub expires: Option<i64>,
    pub secure: bool,
    pub http_only: bool,
    /// `none` | `lax` | `strict` | empty (unspecified).
    pub same_site: String,
}

/// What an import read: the cookies, and how many could not be decrypted.
#[derive(Debug, Default)]
pub struct Read {
    pub cookies: Vec<Cookie>,
    pub undecryptable: usize,
}

// ── Pure ────────────────────────────────────────────────────────────

/// The browser LaunchServices opens `https` links with, from its handlers
/// (the secure plist as JSON). `None` when it is not one clash can read.
pub fn default_from_handlers(json: &str) -> Option<&'static Browser> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let handler = v
        .get("LSHandlers")?
        .as_array()?
        .iter()
        .find(|h| h.get("LSHandlerURLScheme").and_then(|s| s.as_str()) == Some("https"))?
        .get("LSHandlerRoleAll")?
        .as_str()?
        .to_ascii_lowercase();
    BROWSERS.iter().find(|b| b.bundle == handler)
}

/// The profile the browser used last (`Local State`), else `Default`.
pub fn last_profile(local_state: &str) -> String {
    serde_json::from_str::<serde_json::Value>(local_state)
        .ok()
        .and_then(|v| {
            v.pointer("/profile/last_used")
                .and_then(|s| s.as_str())
                .map(str::to_string)
        })
        .filter(|p| !p.is_empty() && !p.contains('/') && !p.contains(".."))
        .unwrap_or_else(|| "Default".into())
}

/// The cookie key from the Keychain password: PBKDF2-HMAC-SHA1, salt
/// `saltysalt`, 1003 rounds, 16 bytes — Chromium's on macOS.
pub fn derive_key(password: &str) -> [u8; 16] {
    let mut key = [0u8; 16];
    pbkdf2::pbkdf2_hmac::<sha1::Sha1>(password.as_bytes(), b"saltysalt", 1003, &mut key);
    key
}

/// A `v10` value decrypted (AES-128-CBC, an IV of 16 spaces). Since cookie
/// database version 24 the plaintext starts with SHA-256 of the cookie's
/// host, which is dropped. `None` when it is not a `v10` value or does not
/// decrypt.
pub fn decrypt(encrypted: &[u8], key: &[u8; 16], host: &str) -> Option<String> {
    let body = encrypted.strip_prefix(b"v10")?;
    let iv = [b' '; 16];
    let plain = cbc::Decryptor::<aes::Aes128>::new(key.into(), &iv.into())
        .decrypt_padded_vec_mut::<Pkcs7>(body)
        .ok()?;
    let digest = Sha256::digest(host.as_bytes());
    let value = if plain.len() >= 32 && plain[..32] == digest[..] {
        &plain[32..]
    } else {
        &plain[..]
    };
    String::from_utf8(value.to_vec()).ok()
}

/// Chromium's time (microseconds since 1601) as Unix seconds; 0 is "none".
pub fn unix_time(chrome_us: i64) -> Option<i64> {
    (chrome_us > 0).then(|| chrome_us / 1_000_000 - 11_644_473_600)
}

fn same_site(v: i64) -> &'static str {
    match v {
        0 => "none",
        1 => "lax",
        2 => "strict",
        _ => "",
    }
}

// ── IO ──────────────────────────────────────────────────────────────

/// The browser macOS opens web links with, when clash can read it.
pub fn default_browser() -> Option<&'static Browser> {
    let plist = dirs::home_dir()?
        .join("Library/Preferences/com.apple.LaunchServices/com.apple.launchservices.secure.plist");
    let out = std::process::Command::new("plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(&plist)
        .output()
        .ok()?;
    default_from_handlers(&String::from_utf8_lossy(&out.stdout))
}

fn profile_dir(b: &Browser) -> Option<PathBuf> {
    let root = dirs::home_dir()?
        .join("Library/Application Support")
        .join(b.dir);
    let state = std::fs::read_to_string(root.join("Local State")).unwrap_or_default();
    Some(root.join(last_profile(&state)))
}

/// The browser's cookies changed after `since` (Unix seconds; 0 = all) and
/// not expired at `now`. Asks the Keychain for the browser's key — macOS
/// shows its prompt the first time — and reads a copy of the cookie
/// database, since the browser holds it open.
pub fn read(b: &Browser, since: i64, now: i64) -> Result<Read, String> {
    let dir = profile_dir(b).ok_or("no home folder")?;
    let db = dir.join("Cookies");
    if !db.is_file() {
        return Err(format!(
            "{} has no cookies here ({})",
            b.label,
            db.display()
        ));
    }
    let out = std::process::Command::new("security")
        .args([
            "find-generic-password",
            "-w",
            "-s",
            b.service,
            "-a",
            b.account,
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "macOS did not give clash {}'s key (the Keychain prompt was refused or is missing)",
            b.label
        ));
    }
    let key = derive_key(String::from_utf8_lossy(&out.stdout).trim());
    let copy = std::env::temp_dir().join(format!("clash-signins-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&copy).map_err(|e| e.to_string())?;
    let result = copy_and_read(&db, &copy, &key, since, now);
    let _ = std::fs::remove_dir_all(&copy);
    result
}

fn copy_and_read(
    db: &Path,
    copy: &Path,
    key: &[u8; 16],
    since: i64,
    now: i64,
) -> Result<Read, String> {
    for suffix in ["", "-wal", "-journal"] {
        let from = PathBuf::from(format!("{}{suffix}", db.display()));
        if from.is_file() {
            std::fs::copy(&from, copy.join(format!("Cookies{suffix}")))
                .map_err(|e| e.to_string())?;
        }
    }
    let conn = rusqlite::Connection::open(copy.join("Cookies")).map_err(|e| e.to_string())?;
    let columns: Vec<String> = conn
        .prepare("PRAGMA table_info(cookies)")
        .and_then(|mut s| s.query_map([], |r| r.get::<_, String>(1))?.collect())
        .map_err(|e| e.to_string())?;
    let changed = if columns.iter().any(|c| c == "last_update_utc") {
        "MAX(creation_utc, last_update_utc)"
    } else {
        "creation_utc"
    };
    let sql = format!(
        "SELECT host_key, name, value, encrypted_value, path, expires_utc, is_secure, is_httponly, samesite, {changed} FROM cookies"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Vec<u8>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, i64>(8)?,
                r.get::<_, i64>(9)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut read = Read::default();
    for row in rows.flatten() {
        let (host, name, value, encrypted, path, expires, secure, http_only, site, changed_at) =
            row;
        let expires = unix_time(expires);
        if expires.is_some_and(|e| e <= now) || unix_time(changed_at).unwrap_or(0) < since {
            continue;
        }
        let value = if value.is_empty() && !encrypted.is_empty() {
            match decrypt(&encrypted, key, &host) {
                Some(v) => v,
                None => {
                    read.undecryptable += 1;
                    continue;
                }
            }
        } else {
            value
        };
        read.cookies.push(Cookie {
            domain: host,
            name,
            value,
            path: if path.is_empty() { "/".into() } else { path },
            expires,
            secure: secure != 0,
            http_only: http_only != 0,
            same_site: same_site(site).into(),
        });
    }
    Ok(read)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockEncryptMut;

    fn encrypt(plain: &[u8], key: &[u8; 16]) -> Vec<u8> {
        let iv = [b' '; 16];
        let mut out = b"v10".to_vec();
        out.extend(
            cbc::Encryptor::<aes::Aes128>::new(key.into(), &iv.into())
                .encrypt_padded_vec_mut::<Pkcs7>(plain),
        );
        out
    }

    #[test]
    fn a_value_decrypts_with_and_without_the_host_digest() {
        let key = derive_key("peanuts");
        assert_eq!(key, derive_key("peanuts"));
        assert_ne!(key, derive_key("other"));
        let old = encrypt(b"session=abc", &key);
        assert_eq!(
            decrypt(&old, &key, ".example.com").as_deref(),
            Some("session=abc")
        );
        let mut new = Sha256::digest(b".example.com").to_vec();
        new.extend(b"tok123");
        assert_eq!(
            decrypt(&encrypt(&new, &key), &key, ".example.com").as_deref(),
            Some("tok123")
        );
        assert_eq!(
            decrypt(&old, &derive_key("wrong"), ".example.com"),
            None,
            "a wrong key does not decrypt"
        );
        assert_eq!(decrypt(b"v11xxxx", &key, "h"), None, "only v10 is read");
    }

    #[test]
    fn chromium_times_and_the_default_browser() {
        assert_eq!(unix_time(0), None);
        assert_eq!(unix_time(13_000_000_000_000_000), Some(1_355_526_400));
        let handlers = r#"{"LSHandlers":[{"LSHandlerURLScheme":"mailto","LSHandlerRoleAll":"com.apple.mail"},
            {"LSHandlerURLScheme":"https","LSHandlerRoleAll":"com.google.Chrome"}]}"#;
        assert_eq!(
            default_from_handlers(handlers).map(|b| b.label),
            Some("Google Chrome")
        );
        let safari = r#"{"LSHandlers":[{"LSHandlerURLScheme":"https","LSHandlerRoleAll":"com.apple.safari"}]}"#;
        assert_eq!(
            default_from_handlers(safari),
            None,
            "Safari's cookies are not readable"
        );
        assert_eq!(default_from_handlers("not json"), None);
        assert_eq!(
            last_profile(r#"{"profile":{"last_used":"Profile 1"}}"#),
            "Profile 1"
        );
        assert_eq!(
            last_profile(r#"{"profile":{"last_used":"../x"}}"#),
            "Default"
        );
        assert_eq!(last_profile(""), "Default");
    }

    #[test]
    fn a_copy_of_the_database_is_read_changed_and_live_cookies_only() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let db = src.join("Cookies");
        let key = derive_key("pw");
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE cookies (creation_utc INTEGER, host_key TEXT, name TEXT, value TEXT, encrypted_value BLOB, path TEXT,
              expires_utc INTEGER, is_secure INTEGER, is_httponly INTEGER, samesite INTEGER, last_update_utc INTEGER);",
        )
        .unwrap();
        let us = |unix: i64| (unix + 11_644_473_600) * 1_000_000;
        let mut digest = Sha256::digest(b".github.com").to_vec();
        digest.extend(b"secret");
        // host, name, value, encrypted value, expires, changed
        type Row<'a> = (&'a str, &'a str, &'a str, Vec<u8>, i64, i64);
        let rows: Vec<Row> = vec![
            (
                ".github.com",
                "user_session",
                "",
                encrypt(&digest, &key),
                us(2_000),
                us(900),
            ),
            ("example.com", "plain", "visible", vec![], 0, us(950)),
            ("old.com", "expired", "x", vec![], us(500), us(900)),
            ("stale.com", "unchanged", "x", vec![], 0, us(100)),
            ("bad.com", "garbled", "", b"v10garbage".to_vec(), 0, us(900)),
        ];
        for (host, name, value, enc, expires, changed) in rows {
            conn.execute(
                "INSERT INTO cookies VALUES (?1, ?2, ?3, ?4, ?5, '/', ?6, 1, 1, 1, ?1)",
                rusqlite::params![changed, host, name, value, enc, expires],
            )
            .unwrap();
        }
        drop(conn);
        let copy = tmp.path().join("copy");
        std::fs::create_dir_all(&copy).unwrap();
        let read = copy_and_read(&db, &copy, &key, 800, 1_000).unwrap();
        let names: Vec<(&str, &str)> = read
            .cookies
            .iter()
            .map(|c| (c.name.as_str(), c.value.as_str()))
            .collect();
        assert_eq!(names, [("user_session", "secret"), ("plain", "visible")]);
        assert_eq!(read.undecryptable, 1);
        assert_eq!(read.cookies[0].expires, Some(2_000));
        assert_eq!(read.cookies[1].expires, None, "a session cookie");
        assert_eq!(
            (read.cookies[0].same_site.as_str(), read.cookies[0].secure),
            ("lax", true)
        );
    }
}
