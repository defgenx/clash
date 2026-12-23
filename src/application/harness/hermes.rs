//! Nous Research's Hermes Agent (`hermes`). Hermes mints its own ids, so
//! clash names each session it spawns by title: `chat -c clash:<id>
//! --create-if-missing` both starts and resumes it. Contract:
//! `docs/hooks.md` → *Hermes sessions*.

use super::{plain_token, Harness, ModelOption, StatusReport};
use crate::application::agent_console::{
    status_parts, AgentConsole, EffortSwitch, Interjection, ModeChoice, ModeSwitch, ModeVia,
    ModelSwitch,
};
use crate::application::autonomy::{exact, nearest, Autonomy, Mapping};
use crate::application::remote::DialogShape;
use crate::domain::entities::AgentKind;

pub struct Hermes;

/// Title prefix of every session clash spawns; the rest is the clash id.
pub const TITLE_PREFIX: &str = "clash:";

/// The title clash gives the Hermes session of clash id `id`.
pub fn session_title(id: &str) -> String {
    format!("{TITLE_PREFIX}{id}")
}

/// The clash id a session title names, when clash spawned it.
pub fn clash_id_of_title(title: &str) -> Option<&str> {
    title.strip_prefix(TITLE_PREFIX).filter(|id| !id.is_empty())
}

/// One row of Hermes's `sessions` table, as far as usage reads it.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct UsageRow {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub model: String,
    pub billing_provider: String,
    /// Seconds since the epoch, as Hermes stores them.
    pub started_at: f64,
    pub last_activity_at: Option<f64>,
    pub tokens: crate::application::usage::Tokens,
    pub cost: Option<f64>,
}

/// The provider and billing a `billing_provider` names: Hermes spells a
/// plan `claude-subscription-…`, and anything else is metered.
pub fn usage_route(billing_provider: &str) -> (String, crate::application::usage::Billing) {
    use crate::application::usage::Billing;
    match billing_provider {
        "" => ("not recorded".into(), Billing::Unknown),
        p if p.contains("subscription") => {
            let vendor = p.split("-subscription").next().unwrap_or(p);
            (
                if vendor == "claude" {
                    "anthropic"
                } else {
                    vendor
                }
                .to_string(),
                Billing::Subscription,
            )
        }
        p => (p.to_string(), Billing::Api),
    }
}

/// Hermes's rows as sessions: it keeps totals per session, so each is one
/// call on the day of its last activity, with no working time. Rows of one
/// clash session (a compression chain) are one session.
pub fn usage_sessions(
    rows: &[UsageRow],
    from_ms: i64,
) -> Vec<crate::application::usage::SessionUsage> {
    use crate::application::usage::SessionUsage;
    let mut out: Vec<SessionUsage> = Vec::new();
    for row in rows {
        let at = (row.last_activity_at.unwrap_or(row.started_at) * 1000.0) as i64;
        if at < from_ms {
            continue;
        }
        let id = clash_id_of_title(&row.title).unwrap_or(&row.id);
        let i = out.iter().position(|s| s.id == id).unwrap_or_else(|| {
            out.push(SessionUsage {
                agent: AgentKind::Hermes,
                id: id.to_string(),
                cwd: row.cwd.clone(),
                title: if clash_id_of_title(&row.title).is_some() {
                    String::new()
                } else {
                    row.title.clone()
                },
                since: from_ms,
                ..SessionUsage::default()
            });
            out.len() - 1
        });
        let s = &mut out[i];
        let (provider, billing) = usage_route(&row.billing_provider);
        s.provider = provider;
        s.billing = billing;
        s.tick(at);
        s.call(0, at, &row.model, row.tokens, row.cost);
    }
    out
}

/// A provider name as Hermes spells them: `openrouter`, `claude-subscription-…`.
fn provider_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The models Hermes's provider cache (`provider_models_cache.json`: one
/// `{ models: [...] }` per provider) lists, each as `provider:model` so the
/// launch can name both.
pub fn parse_hermes_models(json: &str) -> Vec<ModelOption> {
    let Ok(serde_json::Value::Object(providers)) = serde_json::from_str(json) else {
        return Vec::new();
    };
    let mut out: Vec<ModelOption> = Vec::new();
    for (provider, entry) in &providers {
        if !provider_name(provider) {
            continue;
        }
        for m in entry["models"].as_array().into_iter().flatten() {
            let Some(id) = m.as_str().map(str::trim).filter(|id| plain_token(id)) else {
                continue;
            };
            let value = format!("{provider}:{id}");
            if out.iter().any(|o| o.value == value) {
                continue;
            }
            out.push(ModelOption {
                detail: format!("--provider {provider} --model {id}"),
                value,
                label: id.into(),
                group: provider.clone(),
                efforts: None,
            });
        }
    }
    out
}

/// Hermes's `model` on `provider` as its model list names it
/// (`provider:model`, [`parse_hermes_models`]), or the model alone when the
/// provider is not one a list could name.
pub fn hermes_model_value(provider: &str, model: &str) -> String {
    let (provider, model) = (provider.trim(), model.trim());
    if provider_name(provider) && plain_token(model) {
        format!("{provider}:{model}")
    } else {
        model.to_string()
    }
}

impl Harness for Hermes {
    fn kind(&self) -> AgentKind {
        AgentKind::Hermes
    }
    fn label(&self) -> &'static str {
        "Hermes"
    }
    fn short(&self) -> &'static str {
        "HM"
    }
    fn glyph(&self) -> (&'static str, &'static str) {
        ("☿", "green")
    }
    fn full_name(&self) -> &'static str {
        "Hermes Agent"
    }
    fn aliases(&self) -> &'static [&'static str] {
        &["h"]
    }
    fn console(&self) -> &'static dyn AgentConsole {
        &Hermes
    }

    /// It prints its banner with bare `\n` before its REPL takes the
    /// terminal, so a raw start staircases a new session.
    fn raw_startup(&self) -> bool {
        false
    }
    fn status_report(&self) -> Option<StatusReport> {
        Some(StatusReport {
            row: "hermes-plugin",
            name: "Hermes status plugin",
            guide: &["Hermes loads plugins itself. To turn clash's on: `hermes plugins enable clash-status`"],
            enable: Some("hermes plugins enable clash-status"),
        })
    }
    /// One shape starts and resumes: Hermes resolves the title to the live
    /// tip, or creates it.
    fn fresh_args(&self, id: &str, _seeded: &str) -> Vec<String> {
        vec![
            "chat".into(),
            "-c".into(),
            session_title(id),
            "--create-if-missing".into(),
        ]
    }
    /// A session clash did not name, by its Hermes id.
    fn resume_args(&self, target: &str) -> Vec<String> {
        vec!["chat".into(), "--resume".into(), target.into()]
    }
    /// `-q`, whose text seeds the interactive chat as its first turn on a TTY.
    fn with_prompt(&self, mut args: Vec<String>, prompt: &str) -> Vec<String> {
        args.extend(["-q".into(), prompt.into()]);
        args
    }
    /// A model may name its provider (`openrouter:anthropic/claude-…`, split
    /// at the first `:`), which becomes `--provider`.
    fn model_flags(&self, model: &str) -> Vec<String> {
        if let Some((provider, id)) = model.split_once(':') {
            if provider_name(provider) && plain_token(id) {
                return vec![
                    "--provider".into(),
                    provider.into(),
                    "--model".into(),
                    id.into(),
                ];
            }
        }
        vec!["--model".into(), model.into()]
    }
    fn effort_args(&self, effort: &str) -> Vec<String> {
        vec!["--reasoning".into(), effort.into()]
    }

    /// Hermes only knows asking (its default) and `--yolo`.
    fn autonomy(&self, level: Autonomy) -> Mapping {
        match level {
            Autonomy::Full => exact(&["--yolo"]),
            Autonomy::Ask => exact(&[]),
            Autonomy::Look | Autonomy::Edits | Autonomy::Auto => nearest(&[]),
        }
    }
    fn model_hint(&self) -> &'static str {
        "a model Hermes knows, optionally provider:model, one word"
    }

    fn analyst_flags(&self) -> &'static [&'static str] {
        &["-t", "file,skills,todo"]
    }
    fn runs_command(&self, command: &str) -> bool {
        hermes_chat_args(command).is_some()
    }
    fn argv_session_ids(&self, command: &str) -> Option<Vec<String>> {
        hermes_chat_args(command).map(|args| hermes_argv_session_ids(&args))
    }
    fn skill_token(&self, name: &str) -> Option<&'static str> {
        Some(match name {
            "ask" => "clarify",
            "multi" => "multi_select: true",
            "subagent" => "delegate_task",
            "harness" => "Hermes",
            _ => return None,
        })
    }
    fn task_board(&self) -> Option<&'static dyn super::TaskBoard> {
        Some(&Kanban)
    }
}

/// Hermes Kanban, on a board of clash's own: a dispatcher pass there never
/// starts a card of the user's boards.
struct Kanban;

/// The board's slug.
const KANBAN_BOARD: &str = "clash";

fn kanban(rest: &[&str]) -> Vec<String> {
    ["kanban", "--board", KANBAN_BOARD]
        .iter()
        .chain(rest)
        .map(|s| s.to_string())
        .collect()
}

impl super::TaskBoard for Kanban {
    fn clause(&self) -> &'static str {
        "Hermes Kanban, board clash"
    }
    fn env(&self) -> Vec<(String, String)> {
        vec![("HERMES_KANBAN_BOARD".into(), KANBAN_BOARD.into())]
    }
    fn ensure_args(&self) -> Vec<String> {
        kanban(&[
            "boards",
            "create",
            KANBAN_BOARD,
            "--name",
            "clash workflows",
        ])
    }
    fn dispatch_args(&self) -> Vec<String> {
        kanban(&["dispatch", "--json"])
    }
    fn list_args(&self, tenant: &str) -> Vec<String> {
        // One argument: a tenant starting with `-` is not read as an option.
        kanban(&["list", &format!("--tenant={tenant}"), "--json"])
    }
    fn cards(&self, json: &str) -> Vec<crate::domain::workflow::BoardCard> {
        let text = |v: &serde_json::Value, key: &str| {
            v.get(key)
                .and_then(|x| x.as_str())
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect::<String>()
        };
        serde_json::from_str::<Vec<serde_json::Value>>(json)
            .unwrap_or_default()
            .iter()
            .take(100)
            .map(|v| crate::domain::workflow::BoardCard {
                id: text(v, "id"),
                title: text(v, "title"),
                status: text(v, "status"),
                assignee: text(v, "assignee"),
            })
            .filter(|c| !c.id.is_empty())
            .collect()
    }
    fn is_open(&self, status: &str) -> bool {
        !matches!(status, "done" | "archived")
    }
}

/// The session ids a Hermes chat names: `-c clash:<id>` is a session clash
/// spawned (the clash id), `--resume <id>` a Hermes id.
fn hermes_argv_session_ids(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut it = args.iter().map(String::as_str);
    while let Some(a) = it.next() {
        let (flag, inline) = a.split_once('=').map_or((a, None), |(f, v)| (f, Some(v)));
        let value = match flag {
            "-c" | "--continue" | "-r" | "--resume" => inline.or_else(|| it.next()),
            _ => None,
        };
        let Some(v) = value.filter(|v| !v.starts_with('-')) else {
            continue;
        };
        if let Some(id) = clash_id_of_title(v) {
            out.push(id.to_string());
        } else if matches!(flag, "-r" | "--resume") && v != "latest" {
            out.push(v.to_string());
        }
    }
    out
}

/// The line `hermes`'s launcher ends its inline Python with; what follows it
/// in `ps` is the user's argv. The launcher runs as `python3 -I -c '<script>'
/// <args>`, so no basename names it.
const HERMES_LAUNCHER_MARKER: &str = "from hermes_cli.main import main";

/// The argv of a Hermes **chat** (bare `hermes` is one too): after the
/// launcher's inline script, or after a `python3 …/hermes` script path. Any
/// other subcommand — the gateway, `sessions list` — is not a session.
pub(crate) fn hermes_chat_args(command: &str) -> Option<Vec<String>> {
    let base = |t: &str| t.rsplit('/').next().unwrap_or(t).to_string();
    // `ps` prints the inline script's newlines as `\012`.
    let command = command.replace("\\012", " ");
    let mut tokens = command.split_whitespace();
    let first = base(tokens.next()?);
    let args: Vec<String> = if first == "hermes" {
        tokens.map(str::to_string).collect()
    } else if first.starts_with("python") {
        match command.split_once(HERMES_LAUNCHER_MARKER) {
            Some((_, rest)) => rest
                .split_once("sys.exit(main())")
                .map_or(rest, |(_, a)| a)
                .split_whitespace()
                .map(str::to_string)
                .collect(),
            None => {
                let mut rest = command
                    .split_whitespace()
                    .skip(1)
                    .skip_while(|t| t.starts_with('-'));
                if base(rest.next()?) != "hermes" {
                    return None;
                }
                rest.map(str::to_string).collect()
            }
        }
    } else {
        return None;
    };
    let sub = args.iter().position(|a| !a.starts_with('-'));
    // A flag's value can come first (`-m x chat`); only a non-chat
    // subcommand in first position disqualifies on sight.
    match sub {
        None => Some(args),
        Some(i) if args[i] == "chat" => Some(args),
        Some(0) => None,
        Some(_) => args.iter().any(|a| a == "chat").then_some(args),
    }
}

/// Hermes' approval mode, from its status bar: a `⚠ YOLO` part while every
/// command is approved for it.
fn hermes_mode(lines: &[String]) -> Option<String> {
    let yolo = status_parts(lines)?
        .into_iter()
        .any(|part| part.split_whitespace().any(|w| w == "YOLO"));
    Some(if yolo { "YOLO" } else { "asks first" }.to_string())
}

/// The word Hermes' clarify panel calls its typed option, in each language
/// it ships (its `cli.tui.clarify_other_*` strings).
const HERMES_OTHER: [&str; 16] = [
    "Other",
    "Altro",
    "Ander",
    "Autre",
    "Diğer",
    "Egyéb",
    "Eile",
    "Otra",
    "Outro",
    "Sonstiges",
    "Інше",
    "Другое",
    "أخرى",
    "その他",
    "其他",
    "기타",
];

/// Hermes' "Other" row: `Other (type your answer)`, `Other (type below)`, or
/// `Other: <the answer typed earlier>`.
fn hermes_other(label: &str) -> bool {
    HERMES_OTHER.iter().any(|word| {
        label.strip_prefix(word).is_some_and(|rest| {
            [" (", "（", ":", " :", "："]
                .iter()
                .any(|sep| rest.starts_with(sep))
        })
    })
}

impl AgentConsole for Hermes {
    fn label(&self) -> &'static str {
        "Hermes"
    }

    fn builtins(&self) -> &'static [(&'static str, &'static str)] {
        BUILTINS
    }

    /// `/yolo` toggles approvals for the session; the chat CLI binds no key
    /// to it, so the composer borrows the one Hermes' own TUI uses.
    fn mode(&self) -> Option<ModeSwitch> {
        Some(ModeSwitch {
            via: ModeVia::Command("yolo"),
            chord: "shift+Tab",
            label: "⇧⇥ Mode",
            title: "Hermes' mode (/yolo toggles it)",
            modes: &[
                ModeChoice {
                    name: "asks first",
                    label: "Asks first",
                    detail: "Asks before a risky command",
                    start: None,
                },
                ModeChoice {
                    name: "YOLO",
                    label: "YOLO",
                    detail: "Every command approved without asking",
                    start: Some(&["--yolo"]),
                },
            ],
        })
    }

    fn mode_on_screen(&self, lines: &[String]) -> Option<String> {
        hermes_mode(lines)
    }

    /// Its clarify panel: `▸ question`, then the choices and an "Other" row
    /// that takes typed text; a multi-select list is confirmed by Enter.
    fn dialog(&self) -> DialogShape {
        DialogShape {
            typed: Some(hermes_other),
            question_mark: Some('▸'),
            enter_confirms: Some("Submit"),
            ..DialogShape::of(self.choice_markers())
        }
    }

    /// `/steer` injects a message after the next tool call, and the CLI
    /// dispatches it while a turn runs.
    fn interjection(&self) -> Interjection {
        Interjection::Command("/steer")
    }

    /// Hermes' classic CLI interrupts on Ctrl+C: it clears a typed draft
    /// first, and a second press within two seconds exits. Esc, Esc there
    /// backtracks to an earlier prompt.
    fn stop_key(&self) -> &'static str {
        "ctrl-c"
    }

    /// The exit window is two seconds; a margin covers the round trip.
    fn stop_guard_ms(&self) -> Option<u64> {
        Some(2500)
    }

    /// `/model <provider:model>` switches at once.
    fn model_switch(&self) -> Option<ModelSwitch> {
        Some(ModelSwitch { command: "model" })
    }

    /// `/reasoning <level>` sets the effort for this session (`--global`
    /// would save it, which the conversation never asks for).
    fn effort_switch(&self) -> Option<EffortSwitch> {
        Some(EffortSwitch {
            command: "reasoning",
            levels: &[
                "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
            ],
        })
    }
}

/// Hermes' slash-command registry (`hermes_cli/commands.py`), without the
/// commands that only exist in its messaging gateway.
const BUILTINS: &[(&str, &str)] = &[
    ("agents", "Show active agents and running tasks"),
    (
        "approvals",
        "Show or set the dangerous-command approval mode",
    ),
    ("bg", "Run a prompt in a separate background session"),
    ("branch", "Branch the current session"),
    ("btw", "Ask a side question without interrupting"),
    ("clear", "Clear the screen and start a new session"),
    ("compress", "Compress the conversation context"),
    ("config", "Show the current configuration"),
    ("context", "Show the context window in detail"),
    ("diff", "Show git changes in the working directory"),
    ("goal", "Set a standing goal Hermes works on across turns"),
    ("help", "Show the available commands"),
    ("history", "Show the conversation history"),
    ("init", "Generate or update AGENTS.md from a repo scan"),
    ("model", "Switch model for this session"),
    ("new", "Start a new session"),
    ("personality", "Set a predefined personality"),
    (
        "plan",
        "Write a markdown implementation plan without executing",
    ),
    ("queue", "Queue a prompt for the next turn"),
    ("reasoning", "Manage reasoning effort and display"),
    ("resume", "Resume a previously named session"),
    ("retry", "Retry the last message"),
    (
        "review",
        "Spawn a subagent to review the work just discussed",
    ),
    ("rollback", "List or restore filesystem checkpoints"),
    ("sessions", "Browse and resume previous sessions"),
    ("skills", "Search, install, inspect or manage skills"),
    ("status", "Show session, model, token and context info"),
    ("steer", "Inject a message after the next tool call"),
    ("stop", "Kill all running background processes"),
    ("title", "Set a title for the current session"),
    ("tools", "Manage tools"),
    ("undo", "Back up user turns and re-prompt"),
    ("usage", "Show token usage and rate limits"),
    ("yolo", "Toggle skipping dangerous-command approvals"),
];

/// Whether `hermes mcp list` shows the server `name` (its name opens a row).
pub fn lists_mcp_server(list: &str, name: &str) -> bool {
    list.lines()
        .any(|l| l.split_whitespace().next() == Some(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kanban_cards_are_read_leniently_and_bounded() {
        use crate::application::harness::TaskBoard;
        let cards = Kanban.cards(
            r#"[{"id":"t_1","title":"Schema","status":"done","assignee":"default","tenant":"p/s"},
                {"id":"t_2","title":"Routes","status":"running"},
                {"title":"no id"}, 7]"#,
        );
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].assignee, "default");
        assert_eq!(cards[1].assignee, "");
        assert!(!Kanban.is_open(&cards[0].status));
        assert!(Kanban.is_open(&cards[1].status));
        assert!(Kanban.is_open("blocked"));
        // Anything that is not the list is no cards, never an error.
        assert!(Kanban.cards("").is_empty());
        assert!(Kanban.cards(r#"{"error":"no board"}"#).is_empty());
        let long = format!(r#"[{{"id":"t","title":"{}"}}]"#, "x".repeat(500));
        assert_eq!(Kanban.cards(&long)[0].title.chars().count(), 200);
        let many = format!("[{}]", vec![r#"{"id":"t"}"#; 150].join(","));
        assert_eq!(Kanban.cards(&many).len(), 100);
    }

    #[test]
    fn kanban_commands_stay_on_clashs_board() {
        use crate::application::harness::TaskBoard;
        for args in [
            Kanban.ensure_args(),
            Kanban.dispatch_args(),
            Kanban.list_args("p/s"),
        ] {
            assert_eq!(args[..3], ["kanban", "--board", "clash"]);
        }
        assert_eq!(
            Kanban.list_args("p/s")[3..],
            ["list", "--tenant=p/s", "--json"]
        );
        assert_eq!(Kanban.list_args("-x/s")[4], "--tenant=-x/s");
    }

    #[test]
    fn a_clash_title_round_trips_and_nothing_else_names_an_id() {
        assert_eq!(session_title("abc"), "clash:abc");
        assert_eq!(clash_id_of_title("clash:abc"), Some("abc"));
        assert_eq!(clash_id_of_title("clash:"), None);
        assert_eq!(clash_id_of_title("Getting started"), None);
        assert_eq!(
            Hermes.fresh_args("abc", ""),
            ["chat", "-c", "clash:abc", "--create-if-missing"]
        );
    }

    #[test]
    fn mcp_list_rows_are_read_by_name() {
        let list = "  Name  Transport  Tools  Status\n  claude-in-chrome  /usr/bin/claude  all  ✓ enabled\n  clash-browser  clash  all  ✓ enabled\n";
        assert!(lists_mcp_server(list, "claude-in-chrome"));
        assert!(lists_mcp_server(list, "clash-browser"));
        assert!(!lists_mcp_server(
            "  linear  https://x  all\n",
            "clash-browser"
        ));
    }
}
