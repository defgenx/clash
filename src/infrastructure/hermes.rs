//! Hermes Agent (`hermes`) sessions — pure parsers + thin IO over its store.
//!
//! Hermes keeps sessions in SQLite (`<hermes home>/state.db`), owned by its
//! background gateway; clash only ever opens it read-only. Hermes mints its own
//! ids, so clash names each session it spawns by **title** instead:
//! `hermes chat -c clash:<clash-id> --create-if-missing` creates it the first
//! time and resumes it (following compression to the live tip) every time
//! after. A compression rotates a conversation onto a new row whose parent
//! ended with `end_reason = 'compression'`; one conversation is one listed row.
//! Contract: `docs/hooks.md` → *Hermes sessions*.

use std::path::{Path, PathBuf};

use crate::application::conversation_search::{title_of, Found, Query, SearchReport};
pub use crate::application::harness::hermes::{
    clash_id_of_title, MessageRow, SubagentRow, TITLE_PREFIX,
};
use crate::domain::entities::AgentKind;
use crate::infrastructure::fs::backend::encode_project_dir;

/// Name of the status plugin clash installs into `<hermes home>/plugins/`.
pub const PLUGIN_NAME: &str = "clash-status";

/// The Hermes home: `$HERMES_HOME`, else `~/.hermes`.
pub fn default_home() -> PathBuf {
    std::env::var_os("HERMES_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".hermes")))
        .unwrap_or_else(|| PathBuf::from(".hermes"))
}

pub fn state_db(home: &Path) -> PathBuf {
    home.join("state.db")
}

/// Where clash's skills live in Hermes: the `clash` category folder
/// (`Runtime::skills_folder`).
pub fn skills_dir(home: &Path) -> PathBuf {
    home.join("skills").join("clash")
}

/// One `sessions` row, as much of it as clash reads.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    pub id: String,
    pub parent: Option<String>,
    pub end_reason: Option<String>,
    pub title: Option<String>,
    pub cwd: String,
    pub started_at: f64,
    pub last_activity_at: Option<f64>,
    pub ended_at: Option<f64>,
    pub message_count: i64,
}

/// One conversation: a root row and its compression continuations.
#[derive(Debug, Clone, PartialEq)]
pub struct Conversation {
    /// The id clash lists it under: the clash id for a session clash
    /// spawned, else the root's Hermes id.
    pub row_id: String,
    pub root: String,
    /// The live end of the compression chain.
    pub tip: String,
    /// Every Hermes id of the conversation, root first.
    pub chain: Vec<String>,
    /// The user's own title (never a `clash:` one).
    pub title: Option<String>,
    pub cwd: String,
    pub last_activity: f64,
    pub message_count: i64,
}

impl Conversation {
    pub fn spawned_by_clash(&self) -> bool {
        self.row_id != self.root
    }
}

fn compressed(r: &Row) -> bool {
    r.end_reason.as_deref() == Some("compression")
}

/// Pure: fold rows into conversations. A row continues its parent only when
/// the parent ended in a compression; anything else (a `/branch`, a missing
/// parent) starts a conversation of its own. At each step the chain prefers a
/// continuation that compressed again, then an open one, then the most
/// recently active — Hermes's own rule for the tip.
pub fn conversations(rows: &[Row]) -> Vec<Conversation> {
    use std::collections::HashMap;
    let by_id: HashMap<&str, &Row> = rows.iter().map(|r| (r.id.as_str(), r)).collect();
    let mut children: HashMap<&str, Vec<&Row>> = HashMap::new();
    for r in rows {
        if let Some(p) = r.parent.as_deref() {
            children.entry(p).or_default().push(r);
        }
    }
    let continues = |r: &Row| {
        r.parent
            .as_deref()
            .and_then(|p| by_id.get(p))
            .is_some_and(|p| compressed(p))
    };
    let activity = |r: &Row| r.last_activity_at.unwrap_or(r.started_at);
    let mut out = Vec::new();
    for root in rows.iter().filter(|r| !continues(r)) {
        let mut chain = vec![root];
        let mut cur = root;
        while compressed(cur) && chain.len() < 256 {
            let Some(next) = children.get(cur.id.as_str()).and_then(|kids| {
                kids.iter().copied().max_by(|a, b| {
                    (compressed(a), a.ended_at.is_none())
                        .cmp(&(compressed(b), b.ended_at.is_none()))
                        .then(activity(a).total_cmp(&activity(b)))
                })
            }) else {
                break;
            };
            chain.push(next);
            cur = next;
        }
        let root_title = root.title.as_deref().unwrap_or("");
        let row_id = clash_id_of_title(root_title)
            .unwrap_or(&root.id)
            .to_string();
        let title = chain
            .iter()
            .rev()
            .filter_map(|r| r.title.as_deref())
            .find(|t| !t.is_empty() && !t.starts_with(TITLE_PREFIX))
            .map(str::to_string);
        let cwd = chain
            .iter()
            .rev()
            .map(|r| r.cwd.as_str())
            .find(|c| !c.is_empty())
            .unwrap_or("")
            .to_string();
        out.push(Conversation {
            row_id,
            root: root.id.clone(),
            tip: cur.id.clone(),
            chain: chain.iter().map(|r| r.id.clone()).collect(),
            title,
            cwd,
            last_activity: chain.iter().map(|r| activity(r)).fold(0.0, f64::max),
            message_count: chain.iter().map(|r| r.message_count).sum(),
        });
    }
    out
}

/// The conversation a row id or any Hermes id of it names.
pub fn find<'a>(convs: &'a [Conversation], id: &str) -> Option<&'a Conversation> {
    convs
        .iter()
        .find(|c| c.row_id == id || c.chain.iter().any(|h| h == id))
}

/// Pure: whether `config.yaml` lists the clash plugin under `plugins.<list>`
/// (`enabled` or `disabled`), inline (`enabled: [a, b]`) or as a block list. A
/// plain line scan of the top-level `plugins:` mapping — enough for the two
/// shapes `hermes plugins enable|disable` writes.
pub fn plugin_listed_in(config_yaml: &str, list: &str) -> bool {
    let unquote = |s: &str| s.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
    let key = format!("{list}:");
    let mut in_plugins = false;
    let mut in_list: Option<usize> = None;
    for line in config_yaml.lines() {
        let body = line.split(" #").next().unwrap_or(line);
        if body.trim().is_empty() || body.trim_start().starts_with('#') {
            continue;
        }
        let indent = body.len() - body.trim_start().len();
        let text = body.trim();
        if indent == 0 {
            in_plugins = text == "plugins:";
            in_list = None;
            continue;
        }
        if !in_plugins {
            continue;
        }
        if let Some(ind) = in_list {
            if let Some(item) = text.strip_prefix("- ") {
                if indent >= ind && unquote(item) == PLUGIN_NAME {
                    return true;
                }
                continue;
            }
            if indent <= ind {
                in_list = None;
            }
        }
        if let Some(rest) = text.strip_prefix(key.as_str()) {
            let rest = rest.trim();
            if let Some(items) = rest.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
                if items.split(',').any(|p| unquote(p) == PLUGIN_NAME) {
                    return true;
                }
            } else if rest.is_empty() {
                in_list = Some(indent);
            }
        }
    }
    false
}

pub use crate::application::harness::PluginState;

/// Pure: [`PluginState`] from a `config.yaml`. Hermes's own `enable` removes a
/// plugin from `disabled`, so `enabled` wins if both name it.
pub fn plugin_state_in(config_yaml: &str) -> PluginState {
    if plugin_listed_in(config_yaml, "enabled") {
        PluginState::On
    } else if plugin_listed_in(config_yaml, "disabled") {
        PluginState::Disabled
    } else {
        PluginState::Unset
    }
}

/// Where the clash plugin stands in the Hermes install at `home`.
pub fn plugin_state(home: &Path) -> PluginState {
    plugin_state_in(&std::fs::read_to_string(home.join("config.yaml")).unwrap_or_default())
}

/// Enable the clash plugin by running Hermes's own `hermes plugins enable`, so
/// Hermes writes its config itself and reloads its gateway. Blocking (Hermes's
/// startup can take seconds): callers run it off the UI thread. Through
/// `run_bounded`, so its output is drained while it runs and it is killed
/// after `timeout`.
pub fn enable_plugin(bin: &str, home: &Path, timeout: std::time::Duration) -> Result<(), String> {
    let mut cmd = std::process::Command::new(bin);
    cmd.args(["plugins", "enable", PLUGIN_NAME])
        .env("HERMES_HOME", home);
    let ran = crate::infrastructure::connections::run_bounded(cmd, timeout)
        .map_err(|e| format!("`{bin} plugins enable {PLUGIN_NAME}`: {e}"))?;
    if ran.success && plugin_state(home) == PluginState::On {
        Ok(())
    } else {
        Err(format!(
            "`{bin} plugins enable {PLUGIN_NAME}` failed: {}",
            ran.stderr.trim()
        ))
    }
}

/// Have the running gateway load its plugins again, as `hermes plugins enable`
/// does: no restart, its sessions go on. `Ok(false)` when none runs: the next
/// one loads them as it starts. Blocking, for `timeout` per step at most.
pub fn reload_plugins(home: &Path, timeout: std::time::Duration) -> Result<bool, String> {
    use std::io::{BufRead, Write};
    let Ok(mut gateway) = std::os::unix::net::UnixStream::connect(control_socket(home)) else {
        return Ok(false);
    };
    let ask = serde_json::json!({
        "verb": "reload-plugins", "id": 1, "protocol": 1, "params": { "home": home },
    });
    let mut answer = String::new();
    gateway
        .set_read_timeout(Some(timeout))
        .and_then(|()| gateway.set_write_timeout(Some(timeout)))
        .and_then(|()| gateway.write_all(format!("{ask}\n").as_bytes()))
        .and_then(|()| std::io::BufReader::new(gateway).read_line(&mut answer))
        .map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&answer).map_err(|e| e.to_string())?;
    if v["result"]["reloaded"] == true {
        return Ok(true);
    }
    let why = v["error"].as_str().or(v["result"]["error"].as_str());
    Err(why.unwrap_or("no reason given").to_string())
}

/// The gateway's control socket. A home too long for a socket path has it
/// elsewhere, at the path `gateway.sock.path` holds.
fn control_socket(home: &Path) -> PathBuf {
    std::fs::read_to_string(home.join("gateway.sock.path"))
        .ok()
        .filter(|_| !home.join("gateway.sock").exists())
        .map(|path| PathBuf::from(path.trim()))
        .unwrap_or_else(|| home.join("gateway.sock"))
}

// ── IO ───────────────────────────────────────────────────────────────

/// Pure: the SQLite URI clash opens `db` with. A read-only connection cannot
/// create the `-shm` index a WAL database needs, and Hermes's gateway deletes
/// both `-wal` and `-shm` when it exits (it exits when idle) — so with no WAL
/// on disk the file is complete by itself and is opened `immutable`; with one,
/// the gateway is running and its `-shm` exists.
pub fn open_uri(db: &Path, wal_exists: bool) -> String {
    let path: String = db
        .to_string_lossy()
        .chars()
        .map(|c| match c {
            '%' => "%25".to_string(),
            '?' => "%3f".to_string(),
            '#' => "%23".to_string(),
            c => c.to_string(),
        })
        .collect();
    if wal_exists {
        format!("file:{path}?mode=ro")
    } else {
        format!("file:{path}?mode=ro&immutable=1")
    }
}

/// Where a write to the store lands: the write-ahead log while Hermes's
/// gateway runs, then the database.
pub fn database_files(home: &Path) -> [PathBuf; 2] {
    [state_db(home), home.join("state.db-wal")]
}

fn open(home: &Path) -> Option<rusqlite::Connection> {
    let [db, wal] = database_files(home);
    if !db.is_file() {
        return None;
    }
    let wal = wal.exists();
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
        | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
        | rusqlite::OpenFlags::SQLITE_OPEN_URI;
    let conn = rusqlite::Connection::open_with_flags(open_uri(&db, wal), flags)
        .map_err(|e| tracing::debug!("hermes: {} not opened: {e}", db.display()))
        .ok()?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(250));
    Some(conn)
}

/// Pure: the query of every terminal session row that is not archived or
/// hidden. Hermes rewrites a `cli` row's `source` to `local` and keeps the
/// surface in `created_source`, a column older stores lack.
pub fn rows_sql(has_created_source: bool) -> String {
    let terminal = if has_created_source {
        "(source = 'cli' OR (source = 'local' AND created_source = 'cli'))"
    } else {
        "source = 'cli'"
    };
    format!(
        "SELECT id, parent_session_id, end_reason, title, COALESCE(cwd, ''), \
         started_at, last_activity_at, ended_at, COALESCE(message_count, 0) \
         FROM sessions WHERE {terminal} AND archived = 0 AND hidden = 0"
    )
}

/// Every terminal session row (`rows_sql`). A schema this clash does not
/// know reads as no sessions, never as an error.
pub fn load_rows(home: &Path) -> Vec<Row> {
    let Some(conn) = open(home) else {
        return Vec::new();
    };
    let has_created_source = conn
        .prepare("SELECT 1 FROM pragma_table_info('sessions') WHERE name = 'created_source'")
        .and_then(|mut stmt| stmt.exists([]))
        .unwrap_or(false);
    let sql = rows_sql(has_created_source);
    let rows = conn.prepare(&sql).and_then(|mut stmt| {
        stmt.query_map([], |r| {
            Ok(Row {
                id: r.get(0)?,
                parent: r.get(1)?,
                end_reason: r.get(2)?,
                title: r.get(3)?,
                cwd: r.get(4)?,
                started_at: r.get(5)?,
                last_activity_at: r.get(6)?,
                ended_at: r.get(7)?,
                message_count: r.get(8)?,
            })
        })
        .map(|it| it.flatten().collect::<Vec<_>>())
    });
    rows.unwrap_or_else(|e| {
        tracing::debug!("hermes: sessions not read: {e}");
        Vec::new()
    })
}

/// Every session active since `from_ms`, with its token totals and the
/// cost Hermes worked out (`actual_cost_usd`, else its estimate). A store
/// without those columns reads as no usage.
pub fn usage_rows(home: &Path, from_ms: i64) -> Vec<crate::application::harness::hermes::UsageRow> {
    use crate::application::harness::hermes::UsageRow;
    use crate::application::usage::Tokens;
    let Some(conn) = open(home) else {
        return Vec::new();
    };
    let sql = "SELECT id, COALESCE(title, ''), COALESCE(cwd, ''), COALESCE(model, ''), \
               COALESCE(billing_provider, ''), started_at, last_activity_at, \
               COALESCE(input_tokens, 0), COALESCE(output_tokens, 0), \
               COALESCE(cache_read_tokens, 0), COALESCE(cache_write_tokens, 0), \
               COALESCE(actual_cost_usd, estimated_cost_usd) \
               FROM sessions WHERE COALESCE(last_activity_at, started_at) >= ?1";
    let rows = conn.prepare(sql).and_then(|mut stmt| {
        stmt.query_map([from_ms as f64 / 1000.0], |r| {
            let n = |i: usize| r.get::<_, i64>(i).map(|v| v.max(0) as u64);
            Ok(UsageRow {
                id: r.get(0)?,
                title: r.get(1)?,
                cwd: r.get(2)?,
                model: r.get(3)?,
                billing_provider: r.get(4)?,
                started_at: r.get(5)?,
                last_activity_at: r.get(6)?,
                tokens: Tokens {
                    input: n(7)?,
                    output: n(8)?,
                    cache_read: n(9)?,
                    cache_write: n(10)?,
                },
                cost: r.get(11)?,
            })
        })
        .map(|it| it.flatten().collect::<Vec<_>>())
    });
    rows.unwrap_or_else(|e| {
        tracing::debug!("hermes: usage not read: {e}");
        Vec::new()
    })
}

pub fn load_conversations(home: &Path) -> Vec<Conversation> {
    conversations(&load_rows(home))
}

/// The conversations holding a message that answers `query`, as `agent`'s.
pub fn search(home: &Path, agent: AgentKind, query: &Query) -> SearchReport {
    let convs = load_conversations(home);
    let mut out = SearchReport {
        searched: convs.len(),
        total: convs.len(),
        ..SearchReport::default()
    };
    let Some(conn) = open(home) else {
        return out;
    };
    // LIKE folds ASCII case only; `matches` decides.
    let needle = format!("%{}%", String::from_utf8_lossy(query.needle()));
    let Ok(mut stmt) = conn.prepare(
        "SELECT session_id, role, content, timestamp FROM messages \
         WHERE role IN ('user', 'assistant') AND content LIKE ?1 AND active = 1 ORDER BY id",
    ) else {
        return out;
    };
    let rows: Vec<(String, String, String, f64)> = stmt
        .query_map([needle], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .map(|it| it.flatten().collect())
        .unwrap_or_default();
    for (id, role, text, at) in rows {
        if !query.matches(&text) {
            continue;
        }
        let Some(c) = convs.iter().find(|c| c.chain.contains(&id)) else {
            continue;
        };
        let at = (at * 1000.0) as i64;
        let i = out
            .found
            .iter()
            .position(|f| f.id == c.row_id)
            .unwrap_or_else(|| {
                out.found.push(Found {
                    id: c.row_id.clone(),
                    agent,
                    project: encode_project_dir(&c.cwd),
                    cwd: c.cwd.clone(),
                    title: c
                        .title
                        .clone()
                        .unwrap_or_else(|| title_of(&first_prompt(home, &c.root))),
                    ..Found::default()
                });
                out.found.len() - 1
            });
        out.found[i].note(query, role == "user", at, &text);
    }
    out
}

/// The first thing the user said in a conversation.
pub fn first_prompt(home: &Path, root: &str) -> String {
    open(home)
        .and_then(|c| {
            c.query_row(
                "SELECT content FROM messages WHERE session_id = ?1 AND role = 'user' \
                 AND content IS NOT NULL ORDER BY id LIMIT 1",
                [root],
                |r| r.get::<_, String>(0),
            )
            .ok()
        })
        .unwrap_or_default()
}

/// The model the session row `id` runs on and its provider (`model_config`'s,
/// else the one it was billed by; empty when neither is named). Hermes's
/// `/model` rewrites both on the row.
pub fn session_model(home: &Path, id: &str) -> Option<(String, String)> {
    let conn = open(home)?;
    let (model, config, billed) = conn
        .query_row(
            "SELECT model, model_config, billing_provider FROM sessions WHERE id = ?1",
            [id],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .ok()?;
    let model = model
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())?;
    let provider = config
        .and_then(|c| serde_json::from_str::<serde_json::Value>(&c).ok())
        .and_then(|c| c["provider"].as_str().map(str::to_string))
        .or(billed)
        .unwrap_or_default();
    Some((model, provider.trim().to_string()))
}

/// How much of one tool result is read: a conversation shows whether it
/// failed, never the whole of it.
const TOOL_RESULT_CHARS: usize = 20_000;

/// The names of `table`'s columns: older stores lack some.
fn columns(conn: &rusqlite::Connection, table: &str) -> Vec<String> {
    conn.prepare("SELECT name FROM pragma_table_info(?1)")
        .and_then(|mut stmt| {
            stmt.query_map([table], |r| r.get(0))
                .map(|it| it.flatten().collect())
        })
        .unwrap_or_default()
}

/// The messages of a conversation, oldest first: its prompts and answers, the
/// tool calls and their results.
pub fn message_rows(home: &Path, chain: &[String]) -> Vec<MessageRow> {
    let Some(conn) = open(home) else {
        return Vec::new();
    };
    let has = columns(&conn, "messages");
    let text = |name: &str| {
        if has.iter().any(|c| c == name) {
            format!("COALESCE({name}, '')")
        } else {
            "''".to_string()
        }
    };
    let sql = format!(
        "SELECT id, role, \
         CASE role WHEN 'tool' THEN substr(COALESCE(content, ''), 1, {TOOL_RESULT_CHARS}) \
         ELSE COALESCE(content, '') END, \
         {}, {}, {}, {}, COALESCE(timestamp, 0), {}, {} \
         FROM messages WHERE session_id = ?1 AND active = 1 ORDER BY id",
        text("tool_call_id"),
        text("tool_name"),
        text("tool_calls"),
        text("finish_reason"),
        text("display_kind"),
        text("display_metadata"),
    );
    let read = |id: &String| -> rusqlite::Result<Vec<MessageRow>> {
        let mut stmt = conn.prepare_cached(&sql)?;
        let rows = stmt.query_map([id], |r| {
            let metadata: String = r.get(9)?;
            Ok(MessageRow {
                id: r.get(0)?,
                role: r.get(1)?,
                content: r.get(2)?,
                tool_call_id: r.get(3)?,
                tool_name: r.get(4)?,
                tool_calls: r.get(5)?,
                finish_reason: r.get(6)?,
                at: r.get(7)?,
                display_kind: r.get(8)?,
                display_text: serde_json::from_str::<serde_json::Value>(&metadata)
                    .ok()
                    .and_then(|m| m["display_text"].as_str().map(str::to_string))
                    .unwrap_or_default(),
            })
        })?;
        Ok(rows.flatten().collect())
    };
    let mut out = Vec::new();
    for id in chain {
        match read(id) {
            Ok(rows) => out.extend(rows),
            Err(e) => tracing::debug!("hermes: messages not read: {e}"),
        }
    }
    out
}

/// The subagents a conversation started, oldest first.
pub fn subagent_rows(home: &Path, chain: &[String]) -> Vec<SubagentRow> {
    let Some(conn) = open(home) else {
        return Vec::new();
    };
    let sql = "SELECT id, COALESCE(title, ''), COALESCE(model, ''), COALESCE(model_config, ''), \
               started_at, ended_at IS NOT NULL FROM sessions \
               WHERE source = 'subagent' AND parent_session_id = ?1 ORDER BY started_at, id";
    let read = |id: &String| -> rusqlite::Result<Vec<SubagentRow>> {
        let mut stmt = conn.prepare_cached(sql)?;
        let rows = stmt.query_map([id], |r| {
            let config: String = r.get(3)?;
            Ok(SubagentRow {
                id: r.get(0)?,
                title: r.get(1)?,
                model: r.get(2)?,
                handle: serde_json::from_str::<serde_json::Value>(&config)
                    .ok()
                    .and_then(|c| c["_subagent_id"].as_str().map(str::to_string))
                    .unwrap_or_default(),
                started_at: r.get(4)?,
                ended: r.get(5)?,
            })
        })?;
        Ok(rows.flatten().collect())
    };
    chain
        .iter()
        .flat_map(|id| read(id).unwrap_or_default())
        .collect()
}

/// How many subagents each session row started, by its id.
pub fn subagent_counts(home: &Path) -> std::collections::HashMap<String, usize> {
    let Some(conn) = open(home) else {
        return Default::default();
    };
    conn.prepare(
        "SELECT parent_session_id, COUNT(*) FROM sessions \
         WHERE source = 'subagent' AND parent_session_id IS NOT NULL GROUP BY 1",
    )
    .and_then(|mut stmt| {
        stmt.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as usize)))
            .map(|it| it.flatten().collect())
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, parent: Option<&str>, end: Option<&str>, title: Option<&str>) -> Row {
        Row {
            id: id.into(),
            parent: parent.map(str::to_string),
            end_reason: end.map(str::to_string),
            title: title.map(str::to_string),
            ended_at: end.map(|_| 2.0),
            started_at: 1.0,
            ..Row::default()
        }
    }

    /// A compression rotates the conversation onto a new id; the list must
    /// still show one row, under the clash id, resuming at the tip.
    #[test]
    fn a_compressed_conversation_is_one_row_under_its_clash_id() {
        let mut tip = row("local-c", Some("local-b"), None, Some("clash:X #3"));
        tip.cwd = "/w/repo".into();
        tip.last_activity_at = Some(9.0);
        let rows = vec![
            row("local-a", None, Some("compression"), Some("clash:X")),
            row("local-b", Some("local-a"), Some("compression"), None),
            tip,
        ];
        let c = conversations(&rows);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].row_id, "X");
        assert!(c[0].spawned_by_clash());
        assert_eq!(c[0].tip, "local-c");
        assert_eq!(c[0].chain, ["local-a", "local-b", "local-c"]);
        assert_eq!(c[0].cwd, "/w/repo");
        assert_eq!(c[0].last_activity, 9.0);
        assert_eq!(c[0].title, None, "a clash: title is not the user's");
        assert_eq!(find(&c, "local-b").map(|c| c.row_id.as_str()), Some("X"));
    }

    /// A `/branch` child is a conversation of its own, and a session started
    /// outside clash is listed under its Hermes id.
    #[test]
    fn a_branch_is_its_own_conversation() {
        let rows = vec![
            row("local-a", None, None, Some("Refactor")),
            row("local-b", Some("local-a"), None, None),
        ];
        let c = conversations(&rows);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].row_id, "local-a");
        assert!(!c[0].spawned_by_clash());
        assert_eq!(c[0].title.as_deref(), Some("Refactor"));
        assert_eq!(c[1].row_id, "local-b");
    }

    #[test]
    fn the_tip_prefers_a_continuation_that_compressed_again() {
        let mut open_late = row("late", Some("r"), None, None);
        open_late.last_activity_at = Some(50.0);
        let rows = vec![
            row("r", None, Some("compression"), Some("clash:Y")),
            open_late,
            row("again", Some("r"), Some("compression"), None),
            row("end", Some("again"), None, None),
        ];
        assert_eq!(conversations(&rows)[0].tip, "end");
    }

    #[test]
    fn the_plugin_state_reads_either_list_shape() {
        use PluginState::*;
        assert_eq!(
            plugin_state_in("plugins:\n  enabled: [a, clash-status]\n"),
            On
        );
        assert_eq!(
            plugin_state_in(
                "model:\n  default: x\nplugins:\n  enabled:\n    - other\n    - \"clash-status\"\n"
            ),
            On
        );
        assert_eq!(
            plugin_state_in("plugins:\n  enabled:\n  - clash-status\n"),
            On
        );
        assert_eq!(
            plugin_state_in("plugins:\n  disabled: [clash-status]\n  enabled: []\n"),
            Disabled
        );
        assert_eq!(
            plugin_state_in("plugins:\n  enabled:\n    - a\n  disabled:\n    - clash-status\n"),
            Disabled
        );
        assert_eq!(
            plugin_state_in("other:\n  enabled: [clash-status]\n"),
            Unset
        );
        // Exactly what `hermes plugins enable` / `disable` write (0.23.4).
        assert_eq!(
            plugin_state_in("plugins:\n  enabled:\n    - clash-status\n  disabled: []\n"),
            On
        );
        assert_eq!(
            plugin_state_in("plugins:\n  enabled: []\n  disabled:\n    - clash-status\n"),
            Disabled
        );
        assert_eq!(plugin_state_in(""), Unset);
    }

    /// The enable goes through Hermes's own command, whose outcome is read
    /// back from the config rather than trusted from the exit status.
    #[cfg(unix)]
    #[test]
    fn enabling_runs_hermes_and_checks_the_config_it_wrote() {
        let dir = tempfile::TempDir::new().unwrap();
        let fake = dir.path().join("hermes");
        crate::infrastructure::test_script::executable(
            &fake,
            "#!/bin/sh\n[ \"$1 $2 $3\" = \"plugins enable clash-status\" ] || exit 2\n\
             printf 'plugins:\\n  enabled:\\n    - clash-status\\n' > \"$HERMES_HOME/config.yaml\"\n",
        );
        let t = std::time::Duration::from_secs(10);
        assert_eq!(enable_plugin(fake.to_str().unwrap(), dir.path(), t), Ok(()));
        assert_eq!(plugin_state(dir.path()), PluginState::On);

        // Exit 0 without writing the config is not an enable.
        let liar = dir.path().join("liar");
        crate::infrastructure::test_script::executable(&liar, "#!/bin/sh\nexit 0\n");
        let other = tempfile::TempDir::new().unwrap();
        assert!(enable_plugin(liar.to_str().unwrap(), other.path(), t).is_err());
        assert!(enable_plugin("/nonexistent/hermes", other.path(), t).is_err());
    }

    /// A gateway that answers `answer`, and the request it was sent.
    #[cfg(unix)]
    fn fake_gateway(socket: &Path, answer: &'static str) -> std::thread::JoinHandle<String> {
        use std::io::{BufRead, Write};
        let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
        std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut asked = String::new();
            let mut reader = std::io::BufReader::new(conn.try_clone().unwrap());
            reader.read_line(&mut asked).unwrap();
            conn.write_all(answer.as_bytes()).unwrap();
            asked
        })
    }

    #[cfg(unix)]
    #[test]
    fn a_running_gateway_is_asked_to_load_its_plugins_again() {
        let t = std::time::Duration::from_secs(10);
        let dir = tempfile::TempDir::new().unwrap();
        let home = dir.path();
        assert_eq!(reload_plugins(home, t), Ok(false), "no gateway");

        let yes = "{\"ok\": true, \"result\": {\"reloaded\": true}}\n";
        let gateway = fake_gateway(&home.join("gateway.sock"), yes);
        assert_eq!(reload_plugins(home, t), Ok(true));
        let asked: serde_json::Value = serde_json::from_str(&gateway.join().unwrap()).unwrap();
        assert_eq!(asked["verb"], "reload-plugins");
        assert_eq!(asked["params"]["home"], home.to_str().unwrap());
        // A child another test is forking may hold the listener a moment longer.
        let gone = (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            reload_plugins(home, std::time::Duration::from_millis(200)) == Ok(false)
        });
        assert!(gone, "its socket left behind");

        // A long home: the socket is where the pointer says. An older Hermes
        // does not know the request.
        std::fs::remove_file(home.join("gateway.sock")).unwrap();
        let elsewhere = home.join("control.sock");
        std::fs::write(home.join("gateway.sock.path"), elsewhere.to_str().unwrap()).unwrap();
        let no = "{\"ok\": false, \"error\": \"unknown verb: 'reload-plugins'\"}\n";
        let gateway = fake_gateway(&elsewhere, no);
        let refused = reload_plugins(home, t).unwrap_err();
        assert!(refused.contains("unknown verb"), "{refused}");
        gateway.join().unwrap();
    }

    /// Hermes's startup can log far more than a pipe holds; it must not
    /// stall the enable until its timeout.
    #[cfg(unix)]
    #[test]
    fn a_chatty_enable_still_finishes() {
        let dir = tempfile::TempDir::new().unwrap();
        let fake = dir.path().join("hermes");
        crate::infrastructure::test_script::executable(
            &fake,
            "#!/bin/sh\ni=0; while [ $i -lt 4000 ]; do echo 'a log line long enough to fill a pipe buffer quickly' >&2; i=$((i+1)); done\n\
             printf 'plugins:\\n  enabled:\\n    - clash-status\\n' > \"$HERMES_HOME/config.yaml\"\n",
        );
        let started = std::time::Instant::now();
        let t = std::time::Duration::from_secs(20);
        assert_eq!(enable_plugin(fake.to_str().unwrap(), dir.path(), t), Ok(()));
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }

    /// A `/model` switch rewrites the row's model and its provider: both are read back.
    #[test]
    fn a_session_runs_on_its_rows_model_and_provider() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = rusqlite::Connection::open(dir.path().join("state.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, model TEXT, model_config TEXT, billing_provider TEXT);
             INSERT INTO sessions VALUES ('a', 'z-ai/glm-5.3', '{\"provider\": \"openrouter\"}', 'anthropic');
             INSERT INTO sessions VALUES ('b', 'opus', 'not json', 'anthropic');
             INSERT INTO sessions VALUES ('c', ' ', '{}', NULL);
             INSERT INTO sessions VALUES ('d', 'opus', NULL, NULL);",
        )
        .unwrap();
        drop(db);
        let read = |id| session_model(dir.path(), id);
        assert_eq!(
            read("a"),
            Some(("z-ai/glm-5.3".into(), "openrouter".into()))
        );
        assert_eq!(
            read("b"),
            Some(("opus".into(), "anthropic".into())),
            "billed by"
        );
        assert_eq!(read("c"), None, "no model named");
        assert_eq!(read("d"), Some(("opus".into(), String::new())));
        assert_eq!(read("missing"), None);
        assert_eq!(
            session_model(Path::new("/nonexistent/hermes-home"), "a"),
            None
        );
    }

    /// The regression: with Hermes's gateway gone (it exits when idle) its
    /// WAL files are deleted, and a plain read-only open then fails — every
    /// Hermes session vanished from the list until the gateway came back.
    #[test]
    fn a_wal_store_is_readable_with_and_without_its_gateway() {
        let dir = tempfile::TempDir::new().unwrap();
        let writer = rusqlite::Connection::open(dir.path().join("state.db")).unwrap();
        writer
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT, parent_session_id TEXT, \
                 end_reason TEXT, title TEXT, cwd TEXT, started_at REAL, last_activity_at REAL, \
                 ended_at REAL, message_count INTEGER, archived INTEGER DEFAULT 0, \
                 hidden INTEGER DEFAULT 0);
                 INSERT INTO sessions (id, source, title, started_at) VALUES ('local-1', 'cli', 'clash:W', 1.0);",
            )
            .unwrap();
        assert!(dir.path().join("state.db-wal").exists());
        assert_eq!(
            load_conversations(dir.path())[0].row_id,
            "W",
            "gateway running"
        );
        drop(writer);
        assert!(!dir.path().join("state.db-wal").exists());
        assert_eq!(
            load_conversations(dir.path())[0].row_id,
            "W",
            "gateway gone"
        );
        assert_eq!(
            open_uri(Path::new("/a b/50%?#/state.db"), false),
            "file:/a b/50%25%3f%23/state.db?mode=ro&immutable=1"
        );
    }

    /// The real store: a read-only open of a WAL database Hermes writes.
    #[test]
    fn rows_are_read_from_a_state_db() {
        let dir = tempfile::TempDir::new().unwrap();
        let conn = rusqlite::Connection::open(dir.path().join("state.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT NOT NULL, \
             parent_session_id TEXT, end_reason TEXT, title TEXT, cwd TEXT, \
             started_at REAL NOT NULL, last_activity_at REAL, ended_at REAL, \
             message_count INTEGER DEFAULT 0, archived INTEGER NOT NULL DEFAULT 0, \
             hidden INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE messages (id INTEGER PRIMARY KEY, session_id TEXT, role TEXT, \
             content TEXT, timestamp REAL, active INTEGER DEFAULT 1);
             INSERT INTO sessions (id, source, title, cwd, started_at) VALUES \
               ('local-1', 'cli', 'clash:K', '/p', 1.0), \
               ('local-2', 'gui', 'Desktop chat', '', 1.0), \
               ('local-3', 'cli', 'gone', '', 1.0);
             UPDATE sessions SET archived = 1 WHERE id = 'local-3';
             INSERT INTO messages (session_id, role, content, timestamp) VALUES \
               ('local-1', 'user', 'hello', 1.0), ('local-1', 'assistant', 'hi', 2.0);",
        )
        .unwrap();
        drop(conn);
        let convs = load_conversations(dir.path());
        assert_eq!(
            convs.len(),
            1,
            "terminal sessions only, archived ones hidden"
        );
        assert_eq!(convs[0].row_id, "K");
        assert_eq!(first_prompt(dir.path(), "local-1"), "hello");
        let msgs = message_rows(dir.path(), &convs[0].chain);
        assert_eq!(msgs.len(), 2, "an older store lacks the tool columns");
        assert_eq!(msgs[1].role, "assistant");
        assert!(load_conversations(&dir.path().join("missing")).is_empty());
    }

    /// What a held read of an open conversation watches: a message moves the
    /// files' stamp while the gateway holds the log open, and the phone can
    /// send the stamp back.
    #[test]
    fn a_new_message_moves_the_stamp_of_the_database_files() {
        use crate::infrastructure::activity::files_stamp;
        let dir = tempfile::TempDir::new().unwrap();
        let conn = rusqlite::Connection::open(state_db(dir.path())).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE messages (id INTEGER PRIMARY KEY, content TEXT);",
        )
        .unwrap();
        let files = database_files(dir.path());
        let before = files_stamp(&files);
        assert_eq!(files_stamp(&files), before);
        conn.execute("INSERT INTO messages (content) VALUES ('hi')", [])
            .unwrap();
        assert_ne!(files_stamp(&files), before);

        // A long conversation in a store of over 10 GB.
        let stamp =
            "m99999:999999:ffffffffffffffff.12345678901:1797618709251_12345678901:1797618709251"
                .to_string();
        let query = crate::application::remote::turns_query(&format!("stamp={stamp}")).unwrap();
        assert_eq!(query.stamp, Some(stamp));
    }

    /// A store that rewrote terminal rows to `source = 'local'`.
    #[test]
    fn terminal_rows_stored_as_local_are_read() {
        let dir = tempfile::TempDir::new().unwrap();
        let conn = rusqlite::Connection::open(dir.path().join("state.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT NOT NULL, \
             created_source TEXT, parent_session_id TEXT, end_reason TEXT, title TEXT, \
             cwd TEXT, started_at REAL NOT NULL, last_activity_at REAL, ended_at REAL, \
             message_count INTEGER DEFAULT 0, archived INTEGER NOT NULL DEFAULT 0, \
             hidden INTEGER NOT NULL DEFAULT 0);
             INSERT INTO sessions (id, source, created_source, title, started_at) VALUES \
               ('local-1', 'local', 'cli', 'clash:K', 1.0), \
               ('local-2', 'cli', 'cli', 'still cli', 1.0), \
               ('local-3', 'local', 'desktop', 'Desktop chat', 1.0), \
               ('local-4', 'oneshot', 'oneshot', 'chat -q', 1.0);",
        )
        .unwrap();
        drop(conn);
        let mut ids: Vec<String> = load_conversations(dir.path())
            .into_iter()
            .map(|c| c.row_id)
            .collect();
        ids.sort();
        assert_eq!(ids, ["K", "local-2"]);
    }

    #[test]
    fn the_terminal_filter_follows_the_schema() {
        assert!(rows_sql(false).contains("WHERE source = 'cli' AND"));
        assert!(!rows_sql(false).contains("created_source"));
        assert!(rows_sql(true).contains("(source = 'local' AND created_source = 'cli')"));
    }
}
