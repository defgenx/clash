//! Tailscale and Cloudflare Tunnel in front of the remote page, pure half:
//! their command lines, what `tailscale status/serve status --json` and
//! cloudflared's log say. ngrok and the ssh tunnel are `application::tunnel`;
//! the processes `infrastructure::{tailscale, cloudflared}`, the lifecycle
//! `gui/src-tauri/src/tunnel.rs`; the design `docs/remote.md` → *From anywhere*.

// ── Tailscale ───────────────────────────────────────────────────────

/// What `tailscale status --json` says about this machine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TailscaleSelf {
    /// `BackendState`: `Running`, `Stopped`, `NeedsLogin`, `Starting`…
    pub state: String,
    /// Its MagicDNS name, without the trailing dot (`mac.tail1234.ts.net`).
    pub dns_name: String,
    /// The tailnet issues HTTPS certificates (`CertDomains` is not empty).
    pub https: bool,
    /// The tailnet's policy lets this machine use Funnel.
    pub funnel: bool,
}

impl TailscaleSelf {
    pub fn running(&self) -> bool {
        self.state == "Running"
    }
}

pub fn parse_tailscale_status(json: &str) -> Result<TailscaleSelf, String> {
    let v: serde_json::Value =
        serde_json::from_str(json.trim()).map_err(|_| "Tailscale gave no status".to_string())?;
    let me = &v["Self"];
    let caps = me["CapMap"]
        .as_object()
        .map(|m| m.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .chain(
            me["Capabilities"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c.as_str().map(str::to_string)),
        )
        .collect::<Vec<_>>();
    Ok(TailscaleSelf {
        state: v["BackendState"].as_str().unwrap_or("").to_string(),
        dns_name: me["DNSName"]
            .as_str()
            .unwrap_or("")
            .trim_end_matches('.')
            .to_string(),
        https: v["CertDomains"].as_array().is_some_and(|d| !d.is_empty()),
        funnel: caps
            .iter()
            .any(|c| c == "funnel" || c.ends_with("/cap/funnel")),
    })
}

/// Why Tailscale cannot serve the page yet, with the page that fixes it.
/// `None`: it can.
pub fn tailscale_blocker(me: &TailscaleSelf, funnel: bool) -> Option<(String, Option<String>)> {
    if !me.running() {
        let why = match me.state.as_str() {
            "NeedsLogin" => "Tailscale is logged out: sign in from its menu-bar icon",
            "" => "Tailscale is not running: open it",
            _ => "Tailscale is not connected: connect it from its menu-bar icon",
        };
        return Some((why.to_string(), None));
    }
    if me.dns_name.is_empty() {
        return Some((
            "this machine has no Tailscale name: turn on MagicDNS in the admin console".into(),
            Some("https://login.tailscale.com/admin/dns".into()),
        ));
    }
    if !me.https {
        return Some((
            "HTTPS certificates are off in your tailnet: enable HTTPS under DNS in the admin console, then Retry".into(),
            Some("https://login.tailscale.com/admin/dns".into()),
        ));
    }
    if funnel && !me.funnel {
        return Some((
            "your tailnet's policy does not allow Funnel on this machine: add the funnel attribute in the admin console, then Retry".into(),
            Some("https://login.tailscale.com/admin/acls/file".into()),
        ));
    }
    None
}

/// The page's origin on the tailnet.
pub fn tailscale_url(dns_name: &str) -> String {
    format!("https://{dns_name}")
}

/// What Tailscale forwards to: the remote page's own address.
pub fn tailscale_target(upstream: &str) -> String {
    format!("http://{upstream}")
}

/// `tailscale serve|funnel --bg <target>`: Tailscale keeps serving it in the
/// background, clash runs nothing long-lived.
pub fn tailscale_serve_args(funnel: bool, target: &str) -> Vec<String> {
    let verb = if funnel { "funnel" } else { "serve" };
    vec![verb.into(), "--bg".into(), target.into()]
}

/// Stop serving the page (port 443 only: anything else served stays).
pub fn tailscale_off_args(funnel: bool) -> Vec<String> {
    let verb = if funnel { "funnel" } else { "serve" };
    vec![verb.into(), "--https=443".into(), "off".into()]
}

fn same_target(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        s.trim()
            .trim_end_matches('/')
            .replace("://localhost:", "://127.0.0.1:")
    };
    norm(a) == norm(b)
}

/// What `tailscale serve status --json` serves at `/` over HTTPS on 443:
/// the proxy target, or another handler described. `None`: nothing.
fn served_root(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json.trim()).ok()?;
    let web = v["Web"].as_object()?;
    let (_, site) = web.iter().find(|(host, _)| host.ends_with(":443"))?;
    let root = &site["Handlers"]["/"];
    if let Some(p) = root["Proxy"].as_str() {
        return Some(p.to_string());
    }
    if root["Path"].is_string() {
        return Some(format!(
            "the folder {}",
            root["Path"].as_str().unwrap_or("")
        ));
    }
    root.is_object().then(|| "a text page".to_string())
}

/// Tailscale already serves something else at this machine's address: clash
/// would replace it, so it refuses, naming what is there.
pub fn tailscale_conflict(serve_status: &str, target: &str) -> Option<String> {
    served_root(serve_status)
        .filter(|s| !same_target(s, target))
        .map(|s| format!("Tailscale already serves {s} at this machine's address; stop that first (`tailscale serve --https=443 off`), then Retry"))
}

/// Tailscale serves the page now — what clash switches off when it stops.
pub fn tailscale_serves(serve_status: &str, target: &str) -> bool {
    served_root(serve_status).is_some_and(|s| same_target(&s, target))
}

/// Funnel is on for port 443: the page is public, not tailnet-only.
pub fn tailscale_funnel_on(serve_status: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(serve_status.trim())
        .ok()
        .and_then(|v| {
            v["AllowFunnel"].as_object().map(|m| {
                m.iter()
                    .any(|(host, on)| host.ends_with(":443") && on.as_bool() == Some(true))
            })
        })
        .unwrap_or(false)
}

/// The admin page `tailscale serve`/`funnel` asks to visit before it will
/// serve (a feature the tailnet has not turned on yet).
pub fn tailscale_enable_link(output: &str) -> Option<String> {
    output
        .split_whitespace()
        .find(|w| w.starts_with("https://login.tailscale.com/"))
        .map(|w| w.trim_end_matches(['.', ',', ')']).to_string())
}

// ── Cloudflare Tunnel ───────────────────────────────────────────────

/// cloudflared's command line: a quick tunnel to `target` (a new
/// `*.trycloudflare.com` address on every start, no account), or with
/// `named`, the tunnel whose token rides `TUNNEL_TOKEN` — its hostname and
/// where it forwards are set in Cloudflare's dashboard.
pub fn cloudflared_args(target: &str, named: bool) -> Vec<String> {
    let mut args = vec!["tunnel".to_string(), "--no-autoupdate".to_string()];
    if named {
        args.push("run".into());
    } else {
        args.extend(["--url".to_string(), target.to_string()]);
    }
    args
}

/// A tunnel token as typed: one word, no spaces.
pub fn cloudflare_token(raw: &str) -> Result<String, String> {
    let t = raw.trim();
    if !t.chars().any(char::is_whitespace) {
        return Ok(t.to_string());
    }
    // The dashboard's copy button gives a whole command: take its token.
    t.split_whitespace()
        .rev()
        .find(|w| w.starts_with("eyJ"))
        .map(str::to_string)
        .ok_or_else(|| "a tunnel token is one word: copy it again from the dashboard".into())
}

/// What one line of cloudflared's log (stderr) reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloudflaredEvent {
    /// A quick tunnel's address.
    Url(String),
    /// A connection to Cloudflare's edge is registered: traffic flows.
    Connected,
    /// An error line, as a person reads it.
    Error(String),
    Other,
}

pub fn parse_cloudflared_line(line: &str) -> CloudflaredEvent {
    if let Some(url) = line
        .split(|c: char| c.is_whitespace() || c == '|')
        .find(|w| w.starts_with("https://") && w.ends_with(".trycloudflare.com"))
    {
        return CloudflaredEvent::Url(url.to_string());
    }
    if line.contains("Registered tunnel connection") {
        return CloudflaredEvent::Connected;
    }
    let mut words = line.split_whitespace();
    let _time = words.next();
    if words.next() == Some("ERR") {
        let rest: Vec<&str> = words.collect();
        return CloudflaredEvent::Error(cloudflared_error(&rest.join(" ")));
    }
    CloudflaredEvent::Other
}

/// A cloudflared error as a person reads it: the fix for the ones a first
/// setup meets, else its own words.
pub fn cloudflared_error(msg: &str) -> String {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("token") && (lower.contains("invalid") || lower.contains("not valid")) {
        return "Cloudflare refused the tunnel token: copy it again from the tunnel's page in the dashboard".into();
    }
    if lower.contains("failed to request quick tunnel") {
        return "Cloudflare could not open a quick tunnel: check the network, then Retry".into();
    }
    if lower.contains("cannot determine default origin certificate") || lower.contains("cert.pem") {
        return "cloudflared wants a login for this: use a tunnel token instead, or leave it empty for a quick tunnel".into();
    }
    msg.chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn funnel_is_read_from_allow_funnel_on_443() {
        let on = r#"{"AllowFunnel":{"mac.tail1.ts.net:443":true}}"#;
        assert!(super::tailscale_funnel_on(on));
        let other = r#"{"AllowFunnel":{"mac.tail1.ts.net:8443":true}}"#;
        assert!(!super::tailscale_funnel_on(other));
        assert!(!super::tailscale_funnel_on("{}"));
        assert!(!super::tailscale_funnel_on("garbage"));
    }

    use super::*;

    const STATUS: &str = r#"{"BackendState":"Running","CertDomains":["mac.tail1234.ts.net"],
      "Self":{"DNSName":"mac.tail1234.ts.net.","CapMap":{"https":null,"https://tailscale.com/cap/funnel":null}}}"#;

    #[test]
    fn the_status_says_the_name_https_and_funnel() {
        let me = parse_tailscale_status(STATUS).unwrap();
        assert!(me.running());
        assert_eq!(me.dns_name, "mac.tail1234.ts.net");
        assert!(me.https && me.funnel);
        assert_eq!(tailscale_url(&me.dns_name), "https://mac.tail1234.ts.net");
        assert_eq!(tailscale_blocker(&me, true), None);
        let old = parse_tailscale_status(
            r#"{"BackendState":"Running","CertDomains":null,"Self":{"DNSName":"a.b.ts.net.","Capabilities":["funnel"]}}"#,
        )
        .unwrap();
        assert!(
            old.funnel && !old.https,
            "capabilities as a list, no certificates"
        );
        assert!(parse_tailscale_status("not json").is_err());
    }

    #[test]
    fn what_stands_in_the_way_says_its_fix() {
        let me = parse_tailscale_status(STATUS).unwrap();
        let block = |m: &TailscaleSelf, f| tailscale_blocker(m, f).unwrap();
        let out = TailscaleSelf {
            state: "NeedsLogin".into(),
            ..me.clone()
        };
        assert!(block(&out, false).0.contains("sign in"));
        let stopped = TailscaleSelf {
            state: "Stopped".into(),
            ..me.clone()
        };
        assert!(block(&stopped, false).0.contains("connect it"));
        let no_https = TailscaleSelf {
            https: false,
            ..me.clone()
        };
        let (why, link) = block(&no_https, false);
        assert!(why.contains("HTTPS"));
        assert_eq!(
            link.as_deref(),
            Some("https://login.tailscale.com/admin/dns")
        );
        let no_funnel = TailscaleSelf {
            funnel: false,
            ..me.clone()
        };
        assert_eq!(
            tailscale_blocker(&no_funnel, false),
            None,
            "serve needs no funnel"
        );
        assert!(block(&no_funnel, true).0.contains("Funnel"));
    }

    #[test]
    fn serve_runs_in_the_background_and_stops_only_port_443() {
        let t = tailscale_target("127.0.0.1:7878");
        assert_eq!(
            tailscale_serve_args(false, &t),
            ["serve", "--bg", "http://127.0.0.1:7878"]
        );
        assert_eq!(tailscale_serve_args(true, &t)[0], "funnel");
        assert_eq!(tailscale_off_args(false), ["serve", "--https=443", "off"]);
    }

    #[test]
    fn clash_replaces_nothing_tailscale_serves_already() {
        let t = "http://127.0.0.1:7878";
        let ours =
            r#"{"Web":{"mac.ts.net:443":{"Handlers":{"/":{"Proxy":"http://localhost:7878/"}}}}}"#;
        assert_eq!(tailscale_conflict(ours, t), None);
        assert!(tailscale_serves(ours, t));
        let other =
            r#"{"Web":{"mac.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:3000"}}}}}"#;
        assert!(tailscale_conflict(other, t)
            .unwrap()
            .contains("http://127.0.0.1:3000"));
        assert!(!tailscale_serves(other, t));
        let folder = r#"{"Web":{"mac.ts.net:443":{"Handlers":{"/":{"Path":"/srv"}}}}}"#;
        assert!(tailscale_conflict(folder, t)
            .unwrap()
            .contains("the folder /srv"));
        assert_eq!(tailscale_conflict("{}", t), None, "nothing served");
        let elsewhere =
            r#"{"Web":{"mac.ts.net:8443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:3000"}}}}}"#;
        assert_eq!(
            tailscale_conflict(elsewhere, t),
            None,
            "another port is left alone"
        );
    }

    #[test]
    fn serve_asking_for_a_feature_names_its_page() {
        let out = "Serve is not enabled on your tailnet.\nTo enable, visit:\n\n         https://login.tailscale.com/f/serve?node=abc123\n";
        assert_eq!(
            tailscale_enable_link(out).as_deref(),
            Some("https://login.tailscale.com/f/serve?node=abc123")
        );
        assert_eq!(tailscale_enable_link("Available within your tailnet"), None);
    }

    #[test]
    fn cloudflared_runs_a_quick_tunnel_or_a_named_one() {
        assert_eq!(
            cloudflared_args("http://127.0.0.1:7878", false),
            [
                "tunnel",
                "--no-autoupdate",
                "--url",
                "http://127.0.0.1:7878"
            ]
        );
        assert_eq!(
            cloudflared_args("http://127.0.0.1:7878", true),
            ["tunnel", "--no-autoupdate", "run"]
        );
        assert_eq!(cloudflare_token("  eyJh  ").unwrap(), "eyJh");
        assert!(cloudflare_token("a b").is_err());
        assert_eq!(
            cloudflare_token("sudo cloudflared service install eyJhIjoi").unwrap(),
            "eyJhIjoi"
        );
    }

    #[test]
    fn cloudflared_log_lines_read_as_events() {
        let url = "2026-12-09T10:00:00Z INF |  https://quiet-river-tree.trycloudflare.com                                   |";
        assert_eq!(
            parse_cloudflared_line(url),
            CloudflaredEvent::Url("https://quiet-river-tree.trycloudflare.com".into())
        );
        let up = "2026-12-09T10:00:01Z INF Registered tunnel connection connIndex=0 connection=abc event=0 ip=198.41.200.13 location=cdg07 protocol=quic";
        assert_eq!(parse_cloudflared_line(up), CloudflaredEvent::Connected);
        let bad = "2026-12-09T10:00:01Z ERR Provided Tunnel token is not valid.";
        assert!(
            matches!(parse_cloudflared_line(bad), CloudflaredEvent::Error(e) if e.contains("tunnel token"))
        );
        let drop = "2026-12-09T10:05:00Z ERR Connection terminated error=\"timeout: no recent network activity\" connIndex=0";
        assert!(
            matches!(parse_cloudflared_line(drop), CloudflaredEvent::Error(e) if e.starts_with("Connection terminated"))
        );
        assert_eq!(
            parse_cloudflared_line("2026-12-09T10:00:00Z INF Starting tunnel"),
            CloudflaredEvent::Other
        );
    }
}
