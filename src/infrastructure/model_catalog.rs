//! The models each agent CLI says it can run, for the keeper editor: OMP's
//! `omp models --json` (bounded, cached a few minutes) and Hermes's provider
//! model cache. Parsing is `application::harness`; only Hermes's cache file
//! is read — never its `.env` or `auth.json`.

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::application::harness::{self, ModelOption};

const OMP_TIMEOUT: Duration = Duration::from_secs(8);
const KEEP: Duration = Duration::from_secs(600);
/// An empty answer (not installed, timed out) is asked again sooner.
const KEEP_EMPTY: Duration = Duration::from_secs(60);

static OMP_CACHE: Mutex<Option<(String, Instant, Vec<ModelOption>)>> = Mutex::new(None);

/// OMP's chat models, from cache when it is fresh. Blocking.
pub fn omp_models(bin: &str) -> Vec<ModelOption> {
    if let Ok(cache) = OMP_CACHE.lock() {
        if let Some((b, at, models)) = cache.as_ref() {
            let keep = if models.is_empty() { KEEP_EMPTY } else { KEEP };
            if b == bin && at.elapsed() < keep {
                return models.clone();
            }
        }
    }
    let models = run_capture(bin, &["models", "--json"], OMP_TIMEOUT)
        .map(|out| harness::omp::parse_omp_models(&out))
        .unwrap_or_else(|e| {
            tracing::debug!("omp model catalog: {e}");
            Vec::new()
        });
    if let Ok(mut cache) = OMP_CACHE.lock() {
        *cache = Some((bin.to_string(), Instant::now(), models.clone()));
    }
    models
}

/// OMP's own name for the model `id` (its selector), from the last list read
/// for `bin`, however old: never runs OMP, so a turns read stays quick.
pub fn omp_label(bin: &str, id: &str) -> Option<String> {
    let cache = OMP_CACHE.lock().ok()?;
    let (b, _, models) = cache.as_ref()?;
    (b == bin)
        .then(|| {
            models
                .iter()
                .find(|m| m.value == id)
                .map(|m| m.label.clone())
        })
        .flatten()
}

/// Hermes's models, from `<hermes home>/provider_models_cache.json`.
pub fn hermes_models(home: &Path) -> Vec<ModelOption> {
    std::fs::read_to_string(home.join("provider_models_cache.json"))
        .map(|json| harness::hermes::parse_hermes_models(&json))
        .unwrap_or_default()
}

/// Runs `bin args`, returning its stdout; killed and reaped past `timeout`.
fn run_capture(bin: &str, args: &[&str], timeout: Duration) -> Result<String, String> {
    let mut cmd = std::process::Command::new(bin);
    cmd.args(args);
    let ran = crate::infrastructure::connections::run_bounded(cmd, timeout)?;
    if ran.success {
        Ok(ran.stdout)
    } else {
        Err(format!("`{bin} {}` failed", args.join(" ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_cli_or_cache_lists_nothing() {
        assert!(omp_models("/nonexistent/omp-for-clash-tests").is_empty());
        assert!(hermes_models(Path::new("/nonexistent/hermes-home")).is_empty());
    }

    #[test]
    fn a_long_answer_is_read_whole_and_a_slow_one_is_cut_off() {
        let out = run_capture(
            "sh",
            &["-c", "head -c 200000 /dev/zero | tr '\\0' x"],
            OMP_TIMEOUT,
        )
        .unwrap();
        assert_eq!(out.len(), 200_000);
        let started = Instant::now();
        assert!(run_capture("sleep", &["5"], Duration::from_millis(300)).is_err());
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}
