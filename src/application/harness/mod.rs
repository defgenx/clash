//! Everything clash does differently per agent CLI, as one interface: a
//! [`Harness`] per [`AgentKind`], in its own file. Callers ask the harness,
//! never the kind, so a new agent CLI is one more implementation, one arm of
//! [`of`] and an entry in [`ALL`]; its IO half is
//! `infrastructure::harness::Runtime`. Pure.
//! Adding a harness: `docs/harnesses.md`.

pub mod claude;
pub mod claude_usage;
pub mod hermes;
pub mod omp;
pub mod omp_usage;

use std::collections::HashMap;

use serde::Serialize;

use crate::application::agent_console::{AgentConsole, ModeChoice};
use crate::application::autonomy::{self, Autonomy, Mapping};
use crate::domain::entities::AgentKind;

/// Every harness, in display order.
pub const ALL: [AgentKind; 3] = [AgentKind::Claude, AgentKind::Omp, AgentKind::Hermes];

/// The harness of `kind`: the one place an agent kind is matched.
pub fn of(kind: AgentKind) -> &'static dyn Harness {
    match kind {
        AgentKind::Claude => &claude::Claude,
        AgentKind::Omp => &omp::Omp,
        AgentKind::Hermes => &hermes::Hermes,
    }
}

/// Every harness, in [`ALL`] order.
pub fn all() -> impl Iterator<Item = &'static dyn Harness> {
    ALL.into_iter().map(of)
}

/// The kind a wire name or alias names (`claude`, `o`…), case and spaces
/// ignored; `None` for anything else, unlike the lenient `AgentKind::parse`.
pub fn named(s: &str) -> Option<AgentKind> {
    let s = s.trim().to_ascii_lowercase();
    all()
        .find(|h| h.kind().as_str() == s || h.aliases().contains(&s.as_str()))
        .map(|h| h.kind())
}

/// Every agent id for a message, in [`ALL`] order: "claude, omp or hermes".
pub fn ids_phrase() -> String {
    let ids: Vec<&str> = ALL.iter().map(|k| k.as_str()).collect();
    match ids.split_last() {
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// The efforts a team role may name; every harness takes all of them.
pub const EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

/// Which of a role's tool lists a harness enforces; one it does not is asked
/// of the member in its brief instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Enforces {
    pub tools: bool,
    pub disallowed: bool,
}

/// One transcript line into an Insights extract.
pub type InsightReader = fn(&str, &mut crate::application::insights::Extract);

/// How a harness's sessions report their status to clash (Connections).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusReport {
    /// The row's id: `<agent>-hooks`, or `<agent>-plugin` for a plugin.
    pub row: &'static str,
    pub name: &'static str,
    /// The row's guide while it is not working.
    pub guide: &'static [&'static str],
    /// `Some`: a plugin the agent loads itself once this command enables it;
    /// `None`: a file clash writes and hands to every session it starts.
    pub enable: Option<&'static str>,
}

/// What a frontend shows and decides of each harness without asking again
/// (`gui/dist/agents.js`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Descriptor {
    pub id: &'static str,
    pub label: &'static str,
    pub short: &'static str,
    pub full_name: &'static str,
    pub mark: &'static str,
    pub hue: &'static str,
    /// A badge's tooltip: "Runs on …".
    pub title: String,
    /// The agent clash falls back to (`AgentKind::default()`).
    pub base: bool,
    /// What Shift+Enter writes: a line break in its input, not a send.
    pub newline: &'static str,
    pub enforces: Enforces,
    pub keeps_transcript: bool,
    /// The command that enables its status plugin, where it has one.
    pub enable: Option<&'static str>,
    /// The modes a new session can start in (`Agents::with_mode`).
    pub start_modes: Vec<ModeChoice>,
}

/// The modes of `h` its command line can start a session in.
pub fn start_modes(h: &dyn Harness) -> impl Iterator<Item = &'static ModeChoice> {
    let modes = h.console().mode().map_or(&[][..], |m| m.modes);
    modes.iter().filter(|m| m.start.is_some())
}

/// Every harness, in clash's order.
pub fn descriptors() -> Vec<Descriptor> {
    all()
        .map(|h| Descriptor {
            id: h.kind().as_str(),
            label: h.label(),
            short: h.short(),
            full_name: h.full_name(),
            mark: h.glyph().0,
            hue: h.glyph().1,
            title: format!("Runs on {}", h.full_name()),
            base: h.kind() == AgentKind::default(),
            newline: h.console().newline(),
            enforces: h.enforces(),
            keeps_transcript: h.keeps_transcript(),
            enable: h.status_report().and_then(|r| r.enable),
            start_modes: start_modes(h).copied().collect(),
        })
        .collect()
}

/// Where a plugin of clash's stands in the agent's own config.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginState {
    /// Enabled: the agent loads it.
    On,
    /// Disabled by the user; clash never enables it again.
    Disabled,
    /// Never decided, so clash may enable it.
    Unset,
    /// Not in the agent's plugin folder: clash writes it at startup.
    Absent,
}

impl PluginState {
    /// The GUI's spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            PluginState::On => "on",
            PluginState::Disabled => "disabled",
            PluginState::Unset => "off",
            PluginState::Absent => "absent",
        }
    }
}

/// One agent CLI, as clash runs it. A method with a default is a capability
/// the CLI may lack; the default is what clash does without it.
pub trait Harness: Sync {
    fn kind(&self) -> AgentKind;
    /// Its name in prose (`Claude Code`).
    fn label(&self) -> &'static str;
    /// A two-or-three letter tag for chips (`CC`).
    fn short(&self) -> &'static str;
    /// Its name in full, for "Runs on …".
    fn full_name(&self) -> &'static str {
        self.label()
    }
    /// The mark on its turns in the Conversation view and its colour, one of
    /// the `.conv-glyph` hues in `gui/dist/style.css`. An empty mark is the
    /// label's first letter.
    fn glyph(&self) -> (&'static str, &'static str) {
        ("", "accent")
    }
    /// Extra names a typed answer may use for it (`c`).
    fn aliases(&self) -> &'static [&'static str] {
        &[]
    }
    /// What its interactive console takes and draws.
    fn console(&self) -> &'static dyn AgentConsole;

    // ── The command line ──

    /// Whether the PTY starts raw. Off for a CLI that prints with bare `\n`
    /// before taking the terminal (its lines would staircase).
    fn raw_startup(&self) -> bool {
        true
    }
    /// Argv starting a new session under clash id `id`; `seeded` is the
    /// session file its runtime prepared (empty when it prepares none).
    fn fresh_args(&self, id: &str, seeded: &str) -> Vec<String>;
    /// Argv resuming `target`, as its runtime resolved it.
    fn resume_args(&self, target: &str) -> Vec<String>;
    /// `args` with an initial prompt added.
    fn with_prompt(&self, mut args: Vec<String>, prompt: &str) -> Vec<String> {
        args.push(prompt.into());
        args
    }
    /// The flags that run `model` (trimmed, never empty).
    fn model_flags(&self, model: &str) -> Vec<String> {
        vec!["--model".into(), model.into()]
    }
    /// The effort flag for one of [`EFFORTS`].
    fn effort_args(&self, effort: &str) -> Vec<String>;
    /// The flags keeping a session to `tools` and away from `disallowed`, as
    /// far as [`Self::enforces`] says.
    fn tool_args(&self, _tools: &[String], _disallowed: &[String]) -> Vec<String> {
        Vec::new()
    }
    fn enforces(&self) -> Enforces {
        Enforces::default()
    }
    /// `args` with clash's status hook registered from the file `hook` (the
    /// runtime's `status_hook`); `None` where it takes none this way, or the
    /// caller already passed its own.
    fn with_status_hook(&self, _args: &[String], _hook: &str) -> Option<Vec<String>> {
        None
    }
    /// The Connections row for how its sessions report their status; `None`
    /// where they report none.
    fn status_report(&self) -> Option<StatusReport> {
        None
    }

    // ── Setup ──

    /// The command that installs the CLI, named when it is not found.
    fn install_command(&self) -> Option<&'static str> {
        None
    }
    /// The Connections guide shown while the CLI is not found.
    fn setup_guide(&self) -> Vec<String> {
        let l = self.label();
        vec![format!(
            "Optional. Install {l}, or name its binary in Settings › {l}, to start sessions with it."
        )]
    }
    /// Permission rules (`Bash(gh pr view:*)`) the session may use without
    /// asking; empty where the CLI takes none.
    fn allow_args(&self, _rules: &[String]) -> Vec<String> {
        Vec::new()
    }
    /// A folder the session may read and write besides its cwd.
    fn add_dir_args(&self, _dir: &str) -> Vec<String> {
        Vec::new()
    }
    /// The first line of a message that runs `skill`, where a message can.
    fn skill_line(&self, _skill: &str) -> Option<String> {
        None
    }

    // ── Autonomy and models ──

    /// What clash's `level` is here; a level with no equivalent maps to the
    /// nearest safer mode and says so.
    fn autonomy(&self, level: Autonomy) -> Mapping;
    fn default_autonomy(&self) -> Autonomy {
        Autonomy::Ask
    }
    /// Models clash offers besides the configured one and the catalog:
    /// `(value, label, detail)`.
    fn model_presets(&self) -> &'static [(&'static str, &'static str, &'static str)] {
        &[]
    }
    /// The models a keeper may pick: *Default*, the configured model, the
    /// presets, then the catalog, each once.
    fn models(&self, m: &AgentModels) -> Vec<ModelOption> {
        let mut out = vec![default_model_option()];
        push_configured(&mut out, m);
        push_presets(&mut out, self.model_presets());
        push_catalog(&mut out, &m.catalog);
        out
    }
    /// Whether a team role may name `model` (empty = its default).
    fn valid_model(&self, model: &str) -> bool {
        model_token(model)
    }
    /// What [`Self::valid_model`] accepts, for an error message.
    fn model_hint(&self) -> &'static str;
    /// Whether it writes a transcript clash can read runs from (a keeper's
    /// runs, the sessions it started).
    fn keeps_transcript(&self) -> bool {
        false
    }
    /// Whether its transcript says when a turn is over and which background
    /// jobs still run (`application::session_work`), so a keeper is put to
    /// sleep by it rather than by its screen.
    fn work_in_transcript(&self) -> bool {
        false
    }
    /// Whether review rounds are sized onto other models
    /// (`application::review_size`).
    fn sizes_reviews(&self) -> bool {
        false
    }

    // ── Subagents ──

    /// The body of the config overlay pinning its subagents to `model`, for
    /// a CLI that reads one ([`Self::subagent_env`] names its path).
    fn subagent_overlay(&self, _model: &str) -> Option<String> {
        None
    }
    /// The env pinning its subagents to `model`. `overlay` is where
    /// [`Self::subagent_overlay`] was written; `env` reads the inherited
    /// environment.
    fn subagent_env(
        &self,
        _model: &str,
        _overlay: Option<&str>,
        _env: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<(String, String)> {
        Vec::new()
    }

    // ── Facts other features read ──

    /// The Insights analyst's tool limits: read anywhere, write only under
    /// `runs/`, and nothing that could ask.
    fn analyst_flags(&self) -> &'static [&'static str];
    /// Whether `command` (a `ps` command line) runs this CLI.
    fn runs_command(&self, command: &str) -> bool;
    /// How Insights reads one line of its transcripts; `None`: it mines none.
    fn insight_reader(&self) -> Option<InsightReader> {
        None
    }
    /// The session id a transcript's file name gives; `None`: not one of its
    /// top-level session files.
    fn transcript_session_id<'a>(&self, _file_name: &'a str) -> Option<&'a str> {
        None
    }
    /// The session ids its own argv names, when it does not use
    /// `--resume`/`--session-id`; `None` reads those.
    fn argv_session_ids(&self, _command: &str) -> Option<Vec<String>> {
        None
    }
    /// A skill template token's value (`docs/workflows.md` → *Skills per
    /// agent CLI*).
    fn skill_token(&self, name: &str) -> Option<&'static str>;
    /// The task board of its own a workflow lead fans work out on, where
    /// the CLI has one (`docs/workflows.md` → *An agent's own board*).
    fn task_board(&self) -> Option<&'static dyn TaskBoard> {
        None
    }
}

/// An agent CLI's own task board, kept apart from the user's: clash names
/// it, lists an item's cards and runs its dispatcher. Every `*_args` is the
/// argv after the CLI's binary.
pub trait TaskBoard: Sync {
    /// What the kickoff calls it (`Board: <this>.`).
    fn clause(&self) -> &'static str;
    /// The env that points a session of the CLI at the board.
    fn env(&self) -> Vec<(String, String)>;
    /// Creates the board; safe to run when it exists.
    fn ensure_args(&self) -> Vec<String>;
    /// One dispatcher pass: starts the cards that are ready.
    fn dispatch_args(&self) -> Vec<String>;
    /// Lists the cards of `tenant` as JSON.
    fn list_args(&self, tenant: &str) -> Vec<String>;
    /// The cards in that listing; none when it cannot be read.
    fn cards(&self, json: &str) -> Vec<crate::domain::workflow::BoardCard>;
    /// Is a card in this status still to be worked?
    fn is_open(&self, status: &str) -> bool;
}

/// The flags that run `model` on `kind`; none for an empty one.
pub fn model_args(kind: AgentKind, model: &str) -> Vec<String> {
    let model = model.trim();
    if model.is_empty() {
        Vec::new()
    } else {
        of(kind).model_flags(model)
    }
}

/// A team member's flags: model, effort and tool limits, in that order.
pub fn member_args(
    kind: AgentKind,
    model: &str,
    effort: &str,
    tools: &[String],
    disallowed: &[String],
) -> Vec<String> {
    let h = of(kind);
    let mut out = model_args(kind, model);
    if EFFORTS.contains(&effort) {
        out.extend(h.effort_args(effort));
    }
    out.extend(h.tool_args(tools, disallowed));
    out
}

/// A model id of one token, nothing a shell or YAML could read as more.
pub(crate) fn model_token(m: &str) -> bool {
    m.is_empty()
        || (m.len() <= 120
            && m.chars().any(|c| c.is_ascii_alphabetic())
            && m.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-:/@[]+".contains(&b)))
}

/// A tool entry's name: `Bash(git diff *)` → `Bash`.
pub(crate) fn tool_name(t: &str) -> &str {
    t.split('(').next().unwrap_or(t).trim()
}

/// Built-in tool names, deduplicated: MCP tools (`mcp__…`) are not built in.
pub(crate) fn builtin_names(tools: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tools {
        let n = tool_name(t);
        if !n.is_empty() && !n.starts_with("mcp__") && !out.iter().any(|o| o == n) {
            out.push(n.to_string());
        }
    }
    out
}

/// A token that can ride argv as one value: no whitespace, not a flag.
pub(crate) fn plain_token(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && !s.chars().any(|c| c.is_whitespace() || c.is_control())
}

// ── What a keeper may be set to ──
// The GUI's keeper form shows exactly these, and `save_keeper` accepts
// nothing else. Contract: `docs/keepers.md` → *Agent and model*.

/// One harness's configured model and catalog, from its runtime.
#[derive(Debug, Clone, Default)]
pub struct AgentModels {
    /// The model clash's settings name for it; empty = its own default.
    pub lead: String,
    /// The setting `lead` comes from, for the option's detail.
    pub lead_setting: &'static str,
    /// What its own model catalog lists.
    pub catalog: Vec<ModelOption>,
}

/// Every harness's [`AgentModels`]; a missing one offers no configured model
/// and no catalog.
pub type ConfiguredModels = HashMap<AgentKind, AgentModels>;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelOption {
    /// What is stored on the keeper; empty = the agent's own default.
    pub value: String,
    pub label: String,
    pub detail: String,
    /// The provider it runs on (`openrouter`, `anthropic`…); empty for
    /// clash's own presets, `older` for the models an agent CLI keeps behind
    /// its current ones.
    pub group: String,
    /// The reasoning efforts it takes, none for a model without the setting;
    /// absent where the agent CLI does not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub efforts: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutonomyOption {
    pub level: &'static str,
    pub label: &'static str,
    pub detail: &'static str,
    /// The agent's own mode, in its words.
    pub native: String,
    /// False when the agent has no equivalent and `native` is its nearest
    /// safer mode.
    pub exact: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessOptions {
    pub agent: &'static str,
    pub label: &'static str,
    pub installed: bool,
    pub models: Vec<ModelOption>,
    /// What a keeper left on *Default* runs on: clash's setting for this
    /// agent, empty when none is set (the agent CLI's own default).
    pub default_model: String,
    pub autonomy: Vec<AutonomyOption>,
    pub default_autonomy: &'static str,
}

fn model(value: &str, label: &str, detail: &str) -> ModelOption {
    ModelOption {
        value: value.into(),
        label: label.into(),
        detail: detail.into(),
        group: String::new(),
        efforts: None,
    }
}

fn default_model_option() -> ModelOption {
    model("", "Default", "the agent's own default model")
}

/// Appends the configured model unless it is empty or already offered.
fn push_configured(models: &mut Vec<ModelOption>, m: &AgentModels) {
    let value = m.lead.trim();
    if !value.is_empty() && !models.iter().any(|o| o.value == value) {
        models.push(model(value, value, &format!("from {}", m.lead_setting)));
    }
}

fn push_presets(models: &mut Vec<ModelOption>, presets: &[(&str, &str, &str)]) {
    for (value, label, detail) in presets {
        if !models.iter().any(|o| o.value == *value) {
            models.push(model(value, label, detail));
        }
    }
}

fn push_catalog(models: &mut Vec<ModelOption>, catalog: &[ModelOption]) {
    for m in catalog {
        if !models.iter().any(|o| o.value == m.value) {
            models.push(m.clone());
        }
    }
}

pub fn keeper_options(
    installed: impl Fn(AgentKind) -> bool,
    cfg_models: &ConfiguredModels,
) -> Vec<HarnessOptions> {
    let none = AgentModels::default();
    all()
        .map(|h| {
            let m = cfg_models.get(&h.kind()).unwrap_or(&none);
            HarnessOptions {
                agent: h.kind().as_str(),
                label: h.label(),
                installed: installed(h.kind()),
                models: h.models(m),
                default_model: m.lead.trim().to_string(),
                autonomy: autonomy::ALL
                    .into_iter()
                    .map(|level| {
                        let m = h.autonomy(level);
                        AutonomyOption {
                            level: level.as_str(),
                            label: level.label(),
                            detail: level.detail(),
                            native: m.native,
                            exact: m.exact,
                        }
                    })
                    .collect(),
                default_autonomy: h.default_autonomy().as_str(),
            }
        })
        .collect()
}

/// Whether `model` may be saved for `agent`: one clash offers, or the one
/// the keeper already had (so a setting that was changed since does not
/// lock the keeper's form).
pub fn model_allowed(options: &[HarnessOptions], agent: &str, model: &str, previous: &str) -> bool {
    let model = model.trim();
    options
        .iter()
        .find(|o| o.agent == agent.trim())
        .is_some_and(|o| o.models.iter().any(|m| m.value == model) || model == previous.trim())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_ids_phrase_names_every_agent() {
        let phrase = super::ids_phrase();
        for kind in super::ALL {
            assert!(phrase.contains(kind.as_str()), "{phrase}");
        }
        assert!(phrase.contains(" or "));
    }

    use super::*;

    /// The JS tests' registry is what the backend sends.
    #[test]
    fn the_frontend_fixture_is_the_descriptors() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/gui/tests/fixtures/agents.json"
        );
        let want = serde_json::to_value(descriptors()).unwrap();
        if std::env::var_os("CLASH_WRITE_FIXTURES").is_some() {
            std::fs::write(path, serde_json::to_string_pretty(&want).unwrap() + "\n").unwrap();
        }
        let have: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(
            have, want,
            "rerun with CLASH_WRITE_FIXTURES=1 to refresh {path}"
        );
    }

    /// The settings as the runtimes report them.
    #[derive(Default)]
    struct Cfg {
        lead: &'static str,
        omp: &'static str,
        hermes: &'static str,
        omp_catalog: Vec<ModelOption>,
        hermes_catalog: Vec<ModelOption>,
    }

    fn opts(cfg: &Cfg) -> Vec<HarnessOptions> {
        let m = |lead: &str, setting, catalog: &[ModelOption]| AgentModels {
            lead: lead.into(),
            lead_setting: setting,
            catalog: catalog.to_vec(),
        };
        let models = ConfiguredModels::from([
            (AgentKind::Claude, m(cfg.lead, "workflows.lead_model", &[])),
            (
                AgentKind::Omp,
                m(cfg.omp, "workflows.omp_model", &cfg.omp_catalog),
            ),
            (
                AgentKind::Hermes,
                m(cfg.hermes, "workflows.hermes_model", &cfg.hermes_catalog),
            ),
        ]);
        keeper_options(|a| a == AgentKind::Claude, &models)
    }

    #[test]
    fn each_agent_names_its_configured_default_model() {
        let cfg = Cfg {
            lead: " claude-opus-5-5 ",
            omp: "opus",
            ..Default::default()
        };
        let defaults: Vec<String> = opts(&cfg).into_iter().map(|o| o.default_model).collect();
        assert_eq!(defaults, ["claude-opus-5-5", "opus", ""]);
    }

    fn values(o: &HarnessOptions) -> Vec<&str> {
        o.models.iter().map(|m| m.value.as_str()).collect()
    }

    #[test]
    fn each_agent_offers_its_own_models_and_levels() {
        let cfg = Cfg {
            omp: "gpt-5",
            lead: "claude-opus-5-5",
            ..Default::default()
        };
        let o = opts(&cfg);
        assert_eq!(
            o.iter()
                .map(|o| (o.agent, o.label, o.installed))
                .collect::<Vec<_>>(),
            [
                ("claude", "Claude Code", true),
                ("omp", "OMP", false),
                ("hermes", "Hermes", false)
            ]
        );
        assert_eq!(
            values(&o[0]),
            [
                "",
                "claude-opus-5-6",
                "claude-fable-5-2",
                "claude-sonnet-5-6",
                "claude-haiku-5-5",
                "claude-opus-5-5"
            ]
        );
        assert_eq!(o[0].models[1].label, "Opus 5.6");
        assert_eq!(values(&o[1]), ["", "gpt-5", "opus", "sonnet"]);
        assert_eq!(values(&o[2]), [""]);
        assert_eq!(o[0].default_autonomy, "auto");
        assert_eq!(o[1].default_autonomy, "ask");
        assert_eq!(o[2].default_autonomy, "ask");
        for h in &o {
            assert_eq!(h.autonomy.len(), autonomy::ALL.len());
        }
        let auto = |h: &HarnessOptions| {
            h.autonomy
                .iter()
                .find(|a| a.level == "auto")
                .cloned()
                .unwrap()
        };
        assert!(auto(&o[0]).exact);
        assert!(!auto(&o[2]).exact);
        let json = serde_json::to_value(&o[0]).unwrap();
        assert_eq!(json["defaultAutonomy"], "auto");
        assert_eq!(json["models"][0]["value"], "");
    }

    #[test]
    fn a_configured_model_is_offered_once() {
        let o = opts(&Cfg {
            omp: "opus",
            hermes: "nous-4",
            ..Default::default()
        });
        assert_eq!(values(&o[1]), ["", "opus", "sonnet"]);
        assert_eq!(values(&o[2]), ["", "nous-4"]);
        assert_eq!(o[2].models[1].detail, "from workflows.hermes_model");
    }

    #[test]
    fn only_offered_models_or_the_previous_one_are_saved() {
        let o = opts(&Cfg::default());
        assert!(model_allowed(&o, "claude", "claude-haiku-5-5", ""));
        assert!(model_allowed(&o, "claude", "", ""));
        assert!(!model_allowed(&o, "claude", "opus", ""));
        assert!(model_allowed(&o, "omp", "opus", ""));
        assert!(!model_allowed(&o, "hermes", "claude-opus-5-5", ""));
        assert!(model_allowed(&o, "hermes", "old-model", "old-model"));
        assert!(!model_allowed(&o, "codex", "", ""));
    }

    #[test]
    fn claude_offers_the_models_it_lists_itself() {
        let out = concat!(
            r#"{"type":"system","subtype":"hook_started"}"#,
            "\n",
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"models","response":{"models":[
            {"value":"default","resolvedModel":"claude-opus-9","displayName":"Default (recommended)"},
            {"value":"opus","resolvedModel":"claude-opus-9","displayName":"Opus 9","description":"For complex work","supportsEffort":true,"supportedEffortLevels":["low","max"]},
            {"value":"claude-opus-9","resolvedModel":"claude-opus-9","displayName":"Opus 9"},
            {"value":"claude-haiku-4-5-20251001","displayName":"Haiku 4.5","overflow":true},
            {"value":"--flag","displayName":"x"}]}}}"#
        );
        let lines: Vec<&str> = out.splitn(2, '\n').collect();
        let cat =
            claude::parse_claude_models(&format!("{}\n{}\n", lines[0], lines[1].replace('\n', "")));
        let models = AgentModels {
            lead: "claude-opus-9".into(),
            lead_setting: "workflows.lead_model",
            catalog: cat,
        };
        let offered = of(AgentKind::Claude).models(&models);
        let rows: Vec<_> = offered.iter().map(|m| (&*m.value, &*m.label)).collect();
        assert_eq!(
            rows,
            [
                ("", "Default"),
                ("claude-opus-9", "Opus 9"),
                ("claude-haiku-4-5-20251001", "Haiku 4.5"),
            ]
        );
        let (opus, haiku) = (&offered[1], &offered[2]);
        assert_eq!(opus.detail, "For complex work");
        assert_eq!((&*opus.group, &*haiku.group), ("", "older"));
        assert_eq!(
            opus.efforts.as_deref(),
            Some(&["low".to_string(), "max".to_string()][..])
        );
        assert_eq!(haiku.efforts.as_deref(), Some(&[][..]));
        // A list that names no effort at all says nothing about them.
        let silent = r#"{"type":"control_response","response":{"response":{"models":[{"value":"claude-opus-9"}]}}}"#;
        assert_eq!(claude::parse_claude_models(silent)[0].efforts, None);
        assert!(claude::parse_claude_models("not json").is_empty());
    }

    #[test]
    fn claude_ids_and_names_say_the_same_model() {
        use claude::{claude_model_id as id, claude_model_name as name};
        assert_eq!(name("claude-opus-5-6").as_deref(), Some("Opus 5.6"));
        assert_eq!(name("claude-sonnet-5").as_deref(), Some("Sonnet 5"));
        assert_eq!(
            name("claude-haiku-4-5-20251001").as_deref(),
            Some("Haiku 4.5")
        );
        for other in ["opus", "claude-3-7-sonnet", "claude-opus-5-5[1m]", "gpt-5"] {
            assert_eq!(name(other), None, "{other}");
        }
        assert_eq!(id("Opus 5.6").as_deref(), Some("claude-opus-5-6"));
        assert_eq!(id("Opus 5.6 (1M context)"), None);
        assert_eq!(id("default"), None);
    }

    #[test]
    fn omp_offers_every_chat_model_its_catalog_lists() {
        let json = r#"{"models":[
            {"provider":"openrouter","kind":"chat","selector":"openrouter/anthropic/claude-fable-5.2","name":"Claude Fable 5.2"},
            {"provider":"openrouter","kind":"image","selector":"openrouter/x/img"},
            {"provider":"amazon-bedrock","kind":"chat","selector":"amazon-bedrock/anthropic.claude-haiku"},
            {"provider":"openrouter","kind":"chat","selector":"openrouter/anthropic/claude-fable-5.2"},
            {"provider":"evil","kind":"chat","selector":"--yolo"}
        ]}"#;
        let cat = omp::parse_omp_models(json);
        assert_eq!(
            cat.iter()
                .map(|m| (m.value.as_str(), m.label.as_str(), m.group.as_str()))
                .collect::<Vec<_>>(),
            [
                (
                    "openrouter/anthropic/claude-fable-5.2",
                    "Claude Fable 5.2",
                    "openrouter"
                ),
                (
                    "amazon-bedrock/anthropic.claude-haiku",
                    "amazon-bedrock/anthropic.claude-haiku",
                    "amazon-bedrock"
                ),
            ]
        );
        assert!(omp::parse_omp_models("not json").is_empty());
        let o = opts(&Cfg {
            omp_catalog: cat,
            ..Default::default()
        });
        assert_eq!(
            values(&o[1]),
            [
                "",
                "opus",
                "sonnet",
                "openrouter/anthropic/claude-fable-5.2",
                "amazon-bedrock/anthropic.claude-haiku"
            ]
        );
        assert!(model_allowed(
            &o,
            "omp",
            "openrouter/anthropic/claude-fable-5.2",
            ""
        ));
        assert!(!model_allowed(&o, "omp", "openrouter/made/up", ""));
    }

    #[test]
    fn a_hermes_model_is_named_as_its_list_names_it() {
        assert_eq!(
            hermes::hermes_model_value("openrouter", "z-ai/glm-5.3"),
            "openrouter:z-ai/glm-5.3"
        );
        assert_eq!(hermes::hermes_model_value("", "opus"), "opus");
        assert_eq!(hermes::hermes_model_value("../evil", "opus"), "opus");
        assert_eq!(hermes::hermes_model_value("anthropic", "bad id"), "bad id");
    }

    #[test]
    fn hermes_offers_each_providers_models_with_the_provider() {
        let json = r#"{
            "openrouter": {"fp": "x", "models": ["anthropic/claude-fable-5.2", "meta/llama:free", "bad id"]},
            "anthropic": {"models": ["claude-fable-5-2"]},
            "../evil": {"models": ["x"]}
        }"#;
        let cat = hermes::parse_hermes_models(json);
        let vals: Vec<&str> = cat.iter().map(|m| m.value.as_str()).collect();
        assert!(vals.contains(&"openrouter:anthropic/claude-fable-5.2"));
        assert!(vals.contains(&"openrouter:meta/llama:free"));
        assert!(vals.contains(&"anthropic:claude-fable-5-2"));
        assert_eq!(vals.len(), 3);
        let or = cat
            .iter()
            .find(|m| m.value == "openrouter:anthropic/claude-fable-5.2")
            .unwrap();
        assert_eq!(
            (or.label.as_str(), or.group.as_str()),
            ("anthropic/claude-fable-5.2", "openrouter")
        );
        assert!(hermes::parse_hermes_models("[]").is_empty());
        let o = opts(&Cfg {
            hermes_catalog: cat,
            ..Default::default()
        });
        assert!(model_allowed(
            &o,
            "hermes",
            "openrouter:anthropic/claude-fable-5.2",
            ""
        ));
    }

    #[test]
    fn a_model_becomes_its_flags_per_agent() {
        assert!(model_args(AgentKind::Hermes, " ").is_empty());
        assert_eq!(
            model_args(AgentKind::Hermes, "openrouter:anthropic/claude-fable-5.2"),
            [
                "--provider",
                "openrouter",
                "--model",
                "anthropic/claude-fable-5.2"
            ]
        );
        assert_eq!(
            model_args(AgentKind::Hermes, "openrouter:meta/llama:free"),
            ["--provider", "openrouter", "--model", "meta/llama:free"]
        );
        assert_eq!(
            model_args(AgentKind::Hermes, "anthropic/claude-opus-4.6"),
            ["--model", "anthropic/claude-opus-4.6"]
        );
        assert_eq!(
            model_args(AgentKind::Omp, "openrouter/anthropic/claude-fable-5.2"),
            ["--model", "openrouter/anthropic/claude-fable-5.2"]
        );
        assert_eq!(
            model_args(AgentKind::Claude, "claude-opus-5-5"),
            ["--model", "claude-opus-5-5"]
        );
    }

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn each_agent_turns_a_role_into_its_own_flags() {
        let tools = v(&["Read", "Bash(git diff *)", "mcp__gh__pr", "Read"]);
        let no = v(&["Bash(rm *)"]);
        assert_eq!(
            member_args(AgentKind::Claude, "opus", "high", &tools, &no),
            v(&[
                "--model",
                "opus",
                "--effort",
                "high",
                "--tools",
                "Read,Bash",
                "--disallowedTools",
                "Bash(rm *)"
            ])
        );
        assert_eq!(
            member_args(AgentKind::Omp, "openai/gpt-5.2", "max", &tools, &no),
            v(&[
                "--model",
                "openai/gpt-5.2",
                "--thinking=max",
                "--tools=Read,Bash"
            ])
        );
        assert_eq!(
            member_args(AgentKind::Hermes, "openrouter:x/y", "low", &tools, &no),
            v(&[
                "--provider",
                "openrouter",
                "--model",
                "x/y",
                "--reasoning",
                "low"
            ])
        );
    }

    #[test]
    fn nothing_named_adds_no_flag_and_an_unknown_effort_is_dropped() {
        for k in ALL {
            assert!(member_args(k, "", "", &[], &[]).is_empty());
            assert!(member_args(k, "", "ultra", &[], &[]).is_empty());
        }
    }

    #[test]
    fn models_are_checked_by_the_agent_that_runs_them() {
        let claude = of(AgentKind::Claude);
        let omp = of(AgentKind::Omp);
        assert!(claude.valid_model("") && claude.valid_model("sonnet"));
        assert!(omp.valid_model("openai/gpt-5.2+fast"));
        assert!(!omp.valid_model("two words"));
        assert!(!of(AgentKind::Hermes).valid_model("a;b"));
        assert_eq!(of(AgentKind::Omp).kind(), AgentKind::Omp);
    }

    #[test]
    fn every_harness_is_registered_once_under_its_own_kind() {
        for (i, k) in ALL.into_iter().enumerate() {
            assert_eq!(of(k).kind(), k);
            assert!(!ALL[..i].contains(&k));
            assert_eq!(named(k.as_str()), Some(k));
            for a in of(k).aliases() {
                assert_eq!(named(a), Some(k), "{a}");
            }
        }
        assert_eq!(named(" OMP "), Some(AgentKind::Omp));
        assert_eq!(named("codex"), None);
    }

    /// Exactly one harness reads a transcript's file name, so a wild
    /// process's open transcript names one session.
    #[test]
    fn a_transcript_name_belongs_to_one_harness() {
        fn ids(name: &str) -> Vec<(AgentKind, &str)> {
            all()
                .filter_map(|h| Some((h.kind(), h.transcript_session_id(name)?)))
                .collect()
        }
        assert_eq!(ids("abc-123.jsonl"), [(AgentKind::Claude, "abc-123")]);
        assert_eq!(
            ids("2026-09-24T09-23-29-158Z_abc-123.jsonl"),
            [(AgentKind::Omp, "abc-123")]
        );
        assert!(ids("abc-123.json").is_empty());
        assert!(ids(".jsonl").is_empty());
    }

    /// Claude Code's `--settings` goes last, omp's `-e` first (a prompt is
    /// positional); a caller's own `--settings` keeps it; Hermes takes none.
    #[test]
    fn the_status_hook_rides_each_agent_s_own_flag() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let resume = args(&["--resume", "abc"]);
        assert_eq!(
            of(AgentKind::Claude).with_status_hook(&resume, "/h.json"),
            Some(args(&["--resume", "abc", "--settings", "/h.json"]))
        );
        for own in [
            args(&["--settings", "/mine.json"]),
            args(&["--settings=/mine.json"]),
        ] {
            assert_eq!(
                of(AgentKind::Claude).with_status_hook(&own, "/h.json"),
                None
            );
        }
        assert_eq!(
            of(AgentKind::Omp).with_status_hook(&args(&["--resume", "/s.jsonl", "hi"]), "/x.js"),
            Some(args(&["-e", "/x.js", "--resume", "/s.jsonl", "hi"]))
        );
        assert_eq!(of(AgentKind::Hermes).with_status_hook(&resume, "/h"), None);
    }

    #[test]
    fn a_command_line_is_one_harness_s_at_most() {
        for cmd in [
            "claude --resume x",
            "/opt/bin/omp",
            "bun /u/.bun/bin/omp --resume f.jsonl",
            "/usr/local/bin/hermes chat",
        ] {
            assert_eq!(all().filter(|h| h.runs_command(cmd)).count(), 1, "{cmd}");
        }
    }
}
