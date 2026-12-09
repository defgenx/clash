//! What to exec for a session, per agent CLI. Every spawn site — both
//! frontends, the workflow launchers — builds its command line here, so the
//! differences between the agent CLIs live in one file:
//!
//! | | Claude Code | OMP | Hermes |
//! |---|---|---|---|
//! | new session under clash id `X` | `--session-id X` | `--resume <bucket>/<ts>_X.jsonl` (clash seeds the file; omp resumes it) | `chat -c clash:X --create-if-missing` (Hermes mints its own id; the title names it) |
//! | resume | `--resume <conversation>` (forks; chased in the registry) | `--resume <file>` (appends in place) | the same `-c clash:X` (Hermes follows compression to the tip); `chat --resume <id>` for a session clash did not name |
//! | initial prompt | positional | positional | `-q <prompt>` (on a TTY it seeds the interactive chat as its first turn) |
//!
//! Status hooks are injected by the daemon at spawn (`daemon::session`), not
//! here, so a bare `claude`/`omp` from any caller still gets them. Hermes's
//! are a plugin it loads itself (`hooks::install_hooks`).
//!
//! A **workflow** session's models are applied here too
//! ([`Agents::with_workflow_models`]) — at its first launch *and* at every
//! relaunch, since a resume keeps none of the original command line or env.
//! A sized review round's override rides its registry entry.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::application::review_size::RoundModels;
use crate::application::teams;
use crate::domain::entities::AgentKind;
use crate::infrastructure::config::Config;
use crate::infrastructure::hooks::registry::{self, ClashSession};
use crate::infrastructure::{hermes, omp};

/// Binary, argv and extra env for one daemon spawn.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Launch {
    pub bin: String,
    pub args: Vec<String>,
    pub env: HashMap<String, String>,
    /// Start the PTY raw ([`raw_startup`]); the daemon's `raw_startup` flag.
    pub raw_startup: bool,
}

/// Whether `agent` gets a raw PTY at exec. Claude Code and OMP switch the
/// terminal to raw themselves, so a raw start only closes the cooked window
/// before they do. Hermes prints its banner with bare `\n` before its REPL
/// takes the terminal, so on a raw PTY each line starts where the last one
/// ended. See `docs/hooks.md` → Hermes sessions.
pub fn raw_startup(agent: AgentKind) -> bool {
    match agent {
        AgentKind::Claude | AgentKind::Omp => true,
        AgentKind::Hermes => false,
    }
}

/// The `workflows.*` model settings, per harness — what a workflow session
/// is launched with.
#[derive(Debug, Clone, Default)]
pub struct WorkflowModels {
    pub delegation: String,
    pub claude_lead: String,
    pub claude_subagent: String,
    pub omp_lead: String,
    pub omp_subagent: String,
    pub hermes_lead: String,
}

/// Where each agent lives on this machine, from config.
#[derive(Debug, Clone)]
pub struct Agents {
    pub claude_bin: String,
    pub omp_bin: String,
    pub hermes_bin: String,
    /// `~/.claude/projects` — Claude transcripts.
    pub claude_projects_dir: PathBuf,
    /// `~/.omp/agent` — OMP sessions and skills.
    pub omp_dir: PathBuf,
    /// `~/.hermes` — Hermes's session store.
    pub hermes_home: PathBuf,
    pub workflow: WorkflowModels,
    /// Where the OMP subagent overlay is written (clash's data dir).
    pub omp_overlay_path: PathBuf,
    /// `teams.enabled`: agent teams for the sessions they apply to.
    pub teams_enabled: bool,
    /// `insights.model`, for the analyst's launch and every resume.
    pub insights_model: String,
}

// ── Pure argv ────────────────────────────────────────────────────────

/// Argv starting a brand-new session. `omp_file` is where omp must create it.
pub fn fresh_args(agent: AgentKind, id: &str, omp_file: &Path) -> Vec<String> {
    match agent {
        AgentKind::Claude => vec!["--session-id".into(), id.into()],
        AgentKind::Omp => vec!["--resume".into(), omp_file.to_string_lossy().into_owned()],
        AgentKind::Hermes => hermes::launch_args(id),
    }
}

/// Argv resuming `conversation` (Claude; for Hermes its Hermes id) / the
/// transcript at `omp_file` (OMP).
pub fn resume_args(agent: AgentKind, conversation: &str, omp_file: &Path) -> Vec<String> {
    match agent {
        AgentKind::Claude => vec!["--resume".into(), conversation.into()],
        AgentKind::Omp => vec!["--resume".into(), omp_file.to_string_lossy().into_owned()],
        AgentKind::Hermes => hermes::resume_args(conversation),
    }
}

/// Add an initial prompt. Claude Code takes it **first**: its variadic flags
/// (`--add-dir`, `--allowedTools`) swallow every later bare argument, so a
/// prompt after them would be read as one more folder or rule. OMP takes it
/// last; Hermes as `-q`, whose text seeds the interactive chat on a TTY.
pub fn with_prompt(agent: AgentKind, mut args: Vec<String>, prompt: &str) -> Vec<String> {
    match agent {
        AgentKind::Claude => args.insert(0, prompt.into()),
        AgentKind::Hermes => args.extend(["-q".into(), prompt.into()]),
        AgentKind::Omp => args.push(prompt.into()),
    }
    args
}

impl Agents {
    pub fn from_config(cfg: &Config) -> Self {
        Self {
            claude_bin: cfg.general.claude_bin.clone(),
            omp_bin: cfg.general.omp_bin.clone(),
            hermes_bin: cfg.general.hermes_bin.clone(),
            claude_projects_dir: cfg.claude_dir().join("projects"),
            omp_dir: cfg.omp_dir(),
            hermes_home: cfg.hermes_home(),
            workflow: WorkflowModels {
                delegation: cfg.workflows.delegation.clone(),
                claude_lead: cfg.workflows.lead_model.clone(),
                claude_subagent: cfg.workflows.subagent_model.clone(),
                omp_lead: cfg.workflows.omp_model.clone(),
                hermes_lead: cfg.workflows.hermes_model.clone(),
                omp_subagent: cfg.workflows.omp_subagent_model.clone(),
            },
            omp_overlay_path: Config::clash_data_dir()
                .join("omp")
                .join("workflow-models.yml"),
            teams_enabled: cfg.teams.enabled,
            insights_model: cfg.insights.model.clone(),
        }
    }

    /// A session of your own — not a workflow, keeper or Insights one:
    /// [`Self::fresh`] plus agent teams while they are on.
    pub fn session(&self, agent: AgentKind, id: &str, cwd: &str) -> Launch {
        self.with_teams(agent, self.fresh(agent, id, cwd))
    }

    /// Agent teams' env and flag on a Claude Code launch while
    /// `teams.enabled` is on (`docs/teams.md`).
    fn with_teams(&self, agent: AgentKind, mut launch: Launch) -> Launch {
        if self.teams_enabled && agent == AgentKind::Claude {
            launch.env.insert(teams::TEAMS_ENV.into(), "1".into());
            launch
                .args
                .extend(teams::TEAMMATE_MODE_ARGS.map(String::from));
        }
        launch
    }

    /// A team lead: [`Self::with_teams`] plus the Task tools, and a gated
    /// preset's composed `--settings`. Never the workflow subagent pin: it
    /// would override every role's model.
    pub fn team_lead(&self, agent: AgentKind, launch: Launch, settings: Option<&Path>) -> Launch {
        let mut launch = self.with_teams(agent, launch);
        if self.teams_enabled && agent == AgentKind::Claude {
            launch.env.insert(teams::TODO_ENV.into(), "1".into());
            if let Some(path) = settings {
                launch.args.push("--settings".into());
                launch.args.push(path.to_string_lossy().into_owned());
            }
        }
        launch
    }

    /// Only the workflow lead model (`--model`), for a round run as a team.
    pub fn with_lead_model(
        &self,
        agent: AgentKind,
        mut launch: Launch,
        round: &RoundModels,
    ) -> Launch {
        let w = &self.workflow;
        let claude_lead = round.lead.as_deref().unwrap_or(&w.claude_lead);
        if let Some(m) = crate::application::workflow::launch_model(
            agent,
            claude_lead,
            &w.omp_lead,
            &w.hermes_lead,
        ) {
            launch
                .args
                .extend(crate::application::harness::model_args(agent, m));
        }
        launch
    }

    /// The model clash's settings name for `agent` (`workflows.lead_model`,
    /// `workflows.omp_model`, `workflows.hermes_model`); empty = the agent
    /// CLI's own default.
    pub fn default_model(&self, agent: AgentKind) -> &str {
        let w = &self.workflow;
        crate::application::workflow::launch_model(
            agent,
            &w.claude_lead,
            &w.omp_lead,
            &w.hermes_lead,
        )
        .unwrap_or("")
    }

    /// Apply a keeper's launch flags (`application::keeper::launch_flags`) to
    /// `launch` — at its first wake and at every resume, which keeps none of
    /// them. A keeper with no model of its own runs on [`Self::default_model`].
    pub fn with_keeper(
        &self,
        agent: AgentKind,
        mut launch: Launch,
        k: &crate::domain::keeper::Keeper,
        root: &Path,
    ) -> Launch {
        let home = crate::infrastructure::keepers::home(root, &k.id);
        launch.args.extend(crate::application::keeper::launch_flags(
            agent,
            k,
            &home.to_string_lossy(),
            self.default_model(agent),
        ));
        launch
            .env
            .insert("CLASH_KEEPER_ID".to_string(), k.id.clone());
        launch
    }

    /// Apply the workflow models for `agent` to `launch`: the lead model as
    /// `--model`, and the subagent pin as env (Claude Code: model + force
    /// flag; OMP: a config overlay setting its `task` role). Called for a
    /// workflow session's first launch and for every relaunch of one.
    /// `round` overrides the pins for a sized review round (Claude Code only).
    pub fn with_workflow_models(
        &self,
        agent: AgentKind,
        mut launch: Launch,
        round: &RoundModels,
    ) -> Launch {
        use crate::application::workflow::{delegation_env, launch_model, Delegation};
        let w = &self.workflow;
        let claude_lead = round.lead.as_deref().unwrap_or(&w.claude_lead);
        if let Some(m) = launch_model(agent, claude_lead, &w.omp_lead, &w.hermes_lead) {
            launch
                .args
                .extend(crate::application::harness::model_args(agent, m));
        }
        let delegation = Delegation::from_settings(
            &w.delegation,
            match agent {
                AgentKind::Claude => round.subagent.as_deref().unwrap_or(&w.claude_subagent),
                AgentKind::Omp => &w.omp_subagent,
                AgentKind::Hermes => "",
            },
        );
        let overlay = match agent {
            AgentKind::Omp if delegation.subagents && !delegation.subagent_model.is_empty() => {
                self.write_omp_overlay(delegation.subagent_model)
            }
            _ => None,
        };
        let inherited =
            std::env::var(crate::application::workflow::OMP_CONFIG_FILES_ENV).unwrap_or_default();
        launch.env.extend(delegation_env(
            agent,
            &delegation,
            overlay.as_deref(),
            &inherited,
        ));
        launch
    }

    /// Write the OMP subagent overlay when its content changed; `None` when it
    /// cannot be written, which costs the pin and never the session (omp
    /// refuses to start on a missing `PI_CONFIG_FILES` entry).
    fn write_omp_overlay(&self, model: &str) -> Option<String> {
        let path = &self.omp_overlay_path;
        let body = crate::application::workflow::omp_subagent_overlay(model);
        if std::fs::read_to_string(path).ok().as_deref() != Some(body.as_str()) {
            let written = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|_| {
                    crate::infrastructure::fs::atomic::write_atomic(path, body.as_bytes())
                });
            if let Err(e) = written {
                tracing::warn!("omp subagent overlay not written ({}): {e}", path.display());
                return None;
            }
        }
        Some(path.to_string_lossy().into_owned())
    }

    pub fn bin(&self, agent: AgentKind) -> String {
        match agent {
            AgentKind::Claude => self.claude_bin.clone(),
            AgentKind::Omp => self.omp_bin.clone(),
            AgentKind::Hermes => self.hermes_bin.clone(),
        }
    }

    /// A brand-new session under clash id `id`, started in `cwd`.
    pub fn fresh(&self, agent: AgentKind, id: &str, cwd: &str) -> Launch {
        let omp_file = match agent {
            AgentKind::Omp => {
                let file = omp::new_session_path(&self.omp_dir, cwd, id);
                // omp 18 no longer materializes a session at a `--resume`
                // path that does not exist — it errors out instead — so the
                // file has to exist before the spawn. Seeding it is what puts
                // the clash id in omp's hands: filename suffix, header id and
                // session picker all resolve to the row clash lists.
                if let Err(e) = omp::seed_new_session_file(&file, id, cwd) {
                    tracing::warn!("omp session file not seeded ({}): {}", file.display(), e);
                }
                file
            }
            AgentKind::Claude | AgentKind::Hermes => PathBuf::new(),
        };
        Launch {
            bin: self.bin(agent),
            args: fresh_args(agent, id, &omp_file),
            raw_startup: raw_startup(agent),
            ..Launch::default()
        }
    }

    /// Relaunch `session_id` after its process died: resolve the id forward to
    /// the current conversation (lineage, plus Claude's resume forks), record
    /// it, and resume it when a transcript exists — otherwise start fresh
    /// under the same id, since `claude --resume` on a missing transcript
    /// exits into a dead terminal.
    pub fn relaunch(
        &self,
        registry: &HashMap<String, ClashSession>,
        session_id: &str,
        cwd: Option<&str>,
    ) -> Launch {
        let cwd_str = cwd.unwrap_or("");
        self.relaunch_with(registry, session_id, cwd, |conv| {
            claude_transcript_exists(&self.claude_projects_dir, cwd_str, conv)
        })
    }

    /// The Insights analyst's flags ([`crate::application::insights::analyst_flags`]):
    /// at its first spawn and at every resume, which keeps none of them.
    pub fn with_insights(&self, agent: AgentKind, mut launch: Launch) -> Launch {
        launch
            .args
            .extend(crate::application::insights::analyst_flags(
                agent,
                &self.insights_model,
            ));
        launch
    }

    /// [`Self::relaunch`] with the caller's own "does this Claude
    /// conversation have a transcript" check — the GUI also looks under the
    /// project dirs its last session list recorded.
    pub fn relaunch_with(
        &self,
        registry: &HashMap<String, ClashSession>,
        session_id: &str,
        cwd: Option<&str>,
        claude_has_transcript: impl Fn(&str) -> bool,
    ) -> Launch {
        // An unregistered id (a wild takeover) is whichever agent holds its
        // transcript.
        let agent = registry::registered_agent(registry, session_id).unwrap_or_else(|| {
            if omp::find_session_file(&self.omp_dir, session_id).is_some() {
                AgentKind::Omp
            } else if hermes::find(&hermes::load_conversations(&self.hermes_home), session_id)
                .is_some()
            {
                AgentKind::Hermes
            } else {
                AgentKind::Claude
            }
        });
        let cwd = cwd.unwrap_or("");
        let conversation = registry::resolve_latest_conversation(
            registry,
            &self.claude_projects_dir,
            cwd,
            session_id,
        );
        registry::record_resumed_conversation(session_id, &conversation);
        let launch = match agent {
            AgentKind::Claude => {
                if claude_has_transcript(&conversation) {
                    Launch {
                        bin: self.bin(agent),
                        args: resume_args(agent, &conversation, Path::new("")),
                        raw_startup: raw_startup(agent),
                        ..Launch::default()
                    }
                } else {
                    self.fresh(agent, session_id, cwd)
                }
            }
            AgentKind::Omp => match omp::find_session_file(&self.omp_dir, &conversation) {
                Some(file) => Launch {
                    bin: self.bin(agent),
                    args: resume_args(agent, &conversation, &file),
                    raw_startup: raw_startup(agent),
                    ..Launch::default()
                },
                None => self.fresh(agent, session_id, cwd),
            },
            // A session clash named resumes by its title, which Hermes
            // resolves to the live tip; one started elsewhere by its id.
            AgentKind::Hermes => {
                let convs = hermes::load_conversations(&self.hermes_home);
                match hermes::find(&convs, &conversation).filter(|c| !c.spawned_by_clash()) {
                    Some(c) => Launch {
                        bin: self.bin(agent),
                        args: resume_args(agent, &c.tip, Path::new("")),
                        raw_startup: raw_startup(agent),
                        ..Launch::default()
                    },
                    None => self.fresh(agent, session_id, cwd),
                }
            }
        };
        // A resume keeps none of the first launch's flags or env, so a
        // workflow session would otherwise come back on the agent's default
        // model with its subagents unpinned.
        // A sized review round keeps the models it was launched with.
        let workflow = registry::is_workflow_session(registry, session_id);
        if let Some(team) = registry::registered_team(registry, session_id) {
            let round = registry::registered_round_models(registry, session_id);
            let launch = if workflow {
                self.with_lead_model(agent, launch, &round)
            } else {
                launch
            };
            let settings = crate::infrastructure::teams::relaunch_settings(&team);
            let mut launch = self.team_lead(agent, launch, settings.as_deref());
            let root = crate::infrastructure::keepers::root();
            launch.args.extend(keeper_started_flags(
                registry,
                session_id,
                agent,
                true,
                &root,
                self.default_model(agent),
            ));
            launch
        } else if workflow {
            let round = registry::registered_round_models(registry, session_id);
            self.with_workflow_models(agent, launch, &round)
        } else if let Some(id) = registry::registered_keeper(registry, session_id) {
            // A keeper's flags, from its current keeper.json; a keeper since
            // removed relaunches as a plain session.
            let root = crate::infrastructure::keepers::root();
            match crate::infrastructure::keepers::load(&root, &id) {
                Some(k) => self.with_keeper(agent, launch, &k, &root),
                None => launch,
            }
        } else if registry::registered_started_by(registry, session_id).as_deref()
            == Some("insights")
        {
            self.with_insights(agent, launch)
        } else if registry::registered_started_by(registry, session_id).is_some() {
            // Started by a keeper: never teams.
            let mut launch = launch;
            let root = crate::infrastructure::keepers::root();
            launch.args.extend(keeper_started_flags(
                registry,
                session_id,
                agent,
                false,
                &root,
                self.default_model(agent),
            ));
            launch
        } else {
            self.with_teams(agent, launch)
        }
    }
}

/// The flags a session a keeper started runs with (`keeper_bus::start_flags`,
/// `team_start_flags` for a lead), re-applied at every resume: without them it
/// comes back in the agent's default mode and asks before every tool. None when
/// no keeper started it, or that keeper is gone.
fn keeper_started_flags(
    registry: &HashMap<String, ClashSession>,
    session_id: &str,
    agent: AgentKind,
    team: bool,
    root: &Path,
    default_model: &str,
) -> Vec<String> {
    use crate::application::keeper_bus as bus;
    let started_by = registry::registered_started_by(registry, session_id);
    let Some(id) = started_by
        .as_deref()
        .and_then(|s| s.strip_prefix("keeper:"))
    else {
        return Vec::new();
    };
    match crate::infrastructure::keepers::load(root, id) {
        Some(k) if team => bus::team_start_flags(&k),
        Some(k) => bus::start_flags(agent, &k, default_model),
        None => Vec::new(),
    }
}

/// Does a resumable Claude transcript exist? `claude --resume <id>` needs a
/// non-empty `<id>.jsonl` (otherwise it exits 1 into a dead terminal), and
/// Claude encodes the project dir from the *canonical* cwd (`/tmp` →
/// `/private/tmp`), so both spellings are checked.
/// Whether `bin` resolves to a file: a path (`~/` expanded) as is, a bare
/// name on `PATH`.
pub fn bin_available(bin: &str) -> bool {
    if bin.contains('/') {
        return crate::infrastructure::home::expand(bin).is_file();
    }
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|d| d.join(bin).is_file()))
}

pub fn claude_transcript_exists(projects: &Path, cwd: &str, session_id: &str) -> bool {
    use crate::infrastructure::fs::backend::encode_project_dir;
    let mut dirs = Vec::new();
    if !cwd.is_empty() {
        dirs.push(encode_project_dir(cwd));
        if let Ok(canon) = std::fs::canonicalize(cwd) {
            let enc = encode_project_dir(&canon.to_string_lossy());
            if !dirs.contains(&enc) {
                dirs.push(enc);
            }
        }
    }
    dirs.iter().any(|d| {
        let f = projects.join(d).join(format!("{session_id}.jsonl"));
        std::fs::metadata(&f).map(|m| m.len() > 0).unwrap_or(false)
    })
}

/// The working directory recorded in a Claude transcript: the first entry
/// carrying a non-empty `cwd`.
pub fn transcript_cwd<'a>(lines: impl IntoIterator<Item = &'a str>) -> Option<String> {
    lines.into_iter().find_map(|l| {
        serde_json::from_str::<serde_json::Value>(l)
            .ok()?
            .get("cwd")?
            .as_str()
            .filter(|c| !c.is_empty())
            .map(str::to_string)
    })
}

/// Where a Claude conversation lives when nothing else remembers it (a killed
/// session's registry entry is gone): the cwd recorded in its transcript, from
/// whichever project dir holds the largest `<id>.jsonl`.
///
/// Without it a resume runs with no cwd, Claude finds no transcript there and
/// a fresh `--session-id` for an id already on disk fails "already in use".
pub fn find_transcript_cwd(projects: &Path, session_id: &str) -> Option<String> {
    use std::io::BufRead;
    let name = format!("{session_id}.jsonl");
    let best = std::fs::read_dir(projects)
        .ok()?
        .flatten()
        .filter_map(|d| {
            let f = d.path().join(&name);
            let len = std::fs::metadata(&f).ok()?.len();
            (len > 0).then_some((len, f))
        })
        .max_by_key(|(len, _)| *len)?
        .1;
    let file = std::fs::File::open(best).ok()?;
    let lines: Vec<String> = std::io::BufReader::new(file)
        .lines()
        .take(200)
        .map_while(Result::ok)
        .collect();
    transcript_cwd(lines.iter().map(String::as_str))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_cwd_is_the_first_non_empty_cwd() {
        let lines = [
            r#"{"type":"mode"}"#,
            "not json",
            r#"{"type":"user","cwd":""}"#,
            r#"{"type":"user","cwd":"/w/repo"}"#,
            r#"{"type":"user","cwd":"/elsewhere"}"#,
        ];
        assert_eq!(transcript_cwd(lines).as_deref(), Some("/w/repo"));
        assert_eq!(transcript_cwd([r#"{"type":"mode"}"#]), None);
    }

    /// A stray short transcript (a fresh launch that ran in `/`) must not win
    /// over the real conversation.
    #[test]
    fn find_transcript_cwd_takes_the_largest_transcript() {
        let dir = tempfile::TempDir::new().unwrap();
        let write = |proj: &str, body: &str| {
            std::fs::create_dir_all(dir.path().join(proj)).unwrap();
            std::fs::write(dir.path().join(proj).join("S.jsonl"), body).unwrap();
        };
        write("-", "{\"cwd\":\"/\"}\n");
        write(
            "-w-repo",
            "{\"type\":\"mode\"}\n{\"cwd\":\"/w/repo\",\"pad\":\"xxxxxxxxxxxxxxxx\"}\n",
        );
        assert_eq!(
            find_transcript_cwd(dir.path(), "S").as_deref(),
            Some("/w/repo")
        );
        assert_eq!(find_transcript_cwd(dir.path(), "missing"), None);
    }

    #[test]
    fn claude_new_sessions_pin_the_id_and_omp_ones_pin_the_file() {
        let f = Path::new("/s/-p/2026_X.jsonl");
        assert_eq!(fresh_args(AgentKind::Claude, "X", f), ["--session-id", "X"]);
        assert_eq!(
            fresh_args(AgentKind::Omp, "X", f),
            ["--resume", "/s/-p/2026_X.jsonl"]
        );
    }

    #[test]
    fn resume_uses_the_conversation_for_claude_and_the_file_for_omp() {
        let f = Path::new("/s/-p/2026_Y.jsonl");
        assert_eq!(resume_args(AgentKind::Claude, "Y", f), ["--resume", "Y"]);
        assert_eq!(
            resume_args(AgentKind::Omp, "Y", f),
            ["--resume", "/s/-p/2026_Y.jsonl"]
        );
    }

    /// Hermes mints its own ids, so a clash session is named by title — the
    /// same argv starts it and resumes it.
    #[test]
    fn hermes_sessions_start_and_resume_by_their_clash_title() {
        let dir = tempfile::TempDir::new().unwrap();
        let a = agents_with(dir.path(), WorkflowModels::default());
        let fresh = a.fresh(AgentKind::Hermes, "X", "/p");
        assert_eq!(fresh.bin, "hermes");
        assert_eq!(fresh.args, ["chat", "-c", "clash:X", "--create-if-missing"]);
        let reg: HashMap<String, ClashSession> = [(
            "X".to_string(),
            ClashSession {
                session_id: "X".into(),
                name: "X".into(),
                cwd: "/p".into(),
                claude_session_id: "X".into(),
                created_at: String::new(),
                source_branch: None,
                previous_ids: Vec::new(),
                agent: AgentKind::Hermes,
                workflow: false,
                workflow_item: None,
                keeper: None,
                started_by: None,
                team: None,
                lead_model: None,
                subagent_model: None,
            },
        )]
        .into();
        let relaunch = a.relaunch_with(&reg, "X", Some("/p"), |_| false);
        assert_eq!(relaunch.args, fresh.args);
        assert!(!fresh.raw_startup && !relaunch.raw_startup);
        assert_eq!(
            resume_args(AgentKind::Hermes, "local-1", Path::new("")),
            ["chat", "--resume", "local-1"]
        );
    }

    /// Hermes prints its banner with bare `\n`, so a raw start staircases it;
    /// the others set raw themselves.
    #[test]
    fn only_agents_that_set_their_own_termios_start_raw() {
        let dir = tempfile::TempDir::new().unwrap();
        let a = agents_with(dir.path(), WorkflowModels::default());
        assert!(a.fresh(AgentKind::Claude, "X", "/p").raw_startup);
        assert!(a.fresh(AgentKind::Omp, "X", "/p").raw_startup);
        assert!(!a.fresh(AgentKind::Hermes, "X", "/p").raw_startup);
        // A Claude relaunch with a transcript resumes rather than starting fresh.
        let resumed = a.relaunch_with(&HashMap::new(), "Y", Some("/p"), |_| true);
        assert_eq!(resumed.args, ["--resume", "Y"]);
        assert!(resumed.raw_startup);
    }

    /// Every agent spawn passes the launch's own flag: a hardcoded `true` is
    /// how Hermes got a raw PTY.
    #[test]
    fn agent_spawns_take_raw_startup_from_the_launch() {
        for (name, src) in [
            ("app.rs", include_str!("app.rs")),
            (
                "gui main.rs",
                include_str!("../../gui/src-tauri/src/main.rs"),
            ),
            (
                "gui workflows.rs",
                include_str!("../../gui/src-tauri/src/workflows.rs"),
            ),
        ] {
            for call in src.split(".create_session(").skip(1) {
                let args = &call[..call.find(".await").unwrap_or(call.len())];
                if args.contains("launch.bin") {
                    assert!(
                        args.contains("launch.raw_startup"),
                        "{name}: an agent spawn hardcodes its PTY mode:{args}"
                    );
                }
            }
        }
    }

    /// The regression: a keeper woken by a call ran `claude … --add-dir
    /// <home> <call>`, and claude read the call as a second folder.
    #[test]
    fn a_prompt_is_never_read_as_a_flag_value() {
        let base = vec!["--model".to_string(), "opus".to_string()];
        assert_eq!(
            with_prompt(AgentKind::Claude, base.clone(), "do it"),
            ["do it", "--model", "opus"]
        );
        assert_eq!(
            with_prompt(AgentKind::Omp, base.clone(), "do it"),
            ["--model", "opus", "do it"]
        );
        assert_eq!(
            with_prompt(AgentKind::Hermes, base, "do it"),
            ["--model", "opus", "-q", "do it"]
        );
        let dir = tempfile::TempDir::new().unwrap();
        let a = agents_with(dir.path(), WorkflowModels::default());
        let k = crate::domain::keeper::Keeper {
            id: "ci".into(),
            autonomy: "ask".into(),
            ..Default::default()
        };
        let launch = a.with_keeper(
            AgentKind::Claude,
            a.fresh(AgentKind::Claude, "S", "/p"),
            &k,
            dir.path(),
        );
        assert!(launch.args.contains(&"--add-dir".to_string()));
        let args = with_prompt(AgentKind::Claude, launch.args, "[keeper ci] the call");
        assert_eq!(args[0], "[keeper ci] the call");
    }

    /// A session a keeper started resumes with its capped autonomy and model,
    /// never in the agent's default mode; a lead gets the capped autonomy only.
    #[test]
    fn a_keeper_started_session_keeps_its_autonomy_when_resumed() {
        let dir = tempfile::TempDir::new().unwrap();
        let k = crate::domain::keeper::Keeper {
            id: "rr".into(),
            name: "Review requests".into(),
            agent: "claude".into(),
            autonomy: "full".into(),
            model: "opus".into(),
            ..Default::default()
        };
        crate::infrastructure::keepers::save(dir.path(), &k).unwrap();
        let entry = |key: &str, started_by: &str, team: Option<&str>| ClashSession {
            session_id: key.into(),
            name: key.into(),
            cwd: "/p".into(),
            claude_session_id: key.into(),
            created_at: String::new(),
            source_branch: None,
            previous_ids: Vec::new(),
            agent: AgentKind::Claude,
            workflow: false,
            workflow_item: None,
            keeper: None,
            started_by: Some(started_by.into()),
            team: team.map(str::to_string),
            lead_model: None,
            subagent_model: None,
        };
        let mut reg = HashMap::new();
        reg.insert("s".to_string(), entry("s", "keeper:rr", None));
        reg.insert("lead".to_string(), entry("lead", "keeper:rr", Some("t")));
        reg.insert("gone".to_string(), entry("gone", "keeper:nobody", None));
        reg.insert("ins".to_string(), entry("ins", "insights", None));
        let flags = |id: &str, team| {
            keeper_started_flags(&reg, id, AgentKind::Claude, team, dir.path(), "")
        };
        let auto = ["--permission-mode".to_string(), "auto".to_string()];
        let s = flags("s", false);
        assert!(s.windows(2).any(|w| w == auto), "{s:?}");
        assert!(s.contains(&"opus".to_string()), "{s:?}");
        let lead = flags("lead", true);
        assert!(
            lead.windows(2).any(|w| w == auto) && !lead.contains(&"opus".to_string()),
            "{lead:?}"
        );
        assert!(flags("gone", false).is_empty());
        assert!(flags("ins", false).is_empty());
    }

    /// Only your own sessions get agent teams, at the first spawn and on
    /// every relaunch; workflow, keeper and Insights sessions never do.
    #[test]
    fn only_your_own_sessions_and_leads_run_with_agent_teams() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut a = agents_with(dir.path(), WorkflowModels::default());
        let has_teams = |l: &Launch| {
            l.env.contains_key(teams::TEAMS_ENV)
                && l.args.windows(2).any(|w| w == teams::TEAMMATE_MODE_ARGS)
        };
        assert!(!has_teams(&a.session(AgentKind::Claude, "S", "/p")));
        a.teams_enabled = true;
        assert!(has_teams(&a.session(AgentKind::Claude, "S", "/p")));
        assert!(!has_teams(&a.session(AgentKind::Omp, "S", "/p")));
        assert!(!has_teams(&a.fresh(AgentKind::Claude, "S", "/p")));

        let entry = |key: &str| ClashSession {
            session_id: key.into(),
            name: key.into(),
            cwd: "/p".into(),
            claude_session_id: key.into(),
            created_at: String::new(),
            source_branch: None,
            previous_ids: Vec::new(),
            agent: AgentKind::Claude,
            workflow: false,
            workflow_item: None,
            keeper: None,
            started_by: None,
            team: None,
            lead_model: None,
            subagent_model: None,
        };
        let mut reg = HashMap::new();
        reg.insert("mine".to_string(), entry("mine"));
        reg.insert(
            "wf".to_string(),
            ClashSession {
                workflow: true,
                ..entry("wf")
            },
        );
        reg.insert(
            "kp".to_string(),
            ClashSession {
                keeper: Some("ci".into()),
                ..entry("kp")
            },
        );
        reg.insert(
            "ins".to_string(),
            ClashSession {
                started_by: Some("insights".into()),
                ..entry("ins")
            },
        );
        reg.insert(
            "lead".to_string(),
            ClashSession {
                team: Some("no-such-preset-for-this-test".into()),
                ..entry("lead")
            },
        );
        let relaunch = |id: &str| a.relaunch_with(&reg, id, Some("/p"), |_| false);
        assert!(has_teams(&relaunch("mine")));
        for id in ["wf", "kp", "ins"] {
            assert!(!has_teams(&relaunch(id)), "{id} relaunched with teams");
        }
        // The analyst comes back as unable to ask as it started.
        let ins = relaunch("ins");
        assert!(
            ins.args
                .windows(2)
                .any(|w| w == ["--permission-mode", "dontAsk"]),
            "{:?}",
            ins.args
        );
        let lead = relaunch("lead");
        assert!(has_teams(&lead) && lead.env.contains_key(teams::TODO_ENV));
    }

    /// The teams env reaches a session only through `session` (yours) or
    /// `team_lead` (a lead): the workflow, keeper and Insights launchers
    /// build on `fresh`, and a workflow round leads a team only when
    /// `workflow_round_is_team` says so.
    #[test]
    fn bot_launchers_cannot_give_a_session_agent_teams() {
        for (name, src) in [
            (
                "gui workflows.rs",
                include_str!("../../gui/src-tauri/src/workflows.rs"),
            ),
            ("keeper_driver.rs", include_str!("keeper_driver.rs")),
            ("insights.rs", include_str!("insights.rs")),
        ] {
            for banned in [
                ".session(",
                "with_teams(",
                "TEAMS_ENV",
                "TEAMMATE_MODE_ARGS",
            ] {
                assert!(!src.contains(banned), "{name} calls {banned}");
            }
        }
        let insights = include_str!("insights.rs");
        assert!(!insights.contains("team_lead(") && !insights.contains("lead_launch("));
        let wf = include_str!("../../gui/src-tauri/src/workflows.rs");
        assert_eq!(wf.matches("team_lead(").count(), 1);
        assert!(wf.contains("workflow_round_is_team("));
        let keeper = include_str!("keeper_driver.rs");
        assert!(!keeper.contains("team_lead("));
        let start_team = &keeper[keeper.find("fn start_team").unwrap()..];
        assert!(start_team.contains("lead_launch("));
        assert_eq!(keeper.matches("lead_launch(").count(), 1);
    }

    fn agents_with(dir: &Path, w: WorkflowModels) -> Agents {
        Agents {
            claude_bin: "claude".into(),
            omp_bin: "omp".into(),
            hermes_bin: "hermes".into(),
            claude_projects_dir: dir.join("projects"),
            omp_dir: dir.join("omp"),
            hermes_home: dir.join("hermes"),
            workflow: w,
            omp_overlay_path: dir.join("clash").join("workflow-models.yml"),
            teams_enabled: false,
            insights_model: String::new(),
        }
    }

    fn models() -> WorkflowModels {
        WorkflowModels {
            delegation: "subagents".into(),
            claude_lead: "claude-opus-5-5".into(),
            claude_subagent: "claude-sonnet-5-5".into(),
            omp_lead: "glm-5".into(),
            omp_subagent: "glm-5-flash".into(),
            hermes_lead: "anthropic/claude-opus-4.6".into(),
        }
    }

    /// Each harness gets its own lead and its own subagent pin.
    #[test]
    fn workflow_models_are_applied_per_harness() {
        let dir = tempfile::TempDir::new().unwrap();
        let a = agents_with(dir.path(), models());
        let c = a.with_workflow_models(
            AgentKind::Claude,
            Launch::default(),
            &RoundModels::default(),
        );
        assert_eq!(c.args, ["--model", "claude-opus-5-5"]);
        assert_eq!(c.env["CLAUDE_CODE_SUBAGENT_MODEL"], "claude-sonnet-5-5");
        assert_eq!(c.env["CLAUDE_CODE_SUBAGENT_MODEL_FORCE"], "1");

        let o = a.with_workflow_models(AgentKind::Omp, Launch::default(), &RoundModels::default());
        assert_eq!(o.args, ["--model", "glm-5"]);
        let overlay = &o.env["PI_CONFIG_FILES"];
        assert!(overlay.ends_with("workflow-models.yml"), "{overlay}");
        let body = std::fs::read_to_string(overlay).unwrap();
        assert!(body.contains("task: \"glm-5-flash\""), "{body}");
        assert!(!o.env.contains_key("CLAUDE_CODE_SUBAGENT_MODEL"));

        // Hermes: the lead only — its subagents follow Hermes's own config,
        // which runs in its gateway, so no env could pin them.
        let h = a.with_workflow_models(
            AgentKind::Hermes,
            a.fresh(AgentKind::Hermes, "X", "/p"),
            &RoundModels::default(),
        );
        assert_eq!(
            h.args,
            [
                "chat",
                "-c",
                "clash:X",
                "--create-if-missing",
                "--model",
                "anthropic/claude-opus-4.6"
            ]
        );
        assert!(h.env.is_empty());
        let routed = agents_with(
            dir.path(),
            WorkflowModels {
                hermes_lead: "openrouter:anthropic/claude-fable-5.2".into(),
                ..models()
            },
        );
        let r = routed.with_workflow_models(
            AgentKind::Hermes,
            Launch::default(),
            &RoundModels::default(),
        );
        assert_eq!(
            r.args,
            [
                "--provider",
                "openrouter",
                "--model",
                "anthropic/claude-fable-5.2"
            ]
        );

        // Solo pins nothing, empty leads leave the agent's own default.
        let bare = agents_with(
            dir.path(),
            WorkflowModels {
                delegation: "solo".into(),
                ..WorkflowModels::default()
            },
        );
        for agent in [AgentKind::Claude, AgentKind::Omp] {
            assert_eq!(
                bare.with_workflow_models(agent, Launch::default(), &RoundModels::default()),
                Launch::default()
            );
        }
    }

    /// The regression: a resumed workflow session got a bare `--resume`.
    #[test]
    fn a_relaunched_workflow_session_gets_its_models_back_and_others_do_not() {
        use crate::infrastructure::hooks::registry::ClashSession;
        let dir = tempfile::TempDir::new().unwrap();
        let a = agents_with(dir.path(), models());
        let entry = |id: &str, workflow: bool| ClashSession {
            session_id: id.into(),
            name: id.into(),
            cwd: "/p".into(),
            claude_session_id: id.into(),
            created_at: String::new(),
            source_branch: None,
            previous_ids: Vec::new(),
            agent: AgentKind::Claude,
            workflow,
            workflow_item: None,
            keeper: None,
            started_by: None,
            team: None,
            lead_model: None,
            subagent_model: None,
        };
        let reg: HashMap<String, ClashSession> = [
            ("wf".to_string(), entry("wf", true)),
            ("plain".to_string(), entry("plain", false)),
        ]
        .into();
        let wf = a.relaunch_with(&reg, "wf", Some("/p"), |_| true);
        assert_eq!(wf.args, ["--resume", "wf", "--model", "claude-opus-5-5"]);
        assert_eq!(wf.env["CLAUDE_CODE_SUBAGENT_MODEL_FORCE"], "1");
        // Starting fresh because the transcript is gone still pins them.
        let fresh = a.relaunch_with(&reg, "wf", Some("/p"), |_| false);
        assert!(fresh
            .args
            .ends_with(&["--model".into(), "claude-opus-5-5".into()]));
        let plain = a.relaunch_with(&reg, "plain", Some("/p"), |_| true);
        assert_eq!(plain.args, ["--resume", "plain"]);
        assert!(plain.env.is_empty());
    }

    /// A sized review round resumes on the models it was launched with, not
    /// on whatever the pins say now.
    #[test]
    fn a_relaunched_sized_round_keeps_its_override_from_the_registry_entry() {
        let dir = tempfile::TempDir::new().unwrap();
        let a = agents_with(dir.path(), models());
        let entry = |lead: Option<&str>, subagent: Option<&str>| ClashSession {
            session_id: "wf".into(),
            name: "wf".into(),
            cwd: "/p".into(),
            claude_session_id: "wf".into(),
            created_at: String::new(),
            source_branch: None,
            previous_ids: Vec::new(),
            agent: AgentKind::Claude,
            workflow: true,
            workflow_item: Some("p/s".into()),
            lead_model: lead.map(str::to_string),
            subagent_model: subagent.map(str::to_string),
            keeper: None,
            started_by: None,
            team: None,
        };
        let small: HashMap<String, ClashSession> =
            [("wf".to_string(), entry(Some("claude-sonnet-5-5"), None))].into();
        let l = a.relaunch_with(&small, "wf", Some("/p"), |_| true);
        assert_eq!(l.args, ["--resume", "wf", "--model", "claude-sonnet-5-5"]);
        assert_eq!(l.env["CLAUDE_CODE_SUBAGENT_MODEL"], "claude-sonnet-5-5");

        let large: HashMap<String, ClashSession> =
            [("wf".to_string(), entry(None, Some("claude-opus-5-5")))].into();
        let l = a.relaunch_with(&large, "wf", Some("/p"), |_| true);
        assert_eq!(l.args, ["--resume", "wf", "--model", "claude-opus-5-5"]);
        assert_eq!(l.env["CLAUDE_CODE_SUBAGENT_MODEL"], "claude-opus-5-5");
        assert_eq!(l.env["CLAUDE_CODE_SUBAGENT_MODEL_FORCE"], "1");
    }

    #[test]
    fn a_claude_transcript_is_resumable_only_when_non_empty() {
        use crate::infrastructure::fs::backend::encode_project_dir;
        let dir = tempfile::TempDir::new().unwrap();
        let cwd = "/Users/me/proj";
        let sid = "019ed532-ade6-73a1-acfb-6a58581065c7";
        let proj_dir = dir.path().join(encode_project_dir(cwd));
        std::fs::create_dir_all(&proj_dir).unwrap();
        assert!(!claude_transcript_exists(dir.path(), cwd, sid));
        let jsonl = proj_dir.join(format!("{sid}.jsonl"));
        std::fs::write(&jsonl, b"").unwrap();
        assert!(!claude_transcript_exists(dir.path(), cwd, sid));
        std::fs::write(&jsonl, b"{\"type\":\"user\"}\n").unwrap();
        assert!(claude_transcript_exists(dir.path(), cwd, sid));
        assert!(!claude_transcript_exists(dir.path(), "/other/dir", sid));
    }

    #[test]
    fn omp_fresh_launch_creates_the_file_in_omps_bucket_for_the_cwd() {
        let dir = tempfile::TempDir::new().unwrap();
        let agents = Agents {
            claude_bin: "claude".into(),
            omp_bin: "/opt/omp".into(),
            hermes_bin: "hermes".into(),
            claude_projects_dir: PathBuf::from("/nope"),
            omp_dir: dir.path().join("omp-agent"),
            hermes_home: PathBuf::from("/nope"),
            workflow: WorkflowModels::default(),
            omp_overlay_path: PathBuf::from("/nope/overlay.yml"),
            teams_enabled: false,
            insights_model: String::new(),
        };
        let home = dirs::home_dir().unwrap();
        let cwd = home.join("some-project-that-does-not-exist");
        let l = agents.fresh(AgentKind::Omp, "abc", &cwd.to_string_lossy());
        assert_eq!(l.bin, "/opt/omp");
        assert_eq!(l.args[0], "--resume");
        let p = Path::new(&l.args[1]);
        assert!(p.starts_with(dir.path().join("omp-agent").join("sessions")));
        assert_eq!(
            omp::session_id_from_file_name(p.file_name().unwrap().to_str().unwrap()),
            Some("abc")
        );
    }

    /// The regression: omp 18 refuses `--resume` on a session file that does
    /// not exist ("Session … not found. Run `omp --resume` without an
    /// argument…"), so a fresh OMP launch must seed the file it names before
    /// the spawn resumes it — with the clash id inside, or omp's picker and
    /// `--resume <id-prefix>` could never agree with the row clash lists.
    #[test]
    fn fresh_omp_launches_seed_the_session_file_the_spawn_resumes() {
        let dir = tempfile::TempDir::new().unwrap();
        let omp_dir = dir.path().join("agent");
        let agents = Agents {
            claude_bin: "claude".into(),
            omp_bin: "omp".into(),
            hermes_bin: "hermes".into(),
            claude_projects_dir: PathBuf::from("/nope"),
            omp_dir: omp_dir.clone(),
            hermes_home: PathBuf::from("/nope"),
            workflow: WorkflowModels::default(),
            omp_overlay_path: PathBuf::from("/nope/overlay.yml"),
            teams_enabled: false,
            insights_model: String::new(),
        };
        let cwd = dir.path().join("proj");
        std::fs::create_dir_all(&cwd).unwrap();
        let l = agents.fresh(AgentKind::Omp, "abc", &cwd.to_string_lossy());
        let file = Path::new(&l.args[1]);
        assert!(file.exists(), "{}", file.display());

        let body = std::fs::read_to_string(file).unwrap();
        let header: serde_json::Value =
            serde_json::from_str(body.lines().nth(1).expect("seed has a header")).unwrap();
        assert_eq!(header["type"], "session");
        assert_eq!(header["id"], "abc");
        assert_eq!(header["cwd"], cwd.to_string_lossy().as_ref());

        // Listed under the clash id, like any omp transcript.
        assert!(omp::find_session_file(&omp_dir, "abc").is_some());

        // Claude launches touch nothing — no omp bucket is created for them.
        agents.fresh(AgentKind::Claude, "xyz", &cwd.to_string_lossy());
        assert!(omp::find_session_file(&omp_dir, "xyz").is_none());
    }
}
