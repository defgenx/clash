//! OMP's files: one `<bucket>/<ts>_<id>.jsonl` per session
//! (`infrastructure::omp`).

use super::{Runtime, Settings};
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
            home: cfg.omp_dir(),
            lead: cfg.workflows.omp_model.clone(),
            lead_setting: "workflows.omp_model",
            subagent: cfg.workflows.omp_subagent_model.clone(),
        }
    }
    fn catalog(&self, s: &Settings) -> Vec<ModelOption> {
        crate::infrastructure::model_catalog::omp_models(&s.bin)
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
