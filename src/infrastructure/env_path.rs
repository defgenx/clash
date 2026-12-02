//! Login-shell PATH adoption for GUI launches.
//!
//! Apps launched from Finder/Dock inherit launchd's minimal
//! `PATH=/usr/bin:/bin:/usr/sbin:/sbin`, which lacks `~/.local/bin`,
//! Homebrew, npm globals, etc. Sessions then fail to spawn (`claude` not
//! found) and any session that did spawn would run with a crippled PATH.
//! The fix is to ask the user's login shell for its PATH once at startup
//! and adopt it for this process — every child (daemon PTY sessions
//! included) inherits the corrected value.
//!
//! The same query reads the few API keys clash itself uses (`SHELL_KEYS`),
//! kept private to this process: children are not handed them.

use std::process::Command;
use std::sync::OnceLock;

/// Variables read from the login shell for clash's own requests.
const SHELL_KEYS: [&str; 2] = ["OPENROUTER_API_KEY", "JEV_API_KEY"];

/// Marks the start of clash's output, after whatever the rc files print.
const SENTINEL: &str = "__clash_env__";

/// `SHELL_KEYS` as the login shell set them, when this process lacks them.
static SHELL_SECRETS: OnceLock<Vec<(String, String)>> = OnceLock::new();

/// What the login shell reported.
#[derive(Debug, PartialEq)]
struct ShellEnv {
    path: Option<String>,
    keys: Vec<(String, String)>,
}

/// Directories probed as a fallback when the login shell can't be queried.
fn fallback_dirs() -> Vec<String> {
    let home = dirs::home_dir()
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_default();
    vec![
        format!("{home}/.local/bin"),
        format!("{home}/.claude/local"),
        "/opt/homebrew/bin".to_string(),
        "/usr/local/bin".to_string(),
    ]
}

/// Query the user's login shell for its PATH and `SHELL_KEYS`. Returns
/// `None` if the shell can't be run, hangs, or produces nothing usable.
///
/// Runs interactive + login (`-i -l`) because exports commonly live in
/// `.zshrc`, which non-interactive login shells never source. An interactive
/// shell can block on a misbehaving rc file, so the query is bounded by a
/// timeout and runs on a throwaway thread.
fn login_shell_env() -> Option<ShellEnv> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());
    let vars: String = SHELL_KEYS.iter().map(|k| format!(" \"${k}\"")).collect();
    let fmt = format!("'{SENTINEL}\\n%s{}\\n'", "\\n%s".repeat(SHELL_KEYS.len()));
    // fish stores PATH as a list; everything else expands "$PATH" directly.
    // fish sources config.fish for non-interactive shells too, so plain
    // login mode suffices there.
    let (flags, cmd): (&[&str], String) = if shell.ends_with("fish") {
        (
            &["-l", "-c"],
            format!("printf {fmt} (string join : $PATH){vars}"),
        )
    } else {
        (&["-i", "-l", "-c"], format!("printf {fmt} \"$PATH\"{vars}"))
    };
    let args: Vec<String> = flags
        .iter()
        .map(|s| s.to_string())
        .chain(std::iter::once(cmd))
        .collect();

    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = Command::new(&shell)
            .args(&args)
            .stdin(std::process::Stdio::null())
            .output();
        let _ = tx.send(result);
    });
    let out = rx
        .recv_timeout(std::time::Duration::from_secs(3))
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_shell_env_output(&String::from_utf8_lossy(&out.stdout))
}

/// Read clash's block from login-shell output: the lines after the last
/// sentinel are PATH, then each of `SHELL_KEYS` (empty = unset). Startup
/// files may print banners before it.
fn parse_shell_env_output(output: &str) -> Option<ShellEnv> {
    let block = output.rsplit_once(&format!("{SENTINEL}\n"))?.1;
    let mut lines = block.lines().map(str::trim);
    let path = lines.next().filter(|l| l.contains('/')).map(str::to_string);
    let keys = SHELL_KEYS
        .iter()
        .zip(lines)
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    Some(ShellEnv { path, keys })
}

/// An environment variable as this process has it, else as the login shell
/// set it (one of `SHELL_KEYS`, read at startup for a Finder/Dock launch).
pub fn var(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            SHELL_SECRETS
                .get()?
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        })
}

/// Merge `extra` PATH entries into `current`, preserving order and skipping
/// duplicates. Entries from `extra` take precedence (prepended).
fn merge_paths(current: &str, extra: &str) -> String {
    let mut seen = Vec::new();
    for entry in extra.split(':').chain(current.split(':')) {
        if !entry.is_empty() && !seen.iter().any(|e| e == entry) {
            seen.push(entry.to_string());
        }
    }
    seen.join(":")
}

/// Adopt the login shell's PATH for this process. Call once at startup,
/// before anything resolves binaries or spawns children. Falls back to
/// appending well-known bin directories if the shell can't be queried.
///
/// No-op when PATH already contains a home-relative entry — that means we
/// were launched from a real shell and querying the login shell would only
/// add startup latency.
pub fn adopt_login_shell_path() {
    let current = std::env::var("PATH").unwrap_or_default();
    if let Some(home) = dirs::home_dir() {
        let home = home.to_string_lossy();
        if current.split(':').any(|e| e.starts_with(home.as_ref())) {
            return;
        }
    }
    let env = login_shell_env();
    let merged = match env.as_ref().and_then(|e| e.path.as_deref()) {
        Some(login) => merge_paths(&current, login),
        None => merge_paths(&current, &fallback_dirs().join(":")),
    };
    let keys: Vec<(String, String)> = env
        .map(|e| e.keys)
        .unwrap_or_default()
        .into_iter()
        .filter(|(k, _)| std::env::var_os(k).is_none())
        .collect();
    if !keys.is_empty() {
        let names: Vec<&str> = keys.iter().map(|(k, _)| k.as_str()).collect();
        tracing::info!("API keys read from the login shell: {}", names.join(", "));
    }
    let _ = SHELL_SECRETS.set(keys);
    if merged != current {
        tracing::info!("PATH adopted from login shell: {}", merged);
        std::env::set_var("PATH", merged);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_reads_path_and_keys_after_banners() {
        let out = "Welcome!\n__clash_env__\n/Users/x/.local/bin:/usr/bin\nsk-or-1\n\n";
        assert_eq!(
            parse_shell_env_output(out),
            Some(ShellEnv {
                path: Some("/Users/x/.local/bin:/usr/bin".into()),
                keys: vec![("OPENROUTER_API_KEY".into(), "sk-or-1".into())],
            })
        );
    }

    #[test]
    fn parse_without_the_block_is_nothing() {
        assert_eq!(parse_shell_env_output(""), None);
        assert_eq!(parse_shell_env_output("/usr/bin:/bin"), None);
        let bare = parse_shell_env_output("__clash_env__\n\n\n\n").unwrap();
        assert_eq!(
            bare,
            ShellEnv {
                path: None,
                keys: vec![]
            }
        );
    }

    #[test]
    fn merge_prepends_and_dedupes() {
        assert_eq!(
            merge_paths("/usr/bin:/bin", "/Users/x/.local/bin:/usr/bin"),
            "/Users/x/.local/bin:/usr/bin:/bin"
        );
    }

    #[test]
    fn merge_handles_empty_current() {
        assert_eq!(merge_paths("", "/a:/b"), "/a:/b");
    }
}
