//! OMP's files: one `<bucket>/<ts>_<id>.jsonl` per session
//! (`infrastructure::omp`).

pub mod store;

use std::path::{Path, PathBuf};

use super::{Reporting, Runtime, SessionStore, Settings};
use crate::application::agent_browser::{self, McpServer, McpState};
use crate::application::conversation_search::{Query, SearchReport};
use crate::application::harness::ModelOption;
use crate::application::usage::SessionUsage;
use crate::domain::entities::AgentKind;
use crate::infrastructure::config::Config;
use crate::infrastructure::conversation_search::{self, Limit, Transcript};
use crate::infrastructure::omp;

pub struct Omp;

impl Runtime for Omp {
    fn kind(&self) -> AgentKind {
        AgentKind::Omp
    }
    fn settings(&self, cfg: &Config) -> Settings {
        Settings {
            bin: cfg.general.omp_bin.clone(),
            bin_setting: "general.omp_bin",
            home: cfg.omp_dir(),
            lead: cfg.workflows.omp_model.clone(),
            lead_setting: "workflows.omp_model",
            subagent: self.subagent_model(cfg).to_string(),
            subagent_setting: "workflows.omp_subagent_model",
        }
    }
    fn subagent_model<'c>(&self, cfg: &'c Config) -> &'c str {
        &cfg.workflows.omp_subagent_model
    }
    fn install_status_hook(&self, _s: &Settings) -> std::io::Result<()> {
        crate::infrastructure::hooks::install_omp_extension()
    }
    /// `hooks/omp-status.js`, loaded with `-e`.
    fn status_hook(&self) -> Option<PathBuf> {
        Some(crate::infrastructure::hooks::omp_extension_path())
    }
    /// OMP reads MCP servers from `mcp.json` in its agent folder — its
    /// home here (`~/.omp/agent`), its user level; clash edits only the
    /// entry it is asked about and keeps the rest of the file.
    fn mcp_state(&self, s: &Settings, name: &str) -> McpState {
        match std::fs::read_to_string(s.home.join("mcp.json")) {
            Ok(text) if agent_browser::listed_in_mcp_json(&text, name) => McpState::Added,
            _ => McpState::Missing,
        }
    }
    fn add_mcp(&self, s: &Settings, server: &McpServer) -> Result<(), String> {
        let file = s.home.join("mcp.json");
        let current = std::fs::read_to_string(&file).ok();
        write_mcp_json(
            &file,
            &agent_browser::with_server(current.as_deref(), server)?,
        )
    }
    fn remove_mcp(&self, s: &Settings, name: &str) -> Result<(), String> {
        let file = s.home.join("mcp.json");
        let Ok(current) = std::fs::read_to_string(&file) else {
            return Ok(());
        };
        write_mcp_json(&file, &agent_browser::without_server(&current, name)?)
    }
    /// An enabled API-key credential in its `agent.db`.
    fn provider_key(&self, home: &Path, provider: &str) -> Option<String> {
        crate::infrastructure::provider_keys::omp_key(home, provider)
    }
    fn search(&self, home: &Path, query: &Query, limit: &Limit) -> SearchReport {
        let files = omp::list_session_files(home)
            .into_iter()
            .map(|(id, path)| Transcript::new(id, path))
            .collect();
        conversation_search::in_files(self.kind(), files, query, limit)
    }
    /// Each session's transcript, then its subagents' in the folder of the
    /// same name; billing from the credential each answer names.
    fn usage(&self, home: &Path, from_ms: i64) -> Vec<SessionUsage> {
        use crate::application::harness::omp_usage::{billing, read_line, split_provider};
        use crate::infrastructure::usage::{each, jsonl_under, read_file, written_since};
        let files: Vec<(String, PathBuf, Vec<PathBuf>)> = omp::list_session_files(home)
            .into_iter()
            .filter_map(|(id, path)| {
                let subs: Vec<PathBuf> = jsonl_under(&path.with_extension(""), 2)
                    .into_iter()
                    .filter(|p| written_since(p, from_ms))
                    .collect();
                (written_since(&path, from_ms) || !subs.is_empty()).then_some((id, path, subs))
            })
            .collect();
        if files.is_empty() {
            return Vec::new();
        }
        let (by_id, by_provider) = crate::infrastructure::provider_keys::omp_credential_kinds(home);
        let route = |key: &str| {
            let (provider, credential) = split_provider(key);
            let kind = credential
                .and_then(|id| by_id.get(&id))
                .or_else(|| by_provider.get(provider));
            (provider.to_string(), billing(kind.map(String::as_str)))
        };
        each(files.len(), |i| {
            let (id, main, subs) = &files[i];
            let mut out = SessionUsage {
                agent: self.kind(),
                id: id.clone(),
                since: from_ms,
                ..SessionUsage::default()
            };
            read_file(main, read_line, &mut out);
            for sub in subs {
                out.next_file(true);
                read_file(sub, read_line, &mut out);
            }
            out.reroute(&route);
            out
        })
    }
    fn reporting(&self, _s: &Settings, found: bool) -> Option<Reporting> {
        found.then(|| {
            Reporting::Installed(crate::infrastructure::hooks::omp_extension_path().is_file())
        })
    }
    fn store(&self, home: &Path) -> Box<dyn SessionStore> {
        Box::new(store::Store::new(home))
    }
    /// Found by its file name, wherever its bucket is.
    fn transcript(&self, home: &Path, _cwd: &str, id: &str) -> Option<PathBuf> {
        omp::find_session_file(home, id)
    }
    fn catalog(&self, s: &Settings) -> Vec<ModelOption> {
        crate::infrastructure::model_catalog::omp_models(&s.bin)
    }
    fn model_label(&self, s: &Settings, id: &str) -> Option<String> {
        crate::infrastructure::model_catalog::omp_label(&s.bin, id)
    }
    /// omp errors out on a `--resume` path that does not exist, so the file
    /// is seeded before the spawn — which is what puts the clash id in omp's
    /// hands: file-name suffix, header id and session picker all name it.
    fn seed(&self, s: &Settings, id: &str, cwd: &str) -> String {
        let file = omp::new_session_path(&s.home, cwd, id);
        if let Err(e) = omp::seed_new_session_file(&file, id, cwd) {
            tracing::warn!("omp session file not seeded ({}): {}", file.display(), e);
        }
        file.to_string_lossy().into_owned()
    }
    fn resume_target(
        &self,
        s: &Settings,
        _cwd: &str,
        conversation: &str,
        _known: &dyn Fn(&str) -> bool,
    ) -> Option<String> {
        omp::find_session_file(&s.home, conversation).map(|f| f.to_string_lossy().into_owned())
    }
    fn holds(&self, s: &Settings, id: &str) -> bool {
        omp::find_session_file(&s.home, id).is_some()
    }
}

fn write_mcp_json(file: &Path, text: &str) -> Result<(), String> {
    crate::infrastructure::fs::atomic::write_atomic(file, text.as_bytes())
        .map_err(|e| format!("could not write {} ({e})", file.display()))
}
