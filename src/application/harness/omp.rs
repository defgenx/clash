//! oh-my-pi (`omp`).

use super::{builtin_names, plain_token, Harness, ModelOption, StatusReport};
use crate::application::agent_console::{
    status_parts, AgentConsole, DraftAside, DraftBack, EffortSwitch, Interjection, ModeChoice,
    ModeSwitch, ModeVia, ModelSwitch, PanelShape,
};
use crate::application::autonomy::{exact, nearest, Autonomy, Mapping};
use crate::application::remote::{leaves_on_esc, DialogShape};
use crate::domain::entities::AgentKind;

pub struct Omp;

/// The env var listing the config overlays omp layers over the user's own
/// `config.yml` for one run.
pub const CONFIG_FILES_ENV: &str = "PI_CONFIG_FILES";

/// The chat models `omp models --json` lists, each by its exact selector
/// (`openrouter/anthropic/claude-…`), grouped by provider. Unreadable JSON
/// lists nothing.
pub fn parse_omp_models(json: &str) -> Vec<ModelOption> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let mut out: Vec<ModelOption> = Vec::new();
    for m in v["models"].as_array().into_iter().flatten() {
        let kind = m["kind"].as_str().unwrap_or("chat");
        let selector = m["selector"].as_str().unwrap_or("").trim();
        if kind != "chat" || !plain_token(selector) || out.iter().any(|o| o.value == selector) {
            continue;
        }
        let provider = m["provider"].as_str().unwrap_or("").trim();
        let name = m["name"].as_str().map(str::trim).filter(|n| !n.is_empty());
        out.push(ModelOption {
            value: selector.into(),
            label: name.unwrap_or(selector).into(),
            detail: selector.into(),
            group: provider.into(),
            efforts: None,
        });
    }
    out
}

impl Harness for Omp {
    fn kind(&self) -> AgentKind {
        AgentKind::Omp
    }
    fn label(&self) -> &'static str {
        "OMP"
    }
    fn short(&self) -> &'static str {
        "OMP"
    }
    fn glyph(&self) -> (&'static str, &'static str) {
        ("Ω", "blue")
    }
    fn full_name(&self) -> &'static str {
        "OMP (oh-my-pi)"
    }
    fn aliases(&self) -> &'static [&'static str] {
        &["o"]
    }
    fn console(&self) -> &'static dyn AgentConsole {
        &Omp
    }

    /// `--resume <bucket>/<ts>_<id>.jsonl`: the runtime seeds the file, omp
    /// resumes it, so the file name's suffix is the session id.
    fn fresh_args(&self, _id: &str, seeded: &str) -> Vec<String> {
        vec!["--resume".into(), seeded.into()]
    }
    /// The transcript file; omp appends to it in place.
    fn resume_args(&self, target: &str) -> Vec<String> {
        vec!["--resume".into(), target.into()]
    }
    fn effort_args(&self, effort: &str) -> Vec<String> {
        vec![format!("--thinking={effort}")]
    }
    fn tool_args(&self, tools: &[String], _disallowed: &[String]) -> Vec<String> {
        let names = builtin_names(tools);
        if names.is_empty() {
            Vec::new()
        } else {
            vec![format!("--tools={}", names.join(","))]
        }
    }
    fn enforces(&self) -> super::Enforces {
        super::Enforces {
            tools: true,
            disallowed: false,
        }
    }

    /// OMP has no read-only start; asking before every tool is the closest
    /// thing that changes nothing unseen.
    fn autonomy(&self, level: Autonomy) -> Mapping {
        match level {
            Autonomy::Look => nearest(&["--approval-mode=always-ask"]),
            Autonomy::Ask => exact(&["--approval-mode=always-ask"]),
            Autonomy::Edits => exact(&["--approval-mode=write"]),
            Autonomy::Auto => nearest(&["--approval-mode=write"]),
            Autonomy::Full => exact(&["--approval-mode=yolo"]),
        }
    }
    fn model_presets(&self) -> &'static [(&'static str, &'static str, &'static str)] {
        &[
            ("opus", "opus", "OMP model alias"),
            ("sonnet", "sonnet", "OMP model alias"),
        ]
    }
    fn model_hint(&self) -> &'static str {
        "a model omp knows (opus, openai/gpt-5.2…), one word"
    }

    /// omp resolves a subagent's model as: a per-call model, then
    /// `task.agentModelOverrides[<agent>]`, then the agent's own `model` (the
    /// general-purpose `task` agent's is the `@task` role), then the
    /// session's model — so both the role and the override for `task` are
    /// set. Overlays deep-merge over the user's `config.yml`.
    fn subagent_overlay(&self, model: &str) -> Option<String> {
        // A JSON string is a valid YAML scalar, and model ids carry `:` and `/`.
        let m = serde_json::to_string(model.trim()).unwrap_or_else(|_| "\"\"".into());
        Some(format!(
            "# Written by clash from workflows.omp_subagent_model — regenerated on every\n\
             # workflow launch, so edits here are overwritten.\n\
             modelRoles:\n  task: {m}\n\
             task:\n  agentModelOverrides:\n    task: {m}\n"
        ))
    }
    /// The overlay is appended to any the user already passes: the variable
    /// is a list, and replacing it would drop theirs.
    fn subagent_env(
        &self,
        _model: &str,
        overlay: Option<&str>,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<(String, String)> {
        let Some(overlay) = overlay.filter(|o| !o.is_empty()) else {
            return Vec::new();
        };
        let sep = if cfg!(windows) { ";" } else { ":" };
        let inherited = env(CONFIG_FILES_ENV).unwrap_or_default();
        let inherited = inherited.trim_matches(|c| c == ':' || c == ';');
        let value = if inherited.is_empty() {
            overlay.to_string()
        } else {
            format!("{inherited}{sep}{overlay}")
        };
        vec![(CONFIG_FILES_ENV.to_string(), value)]
    }

    fn keeps_transcript(&self) -> bool {
        true
    }
    fn analyst_flags(&self) -> &'static [&'static str] {
        &[
            "--tools=read,write,edit,grep,glob,todo",
            "--approval-mode=write",
        ]
    }
    /// `-e` goes first: a caller's initial prompt is positional, and
    /// anything after a `--` in it would read as message text.
    fn with_status_hook(&self, args: &[String], hook: &str) -> Option<Vec<String>> {
        let mut out = vec!["-e".to_string(), hook.to_string()];
        out.extend_from_slice(args);
        Some(out)
    }
    fn status_report(&self) -> Option<StatusReport> {
        Some(StatusReport {
            row: "omp-hooks",
            name: "OMP status extension",
            guide: &["clash loads its extension into every OMP session it starts. Press Install to write it again."],
            enable: None,
        })
    }
    /// `<ts>_<id>.jsonl` → `<id>`.
    fn transcript_session_id<'a>(&self, file_name: &'a str) -> Option<&'a str> {
        let (_, id) = file_name.strip_suffix(".jsonl")?.split_once('_')?;
        (!id.is_empty()).then_some(id)
    }
    /// `omp`, or a JS runtime (`bun`/`node`) running an `omp` script — how
    /// omp's `#!/usr/bin/env bun` shebang shows up in `ps`.
    fn runs_command(&self, command: &str) -> bool {
        let base = |t: &str| t.rsplit('/').next().unwrap_or(t).to_string();
        let mut tokens = command.split_whitespace();
        match tokens.next().map(base).as_deref() {
            Some("omp") => true,
            Some("bun" | "node") => tokens.next().is_some_and(|t| base(t) == "omp"),
            _ => false,
        }
    }
    fn skill_token(&self, name: &str) -> Option<&'static str> {
        Some(match name {
            "ask" => "ask",
            "multi" => "multi: true",
            "subagent" => "task",
            "harness" => "OMP",
            _ => return None,
        })
    }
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

impl AgentConsole for Omp {
    fn label(&self) -> &'static str {
        "OMP"
    }

    /// It reads LF as Ctrl+J, which inserts a newline.
    fn newline(&self) -> &'static str {
        "\n"
    }

    fn choice_markers(&self) -> &'static [char] {
        &['❯', '→', '›']
    }

    fn builtins(&self) -> &'static [(&'static str, &'static str)] {
        BUILTINS
    }

    /// Enter while it works steers the turn: it reads the message after the
    /// tool call under way.
    fn interjection(&self) -> Interjection {
        Interjection::Typed
    }

    /// Ctrl+U and Ctrl+K cut what is before and after the cursor, line by
    /// line, into one text that Ctrl+Y puts back.
    fn draft_aside(&self) -> Option<DraftAside> {
        Some(DraftAside {
            put: &[b"\x15", b"\x0b"],
            back: Some(DraftBack {
                key: b"\x19",
                ready: |_| true,
            }),
        })
    }

    fn panel(&self) -> Option<PanelShape> {
        Some(PanelShape::Boxed(leaves_on_esc))
    }

    /// Its `ask` and permission dialogs list options without numbers.
    fn dialog(&self) -> DialogShape {
        DialogShape {
            typed: Some(|label| label == "Other"),
            steps: Some(" answered"),
            listed: true,
            ..DialogShape::of(self.choice_markers())
        }
    }

    /// Alt+Shift+P toggles plan mode; Shift+Tab is its thinking level, which
    /// `effort_switch` sets by name.
    fn mode(&self) -> Option<ModeSwitch> {
        Some(ModeSwitch {
            via: ModeVia::Key("alt-shift-p"),
            chord: "alt+shift+KeyP",
            label: "⌥⇧P Mode",
            title: "OMP's mode (Alt+Shift+P toggles plan mode)",
            modes: &[
                ModeChoice {
                    name: "default",
                    label: "Default",
                    detail: "Works as its settings say",
                    start: None,
                },
                ModeChoice {
                    name: "plan mode",
                    label: "Plan",
                    detail: "Plans before it changes anything",
                    start: None,
                },
            ],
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

/// OMP's commands, as named by its own usage and help strings.
const BUILTINS: &[(&str, &str)] = &[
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
