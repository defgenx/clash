//! The remote page's ngrok tunnel, pure half: the command line clash runs,
//! what ngrok's JSON log says, and how its errors read to a person. The
//! process is `infrastructure::ngrok`, its lifecycle `gui/src-tauri/src/tunnel.rs`;
//! the design is `docs/remote.md` → *From anywhere*.

use std::net::SocketAddr;

/// What one line of `ngrok … --log stdout --log-format json` reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NgrokEvent {
    /// The tunnel is up at this `https://` origin.
    Online(String),
    /// The session dropped; ngrok is retrying on its own.
    Reconnecting(String),
    /// A session to ngrok is (again) established: after a drop, the tunnel
    /// is back at the address it had.
    Connected,
    /// ngrok gave up: the readable reason.
    Failed(String),
    /// Anything else.
    Other,
}

/// The address ngrok forwards to: the server's own, with an unspecified bind
/// (`0.0.0.0`, `::`) read as loopback, where it also listens.
pub fn ngrok_upstream(listening: &SocketAddr) -> String {
    match listening {
        SocketAddr::V4(a) if a.ip().is_unspecified() => format!("127.0.0.1:{}", a.port()),
        SocketAddr::V6(a) if a.ip().is_unspecified() => format!("[::1]:{}", a.port()),
        SocketAddr::V4(a) => a.to_string(),
        SocketAddr::V6(a) => format!("[{}]:{}", a.ip(), a.port()),
    }
}

/// `remote.ngrok_domain` as ngrok's `--url`: `name.ngrok-free.app` or
/// `https://name.ngrok-free.app`, a host and nothing else. `None` when empty
/// (ngrok then picks a new address on every start).
pub fn ngrok_domain(raw: &str) -> Result<Option<String>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let host = raw
        .strip_prefix("https://")
        .unwrap_or(raw)
        .trim_end_matches('/');
    let ok = !host.is_empty()
        && host.contains('.')
        && !host.starts_with(['.', '-'])
        && !host.ends_with(['.', '-'])
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if ok {
        Ok(Some(format!("https://{}", host.to_ascii_lowercase())))
    } else {
        Err(format!(
            "not an ngrok domain: `{raw}` (want your-name.ngrok-free.app — a host, no path)"
        ))
    }
}

/// The config clash adds over the user's own: no local agent API. ngrok
/// otherwise serves one on 127.0.0.1:4040, where any process on this Mac can
/// list and open tunnels.
pub const NGROK_OVERLAY: &str = "version: \"3\"\nagent:\n  web_addr: false\n";

/// The arguments clash runs ngrok with. `configs` are merged in order (the
/// user's ngrok.yml, then [`NGROK_OVERLAY`]'s file). `--inspect=false`:
/// ngrok's inspector would record every request — device tokens included.
pub fn ngrok_args(upstream: &str, domain: Option<&str>, configs: &[String]) -> Vec<String> {
    let mut args: Vec<String> = [
        "http",
        upstream,
        "--inspect=false",
        "--log",
        "stdout",
        "--log-format",
        "json",
        "--log-level",
        "info",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if let Some(d) = domain {
        args.push("--url".into());
        args.push(d.into());
    }
    for c in configs {
        args.push("--config".into());
        args.push(c.clone());
    }
    args
}

/// Read one log line. Lines that are not JSON (ngrok prints a few `ERROR:`
/// lines on stderr-like paths) are `Other`.
pub fn parse_ngrok_line(line: &str) -> NgrokEvent {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
        return NgrokEvent::Other;
    };
    let msg = v["msg"].as_str().unwrap_or("");
    let lvl = v["lvl"].as_str().unwrap_or("");
    if msg == "started tunnel" {
        if let Some(url) = v["url"].as_str().filter(|u| u.starts_with("https://")) {
            return NgrokEvent::Online(url.trim_end_matches('/').to_string());
        }
    }
    let err = v["err"].as_str().unwrap_or("");
    match (lvl, msg) {
        ("crit", _) if !err.is_empty() => NgrokEvent::Failed(ngrok_error(err)),
        ("eror", "failed to reconnect session") => NgrokEvent::Reconnecting(ngrok_error(err)),
        (_, "client session established") => NgrokEvent::Connected,
        _ => NgrokEvent::Other,
    }
}

/// An ngrok error as a person reads it: what is wrong and the fix, for the
/// codes a first setup meets; otherwise ngrok's own first line and its code.
pub fn ngrok_error(err: &str) -> String {
    let code = err
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .find(|w| w.starts_with("ERR_NGROK_"))
        .unwrap_or("");
    let fix = match code {
        "ERR_NGROK_4018" => Some(
            "ngrok has no authtoken: sign up at ngrok.com, then paste your authtoken in Settings → \
             Remote (or run `ngrok config add-authtoken` once)",
        ),
        "ERR_NGROK_105" | "ERR_NGROK_106" | "ERR_NGROK_107" => Some(
            "ngrok refused the authtoken: copy it again from dashboard.ngrok.com → Your Authtoken",
        ),
        "ERR_NGROK_108" => Some(
            "your ngrok account already has an agent running elsewhere (a free account allows \
             one): stop that one, then retry",
        ),
        "ERR_NGROK_313" | "ERR_NGROK_320" | "ERR_NGROK_15013" => Some(
            "ngrok refused the domain: use the static domain listed for your account on \
             dashboard.ngrok.com → Domains, or leave it empty",
        ),
        "ERR_NGROK_334" => Some(
            "that domain is already online through another ngrok agent: stop it, then retry",
        ),
        _ => None,
    };
    if let Some(fix) = fix {
        return format!("{fix} ({code})");
    }
    let first = err
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("ngrok failed");
    let first: String = first.chars().take(200).collect();
    if code.is_empty() || first.contains(code) {
        first
    } else {
        format!("{first} ({code})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ngrok_forwards_to_where_the_server_listens() {
        let up = |s: &str| ngrok_upstream(&s.parse().unwrap());
        assert_eq!(up("127.0.0.1:7878"), "127.0.0.1:7878");
        assert_eq!(up("0.0.0.0:7878"), "127.0.0.1:7878");
        assert_eq!(up("100.101.102.103:7878"), "100.101.102.103:7878");
        assert_eq!(up("[::]:7878"), "[::1]:7878");
        assert_eq!(up("[::1]:9"), "[::1]:9");
    }

    #[test]
    fn a_domain_is_a_host_and_nothing_else() {
        let ok = |s: &str| ngrok_domain(s).unwrap();
        assert_eq!(ok(""), None);
        assert_eq!(
            ok("me.ngrok-free.app").as_deref(),
            Some("https://me.ngrok-free.app")
        );
        assert_eq!(
            ok(" https://Me.ngrok-free.app/ ").as_deref(),
            Some("https://me.ngrok-free.app")
        );
        for bad in [
            "me",
            "https://me.ngrok-free.app/remote",
            "me.ngrok-free.app?x=1",
            "user@me.ngrok-free.app",
            "-me.ngrok.app",
            "me.ngrok.app.",
            "me ngrok.app",
            "me.ngrok.app --log=/tmp/x",
        ] {
            assert!(ngrok_domain(bad).is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn the_command_line_turns_the_inspector_off_and_logs_json() {
        let args = ngrok_args("127.0.0.1:7878", None, &[]);
        assert_eq!(args[..2], ["http", "127.0.0.1:7878"]);
        assert!(args.contains(&"--inspect=false".to_string()));
        assert!(args.windows(2).any(|w| w == ["--log-format", "json"]));
        assert!(!args.contains(&"--url".to_string()));
        assert!(!args.contains(&"--config".to_string()));
        let configs = ["/u/ngrok.yml".to_string(), "/c/overlay.yml".to_string()];
        let args = ngrok_args(
            "127.0.0.1:7878",
            Some("https://me.ngrok-free.app"),
            &configs,
        );
        assert!(args
            .windows(2)
            .any(|w| w == ["--url", "https://me.ngrok-free.app"]));
        let at = |c: &str| args.windows(2).position(|w| w == ["--config", c]).unwrap();
        assert!(
            at("/u/ngrok.yml") < at("/c/overlay.yml"),
            "the overlay merges last"
        );
        assert!(NGROK_OVERLAY.contains("web_addr: false"));
    }

    // Lines as ngrok 3.39 writes them.
    const STARTED: &str = r#"{"t":"2026-12-02T22:16:05+0100","lvl":"info","msg":"started tunnel","obj":"tunnels","name":"command_line","addr":{"Scheme":"http","Host":"127.0.0.1:1"},"url":"https://ab12-34.ngrok-free.app"}"#;
    const NO_TOKEN: &str = r#"{"t":"2026-12-02T22:15:52+0100","lvl":"crit","msg":"command failed","err":"authentication failed: This ngrok session is not authenticated. ngrok requires an account and a valid credential to start a session.\n\nSign up for an account: https://dashboard.ngrok.com/signup\nGet your credential: https://dashboard.ngrok.com/get-started/your-authtoken\r\n\r\nERR_NGROK_4018\r\n"}"#;
    const RECONNECT: &str = r#"{"t":"2026-12-02T22:15:52+0100","lvl":"eror","msg":"failed to reconnect session","obj":"tunnels.session","err":"dial tcp: lookup connect.ngrok-agent.com: no such host"}"#;

    #[test]
    fn the_log_says_when_the_tunnel_is_up_and_why_it_failed() {
        assert_eq!(
            parse_ngrok_line(STARTED),
            NgrokEvent::Online("https://ab12-34.ngrok-free.app".into())
        );
        match parse_ngrok_line(NO_TOKEN) {
            NgrokEvent::Failed(m) => {
                assert!(m.contains("no authtoken"), "{m}");
                assert!(m.ends_with("(ERR_NGROK_4018)"), "{m}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            parse_ngrok_line(RECONNECT),
            NgrokEvent::Reconnecting(
                "dial tcp: lookup connect.ngrok-agent.com: no such host".into()
            )
        );
        let session =
            r#"{"lvl":"info","msg":"client session established","obj":"tunnels.session"}"#;
        assert_eq!(parse_ngrok_line(session), NgrokEvent::Connected);
        let info = r#"{"lvl":"info","msg":"open config file","path":"/x/ngrok.yml","err":null}"#;
        assert_eq!(parse_ngrok_line(info), NgrokEvent::Other);
        assert_eq!(
            parse_ngrok_line("ERROR:  ERR_NGROK_4018"),
            NgrokEvent::Other
        );
        // A plain-http url is never taken as the page's address.
        let http = STARTED.replace("https://", "http://");
        assert_eq!(parse_ngrok_line(&http), NgrokEvent::Other);
    }

    #[test]
    fn an_unknown_error_keeps_ngroks_first_line_and_code() {
        let m = ngrok_error("something broke\nmore\r\n\r\nERR_NGROK_9999\r\n");
        assert_eq!(m, "something broke (ERR_NGROK_9999)");
        assert_eq!(ngrok_error(""), "ngrok failed");
        assert!(ngrok_error("x ERR_NGROK_108").contains("already has an agent"));
    }
}
