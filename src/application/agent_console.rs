//! What differs between the agent CLIs a clash session can run, as one
//! interface: its slash-command built-ins, how it takes input while it works,
//! the named keys that interrupt it or cycle its mode, and where its
//! custom commands live. The send decision (`conversation_input`), the `/`
//! menu (`slash_commands`) and the capabilities the Conversation composer
//! drives its controls from all ask the console, never the agent's name, so a
//! CLI that lacks a capability keeps the trait's default and a new CLI is one
//! more implementation (`docs/gui.md` → *Conversation and subagents*).

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::application::remote::DialogShape;
use crate::domain::entities::AgentKind;

/// Every agent kind, for tests.
/// Claude Code's mode, from its footer: `⏵⏵ auto mode on (shift+tab to
/// cycle)` names it, and the default mode shows `? for shortcuts` instead.
/// Neither on screen (a dialog covers the footer): unknown.
fn claude_mode(lines: &[String]) -> Option<String> {
    let tail = &lines[lines.len().saturating_sub(8)..];
    let named = tail.iter().rev().find_map(|l| {
        let (before, _) = l.split_once("(shift+tab to cycle)")?;
        let name = before
            .rsplit('·')
            .next()?
            .trim_matches(|c: char| !c.is_alphanumeric())
            .trim_end_matches(" on");
        (!name.is_empty()).then(|| name.to_string())
    });
    named.or_else(|| {
        tail.iter()
            .any(|l| l.contains("? for shortcuts"))
            .then(|| "default".to_string())
    })
}

#[cfg(test)]
pub const ALL: [AgentKind; 3] = [AgentKind::Claude, AgentKind::Omp, AgentKind::Hermes];

/// The status line at the foot of a screen, as its ` · ` separated parts.
/// `None` when the last line is not one (a dialog covers it).
fn status_parts(lines: &[String]) -> Option<Vec<&str>> {
    let last = lines.iter().rev().find(|l| !l.trim().is_empty())?;
    let parts: Vec<&str> = last.split(" · ").map(str::trim).collect();
    (parts.len() >= 3).then_some(parts)
}

/// OMP's mode, from its status line: a `🗺 Plan` part while plan mode is on
/// (`🗺 Plan ⏸` while paused), none otherwise.
fn omp_mode(lines: &[String]) -> Option<String> {
    let plan = status_parts(lines)?.into_iter().find_map(|part| {
        let mut words = part.split_whitespace().skip(1);
        (words.next() == Some("Plan")).then(|| words.next().is_some())
    });
    let name = match plan {
        Some(true) => "plan paused",
        Some(false) => "plan mode",
        None => "default",
    };
    Some(name.to_string())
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

/// How a mode switch reaches the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModeVia {
    /// A name from `application::remote::key_bytes`.
    Key(&'static str),
    /// A slash command of the console, sent as a message.
    Command(&'static str),
}

/// What changes an agent's mode, with the words its button uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ModeSwitch {
    #[serde(flatten)]
    pub via: ModeVia,
    /// The keys that run it from the composer: modifiers then a
    /// `KeyboardEvent.code`, joined by `+`. The agent's own where it has one.
    pub chord: &'static str,
    pub label: &'static str,
    pub title: &'static str,
}

/// How a session's model is changed from its prompt: `/<command> <model>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ModelSwitch {
    /// The slash command, without the slash.
    pub command: &'static str,
}

/// How a session's reasoning effort is set from its prompt:
/// `/<command> <level>`, one of `levels` (the bare command opens a picker in
/// the agent's terminal, which the conversation never shows).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct EffortSwitch {
    /// The slash command, without the slash.
    pub command: &'static str,
    /// The levels it takes, lowest first; any special word last.
    pub levels: &'static [&'static str],
}

/// How an agent takes a message sent while it works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interjection {
    /// It does not: the message waits for the agent's prompt.
    Never,
    /// Typed text is taken as it is (Claude Code).
    Typed,
    /// Only through a slash command that takes the text as its argument.
    Command(&'static str),
}

impl Interjection {
    pub fn is_taken(self) -> bool {
        self != Self::Never
    }

    /// The word the frontend reads the strategy by.
    pub fn via(self) -> Option<&'static str> {
        match self {
            Self::Never => None,
            Self::Typed => Some("type"),
            Self::Command(_) => Some("command"),
        }
    }

    /// The text to paste for `message`, or `None` when the agent takes none.
    pub fn apply(self, message: &str) -> Option<String> {
        match self {
            Self::Never => None,
            Self::Typed => Some(message.to_string()),
            Self::Command(command) => Some(format!("{command} {message}")),
        }
    }
}

/// What the frontend may offer for a session of one agent
/// (`caps` on `get_session_turns`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub label: &'static str,
    /// Typed input is taken while the agent works.
    pub interject: bool,
    /// How: `"type"` (typed as is) or `"command"` (through a slash command);
    /// `null` where it is not taken.
    pub interject_via: Option<&'static str>,
    pub mode: Option<ModeSwitch>,
    /// How its model is switched, when it can be.
    pub model_switch: Option<ModelSwitch>,
    /// How its reasoning effort is set, when it can be.
    pub effort_switch: Option<EffortSwitch>,
    /// The named key that interrupts the agent's turn.
    pub stop_key: &'static str,
    /// Milliseconds after a stop during which a second one is refused, where
    /// pressing it again does more than stop.
    pub stop_guard_ms: Option<u64>,
    /// The `source`s its `/` menu can hold.
    pub command_sources: Vec<&'static str>,
    /// Its panels are read off the screen by their rule (`panel_rule`).
    pub screen_panels: bool,
}

pub trait AgentConsole: Sync {
    fn label(&self) -> &'static str;

    /// The slash commands the CLI's own registry or documentation names:
    /// `(name, description)`.
    fn builtins(&self) -> &'static [(&'static str, &'static str)];

    /// How a message is taken mid-turn. Where it is not, it waits for the
    /// agent's prompt.
    fn interjection(&self) -> Interjection {
        Interjection::Never
    }

    /// Its own commands run when submitted, even mid-turn, though other
    /// typed text waits for its prompt.
    fn commands_mid_turn(&self) -> bool {
        self.interjection() == Interjection::Typed
    }

    /// The characters a dialog draws before the highlighted option
    /// (`remote::screen_prompt` reads a numbered list as a question only with
    /// one, or a question line above it).
    fn choice_markers(&self) -> &'static [char] {
        &['❯']
    }

    /// The character of the full-width rule the agent draws above a panel
    /// that takes the place of its input box (settings, usage, a picker), for
    /// `conversation_input::screen_panel`. `None` where no such rule exists.
    fn panel_rule(&self) -> Option<char> {
        None
    }

    /// How the agent draws its dialogs, for `remote::screen_prompt`.
    fn dialog(&self) -> DialogShape {
        DialogShape::of(self.choice_markers())
    }

    /// The mode the screen says the agent is in, for a console that switches
    /// one (`mode`). `None` when the screen does not say.
    fn mode_on_screen(&self, _lines: &[String]) -> Option<String> {
        None
    }

    /// The named key that interrupts the current turn.
    fn stop_key(&self) -> &'static str {
        "esc"
    }

    /// How long a second press of the stop key is refused after the first,
    /// when a second press means something else (it exits).
    fn stop_guard_ms(&self) -> Option<u64> {
        None
    }

    /// What switches the agent's mode, when it has one.
    fn mode(&self) -> Option<ModeSwitch> {
        None
    }

    /// The slash command that switches the session's model, when it has one.
    fn model_switch(&self) -> Option<ModelSwitch> {
        None
    }

    /// The slash command that sets the session's reasoning effort, when it has one.
    fn effort_switch(&self) -> Option<EffortSwitch> {
        None
    }

    /// Folders of custom command files (`name.md`, a subfolder a namespace),
    /// for a session in `cwd` of an agent whose own folder is `agent_dir`.
    fn command_folders(&self, _agent_dir: &Path, _cwd: &str) -> Vec<PathBuf> {
        Vec::new()
    }

    /// Whether custom commands are files (`command_folders` lists where).
    fn command_files(&self) -> bool {
        false
    }

    /// Whether enabled plugins add commands and skills of their own.
    fn plugins(&self) -> bool {
        false
    }

    fn capabilities(&self) -> Capabilities {
        let mut command_sources = vec!["builtin"];
        if self.command_files() {
            command_sources.push("command");
        }
        command_sources.push("skill");
        if self.plugins() {
            command_sources.push("plugin");
        }
        Capabilities {
            label: self.label(),
            interject: self.interjection().is_taken(),
            interject_via: self.interjection().via(),
            mode: self.mode(),
            model_switch: self.model_switch(),
            effort_switch: self.effort_switch(),
            stop_key: self.stop_key(),
            stop_guard_ms: self.stop_guard_ms(),
            command_sources,
            screen_panels: self.panel_rule().is_some(),
        }
    }
}

/// The console of `kind`: the one place an agent kind is matched.
pub fn console(kind: AgentKind) -> &'static dyn AgentConsole {
    match kind {
        AgentKind::Claude => &Claude,
        AgentKind::Omp => &Omp,
        AgentKind::Hermes => &Hermes,
    }
}

struct Claude;
struct Omp;
struct Hermes;

impl AgentConsole for Claude {
    fn label(&self) -> &'static str {
        "Claude Code"
    }

    fn panel_rule(&self) -> Option<char> {
        Some('▔')
    }

    fn builtins(&self) -> &'static [(&'static str, &'static str)] {
        CLAUDE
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
            title: "Cycle Claude Code's mode (Shift+Tab): ask, accept edits, plan…",
        })
    }

    fn mode_on_screen(&self, lines: &[String]) -> Option<String> {
        claude_mode(lines)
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

impl AgentConsole for Omp {
    fn label(&self) -> &'static str {
        "OMP"
    }

    fn choice_markers(&self) -> &'static [char] {
        &['❯', '→', '›']
    }

    fn builtins(&self) -> &'static [(&'static str, &'static str)] {
        OMP
    }

    /// Its editor runs a built-in slash command on submit, streaming or not.
    fn commands_mid_turn(&self) -> bool {
        true
    }

    /// Alt+Shift+P toggles plan mode; Shift+Tab is its thinking level, which
    /// `effort_switch` sets by name.
    fn mode(&self) -> Option<ModeSwitch> {
        Some(ModeSwitch {
            via: ModeVia::Key("alt-shift-p"),
            chord: "alt+shift+KeyP",
            label: "⌥⇧P Mode",
            title: "Toggle OMP's plan mode (Alt+Shift+P): it plans before it changes anything",
        })
    }

    fn mode_on_screen(&self, lines: &[String]) -> Option<String> {
        omp_mode(lines)
    }

    /// `/model <selector>` switches at once (fuzzy ids, `provider/id`); the
    /// bare command opens OMP's own picker, which the conversation never shows.
    fn model_switch(&self) -> Option<ModelSwitch> {
        Some(ModelSwitch { command: "model" })
    }

    /// `/effort <level>` sets the thinking level (Shift+Tab only cycles it);
    /// `auto` lets OMP choose per turn.
    fn effort_switch(&self) -> Option<EffortSwitch> {
        Some(EffortSwitch {
            command: "effort",
            levels: &[
                "off", "minimal", "low", "medium", "high", "xhigh", "max", "auto",
            ],
        })
    }
}

impl AgentConsole for Hermes {
    fn label(&self) -> &'static str {
        "Hermes"
    }

    fn builtins(&self) -> &'static [(&'static str, &'static str)] {
        HERMES
    }

    /// `/yolo` toggles approvals for the session; the chat CLI binds no key
    /// to it, so the composer borrows the one Hermes' own TUI uses.
    fn mode(&self) -> Option<ModeSwitch> {
        Some(ModeSwitch {
            via: ModeVia::Command("yolo"),
            chord: "shift+Tab",
            label: "⇧⇥ Mode",
            title: "Toggle Hermes' YOLO mode (/yolo): every command approved without asking",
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

/// Claude Code's built-ins and bundled skills, from its commands reference.
const CLAUDE: &[(&str, &str)] = &[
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

/// OMP's commands, as named by its own usage and help strings.
const OMP: &[(&str, &str)] = &[
    ("add-dir", "Add a workspace directory to this session"),
    (
        "btw",
        "Ask a side question, or browse this session's history of them",
    ),
    ("changelog", "Show changelog entries"),
    ("compact", "Manually compact the session context"),
    ("copy", "Copy the last code block, command or link"),
    ("fast", "Toggle fast mode"),
    ("fork", "Fork this session"),
    (
        "goal",
        "Toggle goal mode, a persistent objective for this session",
    ),
    ("jobs", "Show background jobs"),
    ("login", "Log in with an OAuth provider"),
    (
        "loop",
        "Re-run a prompt on an interval or until a condition holds",
    ),
    ("marketplace", "Manage plugin marketplaces"),
    ("mcp", "Manage MCP servers"),
    ("memory", "Manage memory"),
    ("model", "Switch model for this session"),
    (
        "plan",
        "Toggle plan mode, where the agent plans before executing",
    ),
    ("plugins", "View and manage installed plugins"),
    ("reload-plugins", "Reload all plugins"),
    (
        "remove-dir",
        "Remove a workspace directory from this session",
    ),
    ("rename", "Rename the current session"),
    ("resume", "Resume a different session"),
    ("session", "Show or configure the current session"),
    ("settings", "Open the settings menu"),
    ("slow", "Toggle slow mode"),
    ("stats", "Launch the local stats dashboard"),
    ("todo", "View or modify the agent's todo list"),
    ("usage", "Show provider usage and limits"),
];

/// Hermes' slash-command registry (`hermes_cli/commands.py`), without the
/// commands that only exist in its messaging gateway.
const HERMES: &[(&str, &str)] = &[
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::remote::key_bytes;

    #[test]
    fn claude_codes_mode_is_read_from_its_footer() {
        let screen = |last: &str| vec!["some output".to_string(), last.to_string()];
        let read = |last: &str| console(AgentKind::Claude).mode_on_screen(&screen(last));
        assert_eq!(
            read("  ⏵⏵ auto mode on (shift+tab to cycle) · esc to interrupt").as_deref(),
            Some("auto mode")
        );
        assert_eq!(
            read("  ⏸ plan mode on (shift+tab to cycle)").as_deref(),
            Some("plan mode")
        );
        assert_eq!(read("  ? for shortcuts").as_deref(), Some("default"));
        assert_eq!(read("│ 2. No │"), None, "a dialog covers the footer");
        assert_eq!(console(AgentKind::Omp).mode_on_screen(&screen("x")), None);
    }

    #[test]
    fn omp_and_hermes_modes_are_read_from_their_status_lines() {
        let screen = |last: &str| vec!["some output".to_string(), last.to_string()];
        let omp = |last: &str| console(AgentKind::Omp).mode_on_screen(&screen(last));
        assert_eq!(
            omp(" π · 🖥 host · ◉ GLM 5.3 · 🗺 Plan · 🗑 …/modes · 🆔 01a2").as_deref(),
            Some("plan mode")
        );
        assert_eq!(
            omp(" π · 🖥 host · ◉ GLM 5.3 · 🗺 Plan ⏸ · 🗑 …/modes").as_deref(),
            Some("plan paused")
        );
        assert_eq!(
            omp(" π · 🖥 host · ◉ GLM 5.3 · 🗑 …/My Plan · 🆔 01a2").as_deref(),
            Some("default"),
            "a folder named Plan is not the mode"
        );
        assert_eq!(omp("    ❯ 2 Notify me"), None, "no status line on screen");
        let hermes = |last: &str| console(AgentKind::Hermes).mode_on_screen(&screen(last));
        assert_eq!(
            hermes(" ☤ opus · ctx -- · 20s · ⚠ YOLO · …/modes  / commands · @ files").as_deref(),
            Some("YOLO")
        );
        assert_eq!(
            hermes(" ☤ opus · ctx -- · 54s · …/modes  / commands · @ files").as_deref(),
            Some("asks first")
        );
    }

    #[test]
    fn every_console_switches_its_mode_by_a_key_or_a_command_it_has() {
        for kind in ALL {
            let c = console(kind);
            let mode = c.mode().expect("every console has a mode");
            match mode.via {
                ModeVia::Key(key) => assert!(key_bytes(key).is_some(), "{kind:?}"),
                ModeVia::Command(name) => {
                    assert!(c.builtins().iter().any(|(n, _)| *n == name), "{kind:?}")
                }
            }
            let code = mode.chord.rsplit('+').next().unwrap();
            assert!(code == "Tab" || code.starts_with("Key"), "{kind:?}");
            assert!(
                mode.chord.contains("shift+"),
                "{kind:?}: never a key that types"
            );
        }
    }

    #[test]
    fn every_key_a_console_names_is_one_a_device_may_press() {
        for kind in ALL {
            let c = console(kind);
            assert!(key_bytes(c.stop_key()).is_some(), "{kind:?} stop key");
        }
    }

    #[test]
    fn every_agent_sets_its_effort_by_a_command_with_a_level() {
        let commands = ALL.map(|kind| console(kind).effort_switch().map(|e| e.command));
        assert_eq!(
            commands,
            [Some("effort"), Some("effort"), Some("reasoning")]
        );
        for kind in ALL {
            let e = console(kind).effort_switch().unwrap();
            assert!(!e.levels.is_empty(), "{kind:?}");
            for level in e.levels {
                assert!(
                    level.chars().all(|c| c.is_ascii_lowercase()),
                    "{kind:?} {level}"
                );
            }
        }
        // OMP's Shift+Tab cycles its thinking blind; its mode key is another.
        assert_ne!(
            console(AgentKind::Omp).mode().map(|m| m.via),
            Some(ModeVia::Key("shift-tab"))
        );
    }

    #[test]
    fn claude_code_keeps_everything_it_can_do() {
        let c = console(AgentKind::Claude).capabilities();
        assert!(c.interject);
        assert_eq!(c.stop_key, "esc");
        assert_eq!(c.mode.map(|m| m.via), Some(ModeVia::Key("shift-tab")));
        assert_eq!(c.command_sources, ["builtin", "command", "skill", "plugin"]);
        let folders = console(AgentKind::Claude).command_folders(Path::new("/c"), "/w");
        assert_eq!(
            folders,
            [
                PathBuf::from("/c/commands"),
                PathBuf::from("/w/.claude/commands")
            ]
        );
    }

    #[test]
    fn the_others_default_what_they_lack() {
        for kind in [AgentKind::Omp, AgentKind::Hermes] {
            let c = console(kind).capabilities();
            assert_eq!(c.command_sources, ["builtin", "skill"], "{kind:?}");
            assert!(!console(kind).command_files(), "{kind:?}");
            assert!(console(kind)
                .command_folders(Path::new("/c"), "/w")
                .is_empty());
        }
        assert!(!console(AgentKind::Omp).capabilities().interject);
        assert!(console(AgentKind::Hermes).capabilities().interject);
        assert_eq!(
            console(AgentKind::Hermes).capabilities().interject_via,
            Some("command")
        );
        assert_eq!(
            console(AgentKind::Claude).capabilities().interject_via,
            Some("type")
        );
        assert_eq!(console(AgentKind::Omp).capabilities().interject_via, None);
        // Only Hermes exits on a second Ctrl+C.
        for kind in ALL {
            assert_eq!(
                console(kind).capabilities().stop_guard_ms.is_some(),
                kind == AgentKind::Hermes
            );
        }
        assert_eq!(console(AgentKind::Omp).capabilities().stop_key, "esc");
        assert_eq!(console(AgentKind::Hermes).capabilities().stop_key, "ctrl-c");
        assert_eq!(
            console(AgentKind::Hermes)
                .capabilities()
                .mode
                .map(|m| m.via),
            Some(ModeVia::Command("yolo"))
        );
    }

    #[test]
    fn a_model_switch_names_a_command_the_console_lists() {
        for kind in ALL {
            let c = console(kind);
            let switch = c.model_switch().expect("every console switches models");
            assert!(
                c.builtins().iter().any(|(name, _)| *name == switch.command),
                "{kind:?}"
            );
        }
        let v = serde_json::to_value(console(AgentKind::Omp).capabilities()).unwrap();
        assert_eq!(v["modelSwitch"]["command"], "model");
    }

    #[test]
    fn capabilities_serialize_the_way_the_composer_reads_them() {
        let v = serde_json::to_value(console(AgentKind::Omp).capabilities()).unwrap();
        for field in [
            "label",
            "interject",
            "interjectVia",
            "mode",
            "modelSwitch",
            "effortSwitch",
            "stopKey",
            "stopGuardMs",
            "commandSources",
        ] {
            assert!(v.get(field).is_some(), "{field}");
        }
        assert_eq!(v["effortSwitch"]["command"], "effort");
        assert_eq!(v["effortSwitch"]["levels"][0], "off");
        let claude = serde_json::to_value(console(AgentKind::Claude).capabilities()).unwrap();
        assert_eq!(claude["mode"]["key"], "shift-tab");
    }

    #[test]
    fn an_interjection_is_the_text_or_the_command_that_takes_it() {
        assert_eq!(Interjection::Never.apply("hi"), None);
        assert_eq!(Interjection::Typed.apply("hi"), Some("hi".into()));
        assert_eq!(
            console(AgentKind::Hermes).interjection().apply("hi"),
            Some("/steer hi".into())
        );
        assert_eq!(console(AgentKind::Omp).interjection(), Interjection::Never);
    }

    #[test]
    fn a_console_with_command_files_names_folders_for_them() {
        for kind in ALL {
            let c = console(kind);
            assert_eq!(
                c.command_files(),
                !c.command_folders(Path::new("/c"), "/w").is_empty(),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn every_console_names_a_selection_marker() {
        for kind in ALL {
            assert!(!console(kind).choice_markers().is_empty(), "{kind:?}");
        }
    }

    #[test]
    fn every_agent_is_listed_once() {
        let mut labels: Vec<&str> = ALL.iter().map(|k| console(*k).label()).collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), ALL.len());
    }
}
