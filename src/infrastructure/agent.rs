//! What to exec for a session. Every spawn site — both frontends, the
//! workflow launchers — builds its command line here, from the agent's
//! harness (`application::harness`: argv, prompt, models, env) and runtime
//! (`infrastructure::harness`: settings, session files); nothing here
//! matches an agent kind. Per-agent table: `docs/harnesses.md`.
//!
//! Status hooks are injected by the daemon at spawn (`daemon::session`), not
//! here, so a bare `claude`/`omp` from any caller still gets them.
//!
//! A **workflow** session's models are applied here too
//! ([`Agents::with_workflow_models`]) — at its first launch *and* at every
//! relaunch, since a resume keeps none of the original command line or env.
//! A sized review round's override rides its registry entry.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::application::review_size::RoundModels;
use crate::domain::entities::AgentKind;
use crate::infrastructure::config::Config;
use crate::infrastructure::harness::{self as runtime, Settings};
use crate::infrastructure::hooks::registry::{self, ClashSession};

/// Binary, argv and extra env for one daemon spawn.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Launch {
    pub bin: String,
    pub args: Vec<String>,
    pub env: HashMap<String, String>,
    /// Start the PTY raw (`Harness::raw_startup`); the daemon's `raw_startup` flag.
    pub raw_startup: bool,
}

/// Where each agent CLI lives on this machine and what it runs on, from
/// config (`Runtime::settings`).
#[derive(Debug, Clone)]
pub struct Agents {
    /// Every harness's settings.
    pub harnesses: HashMap<AgentKind, Settings>,
    /// `workflows.delegation`.
    pub delegation: String,
    /// Where subagent overlays are written (clash's data dir):
    /// `<dir>/<agent>/workflow-models.yml`.
    pub overlay_dir: PathBuf,
    /// `teams.enabled`: whether team starts are allowed.
    pub teams_enabled: bool,
    /// `insights.model`, for the analyst's launch and every resume.
    pub insights_model: String,
}

impl Agents {
    pub fn from_config(cfg: &Config) -> Self {
        Self {
            harnesses: runtime::all()
                .map(|r| (r.kind(), r.settings(cfg)))
                .collect(),
            delegation: cfg.workflows.delegation.clone(),
            overlay_dir: Config::clash_data_dir(),
            teams_enabled: cfg.teams.enabled,
            insights_model: cfg.insights.model.clone(),
        }
    }

    /// `agent`'s settings; empty ones for a harness config never named.
    pub fn settings(&self, agent: AgentKind) -> &Settings {
        static NONE: std::sync::OnceLock<Settings> = std::sync::OnceLock::new();
        self.harnesses
            .get(&agent)
            .unwrap_or_else(|| NONE.get_or_init(Settings::default))
    }

    pub fn settings_mut(&mut self, agent: AgentKind) -> &mut Settings {
        self.harnesses.entry(agent).or_default()
    }

    /// Every harness's home, in `harness::ALL` order: where `FsBackend`
    /// lists its sessions from.
    pub fn homes(&self) -> Vec<(AgentKind, std::path::PathBuf)> {
        crate::application::harness::ALL
            .into_iter()
            .map(|k| (k, self.settings(k).home.clone()))
            .collect()
    }

    /// The model clash's settings name for `agent` (`Settings::lead`); empty
    /// = the agent CLI's own default.
    pub fn default_model(&self, agent: AgentKind) -> &str {
        self.settings(agent).lead.trim()
    }

    /// Every harness's configured model and catalog, for the keeper form.
    /// Blocking: a catalog may run its CLI.
    pub fn models(&self) -> crate::application::harness::ConfiguredModels {
        runtime::all()
            .map(|r| (r.kind(), self.configured_models(r.kind())))
            .collect()
    }

    fn configured_models(&self, agent: AgentKind) -> crate::application::harness::AgentModels {
        let s = self.settings(agent);
        crate::application::harness::AgentModels {
            lead: s.lead.clone(),
            lead_setting: s.lead_setting,
            catalog: runtime::of(agent).catalog(s),
        }
    }

    /// The models `agent` can run, *Default* first; asks no other agent's CLI.
    /// Blocking, as [`Self::models`].
    pub fn models_of(&self, agent: AgentKind) -> Vec<crate::application::harness::ModelOption> {
        crate::application::harness::of(agent).models(&self.configured_models(agent))
    }

    /// `agent`'s newest conversation of `id`, where a resume forks it.
    pub fn latest_conversation(&self, agent: AgentKind, cwd: &str, id: &str) -> Option<String> {
        runtime::of(agent).latest_conversation(self.settings(agent), cwd, id)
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
        use crate::application::workflow::{delegation_env, Delegation};
        let h = crate::application::harness::of(agent);
        // A sized round overrides the pins where the harness sizes reviews.
        let round = if h.sizes_reviews() {
            round.clone()
        } else {
            RoundModels::default()
        };
        let lead = round.lead.as_deref().unwrap_or(self.default_model(agent));
        launch
            .args
            .extend(crate::application::harness::model_args(agent, lead));
        let delegation = Delegation::from_settings(
            &self.delegation,
            round
                .subagent
                .as_deref()
                .unwrap_or(&self.settings(agent).subagent),
        );
        let overlay = match h.subagent_overlay(delegation.subagent_model) {
            Some(body) if delegation.subagents && !delegation.subagent_model.is_empty() => {
                self.write_overlay(agent, &body)
            }
            _ => None,
        };
        launch.env.extend(delegation_env(
            agent,
            &delegation,
            overlay.as_deref(),
            &|k| std::env::var(k).ok(),
        ));
        if let Some(board) = h.task_board() {
            launch.env.extend(board.env());
        }
        launch
    }

    /// Write a subagent overlay when its content changed; `None` when it
    /// cannot be written, which costs the pin and never the session (omp
    /// refuses to start on a missing `PI_CONFIG_FILES` entry).
    fn write_overlay(&self, agent: AgentKind, body: &str) -> Option<String> {
        let path = &self
            .overlay_dir
            .join(agent.as_str())
            .join("workflow-models.yml");
        if std::fs::read_to_string(path).ok().as_deref() != Some(body) {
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
        self.settings(agent).bin.clone()
    }

    /// A brand-new session under clash id `id`, started in `cwd`.
    pub fn fresh(&self, agent: AgentKind, id: &str, cwd: &str) -> Launch {
        let h = crate::application::harness::of(agent);
        let seeded = runtime::of(agent).seed(self.settings(agent), id, cwd);
        Launch {
            bin: self.bin(agent),
            args: h.fresh_args(id, &seeded),
            raw_startup: h.raw_startup(),
            ..Launch::default()
        }
    }

    /// `launch` started on `model` (empty = the agent CLI's own default). The
    /// first launch only: a resume keeps the model the conversation is on, so
    /// a later `/model` is never undone.
    pub fn with_model(
        &self,
        agent: AgentKind,
        mut launch: Launch,
        model: &str,
    ) -> Result<Launch, String> {
        use crate::application::harness::plain_token;
        let model = model.trim();
        let h = crate::application::harness::of(agent);
        if !model.is_empty() && !(plain_token(model) && h.valid_model(model)) {
            return Err(format!(
                "Not a model name for {}: {}",
                h.label(),
                h.model_hint()
            ));
        }
        launch
            .args
            .extend(crate::application::harness::model_args(agent, model));
        Ok(launch)
    }

    /// `launch` started in `mode`, a name of its console's `modes` (empty = the
    /// agent's own default). The first launch only, like [`Self::with_model`].
    pub fn with_mode(
        &self,
        agent: AgentKind,
        mut launch: Launch,
        mode: &str,
    ) -> Result<Launch, String> {
        if mode.is_empty() {
            return Ok(launch);
        }
        let h = crate::application::harness::of(agent);
        let flags = crate::application::harness::start_modes(h)
            .find(|m| m.name == mode)
            .and_then(|m| m.start)
            .ok_or_else(|| format!("{} cannot start in this mode: {mode}", h.label()))?;
        launch.args.extend(flags.iter().map(|f| f.to_string()));
        Ok(launch)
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
        self.relaunch_with(registry, session_id, cwd, |_| false)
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

    /// [`Self::relaunch`] with the caller's own "has this conversation a
    /// transcript" check, besides the runtime's — the GUI also looks under
    /// the project dirs its last session list recorded.
    pub fn relaunch_with(
        &self,
        registry: &HashMap<String, ClashSession>,
        session_id: &str,
        cwd: Option<&str>,
        known: impl Fn(&str) -> bool,
    ) -> Launch {
        // An unregistered id (a wild takeover) is whichever agent holds it.
        let agent = registry::registered_agent(registry, session_id).unwrap_or_else(|| {
            runtime::all()
                .find(|r| r.holds(self.settings(r.kind()), session_id))
                .map_or_else(AgentKind::default, |r| r.kind())
        });
        let cwd = cwd.unwrap_or("");
        let conversation =
            registry::resolve_latest_conversation(registry, cwd, session_id, |c, id| {
                self.latest_conversation(agent, c, id)
            });
        registry::record_resumed_conversation(session_id, &conversation);
        let h = crate::application::harness::of(agent);
        let launch = match runtime::of(agent).resume_target(
            self.settings(agent),
            cwd,
            &conversation,
            &known,
        ) {
            Some(target) => Launch {
                bin: self.bin(agent),
                args: h.resume_args(&target),
                raw_startup: h.raw_startup(),
                ..Launch::default()
            },
            None => self.fresh(agent, session_id, cwd),
        };
        // A resume keeps none of the first launch's flags or env, so a
        // workflow session would otherwise come back on the agent's default
        // model with its subagents unpinned.
        // A sized review round keeps the models it was launched with.
        let workflow = registry::is_workflow_session(registry, session_id);
        // A clash team member or lead: its model, effort and tool limits.
        let member = crate::infrastructure::team_runs::relaunch_args(session_id);
        if registry::registered_team(registry, session_id).is_some() {
            let round = registry::registered_round_models(registry, session_id);
            let mut launch = if workflow {
                self.with_workflow_models(agent, launch, &round)
            } else {
                launch
            };
            // A run's members carry a keeper's flags themselves.
            match member {
                Some(args) => launch.args.extend(args),
                None => launch.args.extend(keeper_started_flags(
                    registry,
                    session_id,
                    agent,
                    true,
                    &crate::infrastructure::keepers::root(),
                    self.default_model(agent),
                )),
            }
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
        } else if let Some(args) = member {
            let mut launch = launch;
            launch.args.extend(args);
            launch
        } else if registry::registered_started_by(registry, session_id).is_some() {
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
            launch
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
        Some(k) if team => bus::team_start_flags(agent, &k),
        Some(k) => bus::start_flags(agent, &k, default_model),
        None => Vec::new(),
    }
}

/// Whether `bin` resolves to a file: a path (`~/` expanded) as is, a bare
/// name on `PATH`.
pub fn bin_available(bin: &str) -> bool {
    resolve_bin(bin).is_some()
}

/// The file `bin` runs: a path (`~/` expanded) as is, a bare name from `PATH`.
pub fn resolve_bin(bin: &str) -> Option<std::path::PathBuf> {
    if bin.contains('/') {
        return Some(crate::infrastructure::home::expand(bin)).filter(|p| p.is_file());
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(bin))
        .find(|p| p.is_file())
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
    use crate::application::harness::of;
    use crate::infrastructure::omp;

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
        let f = "/s/-p/2026_X.jsonl";
        assert_eq!(
            of(AgentKind::Claude).fresh_args("X", f),
            ["--session-id", "X"]
        );
        assert_eq!(
            of(AgentKind::Omp).fresh_args("X", f),
            ["--resume", "/s/-p/2026_X.jsonl"]
        );
    }

    #[test]
    fn resume_uses_the_conversation_for_claude_and_the_file_for_omp() {
        assert_eq!(of(AgentKind::Claude).resume_args("Y"), ["--resume", "Y"]);
        assert_eq!(
            of(AgentKind::Omp).resume_args("/s/-p/2026_Y.jsonl"),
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
                preset: None,
                lead_model: None,
                subagent_model: None,
            },
        )]
        .into();
        let relaunch = a.relaunch_with(&reg, "X", Some("/p"), |_| false);
        assert_eq!(relaunch.args, fresh.args);
        assert!(!fresh.raw_startup && !relaunch.raw_startup);
        assert_eq!(
            of(AgentKind::Hermes).resume_args("local-1"),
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
            of(AgentKind::Claude).with_prompt(base.clone(), "do it"),
            ["do it", "--model", "opus"]
        );
        assert_eq!(
            of(AgentKind::Omp).with_prompt(base.clone(), "do it"),
            ["--model", "opus", "do it"]
        );
        assert_eq!(
            of(AgentKind::Hermes).with_prompt(base, "do it"),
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
        let args = of(AgentKind::Claude).with_prompt(launch.args, "[keeper ci] the call");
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
            preset: None,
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

    /// clash's teams are its own: no launcher turns on Claude Code's agent
    /// teams, and a team's sessions start through `team_runs`.
    #[test]
    fn no_launcher_turns_on_claude_codes_agent_teams() {
        for (name, src) in [
            ("agent.rs", include_str!("agent.rs")),
            (
                "gui workflows.rs",
                include_str!("../../gui/src-tauri/src/workflows.rs"),
            ),
            (
                "gui teams.rs",
                include_str!("../../gui/src-tauri/src/teams.rs"),
            ),
            ("keeper_driver.rs", include_str!("keeper_driver.rs")),
            ("team_runs.rs", include_str!("team_runs.rs")),
            ("main.rs", include_str!("../main.rs")),
        ] {
            let code = src.split("#[cfg(test)]").next().unwrap_or(src);
            for banned in ["TEAMS_ENV", "--teammate-mode", "ENABLE_TODO_TOOLS"] {
                assert!(!code.contains(banned), "{name} names {banned}");
            }
        }
        let keeper = include_str!("keeper_driver.rs");
        let start_team = &keeper[keeper.find("fn start_team").unwrap()..];
        assert!(start_team.contains("lead_launch("));
        let wf = include_str!("../../gui/src-tauri/src/workflows.rs");
        assert!(wf.contains("workflow_round_is_team("));
    }

    /// The workflow settings each runtime would read from config.
    #[derive(Default)]
    struct WorkflowModels {
        delegation: String,
        claude_lead: String,
        claude_subagent: String,
        omp_lead: String,
        omp_subagent: String,
        hermes_lead: String,
    }

    fn agents_with(dir: &Path, w: WorkflowModels) -> Agents {
        let s = |bin: &str, home: PathBuf, lead: &str, subagent: &str| Settings {
            bin: bin.into(),
            home,
            lead: lead.into(),
            subagent: subagent.into(),
            ..Settings::default()
        };
        Agents {
            harnesses: HashMap::from([
                (
                    AgentKind::Claude,
                    s(
                        "claude",
                        dir.to_path_buf(),
                        &w.claude_lead,
                        &w.claude_subagent,
                    ),
                ),
                (
                    AgentKind::Omp,
                    s("omp", dir.join("omp"), &w.omp_lead, &w.omp_subagent),
                ),
                (
                    AgentKind::Hermes,
                    s("hermes", dir.join("hermes"), &w.hermes_lead, ""),
                ),
            ]),
            delegation: w.delegation,
            overlay_dir: dir.join("clash"),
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
    fn a_session_starts_on_the_model_picked_for_it() {
        let agents = Agents::from_config(&Config::default());
        let start = |m: &str| agents.with_model(AgentKind::Claude, Launch::default(), m);
        assert_eq!(
            start(" claude-opus-5-6 ").unwrap().args,
            ["--model", "claude-opus-5-6"]
        );
        assert!(start("").unwrap().args.is_empty());
        for bad in ["--dangerous", "a b"] {
            assert!(start(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_session_starts_in_the_mode_picked_for_it() {
        let agents = Agents::from_config(&Config::default());
        let start = |kind, m: &str| agents.with_mode(kind, Launch::default(), m);
        assert_eq!(
            start(AgentKind::Claude, "plan mode").unwrap().args,
            ["--permission-mode", "plan"]
        );
        assert_eq!(start(AgentKind::Hermes, "YOLO").unwrap().args, ["--yolo"]);
        for kind in crate::application::harness::ALL {
            assert!(start(kind, "").unwrap().args.is_empty());
            assert!(start(kind, "--dangerous").is_err());
        }
        assert!(
            start(AgentKind::Omp, "plan mode").is_err(),
            "no flag starts it"
        );
    }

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
        // No model pin for its subagents, only the board its lead fans out on.
        assert_eq!(h.env.len(), 1);
        assert_eq!(h.env["HERMES_KANBAN_BOARD"], "clash");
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
            preset: None,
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
            preset: None,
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
    fn omp_fresh_launch_creates_the_file_in_omps_bucket_for_the_cwd() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut agents = agents_with(Path::new("/nope"), WorkflowModels::default());
        let omp = agents.settings_mut(AgentKind::Omp);
        omp.bin = "/opt/omp".into();
        omp.home = dir.path().join("omp-agent");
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
        let mut agents = agents_with(Path::new("/nope"), WorkflowModels::default());
        agents.settings_mut(AgentKind::Omp).home = omp_dir.clone();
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
