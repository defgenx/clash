//! API keys the agent CLIs on this machine already hold, read so clash's own
//! requests (Jev, `limit_resets`) need no copy (`Runtime::provider_key`:
//! Hermes's `.env`, OMP's `agent.db`). Read only, never written, never handed to a child or
//! the webview. Order and fallbacks: `docs/workflows.md` → *Jev*.

use std::path::{Path, PathBuf};

use crate::application::harness;
use crate::domain::entities::AgentKind;

/// A `provider` key and the label of the agent CLI holding it, the first in
/// clash's order that does.
pub fn from_agents(
    homes: &[(AgentKind, PathBuf)],
    provider: &str,
) -> Option<(String, &'static str)> {
    homes.iter().find_map(|(kind, home)| {
        crate::infrastructure::harness::of(*kind)
            .provider_key(home, provider)
            .map(|k| (k, harness::of(*kind).label()))
    })
}

/// `NAME=value` from `<home>/.env`.
pub(crate) fn dotenv_key(home: &Path, name: &str) -> Option<String> {
    dotenv_value(&std::fs::read_to_string(home.join(".env")).ok()?, name)
}

/// One variable of a dotenv file: `NAME=value`, `export NAME=value`, quoted
/// or not, a trailing ` # comment` dropped from an unquoted value.
fn dotenv_value(text: &str, name: &str) -> Option<String> {
    text.lines().rev().find_map(|line| {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
        let (k, v) = line.split_once('=')?;
        if k.trim() != name {
            return None;
        }
        let v = v.trim();
        let v = match v.chars().next() {
            Some(q @ ('"' | '\'')) => v[1..].split(q).next().unwrap_or(""),
            _ => v.split(" #").next().unwrap_or("").trim(),
        };
        (!v.is_empty()).then(|| v.to_string())
    })
}

/// An enabled API-key credential for `provider` in OMP's `agent.db`
/// (`auth_credentials`: `provider`, `credential_type`, a JSON `data` holding
/// `key`). A schema this clash does not know reads as no key.
pub(crate) fn omp_key(agent_dir: &Path, provider: &str) -> Option<String> {
    let db = agent_dir.join("agent.db");
    if !db.is_file() {
        return None;
    }
    let wal = agent_dir.join("agent.db-wal").exists();
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
        | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
        | rusqlite::OpenFlags::SQLITE_OPEN_URI;
    let uri = crate::infrastructure::hermes::open_uri(&db, wal);
    let conn = rusqlite::Connection::open_with_flags(uri, flags).ok()?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(250));
    let rows = |sql: &str| -> Option<Vec<String>> {
        let mut stmt = conn.prepare(sql).ok()?;
        let rows = stmt.query_map([provider], |r| r.get::<_, String>(0)).ok()?;
        Some(rows.flatten().collect())
    };
    let base =
        "SELECT data FROM auth_credentials WHERE provider = ?1 AND credential_type = 'api_key'";
    let found = rows(&format!(
        "{base} AND disabled_cause IS NULL ORDER BY rowid DESC"
    ))
    .or_else(|| rows(&format!("{base} ORDER BY rowid DESC")))?;
    found.iter().find_map(|data| omp_credential_key(data))
}

/// The kind (`api_key`, `oauth`) of every enabled credential in OMP's
/// `agent.db`, by its id and by its provider (the newest wins). Nothing of
/// the credentials themselves is read.
pub(crate) fn omp_credential_kinds(
    agent_dir: &Path,
) -> (
    std::collections::HashMap<i64, String>,
    std::collections::HashMap<String, String>,
) {
    let mut out = (
        std::collections::HashMap::new(),
        std::collections::HashMap::new(),
    );
    let db = agent_dir.join("agent.db");
    if !db.is_file() {
        return out;
    }
    let wal = agent_dir.join("agent.db-wal").exists();
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
        | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
        | rusqlite::OpenFlags::SQLITE_OPEN_URI;
    let uri = crate::infrastructure::hermes::open_uri(&db, wal);
    let Ok(conn) = rusqlite::Connection::open_with_flags(uri, flags) else {
        return out;
    };
    let _ = conn.busy_timeout(std::time::Duration::from_millis(250));
    let rows = conn
        .prepare("SELECT id, provider, credential_type FROM auth_credentials ORDER BY id")
        .and_then(|mut stmt| {
            stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map(|it| it.flatten().collect::<Vec<_>>())
        })
        .unwrap_or_default();
    for (id, provider, kind) in rows {
        out.0.insert(id, kind.clone());
        out.1.insert(provider, kind);
    }
    out
}

/// The key inside one OMP credential's `data`.
fn omp_credential_key(data: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(data).ok()?;
    ["key", "apiKey"]
        .iter()
        .find_map(|k| v[*k].as_str())
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dotenv_value_is_read_the_ways_hermes_writes_it() {
        let env = "# keys\nOPENAI_API_KEY=x\nOPENROUTER_API_KEY=sk-or-1\n";
        assert_eq!(
            dotenv_value(env, "OPENROUTER_API_KEY").as_deref(),
            Some("sk-or-1")
        );
        assert_eq!(
            dotenv_value(
                "export OPENROUTER_API_KEY=\"sk-or-2\"\n",
                "OPENROUTER_API_KEY"
            )
            .as_deref(),
            Some("sk-or-2")
        );
        assert_eq!(
            dotenv_value(
                "OPENROUTER_API_KEY='sk-or-3' # mine\n",
                "OPENROUTER_API_KEY"
            )
            .as_deref(),
            Some("sk-or-3")
        );
        assert_eq!(
            dotenv_value(
                "OPENROUTER_API_KEY = sk-or-4 # mine\n",
                "OPENROUTER_API_KEY"
            )
            .as_deref(),
            Some("sk-or-4")
        );
        assert_eq!(
            dotenv_value(
                "OPENROUTER_API_KEY=old\nOPENROUTER_API_KEY=new\n",
                "OPENROUTER_API_KEY"
            )
            .as_deref(),
            Some("new")
        );
        assert_eq!(
            dotenv_value("OPENROUTER_API_KEY=\n", "OPENROUTER_API_KEY"),
            None
        );
        assert_eq!(
            dotenv_value("MY_OPENROUTER_API_KEY=x\n", "OPENROUTER_API_KEY"),
            None
        );
    }

    #[test]
    fn hermes_keeps_its_keys_in_its_home() {
        let dir = tempfile::tempdir().unwrap();
        let homes = [
            (AgentKind::Claude, dir.path().join("claude")),
            (AgentKind::Hermes, dir.path().to_path_buf()),
        ];
        assert_eq!(from_agents(&homes, "openrouter"), None);
        std::fs::write(dir.path().join(".env"), "OPENROUTER_API_KEY=sk-or-h\n").unwrap();
        assert_eq!(
            from_agents(&homes, "openrouter"),
            Some(("sk-or-h".to_string(), "Hermes"))
        );
    }

    fn omp_db(dir: &Path, with_disabled: bool) -> rusqlite::Connection {
        let conn = rusqlite::Connection::open(dir.join("agent.db")).unwrap();
        let disabled = if with_disabled {
            ", disabled_cause TEXT"
        } else {
            ""
        };
        conn.execute_batch(&format!(
            "CREATE TABLE auth_credentials (id INTEGER PRIMARY KEY, provider TEXT, \
             credential_type TEXT, data TEXT{disabled});"
        ))
        .unwrap();
        conn
    }

    #[test]
    fn omp_gives_its_enabled_api_key_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(omp_key(dir.path(), "openrouter"), None, "no database");
        let conn = omp_db(dir.path(), true);
        let add = |p: &str, t: &str, d: &str, off: Option<&str>| {
            conn.execute(
                "INSERT INTO auth_credentials (provider, credential_type, data, disabled_cause) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![p, t, d, off],
            )
            .unwrap();
        };
        add("anthropic", "api_key", r#"{"key":"sk-ant"}"#, None);
        add("openrouter", "oauth", r#"{"access":"tok"}"#, None);
        assert_eq!(
            omp_key(dir.path(), "openrouter"),
            None,
            "only an api_key credential"
        );
        add("openrouter", "api_key", r#"{"key":"sk-or-old"}"#, None);
        add(
            "openrouter",
            "api_key",
            r#"{"key":"sk-or-off"}"#,
            Some("revoked"),
        );
        drop(conn);
        assert_eq!(
            omp_key(dir.path(), "openrouter").as_deref(),
            Some("sk-or-old")
        );
    }

    #[test]
    fn an_older_omp_schema_still_reads() {
        let dir = tempfile::tempdir().unwrap();
        let conn = omp_db(dir.path(), false);
        conn.execute(
            "INSERT INTO auth_credentials (provider, credential_type, data) VALUES ('openrouter', 'api_key', '{\"apiKey\":\"sk-or-v0\"}')",
            [],
        )
        .unwrap();
        drop(conn);
        assert_eq!(
            omp_key(dir.path(), "openrouter").as_deref(),
            Some("sk-or-v0")
        );
        std::fs::write(dir.path().join("agent.db"), b"not sqlite").unwrap();
        assert_eq!(
            omp_key(dir.path(), "openrouter"),
            None,
            "an unreadable file is no key"
        );
    }
}
