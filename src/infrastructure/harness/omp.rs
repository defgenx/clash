//! OMP's files: one `<bucket>/<ts>_<id>.jsonl` per session
//! (`infrastructure::omp`).

pub mod store;

use std::path::{Path, PathBuf};

use super::{Reporting, Runtime, SessionStore, Settings};
use crate::application::harness::ModelOption;
use crate::domain::entities::AgentKind;
use crate::infrastructure::config::Config;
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
    /// An enabled API-key credential in its `agent.db`.
    fn provider_key(&self, home: &Path, provider: &str) -> Option<String> {
        crate::infrastructure::provider_keys::omp_key(home, provider)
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
