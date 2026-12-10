//! The closed-clash helper, pure: its launch agent, the yield exchange with
//! the GUI over the port, and what it answers while clash is closed. The
//! process is `clash-gui --remote-helper` (`gui/src-tauri/src/remote_helper.rs`).
//! Contract: `docs/remote.md` → *When clash is closed*.

use std::path::{Path, PathBuf};

use crate::application::remote::InstanceStatus;

/// The launch agent's label, and its file name under `~/Library/LaunchAgents`.
pub const LABEL: &str = "dev.clash.remote-helper";
/// The argument that runs the GUI binary as the helper.
pub const FLAG: &str = "--remote-helper";
/// The fingerprint of the closed state: lists that never change.
pub const CLOSED_HASH: &str = "0";
/// At most one start of clash this often, whoever asks.
pub const LAUNCH_EVERY_MS: i64 = 30_000;

/// The launch agent that keeps the helper running: started at login and
/// restarted if it exits.
pub fn plist(exe: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{}</string>
    <string>{FLAG}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>ProcessType</key>
  <string>Background</string>
</dict>
</plist>
"#,
        xml_escape(exe)
    )
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The `.app` bundle an executable lives in, if any: what `open` starts.
pub fn bundle_of(exe: &Path) -> Option<PathBuf> {
    exe.ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .map(Path::to_path_buf)
}

/// What the GUI sends before it binds the port: the helper lets go of it
/// and stays off while that process lives.
pub fn yield_line(pid: u32) -> String {
    format!("yield {pid}\n")
}

pub fn parse_yield(line: &str) -> Option<u32> {
    line.trim()
        .strip_prefix("yield ")?
        .parse()
        .ok()
        .filter(|p| *p > 0)
}

/// Whether the helper should hold the port: the page is on, the helper is
/// wanted, and no clash that asked for the port is still running.
pub fn should_listen(enabled: bool, helper: bool, gui_alive: bool) -> bool {
    enabled && helper && !gui_alive
}

/// Whether a start may run now, the last one having run at `last` (0: never).
pub fn launch_due(last: i64, now: i64) -> bool {
    last == 0 || now - last >= LAUNCH_EVERY_MS
}

/// `/api/state` while clash is closed: no sessions, no items, and whether a
/// device may start clash (`allow.actions`).
pub fn closed_state(status: &InstanceStatus, actions: bool) -> serde_json::Value {
    serde_json::json!({
        "status": status,
        "sessions": [],
        "workflows": [],
        "workspaces": null,
        "allow": { "actions": actions, "control": false, "teams": false },
        "hash": CLOSED_HASH,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_launch_agent_runs_the_binary_as_the_helper_and_escapes_its_path() {
        let p = plist("/Applications/Clash & Co.app/Contents/MacOS/clash-gui");
        assert!(p.contains(
            "<string>/Applications/Clash &amp; Co.app/Contents/MacOS/clash-gui</string>"
        ));
        assert!(p.contains(&format!("<string>{FLAG}</string>")));
        assert!(p.contains(&format!("<string>{LABEL}</string>")));
        assert!(p.contains("<key>KeepAlive</key>\n  <true/>"));
    }

    #[test]
    fn a_bundled_binary_is_started_through_its_app() {
        assert_eq!(
            bundle_of(Path::new(
                "/Applications/Clash.app/Contents/MacOS/clash-gui"
            )),
            Some(PathBuf::from("/Applications/Clash.app"))
        );
        assert_eq!(bundle_of(Path::new("/usr/local/bin/clash-gui")), None);
    }

    #[test]
    fn the_yield_line_round_trips_and_nothing_else_parses() {
        assert_eq!(parse_yield(&yield_line(4242)), Some(4242));
        for bad in ["yield", "yield 0", "yield -1", "yield x", "stop 12", ""] {
            assert_eq!(parse_yield(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_helper_holds_the_port_only_while_no_clash_does() {
        assert!(should_listen(true, true, false));
        assert!(!should_listen(true, true, true));
        assert!(!should_listen(false, true, false));
        assert!(!should_listen(true, false, false));
    }

    #[test]
    fn starts_are_spaced() {
        assert!(launch_due(0, 5));
        assert!(!launch_due(1_000, 1_000 + LAUNCH_EVERY_MS - 1));
        assert!(launch_due(1_000, 1_000 + LAUNCH_EVERY_MS));
    }

    #[test]
    fn the_closed_state_lists_nothing_and_says_what_a_device_may_do() {
        let status = crate::application::remote::closed_status("studio", "1.2.3", 7, 9);
        let v = closed_state(&status, true);
        assert_eq!(v["status"]["closed"], true);
        assert_eq!(v["sessions"].as_array().unwrap().len(), 0);
        assert_eq!(v["allow"]["actions"], true);
        assert_eq!(v["hash"], CLOSED_HASH);
    }
}
