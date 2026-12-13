//! clash teams (`docs/teams.md`): presets and their validation, the briefs
//! a lead and its members start with, the gate's failure text, and the
//! optional export of roles as Claude Code subagent files with its manifest.
//! Also the read-only view of a team Claude Code runs itself (its runtime
//! files, matched to its lead). A run is `team_run`. Pure.

use crate::application::ids::{slugify, valid_slug};
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Deserializer, Serialize};

use crate::application::harness::{self, Harness};
use crate::application::skill_template::content_hash;
use crate::domain::entities::AgentKind;

/// The lead's member name in `config.json`; never a role's.
pub const LEAD_NAME: &str = "team-lead";
/// How long a task's gate may run, in seconds.
pub const GATE_TIMEOUT_SECS: u64 = 900;

pub const MAX_ROLES: usize = 10;
pub const MAX_PROMPTS: usize = 20;
/// Messages kept in a live view, newest last.
pub const MAX_MESSAGES: usize = 200;
/// A teammate's latest steps a live view carries.
pub const MATE_STEPS: usize = 12;

pub const MODEL_ALIASES: &[&str] = &["sonnet", "opus", "haiku", "fable", "inherit"];
pub use crate::application::harness::EFFORTS;
pub const COLORS: &[&str] = &[
    "red", "blue", "green", "yellow", "purple", "orange", "pink", "cyan",
];

// ── Presets ──────────────────────────────────────────────────────────

/// Where a preset's role files go.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// `~/.claude/agents/`, every project.
    User,
    /// `<project>/.claude/agents/`.
    #[default]
    #[serde(other)]
    Project,
}

/// One teammate role: a subagent definition used as a teammate.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Role {
    pub name: String,
    pub description: String,
    /// The agent CLI it runs on (`claude`, `omp`, `hermes`); empty = the
    /// preset's.
    pub agent: String,
    pub model: String,
    pub effort: String,
    #[serde(deserialize_with = "list_or_csv")]
    pub tools: Vec<String>,
    #[serde(deserialize_with = "list_or_csv")]
    pub disallowed_tools: Vec<String>,
    pub color: String,
    /// The files the role may edit — prose or globs, one per entry.
    pub owns: Vec<String>,
    /// The markdown body.
    pub instructions: String,
}

/// What the lead is asked; clash appends the team brief.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TeamPrompt {
    pub id: String,
    pub label: String,
    pub text: String,
}

/// A team preset, `<clash data>/teams/<id>/team.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TeamPreset {
    pub id: String,
    pub name: String,
    pub about: String,
    pub scope: Scope,
    /// The lead's agent CLI; empty = Claude Code.
    pub agent: String,
    /// The lead's model; empty = the agent's default.
    pub model: String,
    /// The repository, for `project` scope; a start's default directory.
    pub project: String,
    pub roles: Vec<Role>,
    pub prompts: Vec<TeamPrompt>,
    /// Role name → command run when that teammate completes a task.
    pub gate: BTreeMap<String, String>,
    /// Project scope: keep the role files out of commits (`.git/info/exclude`).
    pub local_only: bool,
    /// Fields a newer clash wrote, kept on save.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// `"a, b"` or `["a", "b"]`.
fn list_or_csv<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        List(Vec<String>),
        Text(String),
        Other(serde::de::IgnoredAny),
    }
    Ok(match Either::deserialize(d)? {
        Either::List(v) => v,
        Either::Text(s) => split_csv(&s),
        Either::Other(_) => Vec::new(),
    })
}

fn split_csv(s: &str) -> Vec<String> {
    s.split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn valid_id(id: &str) -> bool {
    valid_slug(id, 40)
}

/// A keeper's `startTeam` that lets the keeper choose per job; never a
/// preset's id, so the two cannot be confused.
pub const AUTO_TEAM: &str = "auto";

/// The agents a preset or role may name (a harness's wire name); empty inherits.
pub fn agent_names() -> Vec<&'static str> {
    harness::ALL.iter().map(|k| k.as_str()).collect()
}

fn valid_agent(a: &str) -> bool {
    a.is_empty() || agent_names().contains(&a)
}

/// The agent the lead runs on.
pub fn lead_kind(p: &TeamPreset) -> AgentKind {
    AgentKind::parse(&p.agent)
}

/// The agent a role runs on: its own, else the lead's.
pub fn role_kind(p: &TeamPreset, r: &Role) -> AgentKind {
    if r.agent.is_empty() {
        lead_kind(p)
    } else {
        AgentKind::parse(&r.agent)
    }
}

fn lead_agent(p: &TeamPreset) -> &'static dyn Harness {
    harness::of(lead_kind(p))
}

fn role_agent(p: &TeamPreset, r: &Role) -> &'static dyn Harness {
    harness::of(role_kind(p, r))
}

fn valid_role_name(name: &str) -> bool {
    valid_slug(name, 30) && name != LEAD_NAME
}

/// A model Claude Code accepts in an agent file: an alias, or a model id —
/// one token, nothing YAML or a shell could read as more.
pub fn valid_model(m: &str) -> bool {
    m.is_empty()
        || MODEL_ALIASES.contains(&m)
        || (m.len() <= 120
            && m.chars().any(|c| c.is_ascii_alphabetic())
            && m.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-:/@[]".contains(&b)))
}

/// A tool entry for `tools`/`disallowedTools` (`Read`, `Bash(git diff *)`,
/// `mcp__server__tool`): one line, no comma — the list is comma-separated.
fn valid_tool(t: &str) -> bool {
    !t.is_empty() && t.len() <= 200 && !t.contains([',', '\n', '\r', '"'])
}

fn one_line(s: &str) -> bool {
    !s.contains(['\n', '\r'])
}

/// Trim, lowercase what is case-insensitive, drop empty list entries.
pub fn normalize(p: &TeamPreset) -> TeamPreset {
    let mut out = p.clone();
    out.id = out.id.trim().to_ascii_lowercase();
    out.name = out.name.trim().to_string();
    out.about = out.about.trim().to_string();
    out.project = out.project.trim().to_string();
    out.agent = out.agent.trim().to_ascii_lowercase();
    out.model = out.model.trim().to_string();
    for r in &mut out.roles {
        r.name = r.name.trim().to_ascii_lowercase();
        r.description = r.description.trim().to_string();
        r.agent = r.agent.trim().to_ascii_lowercase();
        r.model = r.model.trim().to_string();
        if MODEL_ALIASES.contains(&r.model.to_ascii_lowercase().as_str()) {
            r.model = r.model.to_ascii_lowercase();
        }
        r.effort = r.effort.trim().to_ascii_lowercase();
        r.color = r.color.trim().to_ascii_lowercase();
        for list in [&mut r.tools, &mut r.disallowed_tools] {
            let mut seen = BTreeSet::new();
            *list = list
                .iter()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty() && seen.insert(t.clone()))
                .collect();
        }
        r.owns = r
            .owns
            .iter()
            .map(|o| o.trim().to_string())
            .filter(|o| !o.is_empty())
            .collect();
        r.instructions = r.instructions.trim_end().to_string();
    }
    for pr in &mut out.prompts {
        pr.id = pr.id.trim().to_ascii_lowercase();
        pr.label = pr.label.trim().to_string();
        pr.text = pr.text.trim().to_string();
    }
    out.gate = out
        .gate
        .iter()
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .filter(|(_, v)| !v.is_empty())
        .collect();
    out
}

/// Every problem with a (normalized) preset, each prefixed by its field.
pub fn problems(p: &TeamPreset) -> Vec<String> {
    let mut out = Vec::new();
    if !valid_id(&p.id) {
        out.push("id: 1–40 of a-z, 0-9 and -, not starting with -".to_string());
    } else if p.id == AUTO_TEAM {
        out.push(format!(
            "id: '{AUTO_TEAM}' is kept for keepers that choose their team"
        ));
    }
    if p.name.is_empty() || p.name.chars().count() > 60 || !one_line(&p.name) {
        out.push("name: one line, 1–60 characters".to_string());
    }
    if p.about.chars().count() > 500 {
        out.push("about: at most 500 characters".to_string());
    }
    if p.scope == Scope::Project && !p.project.starts_with('/') {
        out.push("project: an absolute folder (project scope)".to_string());
    }
    if !valid_agent(&p.agent) {
        out.push(format!("agent: one of {}", agent_names().join(", ")));
    } else if !lead_agent(p).valid_model(&p.model) {
        out.push(format!("model: {}", lead_agent(p).model_hint()));
    }
    if p.roles.is_empty() {
        out.push("roles: at least one".to_string());
    }
    if p.roles.len() > MAX_ROLES {
        out.push(format!("roles: at most {MAX_ROLES}"));
    }
    let mut names = BTreeSet::new();
    for (i, r) in p.roles.iter().enumerate() {
        let at = format!("roles[{i}]");
        if !valid_role_name(&r.name) {
            out.push(format!(
                "{at}.name: 1–30 of a-z, 0-9 and -, not starting with -, not {LEAD_NAME}"
            ));
        } else if !names.insert(r.name.as_str()) {
            out.push(format!("{at}.name: {} is used twice", r.name));
        }
        if r.description.is_empty()
            || r.description.chars().count() > 1000
            || !one_line(&r.description)
        {
            out.push(format!("{at}.description: one line, 1–1000 characters"));
        }
        if !valid_agent(&r.agent) {
            out.push(format!("{at}.agent: one of {}", agent_names().join(", ")));
        } else if !role_agent(p, r).valid_model(&r.model) {
            out.push(format!("{at}.model: {}", role_agent(p, r).model_hint()));
        }
        if !r.effort.is_empty() && !EFFORTS.contains(&r.effort.as_str()) {
            out.push(format!("{at}.effort: one of {}", EFFORTS.join(", ")));
        }
        if !r.color.is_empty() && !COLORS.contains(&r.color.as_str()) {
            out.push(format!("{at}.color: one of {}", COLORS.join(", ")));
        }
        for (field, list) in [
            ("tools", &r.tools),
            ("disallowedTools", &r.disallowed_tools),
        ] {
            if let Some(bad) = list.iter().find(|t| !valid_tool(t)) {
                out.push(format!(
                    "{at}.{field}: {bad:?} — one line, no comma or quote"
                ));
            }
        }
        if let Some(bad) = r.owns.iter().find(|o| !one_line(o) || o.len() > 300) {
            out.push(format!(
                "{at}.owns: {bad:?} — one line per entry, at most 300 characters"
            ));
        }
        if r.instructions.len() > 64 * 1024 {
            out.push(format!("{at}.instructions: at most 64 KB"));
        }
    }
    if p.prompts.len() > MAX_PROMPTS {
        out.push(format!("prompts: at most {MAX_PROMPTS}"));
    }
    let mut ids = BTreeSet::new();
    for (i, pr) in p.prompts.iter().enumerate() {
        let at = format!("prompts[{i}]");
        if !valid_id(&pr.id) {
            out.push(format!("{at}.id: 1–40 of a-z, 0-9 and -"));
        } else if !ids.insert(pr.id.as_str()) {
            out.push(format!("{at}.id: {} is used twice", pr.id));
        }
        if pr.text.is_empty() || pr.text.len() > 16 * 1024 {
            out.push(format!("{at}.text: 1 character to 16 KB"));
        }
        if !one_line(&pr.label) || pr.label.chars().count() > 80 {
            out.push(format!("{at}.label: one line, at most 80 characters"));
        }
    }
    for (role, cmd) in &p.gate {
        if !names.contains(role.as_str()) {
            out.push(format!("gate.{role}: no role has that name"));
        }
        if cmd.len() > 4000 {
            out.push(format!("gate.{role}: at most 4000 characters"));
        }
    }
    out
}

/// A preset ready to save, or what is wrong with it.
pub fn validated(p: &TeamPreset) -> Result<TeamPreset, String> {
    let p = normalize(p);
    match problems(&p).as_slice() {
        [] => Ok(p),
        all => Err(all.join("; ")),
    }
}

fn team_label(p: &TeamPreset) -> &str {
    if p.name.is_empty() {
        &p.id
    } else {
        &p.name
    }
}

// ── Role files ───────────────────────────────────────────────────────

/// `<id>-<role>`: the agent type, and the role file's stem.
pub fn agent_type(team_id: &str, role: &str) -> String {
    format!("{team_id}-{role}")
}

pub fn role_file_name(team_id: &str, role: &str) -> String {
    format!("{}.md", agent_type(team_id, role))
}

/// The sentence every role's description ends with, so no session picks the
/// role for ad-hoc delegation.
pub fn description_suffix(team: &str) -> String {
    format!(
        "Use only when the {team} team's spawn prompt names this agent type, not for ad-hoc \
         delegation."
    )
}

/// `desc` without a trailing [`description_suffix`] (any team's).
pub fn strip_description_suffix(desc: &str) -> String {
    let d = desc.trim();
    match d.rfind("Use only when the ") {
        Some(at) if d[at..].contains("spawn prompt names this agent type") => {
            d[..at].trim_end().to_string()
        }
        _ => d.to_string(),
    }
}

/// A YAML scalar: plain when that reads back the same, double-quoted otherwise.
pub fn yaml_scalar(s: &str) -> String {
    let reserved = ["true", "false", "null", "yes", "no", "on", "off", "~"];
    let plain = !s.is_empty()
        && s.trim() == s
        && !s.starts_with([
            '-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '\'', '"', '%',
            '@', '`',
        ])
        && !s.contains(": ")
        && !s.contains(" #")
        && !s.ends_with(':')
        && one_line(s)
        && !reserved.contains(&s.to_ascii_lowercase().as_str())
        && s.parse::<f64>().is_err();
    if plain {
        return s.to_string();
    }
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The heading the `owns` list is written under.
const OWNS_HEADING: &str = "## Your files";

/// A role's agent file: the frontmatter fields a teammate honours, then the
/// instructions and the `owns` list.
pub fn render_role(p: &TeamPreset, role: &Role) -> String {
    let desc = format!(
        "{} {}",
        strip_description_suffix(&role.description),
        description_suffix(team_label(p))
    );
    let mut out = String::from("---\n");
    out.push_str(&format!(
        "name: {}\n",
        yaml_scalar(&agent_type(&p.id, &role.name))
    ));
    out.push_str(&format!("description: {}\n", yaml_scalar(desc.trim())));
    for (key, value) in [
        ("model", role.model.clone()),
        ("effort", role.effort.clone()),
        ("tools", role.tools.join(", ")),
        ("disallowedTools", role.disallowed_tools.join(", ")),
        ("color", role.color.clone()),
    ] {
        if !value.is_empty() {
            out.push_str(&format!("{key}: {}\n", yaml_scalar(&value)));
        }
    }
    out.push_str("---\n");
    let body = role.instructions.trim();
    if !body.is_empty() {
        out.push('\n');
        out.push_str(body);
        out.push('\n');
    }
    if !role.owns.is_empty() {
        out.push('\n');
        out.push_str(OWNS_HEADING);
        out.push_str("\n\n");
        for o in &role.owns {
            out.push_str(&format!("- {o}\n"));
        }
    }
    out
}

/// Every role file of a preset in `agents_dir`: path → content.
pub fn desired_files(p: &TeamPreset, agents_dir: &str) -> BTreeMap<String, String> {
    let dir = agents_dir.trim_end_matches('/');
    p.roles
        .iter()
        .map(|r| {
            (
                format!("{dir}/{}", role_file_name(&p.id, &r.name)),
                render_role(p, r),
            )
        })
        .collect()
}

// ── Starting ─────────────────────────────────────────────────────────

/// The text a start asks: `text` when given (the start dialog's edit of a
/// prompt), else the named prompt, else the first; `None` names no prompt
/// on a preset that has none.
pub fn prompt_text(
    p: &TeamPreset,
    prompt_id: Option<&str>,
    text: Option<&str>,
) -> Result<String, String> {
    if let Some(t) = text.map(str::trim).filter(|t| !t.is_empty()) {
        return Ok(t.to_string());
    }
    match prompt_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => p
            .prompts
            .iter()
            .find(|pr| pr.id == id)
            .map(|pr| pr.text.clone())
            .ok_or_else(|| format!("{} has no prompt {id}", p.id)),
        None => Ok(p
            .prompts
            .first()
            .map(|pr| pr.text.clone())
            .unwrap_or_else(|| format!("Lead the {} team on this task.", team_label(p)))),
    }
}

/// How a prompt runs clash's team command: the clash that started the
/// session, else the one on `PATH`.
pub const TEAM_CLI: &str = "\"${CLASH_BIN:-clash}\" team";
/// The line every lead's team brief opens with.
pub const LEAD_MARK: &str = "You lead the clash team ";
/// The line every member's first prompt opens with.
pub const MEMBER_MARK: &str = "You are a member of the clash team ";

fn agent_label(kind: AgentKind) -> &'static str {
    harness::of(kind).label()
}

/// What a role owns, in a phrase.
fn owns_phrase(r: &Role) -> String {
    let owns: Vec<&str> = r
        .owns
        .iter()
        .map(|o| owns_entry(o))
        .filter(|o| !o.is_empty())
        .collect();
    match (owns.is_empty(), role_edits(r)) {
        (false, _) => format!("owns: {}", owns.join("; ")),
        (true, true) => "owns: none named — assign its files from the plan".to_string(),
        (true, false) => "owns no files".to_string(),
    }
}

/// The lead's brief: the teammates and how to lead them through clash.
pub fn lead_brief(p: &TeamPreset) -> String {
    let mut out = format!(
        "{LEAD_MARK}{} ({}). Each teammate is its own agent session, which clash \
         starts the first time you give it work; it sees only what you send it.\n\nTeammates:",
        team_label(p),
        p.id
    );
    for r in &p.roles {
        let kind = role_kind(p, r);
        let model = if r.model.is_empty() {
            String::new()
        } else {
            format!(", {}", r.model)
        };
        out.push_str(&format!(
            "\n- {} ({}{model}): {} — {}",
            r.name,
            agent_label(kind),
            r.description.trim_end_matches('.'),
            owns_phrase(r)
        ));
    }
    out.push_str(&format!(
        "\n\nLead them with these commands, in your shell:\n\
         - `{TEAM_CLI} task add \"<subject>\" --to <name> --detail \"<what, where and why>\" \
         [--after <id>,…]` gives a teammate work; it hears of it once the tasks it waits on are done.\n\
         - `{TEAM_CLI} send <name|all|you> \"<text>\"` sends a message.\n\
         - `{TEAM_CLI} board` shows the tasks, their results and the teammates.\n\
         - `{TEAM_CLI} task done <id> --result \"<text>\"` closes a task yourself.\n\n\
         Your teammates' reports and finished tasks arrive here as prompts that start with \
         \"[clash team {} ·\". Hand the work out rather than doing a teammate's part, keep two \
         teammates' files apart, and wait for their reports before you conclude.",
        p.id
    ));
    out
}

/// The lead's first input: the prompt, then the team brief.
pub fn lead_prompt(p: &TeamPreset, text: &str) -> String {
    format!("{}\n\n{}", text.trim(), lead_brief(p))
}

/// A member's first input, before the messages that started it.
pub fn member_prompt(p: &TeamPreset, r: &Role) -> String {
    let kind = role_kind(p, r);
    let mut out = format!(
        "{MEMBER_MARK}{} ({}), as \"{}\": {}. The lead is \"{LEAD_NAME}\"; you work on \
         what it, or the human, gives you.",
        team_label(p),
        p.id,
        r.name,
        r.description.trim_end_matches('.')
    );
    out.push_str(&format!("\nYou {}.", owns_phrase(r)));
    let can = harness::of(kind).enforces();
    if !can.tools && !r.tools.is_empty() {
        out.push_str(&format!("\nUse only these tools: {}.", r.tools.join(", ")));
    }
    if !can.disallowed && !r.disallowed_tools.is_empty() {
        out.push_str(&format!("\nNever use: {}.", r.disallowed_tools.join(", ")));
    }
    let body = r.instructions.trim();
    if !body.is_empty() {
        out.push_str("\n\n");
        out.push_str(body);
    }
    out.push_str(&format!(
        "\n\nWork with the team through these commands, in your shell:\n\
         - `{TEAM_CLI} board` shows the tasks and who does what.\n\
         - `{TEAM_CLI} task start <id>` when you begin a task.\n\
         - `{TEAM_CLI} task done <id> --result \"<what you did, and where>\"` when it is \
         finished; it runs the team's check first, and a failure is yours to fix before you try \
         again.\n\
         - `{TEAM_CLI} send {LEAD_NAME} \"<text>\"` to ask or report; `send you` reaches the \
         human.\n\n\
         Never commit, push or change git history unless your task says so. New work arrives \
         as prompts that start with \"[clash team {} ·\".",
        p.id
    ));
    out
}

/// The kickoff's `Team:` field for a round run as a team (an implement round,
/// a code review or a verdict): the brief, with the round's agent as lead.
pub fn kickoff_clause(p: &TeamPreset) -> String {
    format!(" Team: {} — you are its lead.\n\n{}\n", p.id, lead_brief(p))
}

/// The kickoff's `Team:` field when the item's preset no longer exists: the
/// round runs solo.
pub fn missing_team_clause(id: &str) -> String {
    format!(
        " Team: none — this item names the team preset {id}, which no longer exists; \
         run this round solo."
    )
}

/// An `owns` entry minus a trailing "— name your paths here", which asks for
/// paths rather than naming any.
fn owns_entry(o: &str) -> &str {
    o.trim()
        .trim_end_matches("name your paths here")
        .trim_end()
        .trim_end_matches('—')
        .trim()
}

/// Whether an implement round runs as a team: an item that names a preset,
/// while teams are on, on any agent. Code reviews are `review_round_is_team`;
/// plan and explain rounds never do.
pub fn workflow_round_is_team(enabled: bool, phase: &str, team: &str) -> bool {
    enabled && phase == "implement" && !team.trim().is_empty()
}

/// Whether a review round runs as a team: a code review or a verdict with a
/// preset picked at launch, while teams are on.
pub fn review_round_is_team(
    enabled: bool,
    target: crate::domain::workflow::ReviewTarget,
    team: &str,
) -> bool {
    use crate::domain::workflow::ReviewTarget as T;
    enabled && matches!(target, T::Diff | T::SelfReview) && !team.trim().is_empty()
}

/// Tools that change files. Mirrored by `EDIT_TOOLS` in `gui/dist/teams.js`.
pub const EDIT_TOOLS: &[&str] = &["Edit", "Write", "MultiEdit", "NotebookEdit"];

/// Whether a role asks for tools that change files: no `tools` list means
/// every tool.
pub fn role_edits(r: &Role) -> bool {
    role_edits_under(
        r,
        harness::Enforces {
            tools: true,
            disallowed: true,
        },
    )
}

/// Whether a role can change files on an agent that enforces `can`. A
/// patterned entry (`Edit(docs/**)`) is launched as the whole tool, so it
/// grants it; only a bare `disallowedTools` entry takes a tool away, and a
/// list the agent does not enforce is only asked for, so it limits nothing.
fn role_edits_under(r: &Role, can: harness::Enforces) -> bool {
    let denied = |t: &str| can.disallowed && r.disallowed_tools.iter().any(|d| d.trim() == t);
    let granted: Vec<&str> = if can.tools && !r.tools.is_empty() {
        r.tools.iter().map(|t| harness::tool_name(t)).collect()
    } else {
        EDIT_TOOLS.to_vec()
    };
    granted.iter().any(|t| EDIT_TOOLS.contains(t) && !denied(t))
}

/// Why a preset cannot review: a reviewer never edits what it reviews, so
/// every role must be read-only. `None` when it can.
pub fn review_team_problem(p: &TeamPreset) -> Option<String> {
    let editors: Vec<&str> = p
        .roles
        .iter()
        .filter(|r| role_edits_under(r, harness::of(role_kind(p, r)).enforces()))
        .map(|r| r.name.as_str())
        .collect();
    (!editors.is_empty()).then(|| {
        format!(
            "the {} team cannot review: {} can edit files, and a reviewer never edits what it \
             reviews",
            team_label(p),
            editors.join(", ")
        )
    })
}

// ── The gate ─────────────────────────────────────────────────────────

/// What a failing gate tells the member closing the task.
pub fn gate_failure(subject: &str, command: &str, code: Option<i32>, output: &str) -> String {
    let lines: Vec<&str> = output.lines().collect();
    let tail = lines[lines.len().saturating_sub(60)..].join("\n");
    let code = code.map_or_else(|| "was stopped".to_string(), |c| format!("exited {c}"));
    let subject = if subject.is_empty() {
        "this task"
    } else {
        subject
    };
    format!("Task \"{subject}\" stays open: `{command}` {code}.\n{tail}")
}

// ── Install manifest ─────────────────────────────────────────────────

/// `teams/<id>/installed.json`: path → hash of what clash last wrote there.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Manifest {
    pub files: BTreeMap<String, String>,
    /// Agents dirs whose role files stay out of commits whatever `localOnly`
    /// says: a workflow round's worktree.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub local: BTreeSet<String>,
}

/// What an install or uninstall does to one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileStep {
    /// Not there: written.
    Create,
    /// Still what clash wrote, and the preset changed it: replaced.
    Replace,
    /// Already what the preset renders.
    Unchanged,
    /// Edited since clash wrote it (or never clash's): keep or overwrite.
    Edited,
    /// A role clash wrote that the preset no longer has, unedited: deleted.
    Remove,
    /// Such a file edited since: left alone.
    KeepEdited,
    /// Recorded but already gone.
    Gone,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedFile {
    pub path: String,
    pub step: FileStep,
}

/// Compare what the preset renders (`desired`), what is on disk (`disk`, for
/// every desired or recorded path that exists) and what clash last wrote.
pub fn plan_files(
    desired: &BTreeMap<String, String>,
    disk: &BTreeMap<String, String>,
    manifest: &Manifest,
) -> Vec<PlannedFile> {
    let mut out = Vec::new();
    for (path, want) in desired {
        let step = match disk.get(path) {
            None => FileStep::Create,
            Some(have) if have == want => FileStep::Unchanged,
            Some(have) if manifest.files.get(path) == Some(&content_hash(have)) => {
                FileStep::Replace
            }
            Some(_) => FileStep::Edited,
        };
        out.push(PlannedFile {
            path: path.clone(),
            step,
        });
    }
    for (path, hash) in &manifest.files {
        if desired.contains_key(path) {
            continue;
        }
        let step = match disk.get(path) {
            None => FileStep::Gone,
            Some(have) if &content_hash(have) == hash => FileStep::Remove,
            Some(_) => FileStep::KeepEdited,
        };
        out.push(PlannedFile {
            path: path.clone(),
            step,
        });
    }
    out
}

/// What an uninstall does: every recorded file goes the way a removed role's
/// would.
pub fn plan_uninstall(disk: &BTreeMap<String, String>, manifest: &Manifest) -> Vec<PlannedFile> {
    plan_files(&BTreeMap::new(), disk, manifest)
}

/// Whether a plan needs the keep / overwrite answer before it runs.
pub fn needs_decision(plan: &[PlannedFile]) -> bool {
    plan.iter().any(|f| f.step == FileStep::Edited)
}

/// The manifest record after a step ran: `Some(hash)` to record, `None` to
/// forget. A kept edit keeps its old record, so it stays detectable.
pub fn record_after(
    step: FileStep,
    overwrite_edited: bool,
    written: &str,
    old: Option<&String>,
) -> Option<String> {
    match step {
        FileStep::Create | FileStep::Replace | FileStep::Unchanged => Some(content_hash(written)),
        FileStep::Edited if overwrite_edited => Some(content_hash(written)),
        FileStep::Edited => old.cloned(),
        FileStep::Remove | FileStep::KeepEdited | FileStep::Gone => None,
    }
}

/// Whether a step writes the file.
pub fn writes(step: FileStep, overwrite_edited: bool) -> bool {
    matches!(step, FileStep::Create | FileStep::Replace)
        || (step == FileStep::Edited && overwrite_edited)
}

/// A preset's install state, for listings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum InstallState {
    NotInstalled,
    Installed,
    /// Some role file is missing or older than the preset.
    Outdated,
    /// Some role file was edited outside clash.
    Edited,
}

impl InstallState {
    pub fn label(self) -> &'static str {
        match self {
            Self::NotInstalled => "not installed",
            Self::Installed => "installed",
            Self::Outdated => "outdated",
            Self::Edited => "edited",
        }
    }
}

pub fn install_state(plan: &[PlannedFile], manifest: &Manifest) -> InstallState {
    if plan.iter().any(|f| f.step == FileStep::Edited) {
        return InstallState::Edited;
    }
    let desired = plan
        .iter()
        .filter(|f| {
            matches!(
                f.step,
                FileStep::Create | FileStep::Replace | FileStep::Unchanged
            )
        })
        .count();
    let current = plan
        .iter()
        .filter(|f| f.step == FileStep::Unchanged)
        .count();
    if manifest.files.is_empty() && current == 0 {
        InstallState::NotInstalled
    } else if current == desired && !plan.iter().any(|f| f.step == FileStep::Remove) {
        InstallState::Installed
    } else {
        InstallState::Outdated
    }
}

// ── .git/info/exclude ────────────────────────────────────────────────

fn exclude_markers(team_id: &str) -> (String, String) {
    (
        format!("# clash team {team_id}: role files kept out of commits (docs/teams.md)"),
        format!("# end clash team {team_id}"),
    )
}

/// The exclude patterns of a preset's role files in a project at `prefix`
/// inside its repository (`git rev-parse --show-prefix`: `""` or `sub/`).
pub fn exclude_patterns(p: &TeamPreset, prefix: &str) -> Vec<String> {
    p.roles
        .iter()
        .map(|r| format!("/{prefix}.claude/agents/{}", role_file_name(&p.id, &r.name)))
        .collect()
}

/// Whether `line` is one of the patterns [`exclude_patterns`] writes for
/// `team_id`, at any prefix.
fn is_exclude_entry(line: &str, team_id: &str) -> bool {
    let marker = format!(".claude/agents/{team_id}-");
    line.starts_with('/')
        && line.ends_with(".md")
        && line
            .find(&marker)
            .is_some_and(|i| !line[i + marker.len()..].contains('/'))
}

/// `existing` with this team's block set to `patterns`; none removes it.
/// Only clash's own lines go: the markers and, between them, the patterns
/// it writes — a line you added inside the block, or after an opening
/// marker whose end you removed, stays.
pub fn exclude_update(existing: &str, team_id: &str, patterns: &[String]) -> String {
    let (open, close) = exclude_markers(team_id);
    let mut kept: Vec<&str> = Vec::new();
    let mut inside = false;
    for line in existing.lines() {
        if line == open {
            inside = true;
        } else if inside && line == close {
            inside = false;
        } else if !inside || !is_exclude_entry(line, team_id) {
            kept.push(line);
        }
    }
    while kept.last().is_some_and(|l| l.trim().is_empty()) {
        kept.pop();
    }
    let mut out = kept.join("\n");
    if !patterns.is_empty() {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&open);
        for p in patterns {
            out.push('\n');
            out.push_str(p);
        }
        out.push('\n');
        out.push_str(&close);
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

// ── Adopt ────────────────────────────────────────────────────────────

/// An agent file's frontmatter and body, read leniently.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentFile {
    pub fields: BTreeMap<String, String>,
    pub lists: BTreeMap<String, Vec<String>>,
    pub body: String,
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        let inner = &v[1..v.len() - 1];
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => {}
                }
            } else {
                out.push(c);
            }
        }
        return out;
    }
    if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
        return v[1..v.len() - 1].replace("''", "'");
    }
    v.to_string()
}

/// `None` without a frontmatter block.
pub fn parse_agent_file(text: &str) -> Option<AgentFile> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut file = AgentFile::default();
    let mut current_list: Option<String> = None;
    let mut closed = false;
    let mut consumed = 1usize;
    for line in lines.by_ref() {
        consumed += 1;
        if line.trim_end() == "---" {
            closed = true;
            break;
        }
        let trimmed = line.trim_start();
        if let (Some(key), Some(item)) = (current_list.as_ref(), trimmed.strip_prefix("- ")) {
            if line.starts_with([' ', '\t', '-']) {
                file.lists
                    .entry(key.clone())
                    .or_default()
                    .push(unquote(item));
                continue;
            }
        }
        current_list = None;
        if line.starts_with([' ', '\t', '#']) || trimmed.is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim().to_string();
        let value = value.trim();
        if value.is_empty() {
            current_list = Some(key);
        } else if let Some(inner) = value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
            file.lists.insert(
                key,
                inner
                    .split(',')
                    .map(unquote)
                    .filter(|s| !s.is_empty())
                    .collect(),
            );
        } else {
            file.fields.insert(key, unquote(value));
        }
    }
    if !closed {
        return None;
    }
    file.body = text
        .lines()
        .skip(consumed)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string();
    Some(file)
}

impl AgentFile {
    fn field(&self, key: &str) -> String {
        self.fields.get(key).cloned().unwrap_or_default()
    }

    fn list(&self, key: &str) -> Vec<String> {
        match (self.lists.get(key), self.fields.get(key)) {
            (Some(l), _) => l.clone(),
            (None, Some(s)) => split_csv(s),
            (None, None) => Vec::new(),
        }
    }
}

/// The `## Your files` bullets of a body, and the body without the heading
/// and those bullets.
pub fn split_owns(body: &str) -> (Vec<String>, String) {
    let mut owns = Vec::new();
    let mut kept: Vec<&str> = Vec::new();
    let mut in_section = false;
    let mut in_item = false;
    for line in body.lines() {
        if line.starts_with("## ") || line.starts_with("# ") {
            in_section = line.trim().eq_ignore_ascii_case(OWNS_HEADING);
            in_item = false;
            if in_section {
                continue;
            }
        }
        if in_section {
            if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                owns.push(item.trim().to_string());
                in_item = true;
                continue;
            }
            // The indented next line of a wrapped bullet.
            if in_item && line.starts_with(' ') && !line.trim().is_empty() {
                if let Some(last) = owns.last_mut() {
                    last.push(' ');
                    last.push_str(line.trim());
                }
                continue;
            }
            in_item = false;
        }
        kept.push(line);
    }
    let mut text = String::new();
    let mut blank = 0;
    for line in kept {
        if line.trim().is_empty() {
            blank += 1;
            continue;
        }
        if !text.is_empty() {
            text.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        text.push_str(line);
    }
    (owns, text)
}

/// A draft preset made from a project's agent files.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Adopted {
    pub preset: TeamPreset,
    /// What was not carried over, and why.
    pub notes: Vec<String>,
}

/// Frontmatter fields a teammate ignores, which adopting drops.
const DROPPED_FIELDS: &[&str] = &[
    "skills",
    "permissionMode",
    "mcpServers",
    "hooks",
    "memory",
    "background",
    "isolation",
    "maxTurns",
    "initialPrompt",
];

/// The longest `<x>-` every name starts with, when there are two or more.
fn common_prefix(names: &[String]) -> Option<String> {
    if names.len() < 2 {
        return None;
    }
    let first = &names[0];
    let mut best: Option<String> = None;
    for (i, c) in first.char_indices() {
        if c != '-' {
            continue;
        }
        let prefix = &first[..=i];
        if names
            .iter()
            .all(|n| n.starts_with(prefix) && n.len() > prefix.len())
        {
            best = Some(prefix.to_string());
        }
    }
    best
}

/// Turn `.claude/agents/*.md` files (`(file name, content)`) into a draft
/// preset for `project`.
pub fn adopt(project: &str, files: &[(String, String)]) -> Adopted {
    let mut notes = Vec::new();
    let mut parsed: Vec<(String, AgentFile)> = Vec::new();
    for (file, text) in files {
        match parse_agent_file(text) {
            Some(a) if !a.field("name").is_empty() && !a.field("description").is_empty() => {
                parsed.push((file.clone(), a))
            }
            _ => notes.push(format!(
                "{file}: skipped — no frontmatter with a name and a description"
            )),
        }
    }
    parsed.sort_by_key(|a| a.1.field("name"));
    let names: Vec<String> = parsed.iter().map(|(_, a)| a.field("name")).collect();
    let prefix = common_prefix(&names);
    let base = project
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("");
    let id = match &prefix {
        Some(p) => slugify(p, 40),
        None => slugify(base, 40),
    };
    let id = if id.is_empty() {
        "team".to_string()
    } else {
        id
    };
    let mut roles = Vec::new();
    let mut taken = BTreeSet::new();
    for (file, a) in &parsed {
        let name = a.field("name");
        let short = name
            .strip_prefix(&format!("{id}-"))
            .unwrap_or(&name)
            .to_string();
        let mut role_name = slugify(&short, 30);
        if role_name.is_empty() || role_name == LEAD_NAME {
            role_name = format!("role{}", roles.len() + 1);
        }
        while !taken.insert(role_name.clone()) {
            role_name.push('x');
        }
        let rendered = role_file_name(&id, &role_name);
        if rendered != *file {
            notes.push(format!(
                "{file}: installing writes it as {rendered}; delete {file} afterwards"
            ));
        }
        let (owns, instructions) = split_owns(&a.body);
        let mut role = Role {
            name: role_name,
            description: strip_description_suffix(&a.field("description")),
            agent: String::new(),
            model: a.field("model"),
            effort: a.field("effort").to_ascii_lowercase(),
            tools: a.list("tools"),
            disallowed_tools: a.list("disallowedTools"),
            color: a.field("color").to_ascii_lowercase(),
            owns,
            instructions,
        };
        if !valid_model(&role.model) {
            notes.push(format!("{file}: model {:?} dropped", role.model));
            role.model.clear();
        }
        if !role.effort.is_empty() && !EFFORTS.contains(&role.effort.as_str()) {
            notes.push(format!("{file}: effort {:?} dropped", role.effort));
            role.effort.clear();
        }
        if !role.color.is_empty() && !COLORS.contains(&role.color.as_str()) {
            notes.push(format!("{file}: color {:?} dropped", role.color));
            role.color.clear();
        }
        let dropped: Vec<&str> = DROPPED_FIELDS
            .iter()
            .copied()
            .filter(|f| a.fields.contains_key(*f) || a.lists.contains_key(*f))
            .collect();
        if !dropped.is_empty() {
            notes.push(format!(
                "{file}: {} not kept — a teammate ignores them",
                dropped.join(", ")
            ));
        }
        roles.push(role);
    }
    let preset = TeamPreset {
        id: id.clone(),
        name: id.clone(),
        about: format!("Adopted from {project}/.claude/agents"),
        scope: Scope::Project,
        project: project.to_string(),
        roles,
        prompts: vec![TeamPrompt {
            id: "start".into(),
            label: "Start".into(),
            text: "Lead the team on this task: <describe the task>. Split it into tasks on the \
                   team's board, by what each teammate owns, and wait for your teammates."
                .into(),
        }],
        local_only: true,
        ..TeamPreset::default()
    };
    Adopted { preset, notes }
}

// ── Templates ────────────────────────────────────────────────────────

fn role(
    name: &str,
    description: &str,
    model: &str,
    color: &str,
    owns: &[&str],
    body: &str,
) -> Role {
    Role {
        name: name.into(),
        description: description.into(),
        model: model.into(),
        color: color.into(),
        owns: owns.iter().map(|s| s.to_string()).collect(),
        instructions: body.into(),
        ..Role::default()
    }
}

/// Shell commands a read-only role is denied: the ones that commit, move a
/// branch or post. A shell is still a shell — this stops the obvious, and the
/// brief says the rest. docs/teams.md → *Read-only roles*.
pub const READ_ONLY_DENIES: &[&str] = &[
    "Bash(git commit *)",
    "Bash(git push *)",
    "Bash(git add *)",
    "Bash(git reset *)",
    "Bash(git checkout *)",
    "Bash(git switch *)",
    "Bash(git restore *)",
    "Bash(git merge *)",
    "Bash(git rebase *)",
    "Bash(git stash *)",
    "Bash(git apply *)",
    "Bash(git cherry-pick *)",
    "Bash(git revert *)",
    "Bash(git clean *)",
    "Bash(gh pr review *)",
    "Bash(gh pr comment *)",
    "Bash(gh pr merge *)",
    "Bash(gh pr close *)",
    "Bash(gh pr edit *)",
    "Bash(gh pr ready *)",
    "Bash(gh issue comment *)",
    "Bash(gh issue create *)",
    "Bash(gh issue edit *)",
    "Bash(gh issue close *)",
    "Bash(gh api *--method POST*)",
    "Bash(gh api *--method PUT*)",
    "Bash(gh api *--method PATCH*)",
    "Bash(gh api *--method DELETE*)",
    "Bash(gh api *-X POST*)",
    "Bash(gh api *-X PUT*)",
    "Bash(gh api *-X PATCH*)",
    "Bash(gh api *-X DELETE*)",
    "Bash(gh api graphql *mutation*)",
];

fn read_only(mut r: Role) -> Role {
    let list = |items: &[&str]| items.iter().map(|s| s.to_string()).collect();
    r.tools = list(&["Read", "Grep", "Glob", "Bash"]);
    r.disallowed_tools = list(READ_ONLY_DENIES);
    r
}

fn prompt(id: &str, label: &str, text: &str) -> TeamPrompt {
    TeamPrompt {
        id: id.into(),
        label: label.into(),
        text: text.into(),
    }
}

/// Feature crew, Debug squad and Review panel, project scope with no project
/// yet — the editor asks for it.
pub fn templates() -> Vec<TeamPreset> {
    let reviewer_body = "You are **reviewer**. You never edit files. Review each implementer's \
        task once it is complete: read its diff (`git diff -- <paths>`) and the code around it, \
        then check correctness, the repository's conventions (CLAUDE.md / AGENTS.md) and the \
        tests. Send each finding to the file's owner with `file:line`, what is wrong and what \
        you would do instead, and argue it out: drop a finding refuted with evidence, keep one \
        that is only disagreed with. Mark your task complete once every finding is settled, \
        and send the lead the settled list.";
    let feature = TeamPreset {
        id: "feature-crew".into(),
        name: "Feature crew".into(),
        about: "Implementers split by area, and a reviewer who argues with them.".into(),
        roles: vec![
            role(
                "backend",
                "Implements the server and core side of a change.",
                "sonnet",
                "blue",
                &["The server and core code, its tests and migrations"],
                "You are **backend**, an implementer on this team. Work only on your files; if \
                 you need a change elsewhere, message its owner with the exact change. Run the \
                 tests your change touches before you mark a task complete, and report the \
                 files you changed and the tests you added.",
            ),
            role(
                "frontend",
                "Implements the user-facing side of a change.",
                "sonnet",
                "green",
                &["The UI code and its tests"],
                "You are **frontend**, an implementer on this team. Work only on your files; if \
                 you need an API that does not exist yet, ask backend for it and wait for its \
                 name and shape — never invent one. Report the files you changed and what still \
                 needs to be seen rendered.",
            ),
            read_only(role(
                "reviewer",
                "Reviews each implementer's change and argues its findings out with the author.",
                "opus",
                "purple",
                &[],
                reviewer_body,
            )),
        ],
        prompts: vec![prompt(
            "build",
            "Build a change",
            "Lead the team on this change: <what to build, with the ticket link>.\n\n\
             First, before you hand anything out, read the repository's instructions and the \
             code the change touches, then write the work as tasks on the team's board: 4 to 6 \
             per implementer, each naming its files, and one reviewer task per implementer \
             task, after it (`--after <id>`). Wait for your teammates instead of implementing \
             tasks yourself. When every task is complete, run the test suite once and give me \
             a summary per area and what the reviewer raised.",
        )],
        scope: Scope::User,
        ..TeamPreset::default()
    };
    let investigator = |name: &str, color: &str| {
        read_only(role(
            name,
            "Investigates one hypothesis about a bug and tries to disprove the others.",
            "sonnet",
            color,
            &[],
            "You are an investigator. The lead gives you one hypothesis about the bug. Read the \
             code, the logs and the git history to prove or disprove it; you never edit a file. \
             Message the other investigators and try to disprove their theories, like a \
             scientific debate: a theory only stands with `file:line` evidence. Report what \
             survived, with its evidence, to the lead.",
        ))
    };
    let debug = TeamPreset {
        id: "debug-squad".into(),
        name: "Debug squad".into(),
        about: "Investigators testing competing hypotheses; nobody edits a file.".into(),
        roles: vec![
            investigator("h1", "red"),
            investigator("h2", "orange"),
            investigator("h3", "yellow"),
        ],
        prompts: vec![prompt(
            "bug",
            "Hunt a bug",
            "Bug: <symptom, how to reproduce it, since when>.\n\nAfter a first look at the code \
             and the logs, give each investigator a different hypothesis. When they agree, or \
             after two rounds of rebuttals, give me the theory that survived with its evidence, \
             the ones ruled out and why, and the smallest fix with the test that would have \
             caught the bug.",
        )],
        scope: Scope::User,
        ..TeamPreset::default()
    };
    let panelist = |name: &str, model: &str, color: &str, what: &str, scope: &str, extra: &str| {
        read_only(role(
            name,
            &format!("Reviews a pull request for {what}."),
            model,
            color,
            &[],
            &format!(
                "You review a pull request for **{what}** only: {scope}. The lead's task names \
                 the PR, its worktree, its base commit, the depth and what earlier passes \
                 already found: read the diff (`git -C <worktree> diff <base>...HEAD`), the PR's \
                 discussion and the code around each change, not only the hunks; at depth \
                 `deep`, also who calls what changed and what the existing tests assert. \
                 {extra}Do not raise again what an earlier pass found or the discussion settled. \
                 Before you report, challenge the other reviewers' top findings and drop any of \
                 yours refuted with evidence. You never edit a file, never check anything out \
                 and never post anything. Send the lead your findings, each with `file:line`, \
                 what is wrong, why it matters, the fix you would make, and `Confidence: \
                 high|medium|low — <what it rests on>`; or say that this pass found nothing new."
            ),
        ))
    };
    let review = TeamPreset {
        id: "review-panel".into(),
        name: "Review panel".into(),
        about: "Reviews one pull request with the clash-pr-review skill: correctness, security \
                and performance, and tests reviewers who challenge each other; the lead picks \
                the depth, verifies every finding and posts the review with its verdict."
            .into(),
        roles: vec![
            panelist(
                "correctness",
                "opus",
                "purple",
                "correctness",
                "logic errors, edge cases, error handling, concurrency, API and data contracts, \
                 and the repository's own conventions (its CLAUDE.md, AGENTS.md and docs)",
                "",
            ),
            panelist(
                "security",
                "sonnet",
                "red",
                "security and performance",
                "authentication and authorization, input handling, injection, secrets and \
                 logging of personal data, permissions; hot paths, N+1 queries, missing \
                 indexes, allocations, blocking calls",
                "",
            ),
            panelist(
                "tests",
                "sonnet",
                "green",
                "tests",
                "whether they prove the change, the edge cases they miss, migrations and their \
                 rollback, and behaviour changes with no test",
                "You may run the tests the change touches when that is quick and needs no \
                 services; say when you could not. ",
            ),
        ],
        prompts: vec![prompt(
            "review",
            "Review a PR",
            "Review <PR URL> with the clash-pr-review skill: run `/clash-pr-review <PR URL> \
             Interactive: no.` and follow it as the lead of this team. The skill is the method \
             — reading the PR's whole discussion, the loop over its ledger, the grades and \
             confidence, the verdict and the posting rules — and your teammates are its \
             reviewers, in place of the subagents it would launch. You never review in their \
             place, and you verify everything they send.\n\n\
             1. Read the PR before you hand anything out: `gh pr view <url> --json \
             title,body,author,baseRefName,headRefName,headRefOid,additions,deletions,\
             changedFiles,files,isDraft`, and every review, review thread and comment it \
             already has. A thread already settled is respected, not raised again; a fix \
             someone claims is checked against the code.\n\
             2. Pick the depth and say why. **Deep** when any of these holds, **standard** \
             otherwise: 300 or more changed lines, or 10 or more files; a `!` in the title; a \
             risky area (auth or permissions, migrations or schemas, payments, deleting or \
             keeping data, concurrency, queues or events, a public or partner API, gateway or \
             deploy config, secrets); or you cannot tell. A standard review that finds the \
             change reaching into a risky area continues as deep.\n\
             3. Check the PR's head out in a worktree beside this repository, never in this \
             checkout: `git fetch origin pull/<n>/head`, then `git worktree add --detach <this \
             folder>-worktrees/review-<n> FETCH_HEAD` (reuse it if it exists, after `git -C \
             <it> checkout --detach FETCH_HEAD`). Note the merge base with the PR's base \
             branch.\n\
             4. Run the skill's loop with the team. Each pass: one task per teammate on the \
             team's board, naming the PR URL, the worktree, the base commit, the depth and \
             what earlier passes found; wait for all three; verify every finding yourself \
             against the code at the PR's head, drop the refuted ones, merge duplicates and \
             record the rest in the ledger. Pass again until one finds nothing new, within the \
             depth's minimum and cap.\n\
             5. Post the review yourself, as the skill says: one GitHub review with a short \
             line comment where each fix goes, and its verdict — APPROVE or REQUEST CHANGES \
             (COMMENT, with the verdict stated, on a draft or on my own PR). Teammates never \
             post.\n\
             6. Tell me the verdict in one line, the depth and its reason, the passes it took \
             and the findings by severity, every ticket and PR as a link. Then remove the \
             worktree (`git worktree remove <it>`).",
        )],
        scope: Scope::User,
        ..TeamPreset::default()
    };
    vec![feature, debug, review]
}

// ── Runtime files (Claude Code's, read-only) ─────────────────────────

/// `~/.claude/teams/<team>/config.json`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TeamConfig {
    pub name: String,
    pub created_at: i64,
    pub lead_agent_id: String,
    pub lead_session_id: String,
    pub lead_process: Option<LeadProcess>,
    pub members: Vec<Member>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LeadProcess {
    pub pid: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Member {
    pub agent_id: String,
    pub name: String,
    pub agent_type: String,
    pub model: String,
    pub color: String,
    pub is_active: Option<bool>,
    pub joined_at: i64,
    pub backend_type: String,
    pub cwd: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

pub fn parse_config(text: &str) -> Option<TeamConfig> {
    serde_json::from_str(text).ok()
}

impl TeamConfig {
    pub fn is_lead(&self, m: &Member) -> bool {
        m.name == LEAD_NAME
            || m.agent_type == LEAD_NAME
            || (!self.lead_agent_id.is_empty() && m.agent_id == self.lead_agent_id)
    }

    /// Members other than the lead that have not been terminated.
    pub fn teammates(&self) -> impl Iterator<Item = &Member> {
        self.members
            .iter()
            .filter(|m| !self.is_lead(m) && !m.terminated())
    }
}

impl Member {
    pub fn terminated(&self) -> bool {
        self.extra.get("terminated").and_then(|v| v.as_bool()) == Some(true)
            || self.extra.get("status").and_then(|v| v.as_str()) == Some("terminated")
    }
}

/// One entry of `inboxes/<agent>.json`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct InboxMessage {
    pub from: String,
    pub text: String,
    pub timestamp: String,
    pub read: bool,
    pub summary: String,
    pub color: String,
}

/// An inbox file's entries; an entry that does not parse is dropped, like
/// Claude Code does.
pub fn parse_inbox(text: &str) -> Vec<InboxMessage> {
    match serde_json::from_str::<Vec<serde_json::Value>>(text) {
        Ok(v) => v
            .into_iter()
            .filter_map(|e| serde_json::from_value(e).ok())
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// A protocol message (JSON inside an inbox entry's `text`).
#[derive(Debug, Clone, PartialEq)]
pub struct Protocol {
    pub kind: String,
    pub fields: serde_json::Map<String, serde_json::Value>,
}

impl Protocol {
    fn s(&self, key: &str) -> String {
        match self.fields.get(key) {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(serde_json::Value::Number(n)) => n.to_string(),
            Some(serde_json::Value::Bool(b)) => b.to_string(),
            _ => String::new(),
        }
    }
}

pub fn parse_protocol(text: &str) -> Option<Protocol> {
    let t = text.trim();
    if !t.starts_with('{') {
        return None;
    }
    let mut fields = match serde_json::from_str::<serde_json::Value>(t).ok()? {
        serde_json::Value::Object(m) => m,
        _ => return None,
    };
    let kind = match fields.remove("type")? {
        serde_json::Value::String(s) if !s.is_empty() => s,
        _ => return None,
    };
    Some(Protocol { kind, fields })
}

/// A protocol message as an event name and a line of text.
pub fn describe(p: &Protocol) -> (String, String) {
    let from = p.s("from");
    let with = |s: String, extra: String| {
        if extra.is_empty() {
            s
        } else {
            format!("{s}: {extra}")
        }
    };
    let (event, text) = match p.kind.as_str() {
        "idle_notification" => {
            let mut t = format!("{from} is idle");
            match p.s("idleReason").as_str() {
                "interrupted" => t.push_str(" (interrupted)"),
                "failed" => t.push_str(" (failed)"),
                _ => {}
            }
            let task = p.s("completedTaskId");
            if !task.is_empty() {
                let status = p.s("completedStatus");
                t.push_str(&format!(
                    ", task #{task} {}",
                    if status.is_empty() {
                        "done".to_string()
                    } else {
                        status
                    }
                ));
            }
            let said = match p.s("summary") {
                s if s.is_empty() => crate::application::text::truncate(
                    &crate::application::activity::plain_line(&p.s("result")),
                    240,
                    "…",
                ),
                s => s,
            };
            ("idle", with(t, said))
        }
        "task_assignment" => (
            "task-assigned",
            format!(
                "task #{} assigned by {}: {}",
                p.s("taskId"),
                p.s("assignedBy"),
                p.s("subject")
            ),
        ),
        "task_completed" => (
            "task-completed",
            with(
                format!(
                    "{} completed task #{}",
                    if from.is_empty() {
                        "a teammate".to_string()
                    } else {
                        from.clone()
                    },
                    p.s("taskId")
                ),
                p.s("taskSubject"),
            ),
        ),
        "teammate_terminated" => ("terminated", p.s("message")),
        "shutdown_request" => (
            "shutdown-request",
            with(format!("{from} asks for a shutdown"), p.s("reason")),
        ),
        "shutdown_approved" => ("shutdown-approved", format!("{from} approved the shutdown")),
        "shutdown_rejected" => (
            "shutdown-rejected",
            with(format!("{from} rejected the shutdown"), p.s("reason")),
        ),
        "plan_approval_request" => (
            "plan-approval-request",
            format!("{from} asks for its plan to be approved"),
        ),
        "plan_approval_response" => (
            "plan-approval-response",
            if p.s("approved") == "true" {
                "plan approved".to_string()
            } else {
                with("plan rejected".to_string(), p.s("feedback"))
            },
        ),
        k if k.contains("permission") || k.contains("sandbox") => {
            ("permission", format!("{from} asks for a permission"))
        }
        k => ("protocol", k.replace('_', " ")),
    };
    (event.to_string(), text)
}

/// `~/.claude/tasks/<team>/<id>.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Task {
    #[serde(deserialize_with = "string_or_number")]
    pub id: String,
    pub subject: String,
    pub description: String,
    pub active_form: String,
    pub owner: String,
    pub status: String,
    #[serde(deserialize_with = "ids")]
    pub blocks: Vec<String>,
    #[serde(deserialize_with = "ids")]
    pub blocked_by: Vec<String>,
}

fn string_or_number<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) => s,
        serde_json::Value::Number(n) => n.to_string(),
        _ => String::new(),
    })
}

fn ids<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Array(v) => v
            .into_iter()
            .filter_map(|x| match x {
                serde_json::Value::String(s) => Some(s),
                serde_json::Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    })
}

pub fn parse_task(text: &str) -> Option<Task> {
    serde_json::from_str::<Task>(text)
        .ok()
        .filter(|t| !t.id.is_empty())
}

impl Task {
    pub fn open(&self) -> bool {
        self.status != "completed"
    }
}

/// Tasks in their list order (numeric ids first, by number).
pub fn sort_tasks(tasks: &mut [Task]) {
    tasks.sort_by(|a, b| match (a.id.parse::<u64>(), b.id.parse::<u64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        (Ok(_), Err(_)) => std::cmp::Ordering::Less,
        (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
        _ => a.id.cmp(&b.id),
    });
}

// ── Lead matching ────────────────────────────────────────────────────

/// The team led by the session answering to any of `aliases` (its id, current
/// conversation and lineage — a resume re-keys the team): the newest one.
pub fn team_for<'a>(configs: &'a [TeamConfig], aliases: &[String]) -> Option<&'a TeamConfig> {
    configs
        .iter()
        .filter(|c| !c.lead_session_id.is_empty() && aliases.contains(&c.lead_session_id))
        .max_by_key(|c| c.created_at)
}

/// The team `session_id` leads, under any of its ids.
pub fn config_for<'a>(
    configs: &'a [TeamConfig],
    registry: &std::collections::HashMap<String, crate::domain::registry::ClashSession>,
    session_id: &str,
) -> Option<&'a TeamConfig> {
    team_for(
        configs,
        &crate::application::registry::session_aliases(registry, session_id),
    )
}

// ── Live view ────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamInfo {
    /// The runtime team name (`session-<8>`).
    pub name: String,
    pub lead_session_id: String,
    pub created_at: i64,
    /// The preset the lead was started from, when clash started it.
    pub preset: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberView {
    pub name: String,
    /// The clash session it runs in, for a clash team; empty otherwise.
    pub session_id: String,
    /// Its agent CLI (`claude`, `omp`, `hermes`).
    pub agent: String,
    pub agent_type: String,
    pub model: String,
    pub color: String,
    pub lead: bool,
    /// `None` when neither the file nor its transcript says.
    pub is_active: Option<bool>,
    pub joined_at: i64,
    pub backend_type: String,
    /// What it is doing, or how its last turn ended; empty when unknown.
    pub doing: String,
    /// Its transcript's last line, epoch ms; 0 when unknown.
    pub active_at: i64,
    /// What the lead gave it to do, in a line; empty when unknown.
    pub task: String,
    /// Its latest run, the last [`MATE_STEPS`] steps kept.
    pub run: Option<crate::domain::activity::Run>,
    /// Tool calls over every run its transcript shows.
    pub steps: usize,
}

/// What a teammate is doing, read from its own transcript.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MateActivity {
    pub working: bool,
    pub doing: String,
    pub at: i64,
    pub task: String,
    pub run: Option<crate::domain::activity::Run>,
    pub steps: usize,
}

/// A teammate's activity from its runs (newest last); a teammate of a
/// stopped lead works no more. `task`: its spawn's description.
pub fn mate_activity(
    runs: &[crate::domain::activity::Run],
    lead_running: bool,
    task: &str,
) -> Option<MateActivity> {
    use crate::application::activity::{run_line, run_status};
    let mut run = runs.last()?.clone();
    if let Some(h) = heard_in(&run.prompt).into_iter().next() {
        run.prompt = h.body;
    }
    let drop = run.steps.len().saturating_sub(MATE_STEPS);
    run.steps.drain(..drop);
    run.skipped += drop;
    Some(MateActivity {
        working: run_status(&run, lead_running) == "working",
        doing: run_line(&run, lead_running),
        at: run.ended_at,
        task: task.to_string(),
        run: Some(run),
        steps: runs.iter().map(|r| r.tools).sum(),
    })
}

/// One `<teammate-message>` block: how Claude Code hands an in-process
/// teammate (and its lead) a message, inside the receiver's transcript.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Heard {
    pub from: String,
    pub color: String,
    pub summary: String,
    pub body: String,
}

/// The `<teammate-message>` blocks in `text`, in order; a block cut short
/// keeps what is there.
pub fn heard_in(text: &str) -> Vec<Heard> {
    const OPEN: &str = "<teammate-message";
    const CLOSE: &str = "</teammate-message>";
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find(OPEN) {
        rest = &rest[i + OPEN.len()..];
        let mut quoted = false;
        let Some(end) = rest.char_indices().find_map(|(j, c)| match c {
            '"' => {
                quoted = !quoted;
                None
            }
            '>' if !quoted => Some(j),
            _ => None,
        }) else {
            break;
        };
        let attrs = &rest[..end];
        rest = &rest[end + 1..];
        let stop = rest.find(CLOSE).unwrap_or(rest.len());
        let attr = |key: &str| {
            let pat = format!(" {key}=\"");
            attrs.find(&pat).map_or(String::new(), |k| {
                let v = &attrs[k + pat.len()..];
                v[..v.find('"').unwrap_or(v.len())].to_string()
            })
        };
        out.push(Heard {
            from: attr("teammate_id"),
            color: attr("color"),
            summary: attr("summary"),
            body: rest[..stop].trim().to_string(),
        });
        rest = &rest[stop..];
    }
    out
}

/// The messages `to` received, read from its transcript `lines`.
pub fn heard_messages<'a>(lines: impl IntoIterator<Item = &'a str>, to: &str) -> Vec<MessageView> {
    use serde_json::Value;
    let mut out = Vec::new();
    for line in lines {
        if !line.contains("<teammate-message") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v.get("type").and_then(Value::as_str) != Some("user") {
            continue;
        }
        let at = v.get("timestamp").and_then(Value::as_str).unwrap_or("");
        let texts: Vec<&str> = match v.pointer("/message/content") {
            Some(Value::String(t)) => vec![t.as_str()],
            Some(Value::Array(items)) => items
                .iter()
                .filter(|it| it.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|it| it.get("text").and_then(Value::as_str))
                .collect(),
            _ => Vec::new(),
        };
        for h in texts.into_iter().flat_map(heard_in) {
            out.push(message_view(
                &h.from, to, at, &h.body, &h.summary, true, &h.color,
            ));
        }
    }
    out
}

/// A message as the views show it: a protocol message as its event.
fn message_view(
    from: &str,
    to: &str,
    at: &str,
    raw: &str,
    summary: &str,
    read: bool,
    color: &str,
) -> MessageView {
    let (event, text) = match parse_protocol(raw) {
        Some(p) => describe(&p),
        None => (String::new(), raw.to_string()),
    };
    MessageView {
        from: from.to_string(),
        to: to.to_string(),
        at: at.to_string(),
        text,
        summary: summary.to_string(),
        read,
        event,
        color: color.to_string(),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageView {
    pub from: String,
    pub to: String,
    pub at: String,
    pub text: String,
    pub summary: String,
    pub read: bool,
    /// Empty for a plain message; else the protocol event (`idle`, …).
    pub event: String,
    pub color: String,
}

/// A reason the lead is waiting on you.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NeedsYou {
    /// `plan` | `shutdown` | `idle`, or `question` (a clash team member wrote to you).
    pub kind: String,
    pub text: String,
    /// The teammate asking; empty when it is the whole team (`idle`).
    pub from: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamLive {
    pub team: TeamInfo,
    pub members: Vec<MemberView>,
    pub tasks: Vec<Task>,
    pub messages: Vec<MessageView>,
    pub needs_you: Vec<NeedsYou>,
    /// The lead is gone and its team folder was left behind: the teammates
    /// it lists are gone too.
    pub orphaned: bool,
    /// Teammates of an earlier run that a resume ended; the lead may still
    /// message them.
    pub gone: u32,
}

/// What the lead's files say it waits on you for. Only a running lead with
/// teammates waits: a plan to approve or a shutdown to answer that nothing
/// answered, or every teammate idle while tasks are open.
pub fn needs_you(
    cfg: &TeamConfig,
    inboxes: &[(String, Vec<InboxMessage>)],
    tasks: &[Task],
) -> Vec<NeedsYou> {
    let protocols: Vec<(&str, Protocol)> = inboxes
        .iter()
        .flat_map(|(to, msgs)| {
            msgs.iter()
                .filter_map(move |m| parse_protocol(&m.text).map(|p| (to.as_str(), p)))
        })
        .collect();
    let answered = |id: &str, kinds: &[&str]| {
        protocols
            .iter()
            .any(|(_, p)| kinds.contains(&p.kind.as_str()) && p.s("requestId") == id)
    };
    let mut out = Vec::new();
    for (to, p) in &protocols {
        let id = p.s("requestId");
        match p.kind.as_str() {
            "plan_approval_request" if !answered(&id, &["plan_approval_response"]) => {
                out.push(NeedsYou {
                    kind: "plan".into(),
                    text: format!("{} waits for its plan to be approved", p.s("from")),
                    from: p.s("from"),
                })
            }
            "shutdown_request"
                if *to == LEAD_NAME
                    && !answered(&id, &["shutdown_approved", "shutdown_rejected"]) =>
            {
                out.push(NeedsYou {
                    kind: "shutdown".into(),
                    text: format!("{} asks to shut down", p.s("from")),
                    from: p.s("from"),
                })
            }
            _ => {}
        }
    }
    let mates: Vec<&Member> = cfg.teammates().collect();
    let open = tasks.iter().filter(|t| t.open()).count();
    if !mates.is_empty() && open > 0 && mates.iter().all(|m| m.is_active == Some(false)) {
        out.push(NeedsYou {
            kind: "idle".into(),
            text: format!(
                "every teammate is idle with {open} task{} open",
                if open == 1 { "" } else { "s" }
            ),
            from: String::new(),
        });
    }
    out
}

/// The live view of one team. `lead_running`: the lead's session is running
/// in clash; without it the team folder is an orphan. `acts`: each
/// teammate's activity by name ([`mate_activity`]), which decides whether it
/// works when the config does not say (Claude Code stopped writing
/// `isActive`). `heard`: the messages its transcripts show
/// ([`heard_messages`]), the only record of an in-process team's.
pub fn live(
    cfg: &TeamConfig,
    inboxes: &[(String, Vec<InboxMessage>)],
    mut tasks: Vec<Task>,
    preset: Option<String>,
    lead_running: bool,
    acts: &BTreeMap<String, MateActivity>,
    heard: &[MessageView],
) -> TeamLive {
    sort_tasks(&mut tasks);
    let mut cfg = cfg.clone();
    for m in cfg.members.iter_mut() {
        if m.is_active.is_none() {
            m.is_active = acts.get(&m.name).map(|a| a.working);
        }
    }
    let cfg = &cfg;
    let members = cfg
        .members
        .iter()
        .filter(|m| !m.terminated())
        .map(|m| MemberView {
            name: m.name.clone(),
            agent_type: m.agent_type.clone(),
            model: m.model.clone(),
            color: m.color.clone(),
            lead: cfg.is_lead(m),
            is_active: m.is_active,
            joined_at: m.joined_at,
            backend_type: m.backend_type.clone(),
            doing: acts
                .get(&m.name)
                .map(|a| a.doing.clone())
                .unwrap_or_default(),
            active_at: acts.get(&m.name).map_or(0, |a| a.at),
            task: acts
                .get(&m.name)
                .map(|a| a.task.clone())
                .unwrap_or_default(),
            run: acts.get(&m.name).and_then(|a| a.run.clone()),
            steps: acts.get(&m.name).map_or(0, |a| a.steps),
            session_id: String::new(),
            // A native team is Claude Code's own feature.
            agent: AgentKind::Claude.as_str().into(),
        })
        .collect();
    let mut messages: Vec<MessageView> = inboxes
        .iter()
        .flat_map(|(to, msgs)| {
            msgs.iter().map(move |m| {
                message_view(
                    &m.from,
                    to,
                    &m.timestamp,
                    &m.text,
                    &m.summary,
                    m.read,
                    &m.color,
                )
            })
        })
        .collect();
    // A message both files and a transcript hold is listed once.
    let known: BTreeSet<(String, String, String)> = messages
        .iter()
        .map(|m| (m.from.clone(), m.to.clone(), m.text.clone()))
        .collect();
    messages.extend(
        heard
            .iter()
            .filter(|m| !known.contains(&(m.from.clone(), m.to.clone(), m.text.clone())))
            .cloned(),
    );
    messages.sort_by(|a, b| a.at.cmp(&b.at));
    if messages.len() > MAX_MESSAGES {
        messages.drain(..messages.len() - MAX_MESSAGES);
    }
    let needs = if lead_running {
        needs_you(cfg, inboxes, &tasks)
    } else {
        Vec::new()
    };
    TeamLive {
        team: TeamInfo {
            name: cfg.name.clone(),
            lead_session_id: cfg.lead_session_id.clone(),
            created_at: cfg.created_at,
            preset,
        },
        members,
        tasks,
        messages,
        needs_you: needs,
        orphaned: !lead_running,
        gone: cfg
            .members
            .iter()
            .filter(|m| !cfg.is_lead(m) && m.terminated())
            .count() as u32,
    }
}

/// What the views say about [`TeamLive::gone`].
pub fn gone_note(gone: u32) -> Option<String> {
    match gone {
        0 => None,
        1 => {
            Some("A teammate from an earlier run is gone; ask the lead to spawn a new one.".into())
        }
        n => Some(format!(
            "{n} teammates from an earlier run are gone; ask the lead to spawn new ones."
        )),
    }
}

// ── Guard ────────────────────────────────────────────────────────────

/// Live teammates of a running lead; a stopped lead has none, whatever a
/// leftover team folder lists.
pub fn live_teammates(cfg: Option<&TeamConfig>, lead_running: bool) -> u32 {
    match cfg {
        Some(c) if lead_running => c.teammates().count() as u32,
        _ => 0,
    }
}

/// What ends a lead's teammates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardAction {
    Reload,
    Stash,
    Kill,
}

/// The sentence saying `teammates` stop with their lead; `None` for none.
/// `resumes`: a clash team's members, which come back with work.
pub fn teammates_lost(teammates: u32, resumes: bool) -> Option<String> {
    match (teammates, resumes) {
        (0, _) => None,
        (1, false) => Some("Its teammate stops and does not come back.".to_string()),
        (n, false) => Some(format!("Its {n} teammates stop and do not come back.")),
        (1, true) => {
            Some("Its teammate stops with it and resumes when the team has work again.".into())
        }
        (n, true) => Some(format!(
            "Its {n} teammates stop with it and resume when the team has work again."
        )),
    }
}

/// The question to ask before `action` on a lead with `teammates`, or `None`
/// when nothing would be lost. A removed lead's clash team never resumes.
pub fn guard_question(
    action: GuardAction,
    name: &str,
    teammates: u32,
    resumes: bool,
) -> Option<String> {
    let verb = match action {
        GuardAction::Reload => "Reload",
        GuardAction::Stash => "Stash",
        GuardAction::Kill => "Remove",
    };
    let resumes = resumes && action != GuardAction::Kill;
    teammates_lost(teammates, resumes).map(|lost| format!("{verb} '{name}'? {lost}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preset() -> TeamPreset {
        TeamPreset {
            id: "clash".into(),
            name: "clash".into(),
            scope: Scope::Project,
            project: "/w/clash".into(),
            roles: vec![
                Role {
                    name: "core".into(),
                    description: "Owns the Rust code.".into(),
                    model: "sonnet".into(),
                    effort: "high".into(),
                    color: "blue".into(),
                    owns: vec!["`src/**`".into(), "`tests/**`".into()],
                    instructions: "You are **core**.".into(),
                    ..Role::default()
                },
                Role {
                    name: "reviewer".into(),
                    description: "Reviews: argues findings out.".into(),
                    tools: vec!["Read".into(), "Grep".into()],
                    ..Role::default()
                },
            ],
            prompts: vec![TeamPrompt {
                id: "build".into(),
                label: "Build".into(),
                text: "Build <x>.".into(),
            }],
            gate: [("core".to_string(), "cargo fmt --check".to_string())].into(),
            ..TeamPreset::default()
        }
    }

    #[test]
    fn a_preset_reads_leniently_and_keeps_what_it_does_not_know() {
        let p: TeamPreset = serde_json::from_str(
            r#"{"id":"x","scope":"galaxy","roles":[{"name":"a","tools":"Read, Grep","owns":["src/**"]}],
               "future":{"k":1}}"#,
        )
        .unwrap();
        assert_eq!(p.scope, Scope::Project);
        assert_eq!(p.roles[0].tools, ["Read", "Grep"]);
        assert_eq!(p.extra["future"]["k"], 1);
        let back = serde_json::to_value(&p).unwrap();
        assert_eq!(back["future"]["k"], 1);
        assert_eq!(back["localOnly"], false);
        let user: TeamPreset = serde_json::from_str(r#"{"scope":"user"}"#).unwrap();
        assert_eq!(user.scope, Scope::User);
    }

    #[test]
    fn validation_names_every_bad_field() {
        assert!(validated(&preset()).is_ok());
        let mut bad = preset();
        bad.id = "-Clash".into();
        bad.roles[0].name = LEAD_NAME.into();
        bad.roles[1].name = "reviewer".into();
        bad.roles.push(Role {
            name: "reviewer".into(),
            description: "two\nlines".into(),
            model: "gpt 5".into(),
            effort: "extreme".into(),
            color: "teal".into(),
            tools: vec!["Bash(a, b)".into()],
            ..Role::default()
        });
        bad.gate.insert("nobody".into(), "true".into());
        bad.prompts.push(TeamPrompt {
            id: "build".into(),
            ..TeamPrompt::default()
        });
        let all = problems(&normalize(&bad)).join("\n");
        for needle in [
            "id:",
            "roles[0].name",
            "roles[2].name: reviewer is used twice",
            "roles[2].description",
            "roles[2].model",
            "roles[2].effort",
            "roles[2].color",
            "roles[2].tools",
            "gate.nobody",
            "prompts[1].id: build is used twice",
            "prompts[1].text",
        ] {
            assert!(all.contains(needle), "{needle} missing from:\n{all}");
        }
        let mut user = preset();
        user.scope = Scope::User;
        user.project.clear();
        assert!(validated(&user).is_ok());
        let mut project = preset();
        project.project = "relative".into();
        assert!(validated(&project).unwrap_err().contains("project:"));
    }

    #[test]
    fn models_are_aliases_or_one_token_ids() {
        for ok in [
            "",
            "sonnet",
            "inherit",
            "claude-opus-5-5",
            "claude-opus-5-5[1m]",
            "us.anthropic.claude-sonnet-4-5-v1:0",
        ] {
            assert!(valid_model(ok), "{ok}");
        }
        for bad in ["gpt 5", "a\nb", "\"x\"", "123"] {
            assert!(!valid_model(bad), "{bad}");
        }
        let mut p = preset();
        p.roles[0].model = "Sonnet".into();
        assert_eq!(normalize(&p).roles[0].model, "sonnet");
    }

    #[test]
    fn a_role_renders_the_fields_a_teammate_honours() {
        let p = preset();
        let core = render_role(&p, &p.roles[0]);
        assert_eq!(
            core,
            "---\nname: clash-core\ndescription: Owns the Rust code. Use only when the clash \
             team's spawn prompt names this agent type, not for ad-hoc delegation.\nmodel: \
             sonnet\neffort: high\ncolor: blue\n---\n\nYou are **core**.\n\n## Your files\n\n- \
             `src/**`\n- `tests/**`\n"
        );
        // A description with `: ` is quoted, so YAML reads it back whole.
        let reviewer = render_role(&p, &p.roles[1]);
        assert!(reviewer.contains("description: \"Reviews: argues findings out. Use only"));
        assert!(reviewer.contains("tools: Read, Grep\n"));
        assert!(!reviewer.contains("model:"));
        // What clash renders, adopt reads back.
        let parsed = parse_agent_file(&reviewer).unwrap();
        assert!(parsed.fields["description"].starts_with("Reviews: argues findings out. Use"));
        assert_eq!(parsed.list("tools"), ["Read", "Grep"]);
        // Rendering twice never doubles the suffix.
        let mut again = p.clone();
        again.roles[0].description = parse_agent_file(&core).unwrap().fields["description"].clone();
        assert_eq!(render_role(&again, &again.roles[0]), core);
    }

    #[test]
    fn yaml_scalars_are_plain_only_when_that_reads_back() {
        assert_eq!(
            yaml_scalar("plain text, with commas"),
            "plain text, with commas"
        );
        assert_eq!(yaml_scalar("team's"), "team's");
        assert_eq!(yaml_scalar("a: b"), "\"a: b\"");
        assert_eq!(yaml_scalar("- x"), "\"- x\"");
        assert_eq!(yaml_scalar("yes"), "\"yes\"");
        assert_eq!(yaml_scalar("1.5"), "\"1.5\"");
        assert_eq!(yaml_scalar("say \"hi\": now"), "\"say \\\"hi\\\": now\"");
        assert_eq!(yaml_scalar(""), "\"\"");
    }

    #[test]
    fn the_lead_is_briefed_on_every_teammate_and_its_agent() {
        let mut p = preset();
        p.roles[1].agent = "hermes".into();
        let lead = lead_prompt(&p, "  Build it.  ");
        assert!(lead.starts_with("Build it.\n\nYou lead the clash team clash (clash)."));
        assert!(lead.contains(
            "\n- core (Claude Code, sonnet): Owns the Rust code — owns: `src/**`; `tests/**`"
        ));
        assert!(
            lead.contains("\n- reviewer (Hermes): Reviews: argues findings out — owns no files")
        );
        assert!(lead.contains("\"${CLASH_BIN:-clash}\" team task add"));
        assert!(lead.contains("\"[clash team clash ·\""));
        // Hermes cannot hold a member to its tools, so its brief asks.
        let reviewer = member_prompt(&p, &p.roles[1]);
        assert!(reviewer.starts_with(
            "You are a member of the clash team clash (clash), as \"reviewer\": Reviews: argues \
             findings out. The lead is \"team-lead\""
        ));
        assert!(reviewer.contains("Use only these tools: Read, Grep."));
        let core = member_prompt(&p, &p.roles[0]);
        assert!(!core.contains("Use only these tools"));
        assert!(core.contains("You are **core**."));
        assert!(core.contains("task done <id>"));
        assert_eq!(prompt_text(&p, None, None).unwrap(), "Build <x>.");
        assert_eq!(prompt_text(&p, Some("build"), None).unwrap(), "Build <x>.");
        assert_eq!(
            prompt_text(&p, Some("build"), Some("Build the login.")).unwrap(),
            "Build the login."
        );
        assert!(prompt_text(&p, Some("nope"), None).is_err());
        let mut none = p.clone();
        none.prompts.clear();
        assert!(prompt_text(&none, None, None)
            .unwrap()
            .contains("clash team"));
    }

    #[test]
    fn code_reviews_and_verdicts_run_as_a_team_only_with_a_read_only_preset() {
        use crate::domain::workflow::ReviewTarget as T;
        assert!(review_round_is_team(true, T::Diff, "review-panel"));
        assert!(review_round_is_team(true, T::SelfReview, "review-panel"));
        for (enabled, target, team) in [
            (false, T::Diff, "review-panel"),
            (true, T::Plan, "review-panel"),
            (true, T::Drift, "review-panel"),
            (true, T::ExplainDiff, "review-panel"),
            (true, T::Diff, " "),
        ] {
            assert!(!review_round_is_team(enabled, target, team));
        }
        let all = templates();
        let by = |id: &str| all.iter().find(|t| t.id == id).unwrap();
        assert_eq!(review_team_problem(by("review-panel")), None);
        assert_eq!(review_team_problem(by("debug-squad")), None);
        let crew = review_team_problem(by("feature-crew")).unwrap();
        assert!(crew.contains("backend, frontend"), "{crew}");
        // A read-only role keeps its shell and loses what commits or posts.
        for t in &all {
            for r in t.roles.iter().filter(|r| !role_edits(r)) {
                assert!(r.tools.iter().any(|t| t == "Bash"), "{}", r.name);
                for deny in [
                    "Bash(git commit *)",
                    "Bash(git push *)",
                    "Bash(gh pr review *)",
                ] {
                    assert!(
                        r.disallowed_tools.iter().any(|d| d == deny),
                        "{} {deny}",
                        r.name
                    );
                }
            }
        }
        assert!(READ_ONLY_DENIES.iter().all(|d| valid_tool(d)));
        // Reading stays possible: a diff, a PR, its review threads.
        assert!(!READ_ONLY_DENIES.iter().any(|d| [
            "Bash(git diff",
            "Bash(gh pr view",
            "Bash(gh pr diff",
            "Bash(gh api graphql -f"
        ]
        .iter()
        .any(|read| d.starts_with(read))));
        let mut r = by("review-panel").roles[0].clone();
        r.tools = Vec::new();
        assert!(role_edits(&r), "no tools list is every tool");
        r.disallowed_tools = EDIT_TOOLS.iter().map(|t| t.to_string()).collect();
        assert!(!role_edits(&r));
    }

    #[test]
    fn a_review_role_is_judged_by_what_its_agent_launches() {
        let all = templates();
        let mut p = all.iter().find(|t| t.id == "review-panel").unwrap().clone();
        assert_eq!(review_team_problem(&p), None);

        // A pattern only narrows permission prompts: `--tools` gets the tool.
        p.roles[0].tools.push("Edit(docs/**)".into());
        assert!(review_team_problem(&p).is_some(), "a patterned Edit edits");
        p.roles[0].disallowed_tools = vec!["Edit(docs/**)".into()];
        assert!(
            review_team_problem(&p).is_some(),
            "a patterned deny keeps the rest"
        );
        p.roles[0].disallowed_tools = vec!["Edit".into()];
        assert_eq!(review_team_problem(&p), None, "a bare deny takes it away");

        // On an agent that enforces no tool list, a read-only list is only asked.
        let mut p = all.iter().find(|t| t.id == "review-panel").unwrap().clone();
        let lax = harness::ALL
            .into_iter()
            .find(|k| !harness::of(*k).enforces().tools);
        if let Some(lax) = lax {
            p.roles[0].agent = lax.as_str().into();
            assert!(review_team_problem(&p).is_some());
        }
    }

    #[test]
    fn the_kickoff_names_roles_and_what_they_own() {
        let clause = kickoff_clause(&preset());
        assert!(clause.starts_with(
            " Team: clash — you are its lead.\n\nYou lead the clash team clash (clash)."
        ));
        assert!(clause.contains("owns: `src/**`; `tests/**`"));
        // An editing role with nothing named is the lead's to assign.
        let mut open = preset();
        open.roles[0].owns = vec!["The UI code — name your paths here".into()];
        assert!(kickoff_clause(&open).contains("— owns: The UI code"));
        open.roles[0].owns.clear();
        assert!(
            kickoff_clause(&open).contains("— owns: none named — assign its files from the plan")
        );
        assert!(kickoff_clause(&open).contains("argues findings out — owns no files"));
        assert!(workflow_round_is_team(true, "implement", "clash"));
        for (enabled, phase, team) in [
            (false, "implement", "clash"),
            (true, "plan", "clash"),
            (true, "revise", "clash"),
            (true, "pr", "clash"),
            (true, "implement", " "),
        ] {
            assert!(!workflow_round_is_team(enabled, phase, team));
        }
        let missing = missing_team_clause("gone");
        assert!(missing.starts_with(" Team: none") && missing.contains("gone"));
        assert!(missing.contains("solo"));
    }

    #[test]
    fn a_failing_gate_shows_the_end_of_its_output() {
        let out: String = (1..=100).map(|i| format!("line {i}\n")).collect();
        let msg = gate_failure("Add X", "cargo fmt --check", Some(1), &out);
        assert!(
            msg.starts_with("Task \"Add X\" stays open: `cargo fmt --check` exited 1.\nline 41\n")
        );
        assert!(msg.ends_with("line 100"));
        assert!(gate_failure("", "x", None, "").contains("this task"));
    }

    fn map<V: AsRef<str>>(pairs: &[(&str, V)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.as_ref().to_string()))
            .collect()
    }

    #[test]
    fn the_manifest_replaces_clashs_files_and_asks_about_edited_ones() {
        let desired = map(&[
            ("/a/new.md", "N"),
            ("/a/same.md", "S"),
            ("/a/old.md", "O2"),
            ("/a/edited.md", "E2"),
            ("/a/foreign.md", "F2"),
        ]);
        let disk = map(&[
            ("/a/same.md", "S"),
            ("/a/old.md", "O1"),
            ("/a/edited.md", "mine"),
            ("/a/foreign.md", "theirs"),
            ("/a/dropped.md", "D"),
            ("/a/dropped-edited.md", "mine"),
        ]);
        let manifest = Manifest {
            files: map(&[
                ("/a/same.md", &content_hash("S")),
                ("/a/old.md", &content_hash("O1")),
                ("/a/edited.md", &content_hash("E1")),
                ("/a/dropped.md", &content_hash("D")),
                ("/a/dropped-edited.md", &content_hash("D")),
                ("/a/vanished.md", &content_hash("V")),
            ]),
            ..Manifest::default()
        };
        let plan = plan_files(&desired, &disk, &manifest);
        let step = |p: &str| plan.iter().find(|f| f.path == p).unwrap().step;
        assert_eq!(step("/a/new.md"), FileStep::Create);
        assert_eq!(step("/a/same.md"), FileStep::Unchanged);
        assert_eq!(step("/a/old.md"), FileStep::Replace);
        assert_eq!(step("/a/edited.md"), FileStep::Edited);
        assert_eq!(step("/a/foreign.md"), FileStep::Edited);
        assert_eq!(step("/a/dropped.md"), FileStep::Remove);
        assert_eq!(step("/a/dropped-edited.md"), FileStep::KeepEdited);
        assert_eq!(step("/a/vanished.md"), FileStep::Gone);
        assert!(needs_decision(&plan));
        assert_eq!(install_state(&plan, &manifest), InstallState::Edited);
        // A kept edit keeps its old record, so it stays detectable.
        let old = manifest.files.get("/a/edited.md");
        assert_eq!(
            record_after(FileStep::Edited, false, "E2", old),
            old.cloned()
        );
        assert_eq!(
            record_after(FileStep::Edited, true, "E2", old),
            Some(content_hash("E2"))
        );
        assert!(!writes(FileStep::Edited, false) && writes(FileStep::Edited, true));
        assert_eq!(record_after(FileStep::Remove, false, "", None), None);
        // Uninstall deletes only what is unedited.
        let un = plan_uninstall(&disk, &manifest);
        assert!(un
            .iter()
            .any(|f| f.path == "/a/same.md" && f.step == FileStep::Remove));
        assert!(un
            .iter()
            .any(|f| f.path == "/a/edited.md" && f.step == FileStep::KeepEdited));
    }

    #[test]
    fn install_state_reads_the_plan() {
        let desired = map(&[("/a/x.md", "X")]);
        let none = Manifest::default();
        let plan = plan_files(&desired, &BTreeMap::new(), &none);
        assert_eq!(install_state(&plan, &none), InstallState::NotInstalled);
        let done = Manifest {
            files: map(&[("/a/x.md", &content_hash("X"))]),
            ..Manifest::default()
        };
        let plan = plan_files(&desired, &map(&[("/a/x.md", "X")]), &done);
        assert_eq!(install_state(&plan, &done), InstallState::Installed);
        let plan = plan_files(&desired, &BTreeMap::new(), &done);
        assert_eq!(install_state(&plan, &done), InstallState::Outdated);
    }

    #[test]
    fn the_exclude_block_is_replaced_and_removed_whole() {
        let base = "# git's own\n*.log\n";
        let lines = vec!["/.claude/agents/clash-core.md".to_string()];
        let one = exclude_update(base, "clash", &lines);
        assert_eq!(
            one,
            "# git's own\n*.log\n\n# clash team clash: role files kept out of commits \
             (docs/teams.md)\n/.claude/agents/clash-core.md\n# end clash team clash\n"
        );
        let (a, b) = (
            "/sub/.claude/agents/clash-a.md".to_string(),
            "/sub/.claude/agents/clash-b.md".to_string(),
        );
        let two = exclude_update(&one, "clash", &[a.clone(), b.clone()]);
        assert_eq!(two.matches("# clash team clash").count(), 1);
        assert!(two.contains(&format!("{a}\n{b}\n# end")));
        assert!(!two.contains("clash-core"));
        let other = exclude_update(&two, "other", &["/.claude/agents/other-o.md".to_string()]);
        assert_eq!(
            exclude_update(&exclude_update(&other, "other", &[]), "clash", &[]),
            base
        );
        assert_eq!(exclude_update("", "clash", &[]), "");
    }

    #[test]
    fn an_exclude_update_removes_only_what_clash_wrote() {
        let (open, close) = exclude_markers("clash");
        let entry = "/.claude/agents/clash-core.md";
        // The end marker was removed by hand: the lines after the block's
        // opening are yours, except clash's own pattern.
        let unclosed = format!("*.log\n{open}\n{entry}\nmy-notes/\n/build\n");
        assert_eq!(
            exclude_update(&unclosed, "clash", &[]),
            "*.log\nmy-notes/\n/build\n"
        );
        // A line you added inside the block survives a rewrite.
        let edited = format!("{open}\n{entry}\n/secrets.env\n{close}\n");
        let next = exclude_update(&edited, "clash", &[entry.to_string()]);
        assert!(next.starts_with("/secrets.env\n"), "{next}");
        assert_eq!(next.matches(entry).count(), 1);
        // Another team's patterns are not this team's.
        let theirs = format!("{open}\n/.claude/agents/other-x.md\n{close}\n");
        assert_eq!(
            exclude_update(&theirs, "clash", &[]),
            "/.claude/agents/other-x.md\n"
        );
    }

    #[test]
    fn exclude_patterns_sit_at_the_project_inside_its_repository() {
        let p = TeamPreset {
            id: "crew".into(),
            roles: vec![Role {
                name: "core".into(),
                ..Role::default()
            }],
            ..TeamPreset::default()
        };
        assert_eq!(exclude_patterns(&p, ""), ["/.claude/agents/crew-core.md"]);
        assert_eq!(
            exclude_patterns(&p, "apps/web/"),
            ["/apps/web/.claude/agents/crew-core.md"]
        );
        assert!(is_exclude_entry(
            "/apps/web/.claude/agents/crew-core.md",
            "crew"
        ));
        assert!(!is_exclude_entry("/.claude/agents/crew-x/y.md", "crew"));
        assert!(!is_exclude_entry(".claude/agents/crew-core.md", "crew"));
    }

    #[test]
    fn frontmatter_reads_quotes_and_lists() {
        let f = parse_agent_file(
            "---\nname: 'it''s'\ndescription: \"a \\\"b\\\": c\"\ntools: [Read, \"Bash\"]\nskills:\n  - one\n  - two\ncolor: blue # comment-ish\n---\n\nBody\n",
        )
        .unwrap();
        assert_eq!(f.fields["name"], "it's");
        assert_eq!(f.fields["description"], "a \"b\": c");
        assert_eq!(f.list("tools"), ["Read", "Bash"]);
        assert_eq!(f.lists["skills"], ["one", "two"]);
        assert_eq!(f.body, "Body");
        assert!(parse_agent_file("no frontmatter").is_none());
        assert!(parse_agent_file("---\nname: x\n").is_none());
    }

    #[test]
    fn owns_come_out_of_the_your_files_section() {
        let (owns, rest) = split_owns(
            "Intro.\n\n## Your files\n\n- `src/**`, except\n  `src/x.rs`\n- `gui/**`\n\nEvery other file is a teammate's.\n\n## How\n\n- a habit\n",
        );
        assert_eq!(owns, ["`src/**`, except `src/x.rs`", "`gui/**`"]);
        assert_eq!(
            rest,
            "Intro.\n\nEvery other file is a teammate's.\n\n## How\n\n- a habit"
        );
    }

    #[test]
    fn adopt_turns_the_example_team_into_a_draft_preset() {
        let file = |name: &str, extra: &str| {
            (
                format!("{name}.md"),
                format!(
                    "---\nname: {name}\ndescription: Teammate role. Use only when the clash team's spawn \
                     prompt names this agent type, not for ad-hoc delegation.\n{extra}---\n\nYou are it.\n\n\
                     ## Your files\n\n- `src/**`\n"
                ),
            )
        };
        let files = vec![
            file("clash-core", "model: sonnet\neffort: high\ncolor: blue\n"),
            file(
                "clash-reviewer",
                "tools: Read, Grep, Glob, Bash\nmodel: opus\nskills: [x]\n",
            ),
            ("README.md".to_string(), "no frontmatter".to_string()),
        ];
        let a = adopt("/w/clash", &files);
        let p = &a.preset;
        assert_eq!(p.id, "clash");
        assert_eq!(p.project, "/w/clash");
        assert!(p.local_only);
        assert_eq!(
            p.roles.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["core", "reviewer"]
        );
        assert_eq!(p.roles[0].description, "Teammate role.");
        assert_eq!(p.roles[0].owns, ["`src/**`"]);
        assert_eq!(p.roles[0].instructions, "You are it.");
        assert_eq!(p.roles[1].tools, ["Read", "Grep", "Glob", "Bash"]);
        assert!(a.notes.iter().any(|n| n.contains("README.md")));
        assert!(a.notes.iter().any(|n| n.contains("skills not kept")));
        assert!(validated(p).is_ok(), "{:?}", validated(p));
        // Installing writes the same paths it read.
        assert!(!a.notes.iter().any(|n| n.contains("installing writes")));
        // A single file keeps its name as the role, the project names the team.
        let single = adopt("/w/My Repo", &[file("reviewer", "")]);
        assert_eq!(single.preset.id, "my-repo");
        assert_eq!(single.preset.roles[0].name, "reviewer");
        assert!(single
            .notes
            .iter()
            .any(|n| n.contains("my-repo-reviewer.md")));
    }

    #[test]
    fn templates_are_valid_once_a_project_is_named() {
        let all = templates();
        assert_eq!(
            all.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["feature-crew", "debug-squad", "review-panel"]
        );
        for t in all {
            // Every project, so a workflow round in any repository can use it.
            assert_eq!(t.scope, Scope::User, "{}", t.id);
            assert!(validated(&t).is_ok(), "{}: {:?}", t.id, validated(&t));
            assert!(t.roles.len() >= 3 && t.roles.len() <= 5, "keep teams small");
            for r in &t.roles {
                assert!(
                    r.owns.iter().all(|o| !o.contains("name your paths")),
                    "{}",
                    r.name
                );
            }
        }
    }

    #[test]
    fn the_review_panel_runs_the_review_skill_and_posts_its_verdict() {
        let all = templates();
        let panel = all.iter().find(|t| t.id == "review-panel").unwrap();
        let text = &panel.prompts[0].text;
        for part in [
            "/clash-pr-review <PR URL> Interactive: no.",
            "**Deep**",
            "you cannot tell",
            "nothing new",
            "APPROVE or REQUEST CHANGES",
            "Post the review yourself",
        ] {
            assert!(text.contains(part), "{part}");
        }
        for r in &panel.roles {
            assert!(r.instructions.contains("never post anything"), "{}", r.name);
            assert!(r.instructions.contains("Confidence:"), "{}", r.name);
            assert!(!r.tools.iter().any(|t| t == "Edit" || t == "Write"));
        }
    }

    const CONFIG: &str = r#"{
      "name": "session-4a264a19", "createdAt": 1750000000000,
      "leadAgentId": "team-lead@session-4a264a19",
      "leadSessionId": "4a264a19-293f-4c93-bc49-16108a0080b9",
      "leadProcess": {"pid": 123, "procStart": "x"},
      "members": [
        {"agentId": "team-lead@session-4a264a19", "name": "team-lead", "agentType": "team-lead", "joinedAt": 0},
        {"agentId": "core@s", "name": "core", "agentType": "clash-core", "model": "sonnet", "color": "blue", "isActive": false, "joinedAt": 1},
        {"agentId": "gui@s", "name": "gui", "agentType": "clash-gui", "isActive": false, "joinedAt": 2},
        {"agentId": "old@s", "name": "old", "agentType": "clash-old", "status": "terminated"}
      ]
    }"#;

    fn inbox(json: &str) -> Vec<InboxMessage> {
        parse_inbox(json)
    }

    #[test]
    fn the_runtime_files_parse_leniently() {
        let cfg = parse_config(CONFIG).unwrap();
        assert_eq!(cfg.lead_process.as_ref().and_then(|p| p.pid), Some(123));
        assert_eq!(
            cfg.teammates().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            ["core", "gui"]
        );
        assert!(parse_config("{ half").is_none());
        let msgs = inbox(
            r#"[{"from":"core","text":"hi","timestamp":"2026-01-01T00:00:00Z","read":false}, 7, {"from":"gui"}]"#,
        );
        assert_eq!(msgs.len(), 2);
        assert!(parse_inbox("not json").is_empty());
        let t = parse_task(
            r#"{"id":3,"subject":"S","status":"in_progress","blockedBy":[1,"2"],"metadata":{}}"#,
        )
        .unwrap();
        assert_eq!(t.id, "3");
        assert_eq!(t.blocked_by, ["1", "2"]);
        assert!(t.open());
        assert!(parse_task(r#"{"subject":"no id"}"#).is_none());
        let mut tasks = vec![
            parse_task(r#"{"id":"10"}"#).unwrap(),
            parse_task(r#"{"id":"2"}"#).unwrap(),
        ];
        sort_tasks(&mut tasks);
        assert_eq!(tasks[0].id, "2");
    }

    #[test]
    fn protocol_messages_become_events() {
        let idle = parse_protocol(r#"{"type":"idle_notification","from":"core","idleReason":"available","completedTaskId":"3","completedStatus":"resolved","summary":"tests pass"}"#).unwrap();
        assert_eq!(
            describe(&idle),
            (
                "idle".into(),
                "core is idle, task #3 resolved: tests pass".into()
            )
        );
        let plan = parse_protocol(
            r#"{"type":"plan_approval_request","from":"gui","requestId":"r1","planContent":"…"}"#,
        )
        .unwrap();
        assert_eq!(describe(&plan).0, "plan-approval-request");
        let no = parse_protocol(r#"{"type":"plan_approval_response","requestId":"r1","approved":false,"feedback":"split it"}"#).unwrap();
        assert_eq!(describe(&no).1, "plan rejected: split it");
        assert!(parse_protocol("plain text").is_none());
        assert!(parse_protocol(r#"{"no":"type"}"#).is_none());
        assert_eq!(
            describe(&parse_protocol(r#"{"type":"brand_new"}"#).unwrap()),
            ("protocol".into(), "brand new".into())
        );
    }

    #[test]
    fn a_lead_waits_on_you_for_plans_shutdowns_and_an_idle_team() {
        let cfg = parse_config(CONFIG).unwrap();
        let inboxes = vec![
            (
                LEAD_NAME.to_string(),
                inbox(
                    r#"[
                  {"from":"gui","text":"{\"type\":\"plan_approval_request\",\"from\":\"gui\",\"requestId\":\"p1\"}","timestamp":"2"},
                  {"from":"core","text":"{\"type\":\"plan_approval_request\",\"from\":\"core\",\"requestId\":\"p2\"}","timestamp":"3"},
                  {"from":"core","text":"{\"type\":\"shutdown_request\",\"from\":\"core\",\"requestId\":\"s1\"}","timestamp":"4"}
                ]"#,
                ),
            ),
            (
                "core".to_string(),
                inbox(
                    r#"[{"from":"team-lead","text":"{\"type\":\"plan_approval_response\",\"requestId\":\"p2\",\"approved\":true}","timestamp":"5"}]"#,
                ),
            ),
        ];
        let tasks = vec![parse_task(r#"{"id":"1","status":"pending"}"#).unwrap()];
        let n = needs_you(&cfg, &inboxes, &tasks);
        assert_eq!(
            n.iter().map(|x| x.kind.as_str()).collect::<Vec<_>>(),
            ["plan", "shutdown", "idle"]
        );
        assert_eq!(n[0].text, "gui waits for its plan to be approved");
        assert_eq!(n[2].text, "every teammate is idle with 1 task open");
        // All tasks done: an idle team is just finished.
        let done = vec![parse_task(r#"{"id":"1","status":"completed"}"#).unwrap()];
        assert!(!needs_you(&cfg, &[], &done).iter().any(|x| x.kind == "idle"));

        let none = BTreeMap::new();
        let view = live(
            &cfg,
            &inboxes,
            tasks.clone(),
            Some("clash".into()),
            true,
            &none,
            &[],
        );
        assert_eq!(view.members.len(), 3);
        assert!(view.members[0].lead);
        assert_eq!(view.messages.len(), 4);
        assert_eq!(view.messages[0].to, LEAD_NAME);
        assert_eq!(
            view.messages.last().unwrap().event,
            "plan-approval-response"
        );
        assert!(!view.orphaned);
        assert_eq!(view.team.preset.as_deref(), Some("clash"));
        // The terminated member is a teammate a resume ended.
        assert_eq!(view.gone, 1);
        assert!(gone_note(1).unwrap().contains("spawn a new one"));
        assert_eq!(gone_note(0), None);
        // A dead lead's folder: an orphan that waits on nobody.
        let dead = live(&cfg, &inboxes, tasks, None, false, &none, &[]);
        assert!(dead.orphaned && dead.needs_you.is_empty());
    }

    #[test]
    fn a_teammate_with_no_is_active_is_read_from_its_transcript() {
        use crate::application::activity::{parse_agent_runs, Roots};
        let cfg = parse_config(
            r#"{"name":"t","leadAgentId":"team-lead@t","members":[
                {"agentId":"team-lead@t","name":"team-lead","agentType":"team-lead"},
                {"agentId":"a@t","name":"a"},
                {"agentId":"b@t","name":"b"}]}"#,
        )
        .unwrap();
        let roots = Roots::default();
        let working = parse_agent_runs(
            [
                r#"{"type":"user","isSidechain":true,"timestamp":"2026-12-07T11:00:00Z","message":{"role":"user","content":"<teammate-message teammate_id=\"team-lead\">Assess it</teammate-message>"}}"#,
                r#"{"type":"assistant","isSidechain":true,"timestamp":"2026-12-07T11:00:05Z","message":{"role":"assistant","stop_reason":"tool_use","content":[{"type":"tool_use","id":"x","name":"Grep","input":{"pattern":"EVALSHA"}}]}}"#,
            ],
            &roots,
        );
        let idle = parse_agent_runs(
            [
                r#"{"type":"user","isSidechain":true,"timestamp":"2026-12-07T11:00:00Z","message":{"role":"user","content":"go"}}"#,
                r#"{"type":"assistant","isSidechain":true,"timestamp":"2026-12-07T11:01:00Z","message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"**Verdict:** already fixed."}]}}"#,
                r#"{"type":"user","isSidechain":true,"timestamp":"2026-12-07T11:01:01Z","message":{"role":"user","content":"<system-reminder>\nOther agents active</system-reminder>"}}"#,
            ],
            &roots,
        );
        let mut acts = BTreeMap::new();
        acts.insert("a".to_string(), mate_activity(&working, true, "").unwrap());
        acts.insert("b".to_string(), mate_activity(&idle, true, "").unwrap());
        let tasks = vec![parse_task(r#"{"id":"1","status":"pending"}"#).unwrap()];
        let view = live(&cfg, &[], tasks.clone(), None, true, &acts, &[]);
        let a = &view.members[1];
        assert_eq!(a.is_active, Some(true));
        assert!(a.doing.contains("EVALSHA"), "{}", a.doing);
        assert!(a.active_at > 0);
        let b = &view.members[2];
        assert_eq!(b.is_active, Some(false));
        assert_eq!(b.doing, "Verdict: already fixed.");
        assert!(view.needs_you.is_empty(), "one teammate still works");
        // Both done with a task open: the lead waits on you.
        acts.insert("a".to_string(), mate_activity(&idle, true, "").unwrap());
        let view = live(&cfg, &[], tasks, None, true, &acts, &[]);
        assert!(view.needs_you.iter().any(|n| n.kind == "idle"));
        // A stopped lead's teammate works no more.
        assert!(!mate_activity(&working, false, "").unwrap().working);
    }

    #[test]
    fn an_in_process_teams_messages_are_read_from_its_transcripts() {
        let blocks = heard_in(
            "Another Claude session sent a message:\n<teammate-message teammate_id=\"tests\" color=\"green\" summary=\"a > b\">\nFindings\n</teammate-message>\n<teammate-message teammate_id=\"tests\">cut sh",
        );
        assert_eq!(blocks.len(), 2);
        assert_eq!(
            (
                blocks[0].from.as_str(),
                blocks[0].color.as_str(),
                blocks[0].summary.as_str(),
                blocks[0].body.as_str()
            ),
            ("tests", "green", "a > b", "Findings"),
            "a `>` inside an attribute does not end the tag"
        );
        assert_eq!(blocks[1].body, "cut sh", "a block cut short keeps its text");
        let lines = [
            r#"{"type":"user","timestamp":"2026-12-07T14:30:07Z","message":{"role":"user","content":"<teammate-message teammate_id=\"tests\" color=\"green\">\n{\"type\":\"idle_notification\",\"from\":\"tests\",\"result\":\"**Nothing** holds.\\nMore\"}\n</teammate-message>"}}"#,
            r#"{"type":"user","timestamp":"2026-12-07T14:31:19Z","message":{"role":"user","content":[{"type":"text","text":"<teammate-message teammate_id=\"correctness\" summary=\"Findings\">No defect.</teammate-message>"}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-07T14:32:00Z","message":{"role":"assistant","content":[{"type":"text","text":"<teammate-message teammate_id=\"x\">quoted</teammate-message>"}]}}"#,
        ];
        let heard = heard_messages(lines, LEAD_NAME);
        assert_eq!(heard.len(), 2, "only what the transcript's owner received");
        assert_eq!(heard[0].event, "idle");
        assert_eq!(
            heard[0].text, "tests is idle: Nothing holds.",
            "an idle with no summary says its result"
        );
        assert_eq!(
            (
                heard[1].from.as_str(),
                heard[1].to.as_str(),
                heard[1].summary.as_str(),
                heard[1].text.as_str()
            ),
            ("correctness", LEAD_NAME, "Findings", "No defect.")
        );
        // A message both an inbox and a transcript hold is listed once.
        let cfg = parse_config(CONFIG).unwrap();
        let inbox = parse_inbox(
            r#"[{"from":"correctness","text":"No defect.","timestamp":"2026-12-07T14:31:19Z"}]"#,
        );
        let view = live(
            &cfg,
            &[(LEAD_NAME.into(), inbox)],
            Vec::new(),
            None,
            true,
            &BTreeMap::new(),
            &heard,
        );
        assert_eq!(view.messages.len(), 2);
    }

    #[test]
    fn a_teammates_card_carries_its_task_its_latest_steps_and_its_total() {
        use crate::application::activity::{parse_agent_runs, Roots};
        let mut lines = vec![
            r#"{"type":"user","isSidechain":true,"timestamp":"2026-12-07T11:00:00Z","message":{"role":"user","content":"<teammate-message teammate_id=\"team-lead\" summary=\"Review it\">Review PR 1</teammate-message>"}}"#.to_string(),
        ];
        for i in 0..15 {
            lines.push(format!(r#"{{"type":"assistant","isSidechain":true,"timestamp":"2026-12-07T11:00:{i:02}Z","message":{{"role":"assistant","stop_reason":"tool_use","content":[{{"type":"tool_use","id":"t{i}","name":"Bash","input":{{"command":"git grep x{i}","description":"Find x{i}"}}}}]}}}}"#));
        }
        let runs = parse_agent_runs(lines.iter().map(String::as_str), &Roots::default());
        let act = mate_activity(&runs, true, "Correctness review").unwrap();
        let run = act.run.as_ref().unwrap();
        assert_eq!(run.prompt, "Review PR 1", "the message wrapper is gone");
        assert_eq!(run.steps.len(), MATE_STEPS);
        assert_eq!(run.skipped, 15 - MATE_STEPS);
        assert_eq!(act.steps, 15);
        assert_eq!(act.doing, "Find x14", "a command reads as what it is for");
        assert_eq!(act.task, "Correctness review");
    }

    #[test]
    fn a_team_is_found_through_the_leads_lineage() {
        let a = parse_config(CONFIG).unwrap();
        let mut b = a.clone();
        b.lead_session_id = "new-id".into();
        b.created_at += 10;
        let configs = vec![a.clone(), b];
        let lineage = vec![
            "clash-key".to_string(),
            "4a264a19-293f-4c93-bc49-16108a0080b9".to_string(),
        ];
        assert_eq!(
            team_for(&configs, &lineage).unwrap().lead_session_id,
            a.lead_session_id
        );
        let both = vec![
            "4a264a19-293f-4c93-bc49-16108a0080b9".to_string(),
            "new-id".to_string(),
        ];
        assert_eq!(team_for(&configs, &both).unwrap().lead_session_id, "new-id");
        assert!(team_for(&configs, &["other".to_string()]).is_none());
    }

    #[test]
    fn the_guard_asks_only_when_teammates_would_be_lost() {
        let cfg = parse_config(CONFIG).unwrap();
        assert_eq!(live_teammates(Some(&cfg), true), 2);
        assert_eq!(live_teammates(Some(&cfg), false), 0);
        assert_eq!(live_teammates(None, true), 0);
        assert_eq!(guard_question(GuardAction::Stash, "lead", 0, false), None);
        assert_eq!(
            guard_question(GuardAction::Reload, "lead", 3, false).unwrap(),
            "Reload 'lead'? Its 3 teammates stop and do not come back."
        );
        assert_eq!(
            guard_question(GuardAction::Kill, "lead", 1, false).unwrap(),
            "Remove 'lead'? Its teammate stops and does not come back."
        );
        assert_eq!(
            guard_question(GuardAction::Stash, "lead", 2, true).unwrap(),
            "Stash 'lead'? Its 2 teammates stop with it and resume when the team has work again."
        );
        assert_eq!(
            guard_question(GuardAction::Kill, "lead", 2, true).unwrap(),
            "Remove 'lead'? Its 2 teammates stop and do not come back.",
            "a removed lead's team never resumes"
        );
        assert_eq!(teammates_lost(0, true), None);
    }

    #[test]
    fn slugs_and_prefixes() {
        assert_eq!(
            common_prefix(&["a-b".into(), "a-c".into()]).as_deref(),
            Some("a-")
        );
        assert_eq!(
            common_prefix(&["a-b-c".into(), "a-b-d".into()]).as_deref(),
            Some("a-b-")
        );
        assert_eq!(common_prefix(&["a-b".into(), "c-d".into()]), None);
        assert_eq!(common_prefix(&["a-b".into()]), None);
    }
}
