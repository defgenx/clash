//! The models each agent CLI says it can run, for every model picker: Claude
//! Code's answer to an SDK `initialize`, OMP's `omp models --json` (both
//! bounded, cached a few minutes) and Hermes's provider model cache. Parsing is `application::harness`; only Hermes's cache file
//! is read — never its `.env` or `auth.json`.

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::application::harness::{self, ModelOption};
use crate::infrastructure::connections::{run_bounded, run_bounded_with_input, Ran};

const ASK_TIMEOUT: Duration = Duration::from_secs(8);
const KEEP: Duration = Duration::from_secs(600);
/// An empty answer (not installed, timed out) is asked again sooner.
const KEEP_EMPTY: Duration = Duration::from_secs(60);

/// The last list read, with the binary it came from.
type Cache = Mutex<Option<(String, Instant, Vec<ModelOption>)>>;

static CLAUDE_CACHE: Cache = Mutex::new(None);
static OMP_CACHE: Cache = Mutex::new(None);

/// The models Claude Code's own `/model` lists, from cache when it is fresh.
/// Blocking. No prompt is sent, so it costs nothing.
pub fn claude_models(bin: &str) -> Vec<ModelOption> {
    cached(&CLAUDE_CACHE, bin, || {
        let mut cmd = std::process::Command::new(bin);
        cmd.args(harness::claude::LIST_MODELS_ARGS)
            // Skips the user's hooks, plugins and MCP servers.
            .env("CLAUDE_CODE_SAFE_MODE", "1")
            // No session lives there, so the wild scan ties it to none.
            .current_dir(std::env::temp_dir());
        let input = harness::claude::LIST_MODELS_REQUEST;
        stdout_of(bin, run_bounded_with_input(cmd, input, ASK_TIMEOUT))
            .map(|out| harness::claude::parse_claude_models(&out))
    })
}

/// OMP's chat models, from cache when it is fresh. Blocking.
pub fn omp_models(bin: &str) -> Vec<ModelOption> {
    cached(&OMP_CACHE, bin, || {
        run_capture(bin, &["models", "--json"], ASK_TIMEOUT)
            .map(|out| harness::omp::parse_omp_models(&out))
    })
}

/// `cache`'s list for `bin` while it is fresh, else what `ask` answers.
fn cached(
    cache: &Cache,
    bin: &str,
    ask: impl FnOnce() -> Result<Vec<ModelOption>, String>,
) -> Vec<ModelOption> {
    if let Ok(cache) = cache.lock() {
        if let Some((b, at, models)) = cache.as_ref() {
            let keep = if models.is_empty() { KEEP_EMPTY } else { KEEP };
            if b == bin && at.elapsed() < keep {
                return models.clone();
            }
        }
    }
    let models = ask().unwrap_or_else(|e| {
        tracing::debug!("model catalog: {e}");
        Vec::new()
    });
    if let Ok(mut cache) = cache.lock() {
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
    stdout_of(bin, run_bounded(cmd, timeout))
}

fn stdout_of(bin: &str, ran: Result<Ran, String>) -> Result<String, String> {
    let ran = ran?;
    if ran.success {
        Ok(ran.stdout)
    } else {
        Err(format!("`{bin}` failed: {}", ran.stderr.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_cli_or_cache_lists_nothing() {
        assert!(omp_models("/nonexistent/omp-for-clash-tests").is_empty());
        assert!(claude_models("/nonexistent/claude-for-clash-tests").is_empty());
        assert!(hermes_models(Path::new("/nonexistent/hermes-home")).is_empty());
    }

    /// A stand-in `claude` that answers only when the request reaches it.
    #[test]
    fn claude_is_asked_on_its_stdin() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("claude");
        std::fs::write(
            &bin,
            "#!/bin/sh\ngrep -q initialize && echo '{\"type\":\"control_response\",\"response\":{\"response\":{\"models\":[{\"value\":\"opus\",\"resolvedModel\":\"claude-opus-9\",\"displayName\":\"Opus 9\"}]}}}'\n",
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let models = claude_models(&bin.to_string_lossy());
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].value, "claude-opus-9");
    }

    #[test]
    fn a_long_answer_is_read_whole_and_a_slow_one_is_cut_off() {
        let out = run_capture(
            "sh",
            &["-c", "head -c 200000 /dev/zero | tr '\\0' x"],
            ASK_TIMEOUT,
        )
        .unwrap();
        assert_eq!(out.len(), 200_000);
        let started = Instant::now();
        assert!(run_capture("sleep", &["5"], Duration::from_millis(300)).is_err());
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}
