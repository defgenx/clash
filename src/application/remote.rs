//! The phone remote's pure half: who may call the API, and what a phone is
//! told about this instance. The server is `gui/src-tauri/src/remote.rs`; the
//! design and security model are `docs/remote.md`.

use std::net::{Ipv4Addr, SocketAddr};

use serde::Serialize;

use crate::application::usage_limit;
use crate::domain::entities::{Session, SessionStatus};
use crate::domain::workflow::WorkflowItem;

/// Random bytes in a pairing token (hex-encoded on disk and on the wire).
pub const TOKEN_BYTES: usize = 32;

/// Lowercase hex of `bytes` — the token's one spelling.
pub fn encode_token(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A token file's content is usable only when it is exactly the shape clash
/// writes; anything else (truncated, edited, empty) is regenerated rather than
/// trusted.
pub fn valid_token(token: &str) -> bool {
    token.len() == TOKEN_BYTES * 2 && token.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Compare a presented token against the expected one in time that does not
/// depend on where they first differ. An empty expected token matches nothing.
pub fn token_matches(expected: &str, presented: &str) -> bool {
    let (e, p) = (expected.as_bytes(), presented.as_bytes());
    if e.is_empty() {
        return false;
    }
    let mut diff = u8::from(e.len() != p.len());
    for (i, &b) in e.iter().enumerate() {
        diff |= b ^ p.get(i).copied().unwrap_or(0);
    }
    diff == 0
}

/// The token an `Authorization: Bearer <token>` header carries.
pub fn bearer(header: Option<&str>) -> Option<&str> {
    let (scheme, token) = header?.trim().split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim())
        .filter(|t| !t.is_empty())
}

/// A parsed `remote.bind`: an address, or a host name to resolve when the
/// server starts (resolving is IO, so it is the caller's).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bind {
    Addr(SocketAddr),
    Host { host: String, port: u16 },
}

impl Bind {
    pub fn port(&self) -> u16 {
        match self {
            Bind::Addr(a) => a.port(),
            Bind::Host { port, .. } => *port,
        }
    }
}

/// Parse `remote.bind` (`host:port`; `localhost` is 127.0.0.1).
pub fn parse_bind(bind: &str) -> Result<Bind, String> {
    let bind = bind.trim();
    if let Ok(addr) = bind.parse::<SocketAddr>() {
        return Ok(Bind::Addr(addr));
    }
    let Some((host, port)) = bind.rsplit_once(':') else {
        return Err(format!("`{bind}` is not a host:port address"));
    };
    let port = port
        .parse::<u16>()
        .map_err(|_| format!("invalid port in `{bind}`"))?;
    let name_char = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '.';
    match host {
        "localhost" => Ok(Bind::Addr(SocketAddr::from(([127, 0, 0, 1], port)))),
        h if !h.is_empty() && h.chars().all(name_char) => Ok(Bind::Host {
            host: h.to_string(),
            port,
        }),
        _ => Err(format!("`{bind}` is not a host:port address")),
    }
}

/// Only reachable from this machine.
pub fn is_loopback(addr: &SocketAddr) -> bool {
    addr.ip().is_loopback()
}

/// The longest decision answer the phone may send, in characters (a
/// paragraph, not a file).
pub const MAX_DECISION_ANSWER: usize = 4000;

/// One address `remote.bind` could listen on, as Settings offers it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BindChoice {
    pub bind: String,
    pub label: String,
    /// `this-machine` | `tailnet` | `lan`: who can reach it.
    pub reach: &'static str,
}

/// A wired or Wi-Fi interface: macOS names them `en0`, `en1`…; Linux
/// `eth0`, `enp3s0`, `wlan0`, `wlp2s0`. Bridges, VPNs, Docker and VM
/// interfaces (`bridge100`, `utun4`, `docker0`, `virbr0`, `veth…`) are not.
fn physical_iface(name: &str) -> bool {
    ["en", "eth", "wl"].iter().any(|p| name.starts_with(p))
}

/// The addresses worth offering for `remote.bind`, from this machine's IPv4
/// interfaces: loopback first, then Tailscale (100.64.0.0/10), then private
/// addresses on a physical interface (`physical_iface`). VM bridges, other VPNs and
/// public addresses are left out: a phone can't reach the first two, and the
/// last would expose the token to the internet.
pub fn bind_choices(ifaces: &[(String, Ipv4Addr)], port: u16) -> Vec<BindChoice> {
    let mut out = vec![BindChoice {
        bind: format!("127.0.0.1:{port}"),
        label: "This computer only".into(),
        reach: "this-machine",
    }];
    let tailnet = |ip: &Ipv4Addr| ip.octets()[0] == 100 && (ip.octets()[1] & 0xc0) == 64;
    let mut lan = Vec::new();
    for (name, ip) in ifaces {
        let choice = |label: String, reach| BindChoice {
            bind: format!("{ip}:{port}"),
            label,
            reach,
        };
        if tailnet(ip) {
            out.push(choice(format!("Tailscale ({ip})"), "tailnet"));
        } else if ip.is_private() && physical_iface(name) {
            lan.push(choice(format!("Local network, {name} ({ip})"), "lan"));
        }
    }
    out.extend(lan);
    out.dedup_by(|a, b| a.bind == b.bind);
    out
}

/// The address a device opens to pair, from the connection that is running:
/// with a tunnel chosen (`remote.tunnel`), the tunnel's own address once it
/// is up (`tunnel_url`) and nothing else — `public_url` and this machine's
/// addresses belong to other routes; with none, `public_url` (a proxy of
/// your own), else the address the page listens on, unless only this machine
/// can reach it. `Err` says why no device can reach it yet.
pub fn device_address(
    tunnel: &str,
    tunnel_url: Option<&str>,
    public_url: &str,
    listening: &SocketAddr,
    ifaces: &[(String, Ipv4Addr)],
    hostname: &str,
) -> Result<String, String> {
    let name = match tunnel.trim() {
        "" => None,
        "tailscale" => Some("Tailscale"),
        "cloudflare" => Some("Cloudflare"),
        "ngrok" => Some("ngrok"),
        "ssh" => Some("SSH"),
        other => Some(other),
    };
    if let Some(name) = name {
        return tunnel_url
            .map(|origin| format!("{}/remote/", origin.trim_end_matches('/')))
            .ok_or_else(|| {
                format!("the {name} tunnel is not up yet: pair once its card says it is connected")
            });
    }
    if let Some(url) = public_page_url(public_url)? {
        return Ok(url);
    }
    if listening.ip().is_loopback() {
        return Err(
            "the page listens on this computer only: pick an address under “Listen on”, or reach it \
             through a tunnel"
                .to_string(),
        );
    }
    Ok(page_url(listening, ifaces, hostname))
}

/// The remote page's address: what the pairing QR code carries — and only
/// that, since pairing needs the code shown on this machine's screen. An
/// unspecified bind (`0.0.0.0`) is not an address a device can open, so one
/// of this machine's own addresses stands in, Tailscale first (as
/// `bind_choices` orders them), and the host name only when it has none.
pub fn page_url(addr: &SocketAddr, ifaces: &[(String, Ipv4Addr)], hostname: &str) -> String {
    let host = if addr.ip().is_unspecified() {
        bind_choices(ifaces, addr.port())
            .into_iter()
            .find(|c| c.reach != "this-machine")
            .and_then(|c| c.bind.rsplit_once(':').map(|(h, _)| h.to_string()))
            .unwrap_or_else(|| hostname.to_string())
    } else if addr.is_ipv6() {
        format!("[{}]", addr.ip())
    } else {
        addr.ip().to_string()
    };
    format!("http://{host}:{}/remote/", addr.port())
}

/// The page's address behind `remote.public_url`: a tunnel or proxy in front
/// of this clash (`tailscale serve`, ngrok). `None` when it is empty. Only an
/// origin and an optional path prefix are taken — no credentials, query or
/// fragment, since the QR code shows it to whoever looks at the screen.
pub fn public_page_url(raw: &str) -> Result<Option<String>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let bad = || format!("not an address a phone can open: `{raw}` (want https://host[/path])");
    let rest = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .ok_or_else(bad)?;
    let scheme = &raw[..raw.len() - rest.len()];
    if rest.contains(['@', '?', '#', ' ', '\\']) || rest.chars().any(|c| c.is_control()) {
        return Err(bad());
    }
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let name = host.rsplit_once(':').map_or(host, |(h, port)| {
        if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) {
            h
        } else {
            host
        }
    });
    if name.is_empty() || name.starts_with('.') || name.ends_with('.') {
        return Err(bad());
    }
    let path = path.trim_end_matches('/');
    let path = path
        .strip_suffix("remote")
        .unwrap_or(path)
        .trim_end_matches('/');
    let prefix = if path.is_empty() {
        String::new()
    } else {
        format!("/{path}")
    };
    Ok(Some(format!("{scheme}{host}{prefix}/remote/")))
}

/// Whether one more device may pair: `Err` says why not, in the words the
/// device and Settings show.
pub fn room_to_pair(paired: usize, max: u32) -> Result<(), String> {
    if paired < max.max(1) as usize {
        Ok(())
    } else {
        Err(format!(
            "device-limit: this clash already has {paired} paired device{} (the most it allows \
             is {max}): unlink one on the desktop — Settings → Remote access → Paired devices — or raise \
             the limit",
            if paired == 1 { "" } else { "s" }
        ))
    }
}

// ── Pairing by code ─────────────────────────────────────────────────────
// Like a TV: this machine shows a short code, the device types it. The code
// never leaves this machine except through a person reading it, so the QR
// code and the address carry no secret, and seeing them pairs nothing.

/// Digits in a pairing code.
pub const PAIR_CODE_DIGITS: usize = 6;
/// How long a pairing window stays open.
pub const PAIR_WINDOW_MS: i64 = 120_000;
/// Wrong codes a window takes before it closes.
pub const PAIR_ATTEMPTS: u32 = 5;

/// An open pairing window: the code this machine shows, until when, and how
/// many wrong codes it still takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingWindow {
    pub code: String,
    pub expires_at: i64,
    pub attempts_left: u32,
}

/// A window for the code drawn from `random` (8 bytes from the OS RNG).
pub fn open_pairing(random: u64, now: i64) -> PairingWindow {
    PairingWindow {
        code: format!("{:06}", random % 1_000_000),
        expires_at: now + PAIR_WINDOW_MS,
        attempts_left: PAIR_ATTEMPTS,
    }
}

/// A typed code, as compared: digits only (`482 913`, `482-913` read the same).
pub fn normalize_code(input: &str) -> String {
    input.chars().filter(|c| c.is_ascii_digit()).collect()
}

/// What a code attempt did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairAttempt {
    /// The code matched: pair the device; the window is closed.
    Paired,
    /// Wrong; this many attempts are left (0: the window is now closed).
    Wrong { left: u32 },
    /// No window is open (never opened, used, expired or locked).
    Closed,
}

/// Try `presented` against the open window, closing it on success, on
/// expiry and when its attempts run out. Compared in constant time.
pub fn try_code(window: &mut Option<PairingWindow>, presented: &str, now: i64) -> PairAttempt {
    let Some(w) = window.as_mut() else {
        return PairAttempt::Closed;
    };
    if now > w.expires_at {
        *window = None;
        return PairAttempt::Closed;
    }
    if token_matches(&w.code, &normalize_code(presented)) {
        *window = None;
        return PairAttempt::Paired;
    }
    w.attempts_left = w.attempts_left.saturating_sub(1);
    let left = w.attempts_left;
    if left == 0 {
        *window = None;
    }
    PairAttempt::Wrong { left }
}

// ── Paired devices ──────────────────────────────────────────────────────
// Each phone or clash paired with this instance holds its own token, so one
// can be unlinked without touching the others. Persisted 0600 by the GUI
// (`remote-devices.json`); a token never goes back to the webview.

/// One device paired with this instance.
#[derive(Debug, Clone, Default, PartialEq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
    pub token: String,
    pub created_at: i64,
    /// Last authorized call, 0 for never (updated at most once a minute).
    pub last_seen_at: i64,
    /// What it said it is (`device_kind` of its User-Agent), when seen.
    pub kind: String,
    /// Its Web Push subscription, while it wants notifications.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push: Option<crate::application::web_push::Subscription>,
}

/// How often a device's last-seen time is rewritten at most.
pub const TOUCH_EVERY_MS: i64 = 60_000;

/// Name of the device made from the single token pairings shared before
/// devices had their own: whatever was paired then keeps working under it.
pub const LEGACY_DEVICE_NAME: &str = "Paired before the device list";

/// The device a presented token belongs to. Every device is compared, in
/// constant time each, so the answer's timing says nothing about which.
pub fn find_device(devices: &[PairedDevice], presented: &str) -> Option<usize> {
    let mut found = None;
    for (i, d) in devices.iter().enumerate() {
        if token_matches(&d.token, presented) && found.is_none() {
            found = Some(i);
        }
    }
    found
}

/// `devices` plus a new one named `name` (trimmed; numbered when taken).
pub fn add_device(
    devices: &[PairedDevice],
    id: &str,
    name: &str,
    token: &str,
    now: i64,
) -> Vec<PairedDevice> {
    let base = match name.trim() {
        "" => "Device".to_string(),
        n => n.chars().take(60).collect(),
    };
    let mut name = base.clone();
    let mut n = 2;
    while devices.iter().any(|d| d.name == name) {
        name = format!("{base} ({n})");
        n += 1;
    }
    let mut out = devices.to_vec();
    out.push(PairedDevice {
        id: id.to_string(),
        name,
        token: token.to_string(),
        created_at: now,
        ..Default::default()
    });
    out
}

/// `devices` without the one whose id is `id`.
pub fn remove_device(devices: &[PairedDevice], id: &str) -> Vec<PairedDevice> {
    devices.iter().filter(|d| d.id != id).cloned().collect()
}

/// Rename device `id`; `None` when there is no such device or no name.
pub fn rename_device(devices: &[PairedDevice], id: &str, name: &str) -> Option<Vec<PairedDevice>> {
    let name: String = name.trim().chars().take(60).collect();
    if name.is_empty() || !devices.iter().any(|d| d.id == id) {
        return None;
    }
    Some(
        devices
            .iter()
            .map(|d| PairedDevice {
                name: if d.id == id {
                    name.clone()
                } else {
                    d.name.clone()
                },
                ..d.clone()
            })
            .collect(),
    )
}

/// Device `id` with its push subscription set (`Some`) or dropped (`None`);
/// `None` when there is no such device. An endpoint belongs to one device: a
/// phone paired again as a new device would otherwise be notified twice.
pub fn set_push(
    devices: &[PairedDevice],
    id: &str,
    push: Option<crate::application::web_push::Subscription>,
) -> Option<Vec<PairedDevice>> {
    if !devices.iter().any(|d| d.id == id) {
        return None;
    }
    let endpoint = push.as_ref().map(|p| p.endpoint.clone());
    Some(
        devices
            .iter()
            .map(|d| {
                let mut d = d.clone();
                if d.id == id {
                    d.push = push.clone();
                } else if endpoint.is_some()
                    && d.push.as_ref().map(|p| &p.endpoint) == endpoint.as_ref()
                {
                    d.push = None;
                }
                d
            })
            .collect(),
    )
}

/// Record a call from device `i`; true when that is worth writing down
/// (first sight, a minute since the last, or it now says what it is).
pub fn touch_device(devices: &mut [PairedDevice], i: usize, kind: &str, now: i64) -> bool {
    let Some(d) = devices.get_mut(i) else {
        return false;
    };
    let kind_changed = !kind.is_empty() && d.kind != kind;
    if now - d.last_seen_at < TOUCH_EVERY_MS && !kind_changed {
        return false;
    }
    d.last_seen_at = now;
    if !kind.is_empty() {
        d.kind = kind.to_string();
    }
    true
}

/// What a User-Agent says the device is, in two words: `iPhone · Safari`,
/// `Android · Chrome`, `Mac · clash`. Empty when it says nothing useful.
pub fn device_kind(user_agent: &str) -> String {
    let ua = user_agent;
    if ua.is_empty() {
        return String::new();
    }
    // Another clash's Machines view (`clash/<version>`).
    if ua.starts_with("clash/") {
        return "clash".into();
    }
    let os = if ua.contains("iPhone") {
        "iPhone"
    } else if ua.contains("iPad") {
        "iPad"
    } else if ua.contains("Android") {
        "Android"
    } else if ua.contains("Mac OS X") || ua.contains("Macintosh") {
        "Mac"
    } else if ua.contains("Windows") {
        "Windows"
    } else if ua.contains("Linux") {
        "Linux"
    } else {
        ""
    };
    let browser = if ua.contains("Edg/") {
        "Edge"
    } else if ua.contains("Firefox/") || ua.contains("FxiOS") {
        "Firefox"
    } else if ua.contains("Chrome/") || ua.contains("CriOS") {
        "Chrome"
    } else if ua.contains("Safari/") {
        "Safari"
    } else {
        ""
    };
    match (os, browser) {
        ("", "") => String::new(),
        (o, "") => o.to_string(),
        ("", b) => b.to_string(),
        (o, b) => format!("{o} · {b}"),
    }
}

/// Another clash instance this GUI has been paired with: its origin and the
/// token its pairing link carried. Persisted 0600 by the GUI; the token never
/// goes back to the webview.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub struct RemotePeer {
    pub name: String,
    pub url: String,
    pub token: String,
}

/// Another clash's address as typed (`100.64.1.2:7878`, or any URL of its
/// page) → its origin, `http://host:port`. Mirrors `parseOrigin` in
/// `gui/dist/remote-model.js`. No credentials, no other scheme.
pub fn parse_origin(text: &str) -> Option<String> {
    let text = text.trim();
    let (scheme, rest) = match text.split_once("://") {
        Some((s, r)) => (s.to_ascii_lowercase(), r),
        None => ("http".to_string(), text),
    };
    if !matches!(scheme.as_str(), "http" | "https") {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let valid = !authority.is_empty()
        && !authority.contains('@')
        && authority
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
    valid.then(|| format!("{scheme}://{authority}"))
}

/// Add or re-pair a peer: one entry per origin, the newest token wins, and a
/// re-pair keeps the name.
pub fn add_peer(
    peers: &[RemotePeer],
    url: &str,
    token: &str,
    name: Option<&str>,
) -> Vec<RemotePeer> {
    let old = peers.iter().find(|p| p.url == url);
    let host = url
        .split_once("://")
        .map(|(_, a)| a)
        .unwrap_or(url)
        .to_string();
    let name = name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .or_else(|| old.map(|p| p.name.clone()))
        .unwrap_or(host);
    let mut out: Vec<RemotePeer> = peers.iter().filter(|p| p.url != url).cloned().collect();
    out.push(RemotePeer {
        name,
        url: url.to_string(),
        token: token.to_string(),
    });
    out
}

/// What a phone polls for each paired machine.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceStatus {
    /// Always `"clash"`, so the page can tell clash from whatever else
    /// answers on that port.
    pub app: &'static str,
    pub hostname: String,
    pub version: String,
    pub pid: u32,
    /// Epoch ms this instance started.
    pub started_at: i64,
    /// Epoch ms on this machine when the status was built — the phone measures
    /// uptime against it, never against its own clock.
    pub now: i64,
    pub sessions_running: usize,
    pub needs_you: usize,
    /// Answered by the closed-clash helper: clash itself is not running.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
}

/// What the closed-clash helper answers for this machine
/// (`application::remote_helper`).
pub fn closed_status(hostname: &str, version: &str, pid: u32, now: i64) -> InstanceStatus {
    InstanceStatus {
        app: "clash",
        hostname: hostname.to_string(),
        version: version.to_string(),
        pid,
        started_at: 0,
        now,
        sessions_running: 0,
        needs_you: 0,
        closed: true,
    }
}

/// Facts about this process the status is built from.
pub struct InstanceFacts<'a> {
    pub hostname: &'a str,
    pub version: &'a str,
    pub pid: u32,
    pub started_at: i64,
    pub now: i64,
}

pub fn instance_status(
    facts: InstanceFacts<'_>,
    sessions: &[Session],
    items: &[WorkflowItem],
) -> InstanceStatus {
    InstanceStatus {
        app: "clash",
        hostname: facts.hostname.to_string(),
        version: facts.version.to_string(),
        pid: facts.pid,
        started_at: facts.started_at,
        now: facts.now,
        sessions_running: sessions.iter().filter(|s| s.is_running).count(),
        needs_you: needs_you(sessions, items, facts.now),
        closed: false,
    }
}

/// How many session and workflow rows the inbox has: `sessionReason` and
/// `workflowReasons` of `gui/dist/attention.js`, the canonical rule — keep
/// the two in step. Rows built from what this count is not given (team
/// needs, keeper results, proposals, Insights) are not in it.
pub fn needs_you(sessions: &[Session], items: &[WorkflowItem], now: i64) -> usize {
    sessions
        .iter()
        .filter(|s| session_needs_you(s, now))
        .count()
        + items.iter().filter(|it| item_needs_you(it)).count()
}

/// `sessionReason`: a held approval or an error always; a finished turn
/// unless the session is clash's own (a keeper, the Insights analyst) and
/// not stopped on its usage limit at `now` (epoch ms).
fn session_needs_you(s: &Session, now: i64) -> bool {
    match s.status {
        SessionStatus::Errored => true,
        SessionStatus::Prompting => s.is_running,
        SessionStatus::Waiting => {
            s.is_running
                && (s
                    .limit
                    .as_ref()
                    .is_some_and(|l| !l.message.is_empty() && usage_limit::active(l, now))
                    || (s.keeper.is_none()
                        && s.started_by.as_deref()
                            != Some(crate::application::insights::STARTED_BY)))
        }
        _ => false,
    }
}

/// `workflowReasons`: any reason at all makes the item one row.
fn item_needs_you(it: &WorkflowItem) -> bool {
    use crate::domain::workflow::{DecisionStatus, WorkflowStatus};
    let finished = it.meta.status.is_terminal();
    let prs = || {
        it.meta
            .pr
            .iter()
            .chain(it.meta.linked_prs.iter())
            .filter(|p| !p.url.is_empty())
    };
    let stalled = !it.agent_alive && !it.agent_resumable && !finished;
    let decision = it.meta.status.needs_attention() && it.run.is_none();
    let change_round = it.meta.status == WorkflowStatus::ChangesRequested;
    let ci_failing = !finished
        && prs().any(|p| p.state != "MERGED" && p.state != "CLOSED" && p.health.checks == "fail");
    let decisions = it.meta.status.can_request_review()
        && it
            .decisions
            .iter()
            .any(|d| d.status == DecisionStatus::Open);
    let unanswered = !finished && prs().filter_map(|p| p.unanswered_comments).sum::<u64>() > 0;
    stalled || decision || change_round || ci_failing || decisions || unanswered
}

// ── Actions (`remote.actions`) ──────────────────────────────────────────

/// The size a phone may give a session (`/fit`): enough for Claude Code's
/// input box, never larger than a desktop terminal would be. `None` refuses.
pub fn fit_size(cols: u16, rows: u16) -> Option<(u16, u16)> {
    ((30..=300).contains(&cols) && (8..=200).contains(&rows)).then_some((cols, rows))
}

/// Whether a session in the GUI's list may be acted on from outside the
/// desktop's own terminal: a wild row is a process clash did not start, which
/// the desktop takes over only after a confirm. The phone's routes and the
/// Conversation composer ask the same question.
pub fn actable(session: &crate::domain::entities::Session) -> bool {
    session.source != crate::domain::entities::SessionSource::Wild
}

/// The keys a paired device may send, by name. A fixed list rather than raw
/// bytes: answering a prompt needs these, and a phone that could send any
/// byte sequence could type anything into a shell.
pub fn key_bytes(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        "1" => b"1",
        "2" => b"2",
        "3" => b"3",
        "4" => b"4",
        "5" => b"5",
        "6" => b"6",
        "7" => b"7",
        "8" => b"8",
        "9" => b"9",
        "enter" => b"\r",
        "esc" => b"\x1b",
        "ctrl-c" => b"\x03",
        "tab" => b"\t",
        "shift-tab" => b"\x1b[Z",
        "alt-shift-p" => b"\x1bP",
        "up" => b"\x1b[A",
        "down" => b"\x1b[B",
        "left" => b"\x1b[D",
        "right" => b"\x1b[C",
        "backspace" => b"\x7f",
        "space" => b" ",
        "ctrl-d" => b"\x04",
        "ctrl-l" => b"\x0c",
        _ => return None,
    })
}

/// The most wheel turns one `/scroll` call sends.
pub const MAX_WHEEL_TURNS: i32 = 30;

/// Mouse-wheel reports for an app that reads the mouse, in its encoding
/// (`ScreenView::mouse`: `sgr`, `utf8` or `x10`): `turns` < 0 scrolls up, at
/// the 0-based cell `(col, row)`. `None` when the screen reads no mouse.
/// Built here, never taken from a device as bytes, like `key_bytes`.
pub fn wheel_bytes(mouse: &str, turns: i32, col: u16, row: u16) -> Option<Vec<u8>> {
    if turns == 0 {
        return None;
    }
    let button: u32 = if turns < 0 { 64 } else { 65 };
    let (x, y) = (u32::from(col) + 1, u32::from(row) + 1);
    let one: Vec<u8> = match mouse {
        "sgr" => format!("\x1b[<{button};{x};{y}M").into_bytes(),
        "utf8" => {
            let mut b = b"\x1b[M".to_vec();
            for v in [button + 32, x + 32, y + 32] {
                let c = char::from_u32(v.min(2047))?;
                b.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
            }
            b
        }
        // One byte a value: past column or row 223 there is no way to say it.
        "x10" => vec![
            0x1b,
            b'[',
            b'M',
            (button + 32) as u8,
            (x.min(223) + 32) as u8,
            (y.min(223) + 32) as u8,
        ],
        _ => return None,
    };
    let n = turns.unsigned_abs().min(MAX_WHEEL_TURNS.unsigned_abs()) as usize;
    Some(one.repeat(n))
}

/// The most a device may type in one call (`/input`): a paste, not a file.
pub const MAX_INPUT_BYTES: usize = 16 * 1024;

/// The longest a screen watch holds its answer, in seconds.
pub const MAX_WATCH_SECS: u64 = 15;

/// A fingerprint of what a screen shows — its coloured cells (`ansi`) and its
/// cursor — so a watching device is answered only when the screen changed.
pub fn screen_hash(ansi: &str, cursor: (u16, u16), cursor_hidden: bool) -> String {
    let tail = format!("{}:{}:{}", cursor.0, cursor.1, cursor_hidden);
    fnv_hex([ansi.as_bytes(), tail.as_bytes()])
}

/// FNV-1a over `parts`, as 16 hex digits: a watch's fingerprint.
fn fnv_hex<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in parts.into_iter().flatten() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// A fingerprint of what `/api/state` serves, so a watching device is
/// answered only when something it shows changed. `status` is left out: it
/// carries the clock (`now`) and is derived from the lists anyway.
pub fn state_hash(state: &serde_json::Value) -> String {
    let mut parts: Vec<Vec<u8>> = Vec::new();
    if let Some(map) = state.as_object() {
        for (k, v) in map.iter().filter(|(k, _)| k.as_str() != "status") {
            parts.push(k.as_bytes().to_vec());
            parts.push(v.to_string().into_bytes());
        }
    }
    fnv_hex(parts.iter().map(Vec::as_slice))
}

/// Turns a device may ask for in one read of a conversation: all of them
/// (`CONV_ALL` in gui/dist/conversation.js).
pub const MAX_TURNS: usize = 5000;

/// Turns read when a device names no count.
pub const DEFAULT_TURNS: usize = 30;

/// The longest a turns read is held for a change of the transcript (`wait`).
pub const MAX_TURNS_WAIT_MS: u64 = 5000;

/// What `GET /api/sessions/{id}/turns` asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnsQuery {
    pub count: usize,
    /// The stamp of the transcript the device shows: a read that finds it
    /// current answers nothing but the caps.
    pub stamp: Option<String>,
    /// A subagent of the session, read instead of the session itself.
    pub agent: Option<String>,
    /// With `stamp` current, how long to hold the read for the transcript to
    /// change, in ms (0: answer at once).
    pub wait_ms: u64,
}

/// A subagent id is joined into a file path: letters, digits, `-`, `_` and an
/// inner `.`, never `..` or a leading dot.
fn is_agent_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.starts_with('.')
        && !id.contains("..")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// A transcript stamp is `<len>:<ms>`, or a message tally followed by the
/// stamps of a database's files (`m3:120:ab.4096:17_0:0`). Anything else cannot be a stamp this clash made, so it asks for a
/// full read.
fn is_stamp(stamp: &str) -> bool {
    !stamp.is_empty()
        && stamp.len() <= 128
        && stamp
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'.' | b'-' | b'_'))
}

/// `?count=&stamp=&agent=&wait=` of a turns read. A count past [`MAX_TURNS`]
/// or a wait past [`MAX_TURNS_WAIT_MS`] is cut to it; a count or a wait that is
/// not a number, or an agent id that cannot name a transcript, is refused.
pub fn turns_query(query: &str) -> Result<TurnsQuery, String> {
    let mut out = TurnsQuery {
        count: DEFAULT_TURNS,
        stamp: None,
        agent: None,
        wait_ms: 0,
    };
    for pair in query.split('&') {
        match pair.split_once('=') {
            Some(("count", v)) => {
                out.count = v
                    .parse::<usize>()
                    .map_err(|_| "count is a number of turns".to_string())?
                    .clamp(1, MAX_TURNS);
            }
            Some(("wait", v)) => {
                out.wait_ms = v
                    .parse::<u64>()
                    .map_err(|_| "wait is a number of milliseconds".to_string())?
                    .min(MAX_TURNS_WAIT_MS);
            }
            // The page percent-encodes the stamp's colon.
            Some(("stamp", v)) => {
                let v = v.replace("%3A", ":").replace("%3a", ":");
                if is_stamp(&v) {
                    out.stamp = Some(v);
                }
            }
            Some(("agent", v)) if !v.is_empty() => {
                if !is_agent_id(v) {
                    return Err("no such subagent".to_string());
                }
                out.agent = Some(v.to_string());
            }
            _ => {}
        }
    }
    Ok(out)
}

/// What `/api/sessions/{id}/image` reads: one picture of the conversation
/// (a turn's or a step's `images[].id`), or of one of its subagents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageQuery {
    pub image: String,
    pub agent: Option<String>,
}

/// `?image=&agent=`, the picture id checked for its shape
/// (`activity::is_picture_id`).
pub fn image_query(query: &str) -> Result<ImageQuery, String> {
    let mut image = None;
    let mut agent = None;
    for pair in query.split('&') {
        match pair.split_once('=') {
            // The page percent-encodes the id's colon.
            Some(("image", v)) => {
                let v = v.replace("%3A", ":").replace("%3a", ":");
                if !crate::application::activity::is_picture_id(&v) {
                    return Err("no such picture".to_string());
                }
                image = Some(v);
            }
            Some(("agent", v)) if !v.is_empty() => {
                if !is_agent_id(v) {
                    return Err("no such subagent".to_string());
                }
                agent = Some(v.to_string());
            }
            _ => {}
        }
    }
    Ok(ImageQuery {
        image: image.ok_or("which picture?")?,
        agent,
    })
}

/// How often a held `/api/state` watch re-reads the caches it serves.
pub const STATE_WATCH_TICK_MS: u64 = 300;

/// The bytes `/input` writes: the text as typed, or — `submit` — the text as
/// a message, sent the way a queued follow-up is (a bracketed paste, then
/// Enter, control bytes stripped). `None` for a message with nothing in it.
pub fn typed_input(text: &str, submit: bool) -> Option<Vec<u8>> {
    use crate::application::prompt_queue;
    if !submit {
        return (!text.is_empty()).then(|| text.as_bytes().to_vec());
    }
    (!prompt_queue::sanitize(text).is_empty()).then(|| prompt_queue::pty_paste(text))
}

/// A device that called within this long is watching: the server keeps the
/// lists it serves fresh while one is (`heartbeat_due`).
pub const DEVICE_ACTIVE_MS: i64 = 45_000;

/// Should the server rebuild a list a device reads? Only while a device is
/// watching and only when the desktop's own refresh has gone quiet for
/// `stale_ms` — a hidden or locked desktop's webview stops polling, and a phone
/// would otherwise read the list as it was when the desktop was left.
pub fn heartbeat_due(now: i64, device_at: i64, refreshed_at: i64, stale_ms: i64) -> bool {
    device_at > 0 && now - device_at < DEVICE_ACTIVE_MS && now - refreshed_at >= stale_ms
}

/// Held `/api/state` watches at once, across every device.
pub const MAX_STATE_WATCHES: usize = 16;

/// `text` cut to `max` characters.
fn clip(text: &str, max: usize) -> String {
    crate::application::text::truncate(text, max, "")
}

/// A team preset as a device lists it: what the start form shows, never the
/// role bodies, gates or tool lists.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamCard {
    pub id: String,
    pub name: String,
    pub about: String,
    /// The start's default folder (may be empty).
    pub project: String,
    /// The teammates' role names; the lead is one session more.
    pub roles: Vec<String>,
    pub prompts: Vec<TeamCardPrompt>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TeamCardPrompt {
    pub id: String,
    pub label: String,
    pub text: String,
}

pub fn team_card(p: &crate::application::teams::TeamPreset) -> TeamCard {
    TeamCard {
        id: p.id.clone(),
        name: if p.name.is_empty() {
            p.id.clone()
        } else {
            p.name.clone()
        },
        about: clip(&p.about, 600),
        project: p.project.clone(),
        roles: p.roles.iter().map(|r| r.name.clone()).collect(),
        prompts: p
            .prompts
            .iter()
            .map(|x| TeamCardPrompt {
                id: x.id.clone(),
                label: if x.label.is_empty() {
                    x.id.clone()
                } else {
                    x.label.clone()
                },
                text: x.text.clone(),
            })
            .collect(),
    }
}

/// The longest prompt a device may hand a team's lead.
pub const MAX_TEAM_PROMPT: usize = 8000;
const MAX_FOLDER: usize = 1024;

/// A team start a device asked for, checked: which of the preset's prompts,
/// the text replacing it, and the folder (`None` = the preset's project).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamStart {
    pub prompt_id: Option<String>,
    pub text: Option<String>,
    pub cwd: Option<String>,
}

/// Read a team start's fields. Blank ones are left out; the folder must be an
/// absolute path, and nothing may be longer than its form field.
pub fn team_start(
    prompt_id: Option<&str>,
    text: Option<&str>,
    cwd: Option<&str>,
) -> Result<TeamStart, String> {
    let prompt_id = prompt_id.map(str::trim).filter(|s| !s.is_empty());
    let text = text.filter(|t| !t.trim().is_empty());
    let cwd = cwd.map(str::trim).filter(|s| !s.is_empty());
    if prompt_id.is_some_and(|p| p.len() > 100) {
        return Err("no such prompt".into());
    }
    if text.is_some_and(|t| t.chars().count() > MAX_TEAM_PROMPT) {
        return Err(format!("a prompt of at most {MAX_TEAM_PROMPT} characters"));
    }
    if cwd.is_some_and(|c| !c.starts_with('/') || c.len() > MAX_FOLDER || c.contains('\0')) {
        return Err("the folder must be an absolute path on that machine".into());
    }
    Ok(TeamStart {
        prompt_id: prompt_id.map(str::to_string),
        text: text.map(str::to_string),
        cwd: cwd.map(str::to_string),
    })
}

/// `?above=1` of a question read: with the scrollback over the screen.
pub fn above_query(query: &str) -> bool {
    query.split('&').any(|pair| pair == "above=1")
}

/// `?after=<hash>&wait=<secs>` of a screen watch: the hash the device shows
/// (a hex fingerprint, anything else ignored) and how long to hold the
/// answer — 10 s by default once there is a hash, at once without one.
pub fn watch_query(query: &str) -> (Option<String>, u64) {
    let mut after = None;
    let mut wait = None;
    for pair in query.split('&') {
        match pair.split_once('=') {
            Some(("after", v))
                if !v.is_empty() && v.len() <= 32 && v.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                after = Some(v.to_string());
            }
            Some(("wait", v)) => wait = v.parse::<u64>().ok(),
            _ => {}
        }
    }
    let wait = match after {
        Some(_) => wait.unwrap_or(10).min(MAX_WATCH_SECS),
        None => 0,
    };
    (after, wait)
}

/// Rows of scrollback a history read returns when it names none.
pub const HISTORY_PAGE: usize = 500;

/// `?rows=<n>` of a history read: how many of the newest rows above the
/// screen to send ([`HISTORY_PAGE`] when absent or unreadable, at least 1).
pub fn history_query(query: &str) -> usize {
    query
        .split('&')
        .find_map(|pair| match pair.split_once('=') {
            Some(("rows", v)) => v.parse::<usize>().ok(),
            _ => None,
        })
        .unwrap_or(HISTORY_PAGE)
        .max(1)
}

/// One option of a numbered prompt on screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize, Default)]
pub struct PromptChoice {
    /// The key that picks it (`"1"`…`"9"`).
    pub key: String,
    pub label: String,
    /// The rows under the label: a wrapped label's rest, or a description.
    #[serde(default)]
    pub detail: String,
    /// A checkbox option's state (`[✔]` / `[ ]`); `None` for a plain option.
    #[serde(default)]
    pub checked: Option<bool>,
    /// The option takes typed text instead of being picked.
    #[serde(default)]
    pub typed: bool,
}

/// A numbered prompt found on screen (a permission dialog, a question).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize, Default)]
pub struct ScreenPrompt {
    /// The line just above the options, when it reads like the question.
    pub question: Option<String>,
    pub choices: Vec<PromptChoice>,
    /// The rows above the options: what the question is about. Two dialogs
    /// with the same question and options differ here.
    #[serde(default)]
    pub about: String,
    /// The row under the cursor: an index into `choices`, or their count
    /// when it is on the `action` row.
    #[serde(default)]
    pub cursor: Option<usize>,
    /// The row under a checkbox list that confirms it (`Submit`, `Next`).
    #[serde(default)]
    pub action: Option<String>,
    /// The dialog holds several questions: ←/→ move between them.
    #[serde(default)]
    pub steps: bool,
    /// The cursor is in a typed option: keys are text there.
    #[serde(default)]
    pub editing: bool,
    /// Its options carry no number: one is reached by moving the cursor
    /// (`conversation_input::key_writes`).
    #[serde(default)]
    pub walk: bool,
}

/// How one agent CLI draws its dialogs (`AgentConsole::dialog`).
#[derive(Debug, Clone, Copy)]
pub struct DialogShape {
    /// The characters drawn before the highlighted option.
    pub markers: &'static [char],
    /// Whether an option's label says it takes typed text.
    pub typed: Option<fn(&str) -> bool>,
    /// Footer words saying ←/→ move between the dialog's questions.
    pub steps: Option<&'static str>,
    /// Footer words shown while the cursor is in a typed option.
    pub editing: Option<&'static str>,
    /// The character the question's line starts with; its wrapped rest
    /// follows, indented.
    pub question_mark: Option<char>,
    /// A checkbox list with no confirming row: Enter confirms it from any
    /// row, and the card calls that action this.
    pub enter_confirms: Option<&'static str>,
    /// Its dialogs are titled boxes whose options carry no number
    /// ([`listed_prompt`]).
    pub listed: bool,
}

impl DialogShape {
    /// A dialog known only by its selection markers.
    pub const fn of(markers: &'static [char]) -> Self {
        Self {
            markers,
            typed: None,
            steps: None,
            editing: None,
            question_mark: None,
            enter_confirms: None,
            listed: false,
        }
    }
}

const BOX_EDGES: [char; 3] = ['│', '|', '┃'];

/// A row's text without the box it may be drawn in (`│ … │`).
fn unboxed(line: &str) -> &str {
    line.trim()
        .trim_start_matches(BOX_EDGES)
        .trim_end_matches(BOX_EDGES)
        .trim()
}

/// How far a row's text is indented, in characters, counting the box edge
/// and the cursor marker as blanks.
fn indent(line: &str, markers: &[char]) -> usize {
    line.chars()
        .take_while(|c| c.is_whitespace() || BOX_EDGES.contains(c) || markers.contains(c))
        .count()
}

/// A checkbox label split into its state and its text: `[✔] Apple`.
fn checkbox(label: &str) -> (Option<bool>, &str) {
    let marks = [
        ("[ ] ", false),
        ("[✔] ", true),
        ("[✓] ", true),
        ("[x] ", true),
        ("[X] ", true),
    ];
    for (mark, on) in marks {
        if let Some(rest) = label.strip_prefix(mark) {
            return (Some(on), rest.trim_start());
        }
    }
    (None, label)
}

/// `"❯ 2. Yes, and don't ask again"` → `(2, None, "Yes, and don't ask again")`.
/// A checkbox drawn before the number (`[x] 1. Apple`) is its state.
fn numbered(line: &str) -> Option<(u32, Option<bool>, String)> {
    let t = unboxed(line)
        .trim_start_matches(['❯', '>', '›', '→'])
        .trim_start();
    let (ticked, t) = checkbox(t);
    let (num, rest) = t.split_once(". ")?;
    if num.len() != 1 {
        return None;
    }
    let n = num.parse::<u32>().ok().filter(|n| (1..=9).contains(n))?;
    let label = rest.trim();
    (!label.is_empty()).then(|| (n, ticked, label.to_string()))
}

/// Whether a row opens with one of the agent's selection markers.
fn marked(line: &str, markers: &[char]) -> bool {
    unboxed(line)
        .chars()
        .next()
        .is_some_and(|c| markers.contains(&c))
}

/// The characters a box's rules are drawn with.
const RULE_CHARS: &str = "─━═╭╮╰╯┌┐└┘";

/// The question whose line starts with `mark`, its wrapped rest joined:
/// `above` holds the rows over the options, nearest first.
fn marked_question(above: &[&str], mark: char) -> Option<String> {
    let at = above.iter().position(|l| l.starts_with(mark))?;
    let mut parts: Vec<&str> = above[..=at].iter().rev().copied().collect();
    parts[0] = parts[0].trim_start_matches(mark).trim_start();
    Some(parts.join(" "))
}

/// Rows and characters kept above a prompt's options as what it is about.
const ABOUT_ROWS: usize = 5;
const ABOUT_CHARS: usize = 600;

/// The options being read, and where their labels start.
#[derive(Default)]
struct Run {
    start: usize,
    choices: Vec<PromptChoice>,
    /// The column the last option's label starts at: rows indented that far
    /// under it are its detail.
    col: usize,
    cursor: Option<usize>,
    action: Option<String>,
}

/// The numbered prompt at the bottom of the screen, if there is one: the last
/// run of options numbered 1, 2, 3… with at least two of them, within the
/// last 20 rows (a list further up is scrollback the agent printed, not a
/// question). Numbering must start at 1 and be consecutive, so ordinary
/// numbered prose ("3. Run the tests") doesn't read as a prompt. A run is a
/// question only when it has a dialog's shape: one of its rows carries the
/// agent's selection marker (`shape.markers`), or the row right above it asks
/// something (ends in `?`). An answer that ends in a numbered list has
/// neither.
pub fn screen_prompt(lines: &[String], shape: &DialogShape) -> Option<ScreenPrompt> {
    numbered_prompt(lines, shape).or_else(|| listed_prompt(lines, shape))
}

/// Where the last titled box (`╭─ Title ─…╮ … ╰…╯`) of a screen starts and
/// ends. A box of output (`╭─── Output ─`) is none.
pub fn titled_box(lines: &[String]) -> Option<(usize, usize)> {
    let end = lines
        .iter()
        .rposition(|l| l.trim_start().starts_with('╰'))?;
    let start = lines[..end]
        .iter()
        .rposition(|l| l.trim_start().starts_with('╭'))?;
    lines[start]
        .trim_start()
        .starts_with("╭─ ")
        .then_some((start, end))
}

/// The title a box's top edge carries.
pub fn box_title(edge: &str) -> &str {
    edge.trim_matches(|c: char| RULE_CHARS.contains(c) || "┬┐".contains(c) || c.is_whitespace())
}

/// Whether a row says Esc closes what is shown (`⎋ to close`): a panel you
/// opened, not a question.
pub fn leaves_on_esc(row: &str) -> bool {
    row.split('⎋').skip(1).any(|after| {
        after
            .trim_start()
            .trim_start_matches("to ")
            .starts_with("close")
    })
}

/// The state an option's mark gives it (`☑ Apple`), and its text. A radio
/// button has none: picking it answers.
fn ticked(text: &str) -> (Option<bool>, &str) {
    let mut chars = text.chars();
    let state = match chars.next() {
        Some('☐') => Some(false),
        Some('☑') => Some(true),
        Some('○' | '◉') => None,
        _ => return (None, text),
    };
    (state, chars.as_str().trim_start())
}

/// The question of a titled box whose options carry no number, the
/// highlighted one marked: a radio or checkbox list, or a permission with its
/// keys under a rule. Options are numbered here by their place.
fn listed_prompt(lines: &[String], shape: &DialogShape) -> Option<ScreenPrompt> {
    if !shape.listed {
        return None;
    }
    let (start, end) = titled_box(lines)?;
    let below = lines[end + 1..].iter().filter(|l| !l.trim().is_empty());
    let rows = &lines[start + 1..end];
    if below.count() > ROWS_UNDER_DIALOG || rows.iter().any(|r| leaves_on_esc(r)) {
        return None;
    }
    let foot = rows.iter().position(|r| r.trim_start().starts_with('├'));
    let marks = ['○', '◉', '☐', '☑', '✓'];
    let keyed = foot.is_some_and(|at| rows[at..].iter().any(|r| r.contains('⎋')));
    let boxed = |r: &String| {
        unboxed(r)
            .trim_start_matches(shape.markers)
            .trim_start()
            .starts_with(marks)
    };
    if !keyed && !rows.iter().any(boxed) {
        return None;
    }
    let rows = &rows[..foot.unwrap_or(rows.len())];
    let cursor = rows.iter().rposition(|r| marked(r, shape.markers))?;
    let col = indent(&rows[cursor], shape.markers);
    let within = |r: &String| !unboxed(r).is_empty() && indent(r, shape.markers) >= col;
    let first = rows[..cursor]
        .iter()
        .rposition(|r| !within(r))
        .map_or(0, |i| i + 1);
    let last = rows[cursor..]
        .iter()
        .position(|r| !within(r))
        .map_or(rows.len(), |i| cursor + i);
    let title = box_title(&lines[start]);
    let steps = shape.steps.is_some_and(|words| title.contains(words));
    let mut out = ScreenPrompt {
        steps,
        walk: true,
        ..ScreenPrompt::default()
    };
    for (at, row) in rows.iter().enumerate().take(last).skip(first) {
        let text = unboxed(row).trim_start_matches(shape.markers).trim_start();
        if indent(row, shape.markers) > col {
            if let Some(choice) = out.choices.last_mut() {
                choice.detail = format!("{} {text}", choice.detail).trim().to_string();
            }
            continue;
        }
        if at == cursor {
            out.cursor = Some(out.choices.len());
        }
        let (checked, text) = ticked(text);
        // `Other: type your own`, or what was typed there.
        let (label, said) = match text.split_once(':') {
            Some((label, said)) if shape.typed.is_some_and(|typed| typed(label)) => {
                (label, said.trim())
            }
            _ => (text, ""),
        };
        out.choices.push(PromptChoice {
            key: (out.choices.len() + 1).to_string(),
            label: label.to_string(),
            detail: if said == "type your own" { "" } else { said }.to_string(),
            checked,
            typed: label.len() < text.len(),
        });
    }
    let confirms = |r: &String| unboxed(r).trim_start_matches(shape.markers).trim() == "Submit";
    if out.choices.len() == 1 && confirms(&rows[cursor]) {
        // Every question answered: only the confirming row is left.
        out.choices.clear();
        out.action = Some("Submit".into());
    } else if !steps && out.choices.iter().any(|c| c.checked.is_some()) {
        out.action = rows[last..].iter().any(confirms).then(|| "Submit".into());
    }
    let mut above: Vec<&str> = rows[..first]
        .iter()
        .rev()
        .map(|r| unboxed(r))
        .filter(|r| !r.is_empty())
        .take(ABOUT_ROWS)
        .collect();
    out.question = above
        .first()
        .filter(|q| q.ends_with('?') && !out.choices.is_empty())
        .map(|q| q.to_string());
    above.push(title);
    above.reverse();
    out.about = above.join("\n").chars().take(ABOUT_CHARS).collect();
    out.editing = out
        .cursor
        .and_then(|at| out.choices.get(at))
        .is_some_and(|c| c.typed);
    Some(out)
}

/// Rows an agent keeps under a dialog: what it is doing, its input box and
/// its status line.
const ROWS_UNDER_DIALOG: usize = 10;

/// [`screen_prompt`] of a dialog whose options are numbered.
fn numbered_prompt(lines: &[String], shape: &DialogShape) -> Option<ScreenPrompt> {
    let tail = &lines[lines.len().saturating_sub(20)..];
    let mut best: Option<(usize, Run)> = None;
    let mut run = Run::default();
    for (i, line) in tail.iter().enumerate() {
        let on_cursor = marked(line, shape.markers);
        let text = unboxed(line).trim_start_matches(shape.markers).trim();
        let under = !run.choices.is_empty() && run.action.is_none() && !text.is_empty();
        let depth = indent(line, shape.markers);
        match numbered(line) {
            Some((n, ticked, label)) if n as usize == run.choices.len() + 1 || n == 1 => {
                if n == 1 {
                    if run.choices.len() >= 2 {
                        best = Some((i, std::mem::take(&mut run)));
                    }
                    run = Run {
                        start: i,
                        ..Run::default()
                    };
                }
                let (checked, rest) = match ticked {
                    Some(_) => (ticked, label.as_str()),
                    None => checkbox(&label),
                };
                let boxes = label.chars().count() - rest.chars().count();
                let dot = line.find(". ").map_or(0, |at| line[..at].chars().count());
                // A wrapped label goes on under it, or two columns past the
                // row's own start (Hermes); a list drawn `N. [ ] label` keeps
                // its confirming row between the two.
                let under_label = dot + 2 + boxes;
                run.col = if boxes > 0 {
                    under_label
                } else {
                    under_label.min(depth + 2)
                };
                if on_cursor {
                    run.cursor = Some(run.choices.len());
                }
                run.choices.push(PromptChoice {
                    key: n.to_string(),
                    label: rest.to_string(),
                    detail: String::new(),
                    checked,
                    typed: shape.typed.is_some_and(|typed| typed(rest)),
                });
            }
            // Under an option, indented to its label: the label's wrapped
            // rest or its description.
            None if under && depth >= run.col.max(5) => {
                let last = run.choices.last_mut().expect("a run has choices");
                if !last.detail.is_empty() {
                    last.detail.push(' ');
                }
                last.detail.push_str(text);
            }
            // Under a checkbox list, indented to its numbers: the row that
            // confirms it.
            None if under && depth >= 5 && run.choices.iter().any(|c| c.checked.is_some()) => {
                run.action = Some(text.to_string());
                if on_cursor {
                    run.cursor = Some(run.choices.len());
                }
            }
            _ => {
                if run.choices.len() >= 2 {
                    best = Some((i, std::mem::take(&mut run)));
                }
                run = Run::default();
            }
        }
    }
    if run.choices.len() >= 2 {
        best = Some((tail.len(), run));
    }
    let (end, mut run) = best?;
    // A titled rule (`╭─ Title ───╮`) is its title.
    let mut above: Vec<&str> = tail[..run.start]
        .iter()
        .rev()
        .map(|l| unboxed(l).trim_matches(|c| RULE_CHARS.contains(c) || c == ' '))
        .filter(|l| !l.is_empty())
        .take(ABOUT_ROWS)
        .collect();
    let question = shape
        .question_mark
        .and_then(|mark| marked_question(&above, mark))
        .or_else(|| {
            above
                .first()
                .filter(|l| l.ends_with('?'))
                .map(|l| l.to_string())
        });
    above.reverse();
    if run.action.is_none() && run.choices.iter().any(|c| c.checked.is_some()) {
        run.action = shape.enter_confirms.map(str::to_string);
    }
    let about: String = above.join("\n").chars().take(ABOUT_CHARS).collect();
    let footer = |words: Option<&str>| {
        words.is_some_and(|w| tail[end.min(tail.len())..].iter().any(|l| l.contains(w)))
    };
    (question.is_some() || run.cursor.is_some()).then_some(ScreenPrompt {
        question,
        about,
        cursor: run.cursor,
        action: run.action,
        steps: footer(shape.steps),
        editing: footer(shape.editing),
        walk: false,
        choices: run.choices,
    })
}

/// A call the desktop's Machines view makes on a paired clash, through the
/// backend that holds the peer's token. Only these exist: the webview names a
/// call, never a path, so it cannot reach a route the phone page could not.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(tag = "call", rename_all = "kebab-case")]
pub enum PeerCall {
    State,
    Screen {
        session: String,
    },
    /// The screen once it differs from `after` (its `screen_hash`), held up
    /// to `wait` seconds.
    Watch {
        session: String,
        after: String,
        wait: u64,
    },
    /// Type `text` into the session (needs the peer's `remote.control`).
    Input {
        session: String,
        text: String,
    },
    Keys {
        session: String,
        key: String,
    },
    Followup {
        session: String,
        text: String,
    },
    Stash {
        session: String,
    },
    Decision {
        project: String,
        slug: String,
        id: String,
        answer: String,
    },
}

/// One path segment, percent-encoded: ids come from another machine's
/// lists, so a `/` or `?` in one must stay inside its segment.
fn segment(raw: &str) -> String {
    let mut out = String::new();
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The HTTP request for a [`PeerCall`]: `(method, path, JSON body)`. Refuses
/// what the server would refuse anyway — an unknown key, an empty id, an
/// empty or oversized text — so nothing malformed leaves the machine.
pub fn peer_route(call: &PeerCall) -> Result<(&'static str, String, Option<String>), String> {
    let id = |s: &str| {
        if s.trim().is_empty() {
            Err("missing id".to_string())
        } else {
            Ok(segment(s))
        }
    };
    let text = |t: &str| {
        let t = t.trim();
        if t.is_empty() || t.chars().count() > 4000 {
            Err("the text must be 1 to 4000 characters".to_string())
        } else {
            Ok(t.to_string())
        }
    };
    let json = |v: serde_json::Value| Some(v.to_string());
    Ok(match call {
        PeerCall::State => ("GET", "/api/state".into(), None),
        PeerCall::Watch {
            session,
            after,
            wait,
        } => (
            "GET",
            format!(
                "/api/sessions/{}/screen?after={}&wait={}",
                id(session)?,
                segment(after),
                (*wait).min(MAX_WATCH_SECS)
            ),
            None,
        ),
        PeerCall::Input { session, text } => {
            if text.is_empty() || text.len() > MAX_INPUT_BYTES {
                return Err("typing is 1 byte to 16 KB at a time".to_string());
            }
            (
                "POST",
                format!("/api/sessions/{}/input", id(session)?),
                json(serde_json::json!({ "text": text })),
            )
        }
        PeerCall::Screen { session } => (
            "GET",
            format!("/api/sessions/{}/screen", id(session)?),
            None,
        ),
        PeerCall::Keys { session, key } => {
            if key_bytes(key).is_none() {
                return Err(format!("unknown key: {key}"));
            }
            (
                "POST",
                format!("/api/sessions/{}/keys", id(session)?),
                json(serde_json::json!({ "key": key })),
            )
        }
        PeerCall::Followup { session, text: t } => (
            "POST",
            format!("/api/sessions/{}/followup", id(session)?),
            json(serde_json::json!({ "text": text(t)? })),
        ),
        PeerCall::Stash { session } => (
            "POST",
            format!("/api/sessions/{}/stash", id(session)?),
            json(serde_json::json!({})),
        ),
        PeerCall::Decision {
            project,
            slug,
            id: d,
            answer,
        } => (
            "POST",
            format!(
                "/api/workflows/{}/{}/decisions/{}",
                id(project)?,
                id(slug)?,
                id(d)?
            ),
            json(serde_json::json!({ "answer": text(answer)? })),
        ),
    })
}

/// What a refused peer call means, for the person who clicked.
pub fn peer_call_error(status: u16) -> String {
    match status {
        401 => "That clash no longer accepts this pairing — pair it again.".into(),
        403 => "Actions are off on that clash: Settings → Remote access → Allow actions.".into(),
        404 => "That session or item is gone on that clash.".into(),
        400 => "That clash refused the request.".into(),
        502 => "That session isn't running on its clash (stashed or exited).".into(),
        s => format!("That clash answered HTTP {s}."),
    }
}

#[cfg(test)]
mod device_tests {
    use super::*;

    #[test]
    fn each_device_has_its_own_token_and_can_be_unlinked_alone() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let devices = add_device(
            &add_device(&[], "1", "iPhone", &a, 10),
            "2",
            "iPhone",
            &b,
            20,
        );
        assert_eq!(devices[1].name, "iPhone (2)", "names stay apart");
        assert_eq!(find_device(&devices, &b), Some(1));
        assert_eq!(find_device(&devices, &"c".repeat(64)), None);
        assert_eq!(find_device(&devices, ""), None);
        let left = remove_device(&devices, "1");
        assert_eq!(
            find_device(&left, &a),
            None,
            "an unlinked token no longer works"
        );
        assert_eq!(
            find_device(&left, &b),
            Some(0),
            "the other device still does"
        );
        let renamed = rename_device(&left, "2", "  Work phone ").unwrap();
        assert_eq!(renamed[0].name, "Work phone");
        assert!(rename_device(&left, "2", "  ").is_none());
        assert!(rename_device(&left, "nope", "x").is_none());
    }

    #[test]
    fn a_screen_fingerprint_moves_with_its_cells_and_its_cursor() {
        let a = screen_hash("abc", (1, 2), false);
        assert_eq!(a, screen_hash("abc", (1, 2), false));
        assert_ne!(a, screen_hash("abd", (1, 2), false));
        assert_ne!(a, screen_hash("abc", (1, 3), false));
        assert_ne!(a, screen_hash("abc", (1, 2), true));
    }

    #[test]
    fn a_state_fingerprint_ignores_the_clock() {
        let a = serde_json::json!({ "status": { "now": 1 }, "sessions": [{ "id": "a" }] });
        let b = serde_json::json!({ "status": { "now": 2 }, "sessions": [{ "id": "a" }] });
        let c = serde_json::json!({ "status": { "now": 2 }, "sessions": [{ "id": "b" }] });
        assert_eq!(state_hash(&a), state_hash(&b));
        assert_ne!(state_hash(&b), state_hash(&c));
        assert_eq!(state_hash(&a).len(), 16);
    }

    #[test]
    fn a_message_is_sent_as_a_paste_then_enter() {
        assert_eq!(typed_input("ls", false), Some(b"ls".to_vec()));
        assert_eq!(typed_input("", false), None);
        assert_eq!(
            typed_input(" fix it\nplease ", true),
            Some(b"\x1b[200~fix it\nplease\x1b[201~\r".to_vec())
        );
        // An escape in the text never ends the paste early.
        assert_eq!(
            typed_input("a\x1b[201~b", true),
            Some(b"\x1b[200~a[201~b\x1b[201~\r".to_vec())
        );
        assert_eq!(typed_input("  \x07 ", true), None);
    }

    #[test]
    fn the_server_refreshes_only_for_a_watching_device() {
        // Nobody has called: never.
        assert!(!heartbeat_due(100_000, 0, 0, 2_500));
        // A device called a moment ago and the list is stale: now.
        assert!(heartbeat_due(100_000, 99_000, 97_000, 2_500));
        // Fresh enough: not yet.
        assert!(!heartbeat_due(100_000, 99_000, 98_000, 2_500));
        // The device went quiet: the desktop's own refresh is enough.
        assert!(!heartbeat_due(
            100_000,
            100_000 - DEVICE_ACTIVE_MS,
            0,
            2_500
        ));
    }

    #[test]
    fn a_team_card_carries_the_start_form_and_nothing_else() {
        use crate::application::teams::{Role, TeamPreset, TeamPrompt};
        let p = TeamPreset {
            id: "review".into(),
            about: "x".repeat(700),
            project: "/code/app".into(),
            roles: vec![
                Role {
                    name: "core".into(),
                    instructions: "secret instructions".into(),
                    ..Default::default()
                },
                Role {
                    name: "docs".into(),
                    ..Default::default()
                },
            ],
            prompts: vec![TeamPrompt {
                id: "p1".into(),
                label: String::new(),
                text: "Review the branch".into(),
            }],
            gate: [("core".to_string(), "cargo test".to_string())].into(),
            ..Default::default()
        };
        let card = team_card(&p);
        assert_eq!(card.name, "review", "an unnamed preset shows its id");
        assert_eq!(card.roles, ["core", "docs"]);
        assert_eq!(card.about.chars().count(), 600);
        assert_eq!(card.prompts[0].label, "p1");
        let json = serde_json::to_string(&card).unwrap();
        assert!(
            !json.contains("secret") && !json.contains("cargo test"),
            "{json}"
        );
    }

    #[test]
    fn a_team_start_is_checked_before_anything_runs() {
        let ok = team_start(Some(" p1 "), Some("  "), Some(" /code/app ")).unwrap();
        assert_eq!(
            ok,
            TeamStart {
                prompt_id: Some("p1".into()),
                text: None,
                cwd: Some("/code/app".into()),
            }
        );
        assert_eq!(
            team_start(None, Some("do it"), None)
                .unwrap()
                .text
                .as_deref(),
            Some("do it")
        );
        assert!(team_start(None, None, Some("code/app")).is_err());
        assert!(team_start(None, None, Some("~/code")).is_err());
        assert!(team_start(None, Some(&"x".repeat(MAX_TEAM_PROMPT + 1)), None).is_err());
        assert!(team_start(Some(&"p".repeat(101)), None, None).is_err());
    }

    #[test]
    fn a_history_query_names_how_many_rows() {
        assert_eq!(history_query("rows=2000"), 2000);
        assert_eq!(history_query("x=1&rows=7"), 7);
        assert_eq!(history_query(""), HISTORY_PAGE);
        assert_eq!(history_query("rows=lots"), HISTORY_PAGE);
        assert_eq!(history_query("rows=0"), 1);
    }

    #[test]
    fn a_watch_query_is_read_strictly() {
        assert_eq!(watch_query("after=0f1e&wait=3"), (Some("0f1e".into()), 3));
        assert_eq!(watch_query("after=0f1e"), (Some("0f1e".into()), 10));
        assert_eq!(
            watch_query("after=0f1e&wait=999"),
            (Some("0f1e".into()), MAX_WATCH_SECS)
        );
        // No hash: answer at once, whatever wait says.
        assert!(above_query("after=0f1e&above=1") && !above_query("above=yes"));
        assert_eq!(watch_query("wait=9"), (None, 0));
        assert_eq!(watch_query("after=not-hex&wait=9"), (None, 0));
        assert_eq!(watch_query(""), (None, 0));
    }

    #[test]
    fn a_watch_and_typing_map_to_their_routes() {
        let (m, p, _) = peer_route(&PeerCall::Watch {
            session: "s 1".into(),
            after: "ab".into(),
            wait: 99,
        })
        .unwrap();
        assert_eq!(
            (m, p.as_str()),
            ("GET", "/api/sessions/s%201/screen?after=ab&wait=15")
        );
        let (m, p, b) = peer_route(&PeerCall::Input {
            session: "s1".into(),
            text: "ls\r".into(),
        })
        .unwrap();
        assert_eq!((m, p.as_str()), ("POST", "/api/sessions/s1/input"));
        assert_eq!(b.unwrap(), r#"{"text":"ls\r"}"#);
        assert!(peer_route(&PeerCall::Input {
            session: "s1".into(),
            text: String::new()
        })
        .is_err());
        assert!(peer_route(&PeerCall::Input {
            session: "s1".into(),
            text: "x".repeat(MAX_INPUT_BYTES + 1)
        })
        .is_err());
        assert_eq!(key_bytes("left"), Some(&b"\x1b[D"[..]));
        assert!(key_bytes("rm -rf").is_none());
    }

    #[test]
    fn last_seen_is_written_at_most_once_a_minute() {
        let mut d = add_device(&[], "1", "p", &"a".repeat(64), 0);
        assert!(touch_device(&mut d, 0, "iPhone · Safari", 1_000));
        assert!(!touch_device(&mut d, 0, "iPhone · Safari", 30_000));
        assert!(touch_device(&mut d, 0, "iPhone · Safari", 61_001));
        assert_eq!(d[0].kind, "iPhone · Safari");
        assert!(!touch_device(&mut d, 7, "", 1));
    }

    #[test]
    fn a_device_says_what_it_is_from_its_browser() {
        let iphone = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1";
        assert_eq!(device_kind(iphone), "iPhone · Safari");
        let android = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Mobile Safari/537.36";
        assert_eq!(device_kind(android), "Android · Chrome");
        assert_eq!(device_kind("clash/1.186.0"), "clash");
        assert_eq!(device_kind(""), "");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn wheel_turns_are_reported_in_the_screens_own_encoding() {
        assert_eq!(
            wheel_bytes("sgr", -2, 9, 4).unwrap(),
            b"\x1b[<64;10;5M\x1b[<64;10;5M".to_vec()
        );
        assert_eq!(
            wheel_bytes("sgr", 1, 0, 0).unwrap(),
            b"\x1b[<65;1;1M".to_vec()
        );
        assert_eq!(
            wheel_bytes("x10", 1, 0, 0).unwrap(),
            vec![0x1b, b'[', b'M', 97, 33, 33]
        );
        assert_eq!(
            wheel_bytes("utf8", -1, 300, 0).unwrap(),
            "\x1b[M`\u{14d}!".as_bytes().to_vec()
        );
        // No mouse, no turn, or a flood: nothing past the cap.
        assert_eq!(wheel_bytes("", 3, 0, 0), None);
        assert_eq!(wheel_bytes("sgr", 0, 0, 0), None);
        assert_eq!(
            wheel_bytes("sgr", 1000, 0, 0).unwrap().len(),
            b"\x1b[<65;1;1M".len() * MAX_WHEEL_TURNS as usize
        );
    }

    #[test]
    fn a_peer_call_maps_to_the_phone_pages_routes_only() {
        use super::{peer_route, PeerCall};
        let r = |c: PeerCall| peer_route(&c);
        assert_eq!(
            r(PeerCall::State).unwrap(),
            ("GET", "/api/state".into(), None)
        );
        let (m, p, b) = r(PeerCall::Keys {
            session: "s1".into(),
            key: "enter".into(),
        })
        .unwrap();
        assert_eq!((m, p.as_str()), ("POST", "/api/sessions/s1/keys"));
        assert_eq!(b.unwrap(), r#"{"key":"enter"}"#);
        // A raw byte sequence is not a key.
        assert!(r(PeerCall::Keys {
            session: "s1".into(),
            key: "rm -rf /\r".into()
        })
        .is_err());
        // Ids stay inside their segment.
        let (_, p, _) = r(PeerCall::Screen {
            session: "../x?y".into(),
        })
        .unwrap();
        assert_eq!(p, "/api/sessions/..%2Fx%3Fy/screen");
        let (_, p, b) = r(PeerCall::Decision {
            project: "web app".into(),
            slug: "fix".into(),
            id: "D1".into(),
            answer: " a) keep ".into(),
        })
        .unwrap();
        assert_eq!(p, "/api/workflows/web%20app/fix/decisions/D1");
        assert_eq!(b.unwrap(), r#"{"answer":"a) keep"}"#);
        assert!(r(PeerCall::Followup {
            session: "s1".into(),
            text: "  ".into()
        })
        .is_err());
        assert!(r(PeerCall::Stash { session: "".into() }).is_err());
        // The webview's JSON names the call.
        let c: PeerCall = serde_json::from_str(r#"{"call":"stash","session":"s1"}"#).unwrap();
        assert_eq!(
            c,
            PeerCall::Stash {
                session: "s1".into()
            }
        );
    }

    use super::*;

    #[test]
    fn a_device_pairs_through_the_connection_that_runs() {
        let at = |s: &str| s.parse::<SocketAddr>().unwrap();
        let ifaces = [("utun4".to_string(), Ipv4Addr::new(100, 101, 102, 103))];
        let addr = |tunnel, url, public, listening| {
            device_address(tunnel, url, public, &at(listening), &ifaces, "mac")
        };
        let ts = "https://mac.tailnet.ts.net";
        // A tunnel chosen: its address once up, never the public_url of another route.
        assert_eq!(
            addr(
                "tailscale",
                Some(ts),
                "https://clash.example.com",
                "127.0.0.1:7878"
            )
            .unwrap(),
            "https://mac.tailnet.ts.net/remote/"
        );
        let down = addr(
            "tailscale",
            None,
            "https://clash.example.com",
            "127.0.0.1:7878",
        )
        .unwrap_err();
        assert!(down.contains("Tailscale tunnel is not up yet"), "{down}");
        assert!(addr("ssh", None, "https://clash.example.com", "127.0.0.1:7878").is_err());
        // No tunnel: your own proxy, else the address it listens on.
        assert_eq!(
            addr("", None, "https://clash.example.com", "127.0.0.1:7878").unwrap(),
            "https://clash.example.com/remote/"
        );
        assert_eq!(
            addr("", None, "", "100.101.102.103:7878").unwrap(),
            "http://100.101.102.103:7878/remote/"
        );
        assert!(addr("", None, "", "127.0.0.1:7878")
            .unwrap_err()
            .contains("this computer only"));
    }
    #[test]
    fn a_push_endpoint_belongs_to_one_device() {
        let sub = |e: &str| crate::application::web_push::Subscription {
            endpoint: e.into(),
            ..Default::default()
        };
        let list = add_device(
            &add_device(&[], "a", "Phone", "t1", 1),
            "b",
            "Phone",
            "t2",
            2,
        );
        let list = set_push(&list, "a", Some(sub("https://web.push.apple.com/1"))).unwrap();
        let list = set_push(&list, "b", Some(sub("https://web.push.apple.com/1"))).unwrap();
        assert!(
            list[0].push.is_none(),
            "the old device lets go of the endpoint"
        );
        assert_eq!(
            list[1].push.as_ref().unwrap().endpoint,
            "https://web.push.apple.com/1"
        );
        let list = set_push(&list, "b", None).unwrap();
        assert!(list.iter().all(|d| d.push.is_none()));
        assert!(set_push(&list, "nobody", None).is_none());
    }

    #[test]
    fn an_image_query_names_one_picture_by_its_shape() {
        assert_eq!(
            image_query("image=u-1%3A2&agent=agent-a1").unwrap(),
            ImageQuery {
                image: "u-1:2".into(),
                agent: Some("agent-a1".into()),
            }
        );
        assert_eq!(image_query("image=u-1:0").unwrap().agent, None);
        for bad in [
            "",
            "agent=a1",
            "image=../x:0",
            "image=u-1",
            "image=u-1:0&agent=../x",
        ] {
            assert!(image_query(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_turns_query_is_bounded_and_names_only_plain_ids() {
        let q = turns_query("").unwrap();
        assert_eq!((q.count, q.stamp, q.agent), (DEFAULT_TURNS, None, None));
        assert_eq!(turns_query("count=5").unwrap().count, 5);
        assert_eq!(turns_query("count=0").unwrap().count, 1);
        assert_eq!(turns_query("count=99999").unwrap().count, MAX_TURNS);
        assert!(turns_query("count=many").is_err());
        assert_eq!(
            turns_query("stamp=123:456&agent=agent-a1_b2.c").unwrap(),
            TurnsQuery {
                count: DEFAULT_TURNS,
                stamp: Some("123:456".into()),
                agent: Some("agent-a1_b2.c".into()),
                wait_ms: 0,
            }
        );
        assert_eq!(turns_query("stamp=1:2&wait=2500").unwrap().wait_ms, 2500);
        assert_eq!(
            turns_query("wait=999999").unwrap().wait_ms,
            MAX_TURNS_WAIT_MS
        );
        assert!(turns_query("wait=soon").is_err());
        assert_eq!(
            turns_query("stamp=9%3A1").unwrap().stamp.as_deref(),
            Some("9:1"),
            "as the page sends it"
        );
        // Not a stamp this clash made: a full read, not an error.
        assert_eq!(turns_query("stamp=a/b").unwrap().stamp, None);
        assert_eq!(
            turns_query(&format!("stamp={}", "1".repeat(129)))
                .unwrap()
                .stamp,
            None
        );
        for agent in ["..", "a..b", ".hidden", "a/b", "a%2fb", "a b"] {
            assert!(turns_query(&format!("agent={agent}")).is_err(), "{agent}");
        }
        assert!(turns_query(&format!("agent={}", "a".repeat(129))).is_err());
    }
    use crate::domain::workflow::{WorkflowPr, WorkflowStatus};

    #[test]
    fn bind_choices_offer_loopback_tailscale_then_the_wifi_only() {
        let ip = |s: &str| s.parse::<Ipv4Addr>().unwrap();
        let ifaces = [
            ("lo0".to_string(), ip("127.0.0.1")),
            ("en0".to_string(), ip("10.33.59.96")),
            ("bridge100".to_string(), ip("192.168.139.3")),
            ("utun4".to_string(), ip("249.24.160.41")),
            ("utun7".to_string(), ip("100.101.102.103")),
            ("en1".to_string(), ip("203.0.113.9")),
            ("en0".to_string(), ip("10.33.59.96")),
        ];
        let got: Vec<_> = bind_choices(&ifaces, 7878)
            .into_iter()
            .map(|c| (c.bind, c.reach))
            .collect();
        assert_eq!(
            got,
            [
                ("127.0.0.1:7878".to_string(), "this-machine"),
                ("100.101.102.103:7878".to_string(), "tailnet"),
                ("10.33.59.96:7878".to_string(), "lan"),
            ]
        );
        // Linux: Wi-Fi is wl…, wired eth…/en…; Docker, libvirt and veth stay out.
        let linux = [
            ("lo".to_string(), ip("127.0.0.1")),
            ("docker0".to_string(), ip("172.17.0.1")),
            ("virbr0".to_string(), ip("192.168.122.1")),
            ("veth1a2b".to_string(), ip("10.9.0.2")),
            ("tailscale0".to_string(), ip("100.70.1.2")),
            ("wlp2s0".to_string(), ip("192.168.1.20")),
            ("eth0".to_string(), ip("10.0.0.5")),
        ];
        let got: Vec<_> = bind_choices(&linux, 7878)
            .into_iter()
            .map(|c| c.bind)
            .collect();
        assert_eq!(
            got,
            [
                "127.0.0.1:7878",
                "100.70.1.2:7878",
                "192.168.1.20:7878",
                "10.0.0.5:7878"
            ]
        );
        // 100.128.x is outside the tailnet range (100.64.0.0/10).
        assert_eq!(
            bind_choices(&[("utun1".into(), ip("100.128.0.1"))], 1).len(),
            1
        );
    }

    #[test]
    fn tokens_are_64_hex_chars_and_compare_exactly() {
        let t = encode_token(&[0xab; TOKEN_BYTES]);
        assert_eq!(t.len(), 64);
        assert!(valid_token(&t));
        assert!(!valid_token(&t[..63]));
        assert!(!valid_token(&format!("{}g", &t[..63])));
        assert!(!valid_token(""));
        assert!(token_matches(&t, &t));
        assert!(!token_matches(&t, &t[..63]));
        assert!(!token_matches(&t, &format!("{t}0")));
        assert!(!token_matches(&t, &encode_token(&[0xac; TOKEN_BYTES])));
        assert!(!token_matches(&t, ""));
        // No token configured lets nobody in, not everybody.
        assert!(!token_matches("", ""));
    }

    #[test]
    fn the_bearer_scheme_is_case_insensitive_and_needs_a_token() {
        assert_eq!(bearer(Some("Bearer abc")), Some("abc"));
        assert_eq!(bearer(Some("bearer  abc ")), Some("abc"));
        assert_eq!(bearer(Some("Basic abc")), None);
        assert_eq!(bearer(Some("Bearer ")), None);
        assert_eq!(bearer(Some("abc")), None);
        assert_eq!(bearer(None), None);
    }

    #[test]
    fn a_public_url_becomes_the_pages_address_and_nothing_else() {
        let ok = |raw: &str| public_page_url(raw).unwrap();
        assert_eq!(ok(""), None);
        assert_eq!(ok("  "), None);
        assert_eq!(
            ok("https://mac.tail1234.ts.net").as_deref(),
            Some("https://mac.tail1234.ts.net/remote/")
        );
        assert_eq!(
            ok("https://abc.ngrok.app/").as_deref(),
            Some("https://abc.ngrok.app/remote/")
        );
        assert_eq!(
            ok("https://abc.ngrok.app/remote/").as_deref(),
            Some("https://abc.ngrok.app/remote/")
        );
        assert_eq!(
            ok("https://proxy.example/clash").as_deref(),
            Some("https://proxy.example/clash/remote/")
        );
        assert_eq!(
            ok("http://mac.local:7878/").as_deref(),
            Some("http://mac.local:7878/remote/")
        );
        for bad in [
            "abc.ngrok.app",
            "ftp://x",
            "https://",
            "https:///remote",
            "https://user:pw@host",
            "https://host/?token=1",
            "https://host/#token=1",
            "https://ho st",
            "javascript:alert(1)",
        ] {
            assert!(public_page_url(bad).is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn a_full_device_list_refuses_one_more() {
        assert!(room_to_pair(0, 5).is_ok());
        assert!(room_to_pair(4, 5).is_ok());
        let full = room_to_pair(5, 5).unwrap_err();
        assert!(full.starts_with("device-limit:"), "{full}");
        assert!(full.contains("5 paired devices"), "{full}");
        // Lowered under the list's size: still refused, nothing unlinked here.
        assert!(room_to_pair(7, 3).is_err());
        assert!(room_to_pair(1, 1).unwrap_err().contains("1 paired device "));
        // A zero limit (not reachable through the schema) still lets one pair.
        assert!(room_to_pair(0, 0).is_ok());
    }

    #[test]
    fn binds_parse_and_say_whether_a_phone_can_reach_them() {
        let addr = |b: &str| match parse_bind(b).unwrap() {
            Bind::Addr(a) => a,
            other => panic!("{b} → {other:?}"),
        };
        let lo = addr("127.0.0.1:7878");
        assert!(is_loopback(&lo));
        assert!(is_loopback(&addr("localhost:7878")));
        let ts = addr("100.64.1.2:7878");
        assert!(!is_loopback(&ts));
        assert!(parse_bind("7878").is_err());
        assert!(parse_bind("localhost:http").is_err());
        assert!(parse_bind(":80").is_err());
        assert!(parse_bind("a b:80").is_err());
        assert_eq!(
            parse_bind("mac.local:7878"),
            Ok(Bind::Host {
                host: "mac.local".into(),
                port: 7878
            })
        );
        assert_eq!(parse_bind("mac.local:7878").unwrap().port(), 7878);
        assert_eq!(page_url(&ts, &[], "mac"), "http://100.64.1.2:7878/remote/");
        let any = addr("0.0.0.0:9");
        assert_eq!(
            page_url(&any, &[], "mac.local"),
            "http://mac.local:9/remote/"
        );
        let ifaces = [
            ("en0".to_string(), Ipv4Addr::new(192, 168, 1, 5)),
            ("utun4".to_string(), Ipv4Addr::new(100, 70, 1, 2)),
        ];
        assert_eq!(page_url(&any, &ifaces, "m"), "http://100.70.1.2:9/remote/");
        assert_eq!(
            page_url(&any, &ifaces[..1], "m"),
            "http://192.168.1.5:9/remote/"
        );
        assert_eq!(
            page_url(&addr("[::1]:9"), &[], "m"),
            "http://[::1]:9/remote/"
        );
    }

    #[test]
    fn an_address_yields_its_origin_and_nothing_else() {
        assert_eq!(
            parse_origin("100.64.1.2:7878"),
            Some("http://100.64.1.2:7878".into())
        );
        assert_eq!(
            parse_origin(" http://mac.tail.ts.net:7878/remote/#x "),
            Some("http://mac.tail.ts.net:7878".into())
        );
        assert_eq!(parse_origin("https://h"), Some("https://h".into()));
        assert_eq!(parse_origin("ftp://h"), None);
        assert_eq!(parse_origin("http://u:p@h:1"), None);
        assert_eq!(parse_origin("http://h h"), None);
        assert_eq!(parse_origin(""), None);
    }

    #[test]
    fn a_pairing_code_works_once_within_its_window_and_locks_after_wrong_tries() {
        let w = open_pairing(1_234_567_890, 1_000);
        assert_eq!(w.code, "567890");
        assert_eq!(open_pairing(7, 0).code, "000007", "always six digits");
        // Typed with spaces or a dash it is the same code; it works once.
        let mut win = Some(w.clone());
        assert_eq!(try_code(&mut win, "567 890", 2_000), PairAttempt::Paired);
        assert_eq!(try_code(&mut win, "567890", 2_000), PairAttempt::Closed);
        // Five wrong codes close the window.
        let mut win = Some(w.clone());
        for left in (0..PAIR_ATTEMPTS).rev() {
            assert_eq!(
                try_code(&mut win, "000000", 2_000),
                PairAttempt::Wrong { left }
            );
        }
        assert_eq!(try_code(&mut win, "567890", 2_000), PairAttempt::Closed);
        // An expired window pairs nothing, even with the right code.
        let mut win = Some(w.clone());
        assert_eq!(
            try_code(&mut win, "567890", 1_000 + PAIR_WINDOW_MS + 1),
            PairAttempt::Closed
        );
        assert!(win.is_none());
        // An empty or partial code is just wrong.
        let mut win = Some(w);
        assert_eq!(
            try_code(&mut win, "", 2_000),
            PairAttempt::Wrong {
                left: PAIR_ATTEMPTS - 1
            }
        );
        assert_eq!(
            try_code(&mut win, "56789", 2_000),
            PairAttempt::Wrong {
                left: PAIR_ATTEMPTS - 2
            }
        );
    }

    #[test]
    fn a_peer_is_one_per_origin_and_a_repair_keeps_its_name() {
        let a = add_peer(&[], "http://h:1", "t1", None);
        assert_eq!(a[0].name, "h:1");
        let b = add_peer(&a, "http://h:1", "t2", Some("Studio Mac"));
        let c = add_peer(&b, "http://h:1", "t3", None);
        assert_eq!(c.len(), 1);
        assert_eq!(
            (c[0].name.as_str(), c[0].token.as_str()),
            ("Studio Mac", "t3")
        );
        assert_eq!(add_peer(&c, "http://g:1", "t", None).len(), 2);
    }

    fn session(status: SessionStatus, running: bool) -> Session {
        Session {
            status,
            is_running: running,
            ..Default::default()
        }
    }

    fn item(status: WorkflowStatus, alive: bool, unanswered: Option<u64>) -> WorkflowItem {
        let mut it = WorkflowItem {
            agent_alive: alive,
            ..Default::default()
        };
        it.meta.status = status;
        it.meta.pr = unanswered.map(|n| WorkflowPr {
            url: "https://github.com/o/r/pull/1".into(),
            unanswered_comments: Some(n),
            ..Default::default()
        });
        it
    }

    /// Mirrors attention.js's rows: one per session that wants you, one per
    /// item however many reasons it has.
    #[test]
    fn needs_you_counts_the_inbox_rows() {
        let sessions = vec![
            session(SessionStatus::Prompting, true),
            session(SessionStatus::Waiting, true),
            session(SessionStatus::Waiting, false), // over, not waiting
            session(SessionStatus::Errored, false),
            session(SessionStatus::Thinking, true),
        ];
        let items = vec![
            item(WorkflowStatus::PlanReview, true, None),
            item(WorkflowStatus::DiffReview, true, Some(2)), // one row, two reasons
            item(WorkflowStatus::Implementing, false, None), // agent gone
            item(WorkflowStatus::Implementing, true, Some(0)),
            item(WorkflowStatus::PrReady, true, Some(1)),
        ];
        assert_eq!(needs_you(&sessions, &items, 0), 3 + 4);
        let st = instance_status(
            InstanceFacts {
                hostname: "mac",
                version: "1.0.0",
                pid: 7,
                started_at: 1,
                now: 2,
            },
            &sessions,
            &items,
        );
        assert_eq!(st.app, "clash");
        assert_eq!(st.sessions_running, 3);
        assert_eq!(st.needs_you, 7);
    }

    /// The cases attention.js leaves out, and the ones it adds.
    #[test]
    fn needs_you_follows_the_inbox_rule() {
        use crate::domain::workflow::{DecisionRecord, DecisionStatus, RunBatch};
        let keeper = Session {
            keeper: Some("ci".into()),
            ..session(SessionStatus::Waiting, true)
        };
        let analyst = Session {
            started_by: Some(crate::application::insights::STARTED_BY.into()),
            ..session(SessionStatus::Waiting, true)
        };
        assert_eq!(needs_you(&[keeper.clone(), analyst], &[], 0), 0);
        let limited = Session {
            limit: Some(crate::domain::entities::UsageLimit {
                message: "resets at 3pm".into(),
                resets_at: 10,
                ..Default::default()
            }),
            ..keeper
        };
        assert_eq!(needs_you(std::slice::from_ref(&limited), &[], 5), 1);
        assert_eq!(needs_you(&[limited], &[], 50), 0, "the limit has reset");

        let none = |it: WorkflowItem| needs_you(&[], &[it], 0);
        let mut resumable = item(WorkflowStatus::Implementing, false, None);
        resumable.agent_resumable = true;
        assert_eq!(none(resumable), 0);
        assert_eq!(none(item(WorkflowStatus::Done, false, Some(3))), 0);
        let mut checking = item(WorkflowStatus::DiffReview, true, None);
        checking.run = Some(RunBatch::default());
        assert_eq!(none(checking), 0);
        assert_eq!(none(item(WorkflowStatus::ChangesRequested, true, None)), 1);
        let mut red = item(WorkflowStatus::Implementing, true, Some(0));
        red.meta.pr.as_mut().unwrap().health.checks = "fail".into();
        assert_eq!(none(red), 1);
        let mut asks = item(WorkflowStatus::PrReady, true, None);
        asks.decisions = vec![DecisionRecord {
            status: DecisionStatus::Open,
            ..Default::default()
        }];
        assert_eq!(none(asks), 1);
    }

    #[test]
    fn only_named_keys_can_be_sent() {
        assert_eq!(key_bytes("1"), Some(&b"1"[..]));
        assert_eq!(key_bytes("enter"), Some(&b"\r"[..]));
        assert_eq!(key_bytes("esc"), Some(&b"\x1b"[..]));
        assert_eq!(key_bytes("ctrl-c"), Some(&b"\x03"[..]));
        // ⌃D and ⌃L are named keys of the typing key bar; ⌃Z is not.
        assert_eq!(key_bytes("ctrl-d"), Some(&b"\x04"[..]));
        for nope in ["0", "10", "a", "rm -rf /", "\x1b", "", "ctrl-z"] {
            assert_eq!(key_bytes(nope), None, "{nope:?}");
        }
    }

    const MARKERS: &[char] = &['❯'];

    fn lines(s: &str) -> Vec<String> {
        s.lines().map(str::to_string).collect()
    }

    #[test]
    fn a_permission_dialog_reads_as_its_options_and_question() {
        let screen = lines(
            "some earlier output\n\
             ╭──────────────────────────────────────────╮\n\
             │ Bash command                             │\n\
             │   cargo test --workspace                 │\n\
             │ Do you want to proceed?                  │\n\
             │ ❯ 1. Yes                                 │\n\
             │   2. Yes, and don't ask again for cargo  │\n\
             │   3. No, and tell Claude what to do (esc)│\n\
             ╰──────────────────────────────────────────╯",
        );
        let p = screen_prompt(&screen, &DialogShape::of(MARKERS)).unwrap();
        assert_eq!(p.question.as_deref(), Some("Do you want to proceed?"));
        let keys: Vec<_> = p.choices.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, ["1", "2", "3"]);
        assert_eq!(p.choices[0].label, "Yes");
        assert_eq!(p.choices[2].label, "No, and tell Claude what to do (esc)");
    }

    /// OMP's dialogs: options without numbers, in a titled box.
    fn listed(rows: &str) -> Option<ScreenPrompt> {
        use crate::application::agent_console::console;
        let shape = console(crate::domain::entities::AgentKind::Omp).dialog();
        screen_prompt(&lines(rows), &shape)
    }

    const UNDER: &str = "\n\n  ⎋ Asking\n──────── ⏱ 13:48 ─\n❯\n────────\n ❓ 8s · host · x";

    #[test]
    fn a_list_without_numbers_reads_as_a_question_by_its_marks() {
        let rows = "╭─ Ask ────────╮\n│ Which fruits?   │\n│   ☑ Apple   │\n│ ❯ ☐ Pear   │\n│   ☑ Other: fig   │\n│\n│   Submit   │\n╰──────╯";
        let p = listed(&format!("{rows}{UNDER}")).unwrap();
        assert_eq!(p.question.as_deref(), Some("Which fruits?"));
        let read: Vec<_> = p
            .choices
            .iter()
            .map(|c| {
                (
                    c.key.as_str(),
                    c.label.as_str(),
                    c.detail.as_str(),
                    c.checked,
                    c.typed,
                )
            })
            .collect();
        assert_eq!(
            read,
            [
                ("1", "Apple", "", Some(true), false),
                ("2", "Pear", "", Some(false), false),
                ("3", "Other", "fig", Some(true), true),
            ]
        );
        assert_eq!((p.cursor, p.action.as_deref()), (Some(1), Some("Submit")));
        assert!(p.walk && !p.steps && !p.editing);
        // The same box once answered marks no row: nothing is asked.
        assert_eq!(listed(&rows.replace('❯', " ")), None);
    }

    #[test]
    fn a_dialog_of_several_questions_shows_the_one_under_the_cursor() {
        let p = listed(&format!(
            "╭─ Ask · 1 of 2 answered ──╮\n│ ✓ Which color?\n│    Red   ✓ Blue\n│\n│ Which size?\n│   ○ Small\n│ ❯ ○ Other:  type your own\n│\n│   Submit\n╰────╯{UNDER}"
        ))
        .unwrap();
        assert_eq!(p.question.as_deref(), Some("Which size?"));
        assert_eq!(p.choices.len(), 2);
        assert_eq!(p.choices[0].checked, None, "a radio button answers at once");
        assert!(p.steps && p.editing && p.action.is_none());
        let done = listed(&format!(
            "╭─ Ask · 2 of 2 answered ──╮\n│ ✓ Which color?\n│    Red   ✓ Blue\n│\n│ ❯ Submit\n╰────╯{UNDER}"
        ))
        .unwrap();
        assert!(done.choices.is_empty() && done.question.is_none());
        assert_eq!(done.action.as_deref(), Some("Submit"));
        assert!(done.about.contains("✓ Which color?"));
    }

    #[test]
    fn a_permission_box_is_a_question_and_a_panel_is_not() {
        let p = listed(&format!(
            "╭─ Allow tool: bash ──╮\n│ Command: touch a\n│ ❯ Approve\n│   Approve bash for this session\n│   Deny\n├────┤\n│ ⏎ select · ⎋ deny\n╰────╯{UNDER}"
        ))
        .unwrap();
        assert_eq!(p.about, "Allow tool: bash\nCommand: touch a");
        assert_eq!(
            p.choices
                .iter()
                .map(|c| c.label.as_str())
                .collect::<Vec<_>>(),
            ["Approve", "Approve bash for this session", "Deny"]
        );
        for panel in [
            "╭─ Settings ──╮\n│ ❯ ☑ Theme\n├───┤\n│ ⏎ change · ⎋ to close\n╰───╯",
            "╭─ Models ─┬──╮\n│ ❯ All models │ x\n│ ⎋ close\n╰───╯",
            "╭─── Output ──╮\n│ ❯ ○ not a dialog\n╰───╯",
        ] {
            assert_eq!(listed(panel), None, "{panel}");
        }
    }

    #[test]
    fn numbered_prose_is_not_a_prompt() {
        // Not starting at 1, a single item, or a gap: none of these is a question.
        assert_eq!(
            screen_prompt(
                &lines("3. Run the tests\n4. Ship it"),
                &DialogShape::of(MARKERS)
            ),
            None
        );
        assert_eq!(
            screen_prompt(&lines("1. Only one"), &DialogShape::of(MARKERS)),
            None
        );
        assert_eq!(
            screen_prompt(&lines("1. a\n3. c"), &DialogShape::of(MARKERS)),
            None
        );
        assert_eq!(screen_prompt(&[], &DialogShape::of(MARKERS)), None);
        // A list far up the screen is scrollback, not the prompt.
        let mut old = lines("1. first\n2. second");
        old.extend(std::iter::repeat_n(String::from("output"), 25));
        assert_eq!(screen_prompt(&old, &DialogShape::of(MARKERS)), None);
    }

    #[test]
    fn the_last_numbered_run_wins_and_no_question_is_invented() {
        let p = screen_prompt(
            &lines("1. old\n2. older\n\nPick one\n❯ 1. Red\n  2. Blue"),
            &DialogShape::of(MARKERS),
        )
        .unwrap();
        assert_eq!(p.choices[0].label, "Red");
        assert_eq!(p.question, None, "\"Pick one\" is no question");
    }

    /// Claude Code's question dialog: no box, each option with its
    /// description on the row below, and a row apart under a rule.
    #[test]
    fn a_question_with_described_options_reads_whole() {
        let screen: Vec<String> = [
            "────────────────────────",
            " ☐ Round mode",
            "",
            "How should this round run?",
            "",
            "❯ 1. Interactive",
            "     Section by section.",
            "  2. Autonomous",
            "     No further questions.",
            "  3. Type something.",
            "────────────────────────",
            "  4. Chat about this",
            "",
            "Enter to select · ↑/↓ to navigate · Esc to cancel",
        ]
        .iter()
        .map(|l| l.to_string())
        .collect();
        let p = screen_prompt(&screen, &DialogShape::of(&['❯'])).unwrap();
        assert_eq!(p.question.as_deref(), Some("How should this round run?"));
        let labels: Vec<&str> = p.choices.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["Interactive", "Autonomous", "Type something."]);
    }

    /// Screens captured from Claude Code's question dialog.
    fn claude_dialog(rows: &str) -> ScreenPrompt {
        use crate::application::agent_console::console;
        let shape = console(crate::domain::entities::AgentKind::Claude).dialog();
        screen_prompt(&lines(rows), &shape).unwrap()
    }

    /// Hermes' panels, as its own renderer draws them.
    const HERMES_CLARIFY: &str =
        "╭─ Hermes Agent needs your input ──────────────────────────────────╮
│ 1 question                                                       │
│ ▸ Pour cette re-review de hivetests#1081 et #1086 : interactive  │
│   ou autonome ?                                                  │
│   ❯ 1. Interactif — on trie les findings ensemble, et je         │
│       confirme avant de poster quoi que ce soit (Recommended)    │
│     2. Autonome — je décide seul et je poste le verdict sans     │
│       confirmation                                               │
│     3. Other (type your answer)                                  │
╰──────────────────────────────────────────────────────────────────╯";
    const HERMES_MULTI: &str = "╭─ Hermes Agent needs your input ────────────────╮
│ 1 question                                     │
│ ▸ Which fruits should I add?                   │
│     [x] 1. Apple                               │
│   ❯ [ ] 2. Banana                              │
│     [ ] 3. Cherry                              │
│     [ ] 4. Other (type your answer)            │
╰────────────────────────────────────────────────╯";
    const HERMES_APPROVAL: &str = "╭────────────────────────────────────────────────╮
│ ⚠️  Dangerous Command                           │
│                                                │
│ rm -rf build/                                  │
│                                                │
│ ❯ 1. Allow once                                │
│   2. Allow for this session                    │
│   3. Add to permanent allowlist                │
│   4. Deny                                      │
│                                                │
│ recursive delete                               │
╰────────────────────────────────────────────────╯";

    fn hermes_dialog(rows: &str) -> ScreenPrompt {
        use crate::application::agent_console::console;
        let shape = console(crate::domain::entities::AgentKind::Hermes).dialog();
        screen_prompt(&lines(rows), &shape).unwrap()
    }

    /// Its options wrap two columns past the row's start, short of the label.
    #[test]
    fn a_hermes_question_reads_its_wrapped_question_and_options() {
        let p = hermes_dialog(HERMES_CLARIFY);
        assert_eq!(
            p.question.as_deref(),
            Some("Pour cette re-review de hivetests#1081 et #1086 : interactive ou autonome ?")
        );
        let rows: Vec<_> = p
            .choices
            .iter()
            .map(|c| (c.key.as_str(), c.label.as_str(), c.detail.as_str(), c.typed))
            .collect();
        assert_eq!(
            rows,
            [
                (
                    "1",
                    "Interactif — on trie les findings ensemble, et je",
                    "confirme avant de poster quoi que ce soit (Recommended)",
                    false
                ),
                (
                    "2",
                    "Autonome — je décide seul et je poste le verdict sans",
                    "confirmation",
                    false
                ),
                ("3", "Other (type your answer)", "", true),
            ]
        );
        assert_eq!((p.cursor, p.action), (Some(0), None));
        assert!(p
            .about
            .starts_with("Hermes Agent needs your input\n1 question"));
        // Any agent's screen reader finds it too: the daemon's status does.
        assert!(screen_prompt(&lines(HERMES_CLARIFY), &DialogShape::of(MARKERS)).is_some());
    }

    #[test]
    fn a_hermes_multi_select_reads_its_ticks_before_the_numbers() {
        let p = hermes_dialog(HERMES_MULTI);
        assert_eq!(p.question.as_deref(), Some("Which fruits should I add?"));
        let rows: Vec<_> = p
            .choices
            .iter()
            .map(|c| (c.label.as_str(), c.checked, c.typed))
            .collect();
        assert_eq!(
            rows,
            [
                ("Apple", Some(true), false),
                ("Banana", Some(false), false),
                ("Cherry", Some(false), false),
                ("Other (type your answer)", Some(false), true),
            ]
        );
        // Enter confirms it from any row.
        assert_eq!((p.cursor, p.action.as_deref()), (Some(1), Some("Submit")));
    }

    #[test]
    fn a_hermes_approval_reads_its_command_and_options() {
        let p = hermes_dialog(HERMES_APPROVAL);
        let labels: Vec<&str> = p.choices.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Allow once",
                "Allow for this session",
                "Add to permanent allowlist",
                "Deny"
            ]
        );
        assert_eq!((p.question, p.cursor), (None, Some(0)));
        assert_eq!(p.about, "⚠️  Dangerous Command\nrm -rf build/");
    }

    #[test]
    fn a_hermes_other_row_is_known_in_its_languages() {
        let p = hermes_dialog(&HERMES_CLARIFY.replace(
            "Other (type your answer)      ",
            "Autre (saisissez votre réponse)",
        ));
        assert!(p.choices[2].typed);
        let p = hermes_dialog(
            &HERMES_CLARIFY.replace("Other (type your answer)", "Other: plum             "),
        );
        assert!(p.choices[2].typed);
        let p = hermes_dialog(
            &HERMES_CLARIFY.replace("Other (type your answer)", "Otherwise skip it       "),
        );
        assert!(!p.choices[2].typed);
    }

    #[test]
    fn a_tabbed_question_reads_its_descriptions_typed_option_and_steps() {
        let p = claude_dialog(
            "──────────────────────────\n  Ask  Colour   Fruits   Submit\n\n  Which colour do you prefer?\n  ❯ 1. Red\n       warm\n    2. Blue\n       cool\n    3. Type something else\n\n  ↑/↓ to navigate · ←/→ to switch · Enter to select · Esc to cancel",
        );
        assert_eq!(p.question.as_deref(), Some("Which colour do you prefer?"));
        let rows: Vec<_> = p
            .choices
            .iter()
            .map(|c| (c.label.as_str(), c.detail.as_str(), c.checked, c.typed))
            .collect();
        assert_eq!(
            rows,
            [
                ("Red", "warm", None, false),
                ("Blue", "cool", None, false),
                ("Type something else", "", None, true),
            ]
        );
        assert_eq!(
            (p.cursor, p.steps, p.editing, p.action),
            (Some(0), true, false, None)
        );
    }

    #[test]
    fn a_checkbox_question_reads_its_ticks_and_its_confirming_row() {
        let p = claude_dialog(
            "  Ask · Fruits\n\n  Which fruits do you like?\n    1. [✔] Apple\n           crisp\n    2. [ ] Pear\n           soft\n    3. [✔] Kiwi 3\n  ❯    Submit\n\n  ↑/↓ to navigate · Enter to confirm · Esc to cancel",
        );
        let rows: Vec<_> = p
            .choices
            .iter()
            .map(|c| (c.label.as_str(), c.detail.as_str(), c.checked))
            .collect();
        assert_eq!(
            rows,
            [
                ("Apple", "crisp", Some(true)),
                ("Pear", "soft", Some(false)),
                ("Kiwi 3", "", Some(true)),
            ]
        );
        assert_eq!(
            (p.action.as_deref(), p.cursor, p.steps),
            (Some("Submit"), Some(3), false)
        );
        // The cursor in the typed option: the footer says so.
        let p = claude_dialog(
            "  Which fruits do you like?\n    1. [ ] Apple\n  ❯ 2. [✔] Kiwi\n       Next\n\n  ↑/↓ to navigate · Enter to confirm · ctrl+g to edit in Vim · Esc to cancel",
        );
        assert_eq!(
            (p.cursor, p.editing, p.action.as_deref()),
            (Some(1), true, Some("Next"))
        );
    }

    /// The step that reviews a tabbed dialog's answers: no question line.
    #[test]
    fn the_review_step_reads_its_answers_as_what_it_is_about() {
        let p = claude_dialog(
            "  Ask  Colour ✔   Fruits ✔   Submit\n\n  Colour:  Blue\n  Fruits:  Apple, Plum\n\n  ❯ 1. Submit answers\n    2. Cancel\n\n  ↑/↓ to navigate · ←/→ to switch · Enter to select · Esc to cancel",
        );
        assert_eq!(p.question, None);
        assert!(p.about.contains("Colour:  Blue") && p.about.contains("Fruits:  Apple, Plum"));
        assert_eq!(p.choices[0].label, "Submit answers");
        assert!(p.steps);
    }

    #[test]
    fn hermes_approval_dialog_is_a_question() {
        let p = screen_prompt(
            &lines(
                "╭─ Dangerous command ─────────╮\n\
                 │ rm -rf build                 │\n\
                 │                              │\n\
                 │ ❯ 1. Allow once              │\n\
                 │   2. Allow for this session  │\n\
                 │   3. Always allow            │\n\
                 │   4. Deny                    │\n\
                 ╰──────────────────────────────╯",
            ),
            &DialogShape::of(MARKERS),
        )
        .unwrap();
        assert_eq!(p.choices.len(), 4);
    }

    #[test]
    fn an_answer_ending_in_a_numbered_list_is_not_a_question() {
        let answer = lines(
            "I found three places to change:\n\n1. the parser\n2. the renderer\n3. the tests\n\n╭──────────╮\n│ > │\n╰──────────╯",
        );
        assert_eq!(screen_prompt(&answer, &DialogShape::of(MARKERS)), None);
        // The list's lead-in is prose, not a question.
        assert_eq!(
            screen_prompt(&lines("Options:\n1. a\n2. b"), &DialogShape::of(MARKERS)),
            None
        );
    }

    #[test]
    fn a_dialog_is_a_question_by_its_marker_or_its_question_line() {
        let marked =
            screen_prompt(&lines("❯ 1. Allow\n  2. Deny"), &DialogShape::of(MARKERS)).unwrap();
        assert_eq!(marked.question, None);
        let asked = screen_prompt(
            &lines("Overwrite the file?\n1. Yes\n2. No"),
            &DialogShape::of(MARKERS),
        )
        .unwrap();
        assert_eq!(asked.question.as_deref(), Some("Overwrite the file?"));
        // Another agent's marker counts only for that agent.
        assert_eq!(
            screen_prompt(&lines("→ 1. Allow\n  2. Deny"), &DialogShape::of(MARKERS)),
            None
        );
        assert!(screen_prompt(&lines("→ 1. Allow\n  2. Deny"), &DialogShape::of(&['→'])).is_some());
    }

    #[test]
    fn a_wrapped_option_label_does_not_end_the_run() {
        let p = screen_prompt(&lines(
            "│ ❯ 1. Yes                 │\n│   2. Yes, and don't ask    │\n│      again for this tool   │\n│   3. No                    │",
        ), &DialogShape::of(MARKERS))
        .unwrap();
        assert_eq!(p.choices.len(), 3);
    }

    #[test]
    fn a_phone_fits_a_session_within_bounds() {
        assert_eq!(fit_size(47, 34), Some((47, 34)));
        assert_eq!(fit_size(29, 34), None, "too narrow for Claude Code's box");
        assert_eq!(fit_size(47, 7), None);
        assert_eq!(fit_size(301, 40), None);
    }
}
