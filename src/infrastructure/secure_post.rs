//! One hardened HTTPS call for the tracker clients (`jira`, `linear`).
//!
//! `curl` with stdin closed, a hard timeout and `--fail-with-body`, the
//! `infrastructure::webhook` approach. The body and the credentials travel
//! through files, never argv: argv is visible to every local process and a
//! body can exceed its limit. The credentials file is written 0600.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::Duration;

/// One POST, small payload — anything past this is a dead connection.
const SEND_TIMEOUT: Duration = Duration::from_secs(15);

/// A fresh path in the temp folder, `clash-<what>-<random>.<ext>`: never
/// guessable, so another local user cannot place a file or a link there first.
pub fn private_temp(what: &str, ext: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("clash-{what}-{}.{ext}", uuid::Uuid::now_v7()))
}

/// Write `content` readable by the owner only (the file holds credentials).
/// The file must not exist yet: a file or link already at the path is
/// refused rather than written through.
pub fn write_private(path: &std::path::Path, content: &str) -> Result<(), String> {
    write_private_bytes(path, content.as_bytes())
}

/// `write_private` for bytes.
pub fn write_private_bytes(path: &std::path::Path, content: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path).map_err(|e| e.to_string())?;
    f.write_all(content).map_err(|e| e.to_string())
}

/// `value` as a double-quoted string in a curl config file (`-K`): one
/// line, so a newline in it cannot start an option of its own.
pub fn curl_config_string(value: &str) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    format!("\"{escaped}\"")
}

/// POST the JSON in `body_file` to `url`, with curl options (`user = …`,
/// `header = …`) read from `config_file`. Returns the response body. `label`
/// names the service in errors.
pub fn post_json(
    url: &str,
    body_file: &std::path::Path,
    config_file: &std::path::Path,
    label: &str,
) -> Result<String, String> {
    let mut cmd = curl(config_file);
    cmd.arg("-X")
        .arg("POST")
        .arg("-H")
        .arg("Content-Type: application/json")
        .arg("--data")
        .arg(format!("@{}", body_file.display()))
        .arg(url);
    finish(cmd, label, "POST")
}

/// GET `url` with the credentials in `config_file`. Returns the response body.
pub fn get_json(url: &str, config_file: &std::path::Path, label: &str) -> Result<String, String> {
    let mut cmd = curl(config_file);
    cmd.arg("-H").arg("Accept: application/json").arg(url);
    finish(cmd, label, "GET")
}

fn curl(config_file: &std::path::Path) -> Command {
    let mut cmd = Command::new("curl");
    cmd.arg("-sS")
        .arg("--max-time")
        .arg(SEND_TIMEOUT.as_secs().to_string())
        .arg("--fail-with-body")
        .arg("-K")
        .arg(config_file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

fn finish(mut cmd: Command, label: &str, verb: &str) -> Result<String, String> {
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("could not run curl: {}", e))?;

    let mut stdout = String::new();
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stdout.take() {
        let _ = pipe.read_to_string(&mut stdout);
    }
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    // curl's own --max-time bounds the call; wait() cannot hang past it.
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(stdout)
    } else {
        // The service's error body says *why* (bad ticket, no permission)
        // where curl's stderr only says 4xx — surface both, briefly.
        let detail: String = format!("{} {}", stderr.trim(), stdout.trim())
            .trim()
            .chars()
            .take(300)
            .collect();
        Err(format!("{} {} failed: {}", label, verb, detail))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_config_value_cannot_add_an_option() {
        assert_eq!(curl_config_string("https://x/y"), r#""https://x/y""#);
        let quoted = curl_config_string("a\"\nheader = \"X: 1\\");
        assert_eq!(quoted, r#""a\"\nheader = \"X: 1\\""#);
        assert_eq!(quoted.lines().count(), 1);
    }
}
