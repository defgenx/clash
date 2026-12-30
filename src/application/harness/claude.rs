//! Claude Code (`claude`).

use std::path::{Path, PathBuf};

use super::{
    builtin_names, default_model_option, model, plain_token, push_catalog, push_configured,
    push_presets, AgentModels, Enforces, Harness, ModelOption, StatusReport,
};
use crate::application::agent_console::{
    AgentConsole, DraftAside, EffortSwitch, Interjection, ModeChoice, ModeSwitch, ModeVia,
    ModelSwitch, PanelShape,
};
use crate::application::autonomy::{exact, nearest, Autonomy, Mapping};
use crate::application::remote::DialogShape;
use crate::domain::entities::AgentKind;

pub struct Claude;

/// How Claude Code is installed.
const INSTALL: &str = "npm install -g @anthropic-ai/claude-code";

/// Offered only while Claude Code does not answer with its own list
/// ([`parse_claude_models`]): `(id, name, detail)`.
const PRESETS: [(&str, &str, &str); 4] = [
    ("claude-opus-5-6", "Opus 5.6", "claude-opus-5-6"),
    ("claude-fable-5-2", "Fable 5.2", "claude-fable-5-2"),
    ("claude-sonnet-5-6", "Sonnet 5.6", "claude-sonnet-5-6"),
    ("claude-haiku-5-5", "Haiku 5.5", "claude-haiku-5-5"),
];

/// Asks Claude Code for its model list over its SDK protocol: `initialize`
/// alone, so no prompt is sent and no session is saved.
pub const LIST_MODELS_ARGS: [&str; 8] = [
    "-p",
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--verbose",
    "--no-session-persistence",
    "--strict-mcp-config",
];
pub const LIST_MODELS_REQUEST: &str =
    "{\"type\":\"control_request\",\"request_id\":\"models\",\"request\":{\"subtype\":\"initialize\"}}\n";

/// The models in Claude Code's `initialize` answer, in its `/model` order,
/// each once by its full id: an alias (`opus`) is stored as the model it
/// stands for, which is what a transcript names. Any other output lists nothing.
pub fn parse_claude_models(out: &str) -> Vec<ModelOption> {
    let answer = out
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v["type"] == "control_response");
    let mut models: Vec<ModelOption> = Vec::new();
    let listed = answer
        .as_ref()
        .and_then(|v| v["response"]["response"]["models"].as_array());
    let says_efforts = listed.is_some_and(|l| l.iter().any(|m| m["supportsEffort"] == true));
    for m in listed.into_iter().flatten() {
        let text = |k: &str| m[k].as_str().map(str::trim).filter(|s| !s.is_empty());
        let Some(value) = text("value").filter(|v| *v != "default") else {
            continue;
        };
        let id = text("resolvedModel").unwrap_or(value);
        if !plain_token(id) || models.iter().any(|o| o.value == id) {
            continue;
        }
        let levels = m["supportedEffortLevels"].as_array();
        models.push(ModelOption {
            group: if m["overflow"] == true { "older" } else { "" }.into(),
            efforts: says_efforts.then(|| {
                let levels = levels.into_iter().flatten();
                levels
                    .filter_map(|l| l.as_str().map(str::to_string))
                    .collect()
            }),
            ..model(
                id,
                text("displayName").unwrap_or(id),
                text("description").unwrap_or(id),
            )
        });
    }
    models
}

/// The name Claude Code shows for a model id: `claude-opus-5-6` is *Opus
/// 5.6*, a dated id included. `None` for an id of another shape.
pub fn claude_model_name(id: &str) -> Option<String> {
    let mut parts = id.strip_prefix("claude-")?.split('-');
    let family = parts.next().filter(|f| is_family(f))?;
    let mut version: Vec<&str> = parts.collect();
    if version.len() > 1 && version.last().is_some_and(|d| d.len() == 8) {
        version.pop();
    }
    if !is_version(&version) {
        return None;
    }
    let (first, rest) = family.split_at(1);
    Some(format!(
        "{}{rest} {}",
        first.to_uppercase(),
        version.join(".")
    ))
}

/// The id behind a name Claude Code shows: *Opus 5.6* is `claude-opus-5-6`.
pub fn claude_model_id(name: &str) -> Option<String> {
    let (family, version) = name.trim().split_once(' ')?;
    let family = family.to_lowercase();
    let version: Vec<&str> = version.split('.').collect();
    (is_family(&family) && is_version(&version))
        .then(|| format!("claude-{family}-{}", version.join("-")))
}

fn is_family(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase())
}

/// One or two numbers (`5`, `5.6`).
fn is_version(parts: &[&str]) -> bool {
    matches!(parts.len(), 1 | 2)
        && parts
            .iter()
            .all(|p| matches!(p.len(), 1 | 2) && p.bytes().all(|b| b.is_ascii_digit()))
}

impl Harness for Claude {
    fn kind(&self) -> AgentKind {
        AgentKind::Claude
    }
    fn label(&self) -> &'static str {
        "Claude Code"
    }
    fn short(&self) -> &'static str {
        "CC"
    }
    fn glyph(&self) -> (&'static str, &'static str) {
        ("✻", "accent")
    }
    fn aliases(&self) -> &'static [&'static str] {
        &["c"]
    }
    fn console(&self) -> &'static dyn AgentConsole {
        &Claude
    }

    fn fresh_args(&self, id: &str, _seeded: &str) -> Vec<String> {
        vec!["--session-id".into(), id.into()]
    }
    /// `--resume <conversation>` forks it; the fork is chased in the registry.
    fn resume_args(&self, target: &str) -> Vec<String> {
        vec!["--resume".into(), target.into()]
    }
    /// The prompt goes **first**: its variadic flags (`--add-dir`,
    /// `--allowedTools`) swallow every later bare argument.
    fn with_prompt(&self, mut args: Vec<String>, prompt: &str) -> Vec<String> {
        args.insert(0, prompt.into());
        args
    }
    fn effort_args(&self, effort: &str) -> Vec<String> {
        vec!["--effort".into(), effort.into()]
    }
    /// `--tools` limits the built-in tools; `--disallowedTools` takes rules.
    fn tool_args(&self, tools: &[String], disallowed: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        let names = builtin_names(tools);
        if !names.is_empty() {
            out.push("--tools".into());
            out.push(names.join(","));
        }
        if !disallowed.is_empty() {
            out.push("--disallowedTools".into());
            out.extend(disallowed.iter().cloned());
        }
        out
    }
    fn enforces(&self) -> Enforces {
        Enforces {
            tools: true,
            disallowed: true,
        }
    }
    fn allow_args(&self, rules: &[String]) -> Vec<String> {
        if rules.is_empty() {
            return Vec::new();
        }
        let mut out = vec!["--allowedTools".to_string()];
        out.extend(rules.iter().cloned());
        out
    }
    fn add_dir_args(&self, dir: &str) -> Vec<String> {
        vec!["--add-dir".into(), dir.into()]
    }
    /// A first line `/<skill>` runs that skill, the rest of the message its input.
    fn skill_line(&self, skill: &str) -> Option<String> {
        Some(format!("/{skill}"))
    }

    fn autonomy(&self, level: Autonomy) -> Mapping {
        match level {
            // Plan mode writes nothing at all — not even a keeper's own
            // notebook — so Look asks before every change instead.
            Autonomy::Look => Mapping {
                native: "its default: asks before every change".into(),
                ..nearest(&[])
            },
            Autonomy::Ask => exact(&[]),
            Autonomy::Edits => exact(&["--permission-mode", "acceptEdits"]),
            Autonomy::Auto => exact(&["--permission-mode", "auto"]),
            Autonomy::Full => exact(&["--permission-mode", "bypassPermissions"]),
        }
    }
    fn default_autonomy(&self) -> Autonomy {
        Autonomy::Auto
    }
    fn model_presets(&self) -> &'static [(&'static str, &'static str, &'static str)] {
        &PRESETS
    }
    /// Its own list, or the presets while it gives none; both come before the
    /// configured model, as they carry the names Claude Code shows.
    fn models(&self, m: &AgentModels) -> Vec<ModelOption> {
        let mut out = vec![default_model_option()];
        if m.catalog.is_empty() {
            push_presets(&mut out, self.model_presets());
        }
        push_catalog(&mut out, &m.catalog);
        push_configured(&mut out, m);
        out
    }
    fn valid_model(&self, model: &str) -> bool {
        crate::application::teams::valid_model(model)
    }
    fn model_hint(&self) -> &'static str {
        "sonnet, opus, haiku, fable, inherit or a model id"
    }
    fn sizes_reviews(&self) -> bool {
        true
    }
    fn keeps_transcript(&self) -> bool {
        true
    }
    fn work_in_transcript(&self) -> bool {
        true
    }

    /// The model alone is only a fallback: a per-call `model`, agent
    /// frontmatter and the built-in Explore agent all beat it, so the force
    /// flag goes with it.
    fn subagent_env(
        &self,
        model: &str,
        _overlay: Option<&str>,
        _env: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<(String, String)> {
        vec![
            ("CLAUDE_CODE_SUBAGENT_MODEL".to_string(), model.to_string()),
            (
                "CLAUDE_CODE_SUBAGENT_MODEL_FORCE".to_string(),
                "1".to_string(),
            ),
        ]
    }

    /// `dontAsk` refuses whatever is not allowed, without a prompt. File
    /// tools match `Edit(…)` rules only: a `Write(…)` rule is ignored.
    fn analyst_flags(&self) -> &'static [&'static str] {
        &[
            "--permission-mode",
            "dontAsk",
            "--allowedTools",
            "Read Glob Grep Edit(./runs/**) Skill TodoWrite",
            "--disallowedTools",
            "AskUserQuestion Bash",
        ]
    }
    /// `--settings` merges over the user's own settings; a caller that
    /// brought its own `--settings` keeps it rather than passing it twice.
    fn with_status_hook(&self, args: &[String], hook: &str) -> Option<Vec<String>> {
        if args
            .iter()
            .any(|a| a == "--settings" || a.starts_with("--settings="))
        {
            return None;
        }
        let mut out = args.to_vec();
        out.extend(["--settings".to_string(), hook.to_string()]);
        Some(out)
    }
    fn status_report(&self) -> Option<StatusReport> {
        Some(StatusReport {
            row: "claude-hooks",
            name: "Claude Code status hooks",
            guide: &[
                "clash hands its hooks to every Claude Code session it starts (`claude --settings`): nothing goes into your own settings.json.",
                "Press Install to write them again, then start a session: this line turns to Working when it reports.",
            ],
            enable: None,
        })
    }
    fn install_command(&self) -> Option<&'static str> {
        Some(INSTALL)
    }
    fn setup_guide(&self) -> Vec<String> {
        vec![
            format!("Install Claude Code: `{INSTALL}`"),
            "Run `claude` once in a terminal and sign in.".into(),
            "Installed somewhere unusual? Name its binary in Settings › Claude Code.".into(),
        ]
    }
    fn insight_reader(&self) -> Option<super::InsightReader> {
        Some(crate::application::insights::read_line)
    }
    /// `<id>.jsonl`; an id never holds `_`, which OMP's names do.
    fn transcript_session_id<'a>(&self, file_name: &'a str) -> Option<&'a str> {
        file_name
            .strip_suffix(".jsonl")
            .filter(|id| !id.is_empty() && !id.contains('_'))
    }
    /// By executable basename, so `/Users/foo/claude-experiments/runner` is not one.
    fn runs_command(&self, command: &str) -> bool {
        command
            .split_whitespace()
            .next()
            .is_some_and(|t| t.rsplit('/').next() == Some("claude"))
    }
    fn skill_token(&self, name: &str) -> Option<&'static str> {
        Some(match name {
            "ask" => "AskUserQuestion",
            "multi" => "multiSelect: true",
            "subagent" => "Agent",
            "harness" => "Claude Code",
            _ => return None,
        })
    }
}

const MODES: &[ModeChoice] = &[
    ModeChoice {
        name: "manual mode",
        label: "Manual",
        detail: "Asks before it edits or runs a command",
        start: Some(&["--permission-mode", "manual"]),
    },
    ModeChoice {
        name: "accept edits",
        label: "Accept edits",
        detail: "Edits files without asking",
        start: Some(&["--permission-mode", "acceptEdits"]),
    },
    ModeChoice {
        name: "plan mode",
        label: "Plan",
        detail: "Plans before it changes anything",
        start: Some(&["--permission-mode", "plan"]),
    },
    ModeChoice {
        name: "auto mode",
        label: "Auto",
        detail: "Acts alone; risky actions are checked first",
        start: Some(&["--permission-mode", "auto"]),
    },
];

/// Claude Code's mode, from its footer: `⏵⏵ auto mode on` or `⏸ plan mode on`,
/// whose `(shift+tab to cycle)` is missing in manual mode and on a narrow
/// screen. An older version shows `? for shortcuts` in manual mode. Neither on
/// screen (a dialog covers the footer): unknown.
fn claude_mode(lines: &[String]) -> Option<String> {
    let tail = &lines[lines.len().saturating_sub(8)..];
    let named = tail.iter().rev().find_map(|l| {
        let (_, footer) = l.split_once("⏵⏵ ").or_else(|| l.split_once("⏸ "))?;
        let (name, rest) = footer.split_once(" on")?;
        let whole = rest.is_empty() || rest.starts_with(' ');
        (whole && !name.trim().is_empty()).then(|| name.trim().to_string())
    });
    named.or_else(|| {
        tail.iter()
            .any(|l| l.contains("? for shortcuts"))
            .then(|| "manual mode".to_string())
    })
}

impl AgentConsole for Claude {
    fn label(&self) -> &'static str {
        "Claude Code"
    }

    /// Ctrl+S stashes the prompt, and Claude Code puts it back by itself. On
    /// an empty box it would bring an older one back.
    fn draft_aside(&self) -> Option<DraftAside> {
        Some(DraftAside {
            put: &[b"\x13"],
            back: None,
        })
    }

    /// Its transcript records what a command printed.
    fn prints_answers(&self) -> bool {
        false
    }

    /// The input box's own since 2.1.358; `▔` in older versions.
    fn panel(&self) -> Option<PanelShape> {
        Some(PanelShape::Ruled(&['▔', '─']))
    }

    fn builtins(&self) -> &'static [(&'static str, &'static str)] {
        BUILTINS
    }

    /// Claude Code takes what is typed while it works.
    fn interjection(&self) -> Interjection {
        Interjection::Typed
    }

    fn mode(&self) -> Option<ModeSwitch> {
        Some(ModeSwitch {
            via: ModeVia::Key("shift-tab"),
            chord: "shift+Tab",
            label: "⇧⇥ Mode",
            title: "Claude Code's mode (Shift+Tab cycles it)",
            modes: MODES,
        })
    }

    fn mode_on_screen(&self, lines: &[String]) -> Option<String> {
        claude_mode(lines)
    }

    fn mode_named(&self, recorded: &str) -> Option<&'static str> {
        Some(match recorded {
            "default" | "manual" => "manual mode",
            "acceptEdits" => "accept edits",
            "plan" => "plan mode",
            "auto" => "auto mode",
            "bypassPermissions" => "bypass permissions",
            _ => return None,
        })
    }

    /// Its question dialog: a last option that takes text, a tab per
    /// question, and a footer that changes while the cursor is in the text.
    fn dialog(&self) -> DialogShape {
        DialogShape {
            typed: Some(|label| label.starts_with("Type something")),
            steps: Some("←/→ to switch"),
            editing: Some("to edit in"),
            ..DialogShape::of(self.choice_markers())
        }
    }

    /// `/model <name>` switches at once.
    fn model_switch(&self) -> Option<ModelSwitch> {
        Some(ModelSwitch { command: "model" })
    }

    /// `/effort <level>`; `auto` is the model's default.
    fn effort_switch(&self) -> Option<EffortSwitch> {
        Some(EffortSwitch {
            command: "effort",
            levels: &["low", "medium", "high", "xhigh", "max", "auto"],
        })
    }

    fn command_folders(&self, agent_dir: &Path, cwd: &str) -> Vec<PathBuf> {
        let mut folders = vec![agent_dir.join("commands")];
        if !cwd.is_empty() {
            folders.push(Path::new(cwd).join(".claude").join("commands"));
        }
        folders
    }

    fn command_files(&self) -> bool {
        true
    }

    fn plugins(&self) -> bool {
        true
    }
}

/// Claude Code's built-ins and bundled skills, from its commands reference.
const BUILTINS: &[(&str, &str)] = &[
    ("add-dir", "Add a working directory for file access"),
    ("advisor", "Enable or disable the advisor tool"),
    ("agents", "Manage subagents"),
    (
        "batch",
        "Orchestrate a large change across the codebase in parallel",
    ),
    ("branch", "Branch the conversation at this point"),
    (
        "btw",
        "Ask a side question without adding to the conversation",
    ),
    ("cd", "Move the session to another working directory"),
    ("clear", "Start a new conversation with empty context"),
    ("code-review", "Review the current diff or a pull request"),
    ("compact", "Summarize the conversation to free context"),
    ("config", "Open the settings"),
    ("context", "Show how the context window is used"),
    ("copy", "Copy the last response to the clipboard"),
    ("cost", "Show session cost and usage"),
    ("debug", "Enable debug logging and troubleshoot issues"),
    ("diff", "Review the changes in the working tree"),
    ("doctor", "Run a setup checkup"),
    ("effort", "Set the effort level"),
    ("exit", "Exit the CLI"),
    ("export", "Export the conversation as plain text"),
    ("fast", "Toggle fast mode"),
    ("focus", "Toggle the focus view"),
    ("goal", "Keep working across turns until a condition is met"),
    ("help", "Show help and the available commands"),
    ("hooks", "View hook configurations"),
    ("ide", "Manage IDE integrations"),
    ("init", "Initialize the project with a CLAUDE.md"),
    ("login", "Sign in to your Anthropic account"),
    ("logout", "Sign out of your Anthropic account"),
    (
        "loop",
        "Run a prompt repeatedly while the session stays open",
    ),
    ("mcp", "Manage MCP server connections"),
    ("memory", "Edit CLAUDE.md files and auto memory"),
    ("model", "Switch the model"),
    ("output-style", "List or switch output styles"),
    ("permissions", "Manage tool permission rules"),
    ("plan", "Enter plan mode"),
    ("plugin", "Manage plugins"),
    ("recap", "Summarize the current session in one line"),
    ("reload-plugins", "Reload all active plugins"),
    ("rename", "Rename the current session"),
    ("resume", "Resume a conversation"),
    ("review", "Review the current diff or a pull request"),
    (
        "rewind",
        "Rewind the conversation or the code to a previous point",
    ),
    (
        "schedule",
        "Create, update, list or run cloud scheduled tasks",
    ),
    (
        "security-review",
        "Analyze the branch's changes for security vulnerabilities",
    ),
    (
        "simplify",
        "Review the changed code for cleanup and apply the fixes",
    ),
    ("skills", "List the available skills"),
    ("status", "Show version, model, account and connectivity"),
    ("statusline", "Configure the status line"),
    ("tasks", "View and manage background work"),
    ("theme", "Change the color theme"),
    ("usage", "Show session cost, plan limits and activity"),
];
