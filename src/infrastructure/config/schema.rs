//! The config schema — one table that every other consumer reads.
//!
//! This is the single source of truth the plan's Decision 1 calls for. It
//! drives, with no duplication:
//!
//! - the **defaults** every layer falls back to (`Prop::default`),
//! - **validation** of a user's `config.toml` (`validate_table`),
//! - the **JSON Schema** export for editor completion (`json_schema`),
//! - the annotated **`--defaults`** dump (`defaults_toml`),
//! - the **GUI settings migration** (`Prop::gui_key` maps a blob key to a
//!   config path — see [`super::migrate`]),
//! - the **frontend hints** a generated settings UI needs (`term_option`,
//!   `refit`, `restart_required`) — without these, a schema-driven panel
//!   cannot reproduce the live-apply behaviour the hand-wired one has.
//!
//! Everything here is pure: no IO, no globals. Tests at the bottom pin the
//! invariants the rest of the system assumes (every prop has a doc string, a
//! default that satisfies its own constraints, and a unique path).

use serde_json::{json, Map as JsonMap, Value as Json};
use std::collections::BTreeMap;

/// Where a setting actually lives.
///
/// The plan's Decision 2: only 7 of the GUI's 28 settings are meaningful to
/// both frontends. The other 21 configure xterm (or the GUI chrome) and can
/// never be read by the TUI, so they stay in the GUI's own store. They still
/// get schema entries so one validator covers both and a generated settings
/// panel can render every row from one table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Lives in `config.toml`; both frontends read it.
    Shared,
    /// Lives in the GUI's `gui-state.json` settings blob; GUI-only.
    GuiLocal,
}

/// A property's type and its constraints. Constraints are part of the schema
/// so the range checks live in exactly one place (they used to be hand-written
/// per key in `applyWorkspacesData`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Bool,
    Int {
        min: i64,
        max: i64,
    },
    Float {
        min: f64,
        max: f64,
    },
    Str,
    /// A filesystem path. Serialized as a string; `""` means "unset, use the
    /// computed default" (the `Option<PathBuf>` fields).
    Path,
    Enum(&'static [&'static str]),
}

/// A property's default value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Val {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(&'static str),
}

impl Val {
    pub fn to_toml(self) -> toml::Value {
        match self {
            Val::Bool(b) => toml::Value::Boolean(b),
            Val::Int(i) => toml::Value::Integer(i),
            Val::Float(f) => toml::Value::Float(f),
            Val::Str(s) => toml::Value::String(s.to_string()),
        }
    }

    pub fn to_json(self) -> Json {
        match self {
            Val::Bool(b) => json!(b),
            Val::Int(i) => json!(i),
            Val::Float(f) => json!(f),
            Val::Str(s) => json!(s),
        }
    }
}

/// One configurable setting.
#[derive(Debug, Clone, Copy)]
pub struct Prop {
    /// Dotted path into the config document, e.g. `"sessions.refresh_secs"`.
    pub path: &'static str,
    /// The legacy `gui-state.json` settings-blob key this property came from,
    /// when it has one. Drives the one-shot migration and lets the GUI keep
    /// talking camelCase while the file is snake_case.
    pub gui_key: Option<&'static str>,
    pub kind: Kind,
    pub default: Val,
    /// One-line description. Shown in `--defaults`, the JSON Schema
    /// `description`, and (later) the generated settings row.
    pub doc: &'static str,
    pub scope: Scope,
    /// The xterm option this maps to, when the GUI can live-apply it.
    pub term_option: Option<&'static str>,
    /// Changing this alters cell metrics, so open terminals must be refit.
    /// The discriminator for the coalesced reload fan-out (plan Issue 14).
    pub refit: bool,
    /// Cannot be applied to already-running things; reported as "applies to
    /// new sessions" instead of silently doing nothing.
    pub restart_required: bool,
    /// May be overridden by a repo-local `.clash/config.toml`. Deliberately
    /// false for anything that affects how binaries are launched — a cloned
    /// repo must not be able to redirect `claude_bin`.
    pub project_allowed: bool,
}

impl Prop {
    const fn new(path: &'static str, kind: Kind, default: Val, doc: &'static str) -> Self {
        Self {
            path,
            gui_key: None,
            kind,
            default,
            doc,
            scope: Scope::Shared,
            term_option: None,
            refit: false,
            restart_required: false,
            project_allowed: false,
        }
    }
    const fn gui(mut self, key: &'static str) -> Self {
        self.gui_key = Some(key);
        self
    }
    const fn local(mut self) -> Self {
        self.scope = Scope::GuiLocal;
        self
    }
    const fn term(mut self, opt: &'static str) -> Self {
        self.term_option = Some(opt);
        self
    }
    const fn refit(mut self) -> Self {
        self.refit = true;
        self
    }
    const fn restart(mut self) -> Self {
        self.restart_required = true;
        self
    }
    const fn project(mut self) -> Self {
        self.project_allowed = true;
        self
    }

    /// The table this property lives in — its path minus the leaf
    /// (`trackers.jira` for `trackers.jira.site`, `""` for a root-level key).
    /// The TOML emitters write it as the `[header]`.
    pub fn section(&self) -> &'static str {
        match self.path.rsplit_once('.') {
            Some((section, _)) => section,
            None => "",
        }
    }

    /// The leaf key name.
    pub fn leaf(&self) -> &'static str {
        match self.path.rsplit_once('.') {
            Some((_, leaf)) => leaf,
            None => self.path,
        }
    }
}

/// Font weights xterm accepts — CSS keywords plus the numeric steps. Mirrors
/// the GUI's `FONT_WEIGHTS`, which is now validated against this list.
const FONT_WEIGHTS: &[&str] = &["300", "normal", "500", "600", "bold", "800"];

/// The built-in theme keys (the GUI's `THEMES` table).
///
/// Hardcoded because themes are code today. Phase 5 (user themes) moves
/// `THEMES` to data, at which point this becomes a dynamic list; until then an
/// unknown theme name is a *warning* that falls back to the default, never a
/// hard error, so a config written by a newer clash stays loadable.
const THEMES: &[&str] = &[
    "clash-dark",
    "clash-light",
    "solarized-dark",
    "solarized-light",
    "nord",
    "tokyo-night",
    "catppuccin-mocha",
    "catppuccin-latte",
    "gruvbox-dark",
    "dracula",
    "one-dark",
    "github-light",
    "aubergine",
    "ember",
    "forest",
    "deep-sea",
    "midnight",
    "dusk",
    "aurora",
    "nebula",
    "sunset",
    "glacier",
    "high-contrast-dark",
    "paper",
    "mint",
    "daybreak",
    "sorbet",
    "lavender",
    "seafoam",
    "blossom",
    "vaporwave",
    "cyberpunk",
    "mango",
    "bubblegum",
    "lava-lamp",
    "northern-lights",
    "blue-whale",
    "disco",
    "jellyfish",
    "synthwave",
    "campfire",
    "koi-pond",
    "stardust",
    "mirage",
    "sakura",
    "unicorn",
    "high-contrast-light",
];

/// The current config schema version. Bumped whenever a key moves or changes
/// meaning; [`super::migrate::migrate_document`] upgrades older documents in
/// place. v1 was the flat, un-namespaced file (5 keys, no sections); v2 kept
/// Jira under `[workflows]`, v3 moved it into `[trackers.jira]`; v4 gave Slack
/// and Discord their own `[chat.*]` tables and named every "who reaches it"
/// key `via`.
pub const SCHEMA_VERSION: i64 = 4;

/// Every configurable property, in the order `--defaults` emits them.
pub const PROPS: &[Prop] = &[
    // ── [general] ───────────────────────────────────────────────────
    Prop::new(
        "general.claude_bin",
        Kind::Str,
        Val::Str("claude"),
        "The `claude` binary to spawn sessions with — a name resolved on PATH, or an absolute path.",
    )
    .restart(),
    Prop::new(
        "general.omp_bin",
        Kind::Str,
        Val::Str("omp"),
        "The `omp` (oh-my-pi) binary to spawn OMP sessions with — a name resolved on PATH, or \
         an absolute path.",
    )
    .restart(),
    Prop::new(
        "general.hermes_bin",
        Kind::Str,
        Val::Str("hermes"),
        "The `hermes` (Hermes Agent) binary to spawn Hermes sessions with — a name resolved on \
         PATH, or an absolute path.",
    )
    .restart(),
    Prop::new(
        "general.default_agent",
        Kind::Enum(&["claude", "omp", "hermes"]),
        Val::Str("claude"),
        "Agent pre-selected when starting a new session: `claude` (Claude Code), `omp` \
         (oh-my-pi) or `hermes` (Hermes Agent). Every new-session dialog still lets you pick \
         another one.",
    ),
    Prop::new(
        "general.debounce_ms",
        Kind::Int { min: 10, max: 5000 },
        Val::Int(200),
        "Filesystem-watcher debounce in milliseconds. Higher means fewer, larger refresh batches.",
    )
    .restart(),
    Prop::new(
        "general.skills_update",
        Kind::Enum(&["ask", "all", "untouched", "keep"]),
        Val::Str("ask"),
        "What to do when a clash upgrade ships agent skills over ones you edited by hand: \
         `ask` shows a popup at startup; `all` overwrites your edits; `keep` (and its older \
         synonym `untouched`) keeps them. Skills you never edited are always refreshed, \
         missing ones always install, and retired ones are removed unless you edited them — \
         none of that asks.",
    ),
    Prop::new(
        "general.update_check",
        Kind::Bool,
        Val::Bool(true),
        "Look for a newer clash release in the background — at startup, and every 6 hours \
         while the GUI runs. A release found is announced (a toast, and the version in the \
         sidebar becomes an update button); nothing is installed until you ask.",
    ),
    // ── [paths] ─────────────────────────────────────────────────────
    Prop::new(
        "paths.claude_dir",
        Kind::Path,
        Val::Str(""),
        "Claude Code data directory. Empty means `~/.claude`.",
    )
    .project(),
    Prop::new(
        "paths.omp_dir",
        Kind::Path,
        Val::Str(""),
        "OMP (oh-my-pi) agent directory — where its sessions and skills live. Empty means \
         `~/.omp/agent`.",
    )
    .restart(),
    Prop::new(
        "paths.hermes_dir",
        Kind::Path,
        Val::Str(""),
        "Hermes Agent home — where its session store (`state.db`) and plugins live. Empty \
         means `$HERMES_HOME`, else `~/.hermes`.",
    )
    .restart(),
    Prop::new(
        "paths.scratch_dir",
        Kind::Path,
        Val::Str(""),
        "Where scratch notes live. Empty means `~/.clash/scratch`.",
    )
    .project(),
    Prop::new(
        "paths.workflows_dir",
        Kind::Path,
        Val::Str(""),
        "Where workflow items live. Empty means `~/.clash/workflows`.",
    )
    .project(),
    // ── [sessions] ──────────────────────────────────────────────────
    Prop::new(
        "sessions.default_cwd",
        Kind::Path,
        Val::Str(""),
        "Directory pre-filled when starting a new session. Empty means your home directory.",
    )
    .gui("defaultCwd"),
    Prop::new(
        "sessions.confirm_kill",
        Kind::Bool,
        Val::Bool(true),
        "Ask for confirmation before removing a session. Stashing never asks.",
    )
    .gui("confirmKill"),
    Prop::new(
        "sessions.show_external",
        Kind::Bool,
        Val::Bool(true),
        "Desktop app: show sessions started outside clash that no workspace holds, under \
         EXTERNAL and UNASSIGNED. One opened or moved into a workspace stays there.",
    )
    .gui("showExternal")
    .local(),
    Prop::new(
        "sessions.refresh_secs",
        Kind::Int { min: 1, max: 30 },
        Val::Int(2),
        "How often the GUI polls the session list, in seconds. The TUI refreshes on filesystem \
         events and keeps its own faster backstop poll.",
    )
    .gui("refreshSecs"),
    // ── [terminal] — shared ─────────────────────────────────────────
    Prop::new(
        "terminal.shell",
        Kind::Str,
        Val::Str(""),
        "Shell for in-app terminals. Empty means `$SHELL`.",
    )
    .gui("termShell"),
    Prop::new(
        "terminal.tui_terminal",
        Kind::Str,
        Val::Str(""),
        "Terminal emulator the TUI launcher uses. Empty means auto-detect.",
    )
    .gui("tuiTerminal"),
    // ── [notifications] ─────────────────────────────────────────────
    Prop::new(
        "notifications.enabled",
        Kind::Bool,
        Val::Bool(true),
        "Show desktop notifications when a session needs attention.",
    )
    .gui("notifications"),
    Prop::new(
        "notifications.title_attention",
        Kind::Bool,
        Val::Bool(true),
        "Show a count of sessions needing input in the window title, e.g. `clash (2!)`.",
    )
    .gui("titleAttention"),
    // ── [remote] ────────────────────────────────────────────────────
    Prop::new(
        "remote.enabled",
        Kind::Bool,
        Val::Bool(false),
        "Serve clash's phone page and its read-only API from the GUI, so a phone can see this \
         instance (connected, sessions, items waiting on you). Every API call needs the pairing \
         token. See docs/remote.md.",
    ),
    Prop::new(
        "remote.bind",
        Kind::Str,
        Val::Str("127.0.0.1:7878"),
        "Address the remote server listens on, `host:port`. The default is loopback only; set \
         your Tailscale address (`100.x.y.z:7878`) to reach it from your phone.",
    ),
    Prop::new(
        "remote.actions",
        Kind::Bool,
        Val::Bool(false),
        "Let a paired device act, not only look: watch a session's screen, answer its prompt \
         (named keys), queue a follow-up, start, resume, stash, reload and kill sessions, and \
         answer workflow decisions. Off keeps the remote API read-only. See docs/remote.md.",
    ),
    Prop::new(
        "remote.control",
        Kind::Bool,
        Val::Bool(false),
        "Let a paired device type into a session, as at the desktop's keyboard: any text and \
         key, not only the named keys. Needs `remote.actions`. A device's token then types \
         commands, so unlink any device you lose (Settings → Remote access → Paired devices).",
    ),
    Prop::new(
        "remote.push",
        Kind::Bool,
        Val::Bool(false),
        "Send notifications to the paired devices that turned them on: a session waiting for \
         your answer, an error, a turn of yours that ended — while this window is not in front. \
         Web Push, end-to-end encrypted; the page must be opened over https. See docs/remote.md.",
    ),
    Prop::new(
        "remote.helper",
        Kind::Bool,
        Val::Bool(false),
        "Keep a small helper running (a launch agent, macOS only) that answers at the page's \
         address while clash is closed, so a phone says \"closed\" rather than \"unreachable\" \
         and, with `remote.actions`, can start clash. See docs/remote.md.",
    ),
    Prop::new(
        "remote.max_devices",
        Kind::Int { min: 1, max: 50 },
        Val::Int(5),
        "How many devices may be paired at once. A full list refuses a new pairing until one \
         is unlinked; lowering it unlinks nothing.",
    ),
    Prop::new(
        "remote.public_url",
        Kind::Str,
        Val::Str(""),
        "The address devices reach this clash at when it is not `remote.bind`: \
         `https://host[/path]`, for a tunnel or reverse proxy in front of it (`tailscale \
         serve`, your own server with `remote.tunnel = \"ssh\"`). The pairing QR code and \
         address show it. Empty uses the bind address. See docs/remote.md.",
    ),
    Prop::new(
        "remote.tunnel",
        Kind::Enum(&["off", "ngrok", "ssh", "tailscale", "cloudflare"]),
        Val::Str("off"),
        "Reach this clash from anywhere, through a tunnel clash runs itself while the remote \
         server is on. `tailscale` runs `tailscale serve` (your tailnet only; with \
         `remote.tailscale_funnel`, public). `cloudflare` runs cloudflared: a quick tunnel, \
         or the named tunnel of `remote.cloudflare_token`, serving `remote.public_url`. \
         `ngrok` runs ngrok and pairs over its address (it wins over `remote.public_url`). \
         `ssh` runs `ssh -R` to your own server (`remote.ssh_host`), where a reverse proxy \
         serves `remote.public_url`. All but Tailscale without Funnel put the page on the \
         internet, behind the pairing code and device tokens. `off` runs no tunnel. See \
         docs/remote.md.",
    ),
    Prop::new(
        "remote.tailscale_funnel",
        Kind::Bool,
        Val::Bool(false),
        "With `remote.tunnel = \"tailscale\"`: Tailscale Funnel instead of Serve, which puts \
         the page on the public internet at the machine's Tailscale address. Off keeps it \
         to your tailnet.",
    ),
    Prop::new(
        "remote.tailscale_path",
        Kind::Str,
        Val::Str(""),
        "The tailscale CLI. Empty finds it on PATH, in /opt/homebrew/bin and /usr/local/bin, \
         then inside /Applications/Tailscale.app.",
    ),
    Prop::new(
        "remote.cloudflare_token",
        Kind::Str,
        Val::Str(""),
        "With `remote.tunnel = \"cloudflare\"`: the token of a tunnel made in Cloudflare's \
         dashboard (Zero Trust → Networks → Tunnels), handed to cloudflared as TUNNEL_TOKEN; \
         its public hostname goes in `remote.public_url`. Empty runs a quick tunnel, at a new \
         `*.trycloudflare.com` address every start. Stored in config.toml like the tracker \
         tokens.",
    ),
    Prop::new(
        "remote.cloudflare_path",
        Kind::Str,
        Val::Str(""),
        "The cloudflared binary. Empty finds it on PATH, then in /opt/homebrew/bin and \
         /usr/local/bin.",
    ),
    Prop::new(
        "remote.ngrok_domain",
        Kind::Str,
        Val::Str(""),
        "Override: a domain reserved on your ngrok account (`name.ngrok-free.app`). Empty \
         uses the address ngrok gives your account — on current accounts its static domain, \
         the same at every start.",
    ),
    Prop::new(
        "remote.ngrok_authtoken",
        Kind::Str,
        Val::Str(""),
        "Override: an ngrok authtoken for this clash, handed to ngrok in its environment. \
         Empty uses ngrok's own (ngrok.yml from `ngrok config add-authtoken`, or \
         `NGROK_AUTHTOKEN`). Stored in config.toml like the tracker tokens.",
    ),
    Prop::new(
        "remote.ngrok_path",
        Kind::Str,
        Val::Str(""),
        "The ngrok binary. Empty finds it on PATH, then in /opt/homebrew/bin and /usr/local/bin.",
    ),
    Prop::new(
        "remote.ssh_host",
        Kind::Str,
        Val::Str(""),
        "The server `remote.tunnel = \"ssh\"` connects to: an ssh destination (`user@host`) \
         or a `~/.ssh/config` alias. clash uses your ssh keys and config and stores none; \
         a server that wants a password gets one asked in a dialog, held in memory only. \
         Empty: the ssh tunnel cannot start.",
    ),
    Prop::new(
        "remote.ssh_remote_port",
        Kind::Int {
            min: 1024,
            max: 65535,
        },
        Val::Int(7878),
        "The port the ssh tunnel opens on the server's loopback (`127.0.0.1:<port>`), which \
         your reverse proxy forwards to.",
    ),
    Prop::new(
        "remote.ssh_setup",
        Kind::Enum(&["auto", "manual"]),
        Val::Str("auto"),
        "Who sets up the server side of the ssh tunnel. `auto` (Linux servers only): \"Set \
         up my server\" runs a script written for the server's distribution there over ssh \
         (Caddy in Docker, in `~/clash-tunnel/`, on ports 80/443 or free ones beside them). \
         `manual`: clash runs nothing on the server and shows the files and commands to copy.",
    ),
    Prop::new(
        "remote.ssh_email",
        Kind::Str,
        Val::Str(""),
        "Email for certificate notices, written into the server's Caddyfile by \"Set up my \
         server\" and sent to Let's Encrypt from there. Empty: no address is given and \
         expiry notices are not sent.",
    ),
    Prop::new(
        "remote.ssh_path",
        Kind::Str,
        Val::Str(""),
        "The ssh binary. Empty finds it on PATH, then in /usr/bin.",
    ),
    // ── [jev] ───────────────────────────────────────────────────────
    // TypeSafe's decision model in the workflows (application::jev). Off by
    // default: an enabled Jev sends item excerpts to the endpoint below.
    Prop::new(
        "jev.enabled",
        Kind::Bool,
        Val::Bool(false),
        "Ask Jev, TypeSafe's decision model, to help decide workflow steps: what comes next, \
         whether a review round is worth a change round, which option of an open decision to \
         take, and how risky a change is. Jev can hold an automatic step back but never starts \
         one. When on, each item's stage, plan, latest review round, hand-off and change \
         (excerpts, under 24 KB) are sent to the endpoint. See docs/workflows.md → Jev.",
    ),
    Prop::new(
        "jev.provider",
        Kind::Enum(&["openrouter", "custom"]),
        Val::Str("openrouter"),
        "Where Jev is reached. `openrouter`: OpenRouter's Decisions endpoint (an OpenRouter key; \
         no TypeSafe account). `custom`: any endpoint speaking the same API, at `jev.base_url`.",
    ),
    Prop::new(
        "jev.model",
        Kind::Str,
        Val::Str("typesafe/jev-1.14"),
        "Jev model id. Pinned rather than `~typesafe/jev-latest`: confidence thresholds are \
         per model, so a silent upgrade would move what `jev.threshold` means.",
    ),
    Prop::new(
        "jev.api_key",
        Kind::Str,
        Val::Str(""),
        "API key for the provider. Empty reads `OPENROUTER_API_KEY` (openrouter) or \
         `JEV_API_KEY` from the environment or the login shell, and with neither the request \
         goes out without a key. Stored in config.toml like the tracker tokens, \
         and never shown back in the GUI.",
    ),
    Prop::new(
        "jev.base_url",
        Kind::Str,
        Val::Str(""),
        "Full URL of the Decisions endpoint. Empty uses OpenRouter's \
         (`https://openrouter.ai/api/alpha/decisions`); required for `custom`.",
    ),
    Prop::new(
        "jev.threshold",
        Kind::Float { min: 0.5, max: 0.99 },
        Val::Float(0.9),
        "How sure Jev must be for its answer to count: a pick needs this probability, and a \
         veto needs the opposite answer at this level. Lower it (0.8) if Jev rarely speaks.",
    ),
    Prop::new(
        "jev.next_step",
        Kind::Bool,
        Val::Bool(true),
        "Jev suggests the next step of a parked item, below clash's own checks and the agents' \
         Next lines. Its suggestion never starts anything on autopilot.",
    ),
    Prop::new(
        "jev.apply_veto",
        Kind::Bool,
        Val::Bool(true),
        "Jev scores each review round: when it is confident the findings are not worth a change \
         round, a check run holds their automatic apply for you instead of starting an \
         executor. It never applies anything itself.",
    ),
    Prop::new(
        "jev.decisions",
        Kind::Bool,
        Val::Bool(true),
        "Jev suggests an option for each open decision; *Take Jev's picks* answers with them. \
         Nothing is answered without that click.",
    ),
    Prop::new(
        "jev.review_depth",
        Kind::Bool,
        Val::Bool(true),
        "Jev scores how risky a change is; a risky one makes the suggested code review a deep \
         one (a deep review it alone asked for never starts on autopilot).",
    ),
    // ── [keepers] ───────────────────────────────────────────────────
    // Sessions with a standing charter (docs/keepers.md). Off by default:
    // an enabled keeper starts agent turns nobody clicked for.
    Prop::new(
        "keepers.enabled",
        Kind::Bool,
        Val::Bool(false),
        "Run keepers: sessions with a charter that clash wakes on a schedule, on one of its own \
         signals (a hand-back, failing CI, new PR threads or decisions, an errored session) or \
         when you call them, and stashes again once idle. See docs/keepers.md.",
    ),
    Prop::new(
        "keepers.daily_calls",
        Kind::Int { min: 0, max: 500 },
        Val::Int(24),
        "How many calls a keeper's wakes get a day unless its own limit says otherwise; 0 is \
         no limit. Calls past it are recorded as skipped.",
    ),
    Prop::new(
        "keepers.sleep_after",
        Kind::Int { min: 0, max: 1440 },
        Val::Int(20),
        "Minutes an idle keeper, or a session it started, stays running before it is stashed, when \
         keepers.stash_when_done is off; its next call resumes the same conversation. 0 keeps \
         keepers running, whatever stash_when_done says.",
    ),
    Prop::new(
        "keepers.stash_when_done",
        Kind::Bool,
        Val::Bool(true),
        "Stash a keeper as soon as its run is over — a minute after it finished, with nothing \
         still running in it (no background shell, subagent or monitor), nothing left to \
         deliver and no terminal open on it — instead of after keepers.sleep_after idle \
         minutes. Its next call resumes the same conversation. The sessions it started are \
         stashed the same way once their job is done.",
    ),
    Prop::new(
        "keepers.keep_calls",
        Kind::Int { min: 50, max: 1000 },
        Val::Int(200),
        "Calls kept per keeper, with what each one did. Older ones are dropped, oldest first; \
         a call still waiting is never dropped.",
    ),
    Prop::new(
        "keepers.page_size",
        Kind::Int { min: 5, max: 100 },
        Val::Int(20),
        "Rows a keeper's page shows at a time in its calls and in the sessions it started; the \
         rest is one page further.",
    ),
    Prop::new(
        "keepers.webhooks",
        Kind::Bool,
        Val::Bool(false),
        "Accept keeper webhooks: a signed POST to /api/keepers/<id>/hook on the remote server \
         wakes a keeper that has a webhook wake. Off: that route refuses every request and the \
         editor offers no webhook wake. The sender must reach the remote server, so it needs \
         remote.enabled and a public address.",
    ),
    Prop::new(
        "keepers.workspace",
        Kind::Bool,
        Val::Bool(true),
        "Desktop app: keep keepers' sessions, and the sessions keepers start, in a workspace of \
         their own named Keepers (created when the first one appears). Off: such a session \
         joins whichever workspace you open it in.",
    ),
    // ── [insights] ──────────────────────────────────────────────────
    // docs/insights.md. Off by default: a run reads your transcripts and
    // starts an agent session.
    Prop::new(
        "insights.enabled",
        Kind::Bool,
        Val::Bool(false),
        "Insights: read how you worked over the last days, find what you repeat, and have an \
         agent suggest a keeper, a workflow item, a skill or an instruction that would do it for \
         you. Nothing is created without your click. See docs/insights.md.",
    ),
    Prop::new(
        "insights.days",
        Kind::Int { min: 3, max: 60 },
        Val::Int(14),
        "Days of conversations the miner reads.",
    ),
    Prop::new(
        "insights.every_days",
        Kind::Int { min: 0, max: 90 },
        Val::Int(7),
        "Start a run on its own every N days while the GUI runs; 0 runs only when asked.",
    ),
    Prop::new(
        "insights.daily_alert",
        Kind::Int {
            min: 0,
            max: 100_000,
        },
        Val::Int(0),
        "Tell me when a day's usage passes this many US dollars at list prices; 0 never does.",
    ),
    Prop::new(
        "insights.exclude",
        Kind::Str,
        Val::Str(""),
        "Comma-separated path prefixes whose conversations are never read (`~` allowed).",
    ),
    Prop::new(
        "insights.agent",
        Kind::Enum(&["claude", "omp", "hermes"]),
        Val::Str("claude"),
        "Agent CLI that runs the analyst.",
    ),
    Prop::new(
        "insights.model",
        Kind::Str,
        Val::Str(""),
        "Model the analyst runs on; empty uses the agent CLI's own default.",
    ),
    // ── [teams] ─────────────────────────────────────────────────────
    // clash teams (docs/teams.md). Off by default: every member is a full
    // session.
    Prop::new(
        "teams.enabled",
        Kind::Bool,
        Val::Bool(false),
        "Teams: a lead and one session per role, on Claude Code, OMP or Hermes, run by clash. \
         On, team presets and Start team appear, and keepers and workflow rounds may run as a \
         team; off, no team starts and running ones get no deliveries. See docs/teams.md.",
    ),
    // ── [workflows] ─────────────────────────────────────────────────
    Prop::new(
        "workflows.agent",
        Kind::Enum(&["ask", "claude", "omp", "hermes"]),
        Val::Str("ask"),
        "Agent CLI workflow sessions (plan, implement, reviews, explanations, shares) run on: \
         `claude`, `omp`, `hermes`, or `ask` to choose at every step. An item's ⚙ Settings tab can \
         override it.",
    ),
    Prop::new(
        "workflows.omp_model",
        Kind::Str,
        Val::Str(""),
        "Model OMP workflow sessions are launched with (`--model`, omp's fuzzy match). Empty \
         uses omp's own default model; Claude sessions use `workflows.lead_model`.",
    ),
    Prop::new(
        "workflows.hermes_model",
        Kind::Str,
        Val::Str(""),
        "Model Hermes workflow sessions are launched with (`--model`, e.g. \
         `anthropic/claude-opus-4.6`; `provider:model` such as `openrouter:anthropic/claude-…` \
         also passes `--provider`). Empty uses Hermes's own default model. Hermes subagents \
         always run on `delegation.model` from Hermes's `config.yaml`: Hermes has no \
         per-session override, and its delegation runs in its shared gateway.",
    ),
    Prop::new(
        "workflows.lead_model",
        Kind::Str,
        Val::Str("claude-opus-5-5"),
        "Model every Claude workflow session (plan, implement, reviews, explanations, shares) \
         runs on — the lead that plans, splits the work and verifies it. Empty uses Claude \
         Code's own default.",
    ),
    Prop::new(
        "workflows.delegation",
        Kind::Enum(&["subagents", "solo", "team"]),
        Val::Str("subagents"),
        "How workflow sessions split their work. `subagents` lets the lead fan \
         implementation, exploration and review passes out to parallel subagents — sized to \
         the round, so small work stays with the lead — and verify what they return; `solo` \
         does everything in the one session. `team` means `subagents`; teams are a \
         separate choice, made per item.",
    ),
    Prop::new(
        "workflows.assist",
        Kind::Enum(&["suggest", "autopilot", "off"]),
        Val::Str("suggest"),
        "How much a workflow item's next step is decided for you. `suggest` highlights the \
         recommended action with its reason; `autopilot` also starts it when it decides \
         nothing (a review round, applying a round that said apply) and always stops before \
         an approval; `off` keeps the plain action bar.",
    ),
    Prop::new(
        "workflows.auto_limit",
        Kind::Int { min: 1, max: 8 },
        Val::Int(2),
        "How many workflow items may have an agent working at once before clash stops \
         starting more on its own. Only items set to move on their own are started; the \
         ones you start yourself count toward the limit.",
    ),
    Prop::new(
        "workflows.explain_detail",
        Kind::Enum(&["overview", "critical", "full"]),
        Val::Str("critical"),
        "How much of an explanation a ◫ Explain round writes up front — the cost knob. \
         `overview` draws the overview only; `critical` also opens the parts it flags \
         critical; `full` opens every part. Everything deeper is a dive you start by \
         clicking a part. Each launch can override it.",
    ),
    Prop::new(
        "workflows.subagent_model",
        Kind::Str,
        Val::Str("claude-sonnet-5-5"),
        "Model a Claude Code lead's subagents run on under `subagents` delegation, forced through \
         `CLAUDE_CODE_SUBAGENT_MODEL` + `CLAUDE_CODE_SUBAGENT_MODEL_FORCE` (Claude Code's \
         built-in Explore agent keeps its own model). Empty lets them inherit the lead's \
         model. OMP sessions use `workflows.omp_subagent_model`.",
    ),
    Prop::new(
        "workflows.omp_subagent_model",
        Kind::Str,
        Val::Str(""),
        "Model an OMP lead's subagents run on under `subagents` delegation (omp's fuzzy match), \
         pinned through a per-run config overlay that sets omp's `task` model role. Empty \
         leaves omp's own task model. Claude Code sessions use `workflows.subagent_model`.",
    ),
    Prop::new(
        "workflows.review_sizing",
        Kind::Enum(&["auto", "off"]),
        Val::Str("auto"),
        "Size code reviews (verdict rounds included) by the change they read: a small change \
         (≤150 changed lines and ≤5 files, one PR) runs its lead on \
         `workflows.small_review_model`, a large one (≥800 lines or ≥25 files) its subagents \
         on `workflows.large_review_subagent_model`, anything else on the regular models. \
         The kickoff states the size either way. `off` measures nothing. Claude Code only: \
         OMP sessions keep their own models.",
    ),
    Prop::new(
        "workflows.small_review_model",
        Kind::Str,
        Val::Str("claude-sonnet-5-5"),
        "Lead model of a small sized review round (its subagents keep \
         `workflows.subagent_model`). Empty uses `workflows.lead_model`. Claude Code only — \
         OMP sessions ignore sizing.",
    ),
    Prop::new(
        "workflows.large_review_subagent_model",
        Kind::Str,
        Val::Str("claude-opus-5-5"),
        "Subagent model of a large sized review round (its lead keeps \
         `workflows.lead_model`). Empty uses `workflows.subagent_model`. Claude Code only — \
         OMP sessions ignore sizing.",
    ),
    Prop::new(
        "workflows.workspace_dir",
        Kind::Path,
        Val::Str(""),
        "The folder holding your repositories, where new workflow items live: their agents \
         start there and the ticket and plan decide which repositories change. Nothing is \
         created — it is a folder you already have, never a repository itself. Empty asks \
         when you create an item.",
    ),
    Prop::new(
        "workflows.pr_skill",
        Kind::Str,
        Val::Str("hivebrite-engineering:github-pr"),
        "Skill the workflow PR phase opens pull requests with. `none` disables it (the agent \
         follows the repo's own PR conventions with `gh`); the skill itself falls back to \
         conventions when it isn't installed in the session.",
    ),
    Prop::new(
        "workflows.forge",
        Kind::Enum(&["auto", "github", "none"]),
        Val::Str("auto"),
        "Code forge for workflow PR features. `auto` detects from the repo's origin remote \
         (unknown hosts count as GitHub, so GitHub Enterprise keeps working); `none` disables \
         change-request features for repos without a supported forge.",
    ),
    Prop::new(
        "workflows.pr_stacking",
        Kind::Bool,
        Val::Bool(false),
        "Treat a workflow item's PRs as a GitHub stack when each one's base branch is another's \
         head: chips show the order, PR actions default to the whole stack, and review rounds \
         read each layer against its parent. Off by default; an item can override it in its \
         ⚙ Settings tab. GitHub only.",
    ),
    Prop::new(
        "workflows.notify_webhook",
        Kind::Enum(&["off", "slack", "discord"]),
        Val::Str("off"),
        "Announce workflow items that park at a decision state (plan review, diff review, PR \
         draft) on that chat's webhook (`chat.slack.webhook` / `chat.discord.webhook`), \
         whatever its `via`: nobody is there to run a session. Only agent-driven transitions \
         post, never your own clicks. `off` announces nothing.",
    ),
    // ── [trackers] ──────────────────────────────────────────────────
    // Ticket systems: where the keys agents write link to, and where a share
    // posts. A key belongs to the tracker listing its prefix, else to the
    // primary — Jira and Linear keys share one shape, so nothing else can tell.
    Prop::new(
        "trackers.primary",
        Kind::Enum(&["jira", "linear", "none"]),
        Val::Str("jira"),
        "The tracker a ticket key belongs to when no tracker lists its prefix. Falls back to \
         the only configured tracker. `none` turns ticket linking off: agents mention keys \
         unlinked and never ask for a host.",
    ),
    Prop::new(
        "trackers.jira.site",
        Kind::Str,
        Val::Str(""),
        "Jira site (e.g. `yourorg.atlassian.net`): keys link to `<site>/browse/<KEY>`, and \
         the share dialog offers \"Post to Jira\". Empty means no Jira tracker.",
    ),
    Prop::new(
        "trackers.jira.prefixes",
        Kind::Str,
        Val::Str(""),
        "Ticket-key prefixes that belong to Jira (`PS, OPS`), when another tracker is \
         configured too. Keys with an unlisted prefix go to `trackers.primary`.",
    ),
    Prop::new(
        "trackers.jira.via",
        Kind::Enum(&["agent", "clash"]),
        Val::Str("agent"),
        "How Jira is reached, for everything that posts to it (a share, a keeper's reply). \
         `agent`: a session posts, with `trackers.jira.skill` when one is named, else the \
         Jira tools it has (an MCP server). `clash`: clash posts over HTTPS with the site, \
         `trackers.jira.email` and `trackers.jira.api_token`. A choice, never a fallback.",
    ),
    Prop::new(
        "trackers.jira.skill",
        Kind::Str,
        Val::Str(""),
        "Skill a session posts to Jira with (`via = agent`). Empty: the session's own Jira \
         tools; a named skill that is not installed falls back to them too.",
    ),
    Prop::new(
        "trackers.jira.email",
        Kind::Str,
        Val::Str(""),
        "Jira account email the API token belongs to (`via = clash`). Empty: clash cannot \
         post to Jira itself.",
    ),
    Prop::new(
        "trackers.jira.api_token",
        Kind::Str,
        Val::Str(""),
        "Jira API token (id.atlassian.com → Security → API tokens), for `via = clash`. \
         Stored in config.toml (0600), never shown again. Empty: clash cannot post to Jira \
         itself.",
    ),
    Prop::new(
        "trackers.linear.workspace",
        Kind::Str,
        Val::Str(""),
        "Linear workspace — its slug (`acme`) or any URL inside it: keys link to \
         `https://linear.app/<slug>/issue/<KEY>`, and the share dialog offers \"Post to \
         Linear\". Empty means no Linear tracker.",
    ),
    Prop::new(
        "trackers.linear.prefixes",
        Kind::Str,
        Val::Str(""),
        "Ticket-key prefixes (team keys) that belong to Linear (`ENG, WEB`), when another \
         tracker is configured too. Keys with an unlisted prefix go to `trackers.primary`.",
    ),
    Prop::new(
        "trackers.linear.via",
        Kind::Enum(&["agent", "clash"]),
        Val::Str("agent"),
        "How Linear is reached. `agent`: a session posts, with `trackers.linear.skill` or \
         the Linear tools it has. `clash`: clash posts through Linear's API with \
         `trackers.linear.api_key`. A choice, never a fallback.",
    ),
    Prop::new(
        "trackers.linear.skill",
        Kind::Str,
        Val::Str(""),
        "Skill a session posts to Linear with (`via = agent`). Empty: the session's own \
         Linear tools.",
    ),
    Prop::new(
        "trackers.linear.api_key",
        Kind::Str,
        Val::Str(""),
        "Linear personal API key (Settings → Security & access → Personal API keys), for \
         `via = clash`. Stored in config.toml (0600), never shown again. Empty: clash cannot \
         post to Linear itself.",
    ),
    // ── [chat] ──────────────────────────────────────────────────────
    // Slack and Discord, one table each, the trackers' shape: `via` says who
    // posts. Read by sharing, keepers and decision announcements alike.
    Prop::new(
        "chat.slack.via",
        Kind::Enum(&["agent", "clash"]),
        Val::Str("agent"),
        "How Slack is reached, for a share and a keeper's replies. `agent`: a session \
         posts, with `chat.slack.skill` or the Slack tools it has (an MCP server). `clash`: \
         clash posts to `chat.slack.webhook`. A choice, never a fallback.",
    ),
    Prop::new(
        "chat.slack.skill",
        Kind::Str,
        Val::Str(""),
        "Skill a session posts to Slack with (`via = agent`). Empty: the session's own \
         Slack tools.",
    ),
    Prop::new(
        "chat.slack.webhook",
        Kind::Str,
        Val::Str(""),
        "Slack incoming-webhook URL: where clash posts (`via = clash`) and where \
         `workflows.notify_webhook = slack` announces. Empty: clash cannot post to Slack \
         itself. Nothing is sent without a click or that opt-in.",
    ),
    Prop::new(
        "chat.discord.via",
        Kind::Enum(&["agent", "clash"]),
        Val::Str("agent"),
        "How Discord is reached, for a share. `agent`: a session posts, with \
         `chat.discord.skill` or the Discord tools it has. `clash`: clash posts to \
         `chat.discord.webhook`. A choice, never a fallback.",
    ),
    Prop::new(
        "chat.discord.skill",
        Kind::Str,
        Val::Str(""),
        "Skill a session posts to Discord with (`via = agent`). Empty: the session's own \
         Discord tools.",
    ),
    Prop::new(
        "chat.discord.webhook",
        Kind::Str,
        Val::Str(""),
        "Discord webhook URL: where clash posts (`via = clash`) and where \
         `workflows.notify_webhook = discord` announces. Empty: clash cannot post to \
         Discord itself. Nothing is sent without a click or that opt-in.",
    ),
    // ── [appearance] — GUI-local ────────────────────────────────────
    Prop::new(
        "appearance.theme",
        Kind::Enum(THEMES),
        Val::Str("clash-dark"),
        "Colour theme for the window chrome and the terminals.",
    )
    .gui("theme")
    .local(),
    Prop::new(
        "appearance.theme_follow",
        Kind::Bool,
        Val::Bool(false),
        "Follow the system's light and dark appearance: `appearance.theme_dark` while it is \
         dark, `appearance.theme_light` while it is light, instead of `appearance.theme`.",
    )
    .gui("themeFollow")
    .local(),
    Prop::new(
        "appearance.theme_dark",
        Kind::Enum(THEMES),
        Val::Str("clash-dark"),
        "The theme while the system is dark, with `appearance.theme_follow` on.",
    )
    .gui("themeDark")
    .local(),
    Prop::new(
        "appearance.theme_light",
        Kind::Enum(THEMES),
        Val::Str("clash-light"),
        "The theme while the system is light, with `appearance.theme_follow` on.",
    )
    .gui("themeLight")
    .local(),
    Prop::new(
        "appearance.backdrop_live",
        Kind::Bool,
        Val::Bool(true),
        "In an animated theme, the backdrop follows the agents: it drifts slowly while \
         nothing runs, speeds up as sessions work, and glows at the edges while one waits \
         for your approval.",
    )
    .gui("backdropLive")
    .local(),
    Prop::new(
        "appearance.layout",
        Kind::Enum(&["classic", "rail", "tabbed", "dock", "split", "topbar"]),
        Val::Str("classic"),
        "How the GUI's sidebar is arranged: `classic` (one column, collapsible sections), \
         `rail` (an icon rail and sessions on the left, one other view at a time on the \
         right — or views stacked in both sidebars, with `appearance.rail_stack`), `tabbed` (one column, a tab \
         strip switches views), `dock` (the views side by side under the terminals), `split` \
         (sessions on the left, the other views on the right) or `topbar` (one bar across \
         the top, views drop down under it).",
    )
    .gui("layout")
    .local(),
    Prop::new(
        "appearance.rail_stack",
        Kind::Bool,
        Val::Bool(false),
        "Rail layout only: both sidebars stack views (a rail icon adds or removes its view, \
         right-click or drag moves it to the other side) instead of showing one at a time.",
    )
    .gui("railStack")
    .local(),
    Prop::new(
        "appearance.workflow_view",
        Kind::Enum(&["workbench", "tabs"]),
        Val::Str("workbench"),
        "How a workflow item's tab is laid out in the GUI: `workbench` (a grouped outline \
         beside the content, the next step on top of it) or `tabs` (one row of tabs above the \
         content, the actions below it).",
    )
    .gui("workflowView")
    .local(),
    // The top bar's items, each shown or hidden (docs/gui.md → The top bar).
    Prop::new(
        "appearance.topbar_new_tab",
        Kind::Bool,
        Val::Bool(true),
        "The GUI's top bar shows the New tab button (a terminal or a browser tab).",
    )
    .gui("tbNewTab")
    .local(),
    Prop::new(
        "appearance.topbar_stash_all",
        Kind::Bool,
        Val::Bool(true),
        "The GUI's top bar shows the Stash all button.",
    )
    .gui("tbStashAll")
    .local(),
    Prop::new(
        "appearance.topbar_panes",
        Kind::Bool,
        Val::Bool(true),
        "The GUI's top bar shows the Split pane and Close pane buttons.",
    )
    .gui("tbPanes")
    .local(),
    Prop::new(
        "appearance.topbar_files",
        Kind::Bool,
        Val::Bool(true),
        "The GUI's top bar shows the Files panel button.",
    )
    .gui("tbFiles")
    .local(),
    Prop::new(
        "appearance.topbar_details",
        Kind::Bool,
        Val::Bool(true),
        "The GUI's top bar shows the details panel (Inspector) button.",
    )
    .gui("tbDetails")
    .local(),
    Prop::new(
        "appearance.topbar_usage",
        Kind::Bool,
        Val::Bool(true),
        "The GUI's top bar shows the live usage pill: what the agents spent lately, read every 15 seconds while it shows.",
    )
    .gui("tbUsage")
    .local(),
    Prop::new(
        "appearance.topbar_resources",
        Kind::Bool,
        Val::Bool(true),
        "The GUI's top bar shows the memory and CPU pill.",
    )
    .gui("tbResources")
    .local(),
    Prop::new(
        "appearance.topbar_shortcuts",
        Kind::Bool,
        Val::Bool(true),
        "The GUI's top bar shows the keyboard shortcuts button.",
    )
    .gui("tbShortcuts")
    .local(),
    Prop::new(
        "appearance.topbar_usage_figure",
        Kind::Enum(&["hour", "pace", "recent"]),
        Val::Str("hour"),
        "What the top bar's live usage pill shows: `hour` (the last hour's cost), `pace` \
         (the last 5 minutes' rate over an hour) or `recent` (the last 5 minutes).",
    )
    .gui("tbUsageFigure")
    .local(),
    // ── [terminal] — GUI-local (xterm rendering) ────────────────────
    Prop::new(
        "terminal.font_size",
        Kind::Int { min: 9, max: 24 },
        Val::Int(13),
        "Terminal font size in pixels.",
    )
    .gui("fontSize")
    .local()
    .term("fontSize")
    .refit(),
    Prop::new(
        "terminal.font_family",
        Kind::Str,
        Val::Str("SF Mono, Menlo, monospace"),
        "Terminal font stack (CSS font-family syntax).",
    )
    .gui("fontFamily")
    .local()
    .term("fontFamily")
    .refit(),
    Prop::new(
        "terminal.font_weight",
        Kind::Enum(FONT_WEIGHTS),
        Val::Str("normal"),
        "Weight for normal terminal text.",
    )
    .gui("fontWeight")
    .local()
    .term("fontWeight"),
    Prop::new(
        "terminal.font_weight_bold",
        Kind::Enum(FONT_WEIGHTS),
        Val::Str("bold"),
        "Weight for bold terminal text.",
    )
    .gui("fontWeightBold")
    .local()
    .term("fontWeightBold"),
    Prop::new(
        "terminal.line_height",
        Kind::Float { min: 1.0, max: 2.0 },
        Val::Float(1.0),
        "Terminal line height as a multiple of the font size.",
    )
    .gui("lineHeight")
    .local()
    .term("lineHeight")
    .refit(),
    Prop::new(
        "terminal.letter_spacing",
        Kind::Float {
            min: -2.0,
            max: 5.0,
        },
        Val::Float(0.0),
        "Extra space between terminal characters, in pixels.",
    )
    .gui("letterSpacing")
    .local()
    .term("letterSpacing")
    .refit(),
    Prop::new(
        "terminal.scrollback",
        Kind::Int {
            min: 0,
            max: 200_000,
        },
        Val::Int(10_000),
        "Lines of terminal scrollback to keep.",
    )
    .gui("scrollback")
    .local()
    .term("scrollback"),
    Prop::new(
        "terminal.cursor_style",
        Kind::Enum(&["block", "bar", "underline"]),
        Val::Str("block"),
        "Cursor shape in a focused terminal.",
    )
    .gui("cursorStyle")
    .local()
    .term("cursorStyle"),
    Prop::new(
        "terminal.cursor_inactive_style",
        Kind::Enum(&["outline", "block", "bar", "underline", "none"]),
        Val::Str("outline"),
        "Cursor shape in an unfocused terminal.",
    )
    .gui("cursorInactiveStyle")
    .local()
    .term("cursorInactiveStyle"),
    Prop::new(
        "terminal.cursor_width",
        Kind::Int { min: 1, max: 5 },
        Val::Int(1),
        "Thickness of a bar cursor, in pixels.",
    )
    .gui("cursorWidth")
    .local()
    .term("cursorWidth"),
    Prop::new(
        "terminal.cursor_blink",
        Kind::Bool,
        Val::Bool(false),
        "Blink the terminal cursor.",
    )
    .gui("cursorBlink")
    .local()
    .term("cursorBlink"),
    Prop::new(
        "terminal.minimum_contrast",
        Kind::Float { min: 1.0, max: 21.0 },
        Val::Float(1.0),
        "Minimum contrast ratio between terminal text and background. 1 = off.",
    )
    .gui("minimumContrast")
    .local()
    .term("minimumContrastRatio"),
    Prop::new(
        "terminal.bright_bold",
        Kind::Bool,
        Val::Bool(false),
        "Draw bold terminal text in the bright ANSI colours.",
    )
    .gui("brightBold")
    .local()
    .term("drawBoldTextInBrightColors"),
    Prop::new(
        "terminal.scroll_speed",
        Kind::Int { min: 1, max: 10 },
        Val::Int(1),
        "Lines scrolled per wheel notch.",
    )
    .gui("scrollSpeed")
    .local()
    .term("scrollSensitivity"),
    Prop::new(
        "terminal.smooth_scroll",
        Kind::Int { min: 0, max: 500 },
        Val::Int(0),
        "Smooth-scroll animation in milliseconds. 0 = instant.",
    )
    .gui("smoothScroll")
    .local()
    .term("smoothScrollDuration"),
    Prop::new(
        "terminal.copy_on_select",
        Kind::Bool,
        Val::Bool(false),
        "Copy to the clipboard as soon as text is selected.",
    )
    .gui("copyOnSelect")
    .local(),
    Prop::new(
        "terminal.right_click_word",
        Kind::Bool,
        Val::Bool(true),
        "Right-click selects the word under the pointer.",
    )
    .gui("rightClickWord")
    .local()
    .term("rightClickSelectsWord"),
    Prop::new(
        "terminal.option_meta",
        Kind::Bool,
        Val::Bool(true),
        "⌥ sends Esc (Meta) in terminals. Off means ⌥ always composes characters.",
    )
    .gui("optionMeta")
    .local()
    .term("macOptionIsMeta"),
    Prop::new(
        "terminal.bell_toast",
        Kind::Bool,
        Val::Bool(false),
        "Surface a terminal bell as an in-app toast.",
    )
    .gui("bellToast")
    .local(),
    // ── [browser] — GUI-local ───────────────────────────────────────
    Prop::new(
        "browser.link_open",
        Kind::Enum(&["ask", "embedded", "external"]),
        Val::Str("ask"),
        "How links open: ask each time, in clash's browser panel, or in the system browser. \
         Applies to every link clash opens — terminal hyperlinks, workflow PR buttons, session \
         PR/repository rows, listening ports, links inside a rendered plan — not just the \
         terminal's. Non-http(s) schemes (mailto:, tel:, file:) always go to the OS, which has \
         the handler for them.",
    )
    .gui("linkOpen")
    .local(),
    Prop::new(
        "browser.signins",
        Kind::Enum(&["off", "auto"]),
        Val::Str("off"),
        "Sign-ins in clash's browser panel: off, or `auto` — at the first browser tab of each \
         launch, bring in the cookies of your default browser (Chrome, Brave, Edge, Arc, \
         Vivaldi or Chromium) changed since the last time, so its pages open signed in. macOS \
         asks once for that browser's key. Every tab keeps its own sign-ins across launches \
         either way.",
    )
    .gui("browserSignins")
    .local(),
    Prop::new(
        "browser.agents",
        Kind::Enum(&["off", "ask", "on"]),
        Val::Str("ask"),
        "Whether agent sessions may drive clash's browser with `clash browser` (open tabs, read \
         pages, click, type, run scripts, take screenshots) on the sites you are signed in to: \
         never, ask once per session, or always.",
    )
    .gui("browserAgents")
    .local(),
    Prop::new(
        "browser.engine",
        Kind::Enum(&["auto", "chrome", "clash"]),
        Val::Str("auto"),
        "The browser `clash browser` drives: `chrome` — your Chrome-family browser (Chrome, \
         Brave, Edge, Chromium, Vivaldi) over its DevTools protocol; `clash` — clash's own \
         browser tabs; `auto` — your browser when one is installed, else clash's tabs.",
    )
    .gui("browserEngine")
    .local(),
    Prop::new(
        "browser.chrome_profile",
        Kind::Enum(&["yours", "separate"]),
        Val::Str("yours"),
        "Which profile of your browser agents use: `yours` — your everyday one, once you turn \
         its remote debugging on at chrome://inspect/#remote-debugging; `separate` — one clash \
         starts, in <clash data>/chrome-profile.",
    )
    .gui("browserChromeProfile")
    .local(),
];

/// Look up a property by its dotted path.
pub fn prop(path: &str) -> Option<&'static Prop> {
    PROPS.iter().find(|p| p.path == path)
}

/// Look up a property by its legacy GUI settings-blob key.
pub fn prop_by_gui_key(key: &str) -> Option<&'static Prop> {
    PROPS.iter().find(|p| p.gui_key == Some(key))
}

/// Every property that lives in `config.toml`.
pub fn shared_props() -> impl Iterator<Item = &'static Prop> {
    PROPS.iter().filter(|p| p.scope == Scope::Shared)
}

// ── Validation ──────────────────────────────────────────────────────

/// A problem found in a config document.
///
/// Distinguishes *errors* (a value the schema rejects) from *warnings* (a key
/// the schema doesn't know). An unknown key is deliberately not an error: a
/// config written by a newer clash must stay loadable by an older one, which
/// is the same forward-compatibility stance the domain types take with
/// `#[serde(flatten)]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Issue {
    pub path: String,
    pub message: String,
    pub severity: Severity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let tag = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        write!(f, "{}: {}: {}", tag, self.path, self.message)
    }
}

/// Check one value against a property's declared type and constraints.
/// Returns `None` when the value is acceptable.
pub fn check_value(p: &Prop, value: &toml::Value) -> Option<String> {
    match (&p.kind, value) {
        (Kind::Bool, toml::Value::Boolean(_)) => None,
        (Kind::Int { min, max }, toml::Value::Integer(i)) => {
            if i < min || i > max {
                Some(format!("must be between {} and {} (got {})", min, max, i))
            } else {
                None
            }
        }
        // An integer is a valid float in TOML's eyes for our purposes — writing
        // `line_height = 1` should not be an error just because it has no `.0`.
        (Kind::Float { min, max }, toml::Value::Integer(i)) => {
            let f = *i as f64;
            if f < *min || f > *max {
                Some(format!("must be between {} and {} (got {})", min, max, i))
            } else {
                None
            }
        }
        (Kind::Float { min, max }, toml::Value::Float(f)) => {
            if !f.is_finite() || f < min || f > max {
                Some(format!("must be between {} and {} (got {})", min, max, f))
            } else {
                None
            }
        }
        (Kind::Str, toml::Value::String(_)) | (Kind::Path, toml::Value::String(_)) => None,
        (Kind::Enum(allowed), toml::Value::String(s)) => {
            if allowed.contains(&s.as_str()) {
                None
            } else {
                Some(format!(
                    "must be one of {} (got {:?})",
                    allowed.join(", "),
                    s
                ))
            }
        }
        _ => Some(format!(
            "expected {}, got {}",
            kind_name(&p.kind),
            value.type_str()
        )),
    }
}

fn kind_name(kind: &Kind) -> &'static str {
    match kind {
        Kind::Bool => "a boolean",
        Kind::Int { .. } => "an integer",
        Kind::Float { .. } => "a number",
        Kind::Str => "a string",
        Kind::Path => "a path string",
        Kind::Enum(_) => "one of a fixed set of strings",
    }
}

/// Validate a whole config document against the schema.
///
/// Walks every leaf in the table (so a typo two sections deep is still found)
/// and reports unknown paths as warnings, bad values as errors. `[[ides]]` and
/// the reserved `[keymap]`/`[actions]` sections are skipped — they are
/// free-form or belong to later phases, and reporting them would train users
/// to ignore the output.
pub fn validate_table(table: &toml::Table) -> Vec<Issue> {
    let mut issues = Vec::new();
    for (path, value) in super::layers::leaves(table) {
        if is_reserved(&path) {
            continue;
        }
        match prop(&path) {
            Some(p) => {
                if let Some(message) = check_value(p, value) {
                    issues.push(Issue {
                        path,
                        message,
                        severity: Severity::Error,
                    });
                }
            }
            None => issues.push(Issue {
                path,
                message: "unknown setting (kept as-is, but clash does not read it)".to_string(),
                severity: Severity::Warning,
            }),
        }
    }
    issues.sort_by(|a, b| a.path.cmp(&b.path));
    issues
}

/// Sections and keys the schema deliberately does not model.
///
/// `ides` is a free-form array of tables; `keymap` and `actions` are declared
/// by later phases of the config plan and must round-trip untouched until
/// then; `schema_version` is metadata, not a setting.
fn is_reserved(path: &str) -> bool {
    // `[[ides]]` is an array, and `leaves()` treats arrays as leaves, so the
    // path is the bare section name — not `ides.<something>`.
    const SECTIONS: &[&str] = &["ides", "keymap", "actions"];
    path == "schema_version"
        || SECTIONS
            .iter()
            .any(|s| path == *s || path.starts_with(&format!("{}.", s)))
}

// ── Exports ─────────────────────────────────────────────────────────

/// The defaults as a `toml::Table` — the innermost config layer.
pub fn defaults_table() -> toml::Table {
    let mut table = toml::Table::new();
    table.insert(
        "schema_version".to_string(),
        toml::Value::Integer(SCHEMA_VERSION),
    );
    for p in shared_props() {
        super::layers::set_path(&mut table, p.path, p.default.to_toml());
    }
    table
}

/// The annotated default config file — `clash config --defaults`.
///
/// Zed's "open default settings" idea: the full file, every key present with
/// its default and its doc comment, ready to copy lines out of. Only shared
/// properties appear; GUI-local ones are not read from this file.
pub fn defaults_toml() -> String {
    let mut out = String::new();
    out.push_str("# clash configuration — annotated defaults.\n");
    out.push_str("# Copy the lines you want into your own config.toml.\n");
    out.push_str("# Path: see `clash config --path`\n\n");
    out.push_str(&format!("schema_version = {}\n", SCHEMA_VERSION));

    let mut by_section: BTreeMap<&str, Vec<&Prop>> = BTreeMap::new();
    for p in shared_props() {
        by_section.entry(p.section()).or_default().push(p);
    }
    for (section, props) in by_section {
        out.push_str(&format!("\n[{}]\n", section));
        for p in props {
            out.push_str(&format!("# {}\n", p.doc));
            if p.restart_required {
                out.push_str(
                    "# Takes effect on restart; already-running things keep their value.\n",
                );
            }
            out.push_str(&format!(
                "{} = {}\n",
                p.leaf(),
                toml_scalar(&p.default.to_toml())
            ));
        }
    }
    out.push_str("\n# Editors offered when opening a project or a scratch note.\n");
    out.push_str("# [[ides]]\n# name = \"VS Code\"\n# command = \"code\"\n# terminal = false\n");
    out
}

/// Render a scalar the way TOML wants it. Only used for the defaults dump, so
/// it only needs to handle the scalar kinds the schema can express.
fn toml_scalar(v: &toml::Value) -> String {
    match v {
        toml::Value::String(s) => format!("{:?}", s),
        toml::Value::Integer(i) => i.to_string(),
        toml::Value::Float(f) => {
            // TOML floats need a decimal point; `1` would parse as an integer.
            if f.fract() == 0.0 {
                format!("{:.1}", f)
            } else {
                f.to_string()
            }
        }
        toml::Value::Boolean(b) => b.to_string(),
        other => other.to_string(),
    }
}

/// The JSON Schema for `config.toml` — `clash config --schema`.
///
/// Point taplo / Even Better TOML at it for completion and inline docs, which
/// is what Decision 1 trades JSONC's `$schema` for. `x-`-prefixed keys carry
/// the frontend hints a generated settings UI needs; JSON Schema validators
/// ignore unknown keywords, so they cost nothing.
pub fn json_schema() -> Json {
    let mut sections: BTreeMap<&str, JsonMap<String, Json>> = BTreeMap::new();

    for p in PROPS {
        let mut node = JsonMap::new();
        match p.kind {
            Kind::Bool => {
                node.insert("type".into(), json!("boolean"));
            }
            Kind::Int { min, max } => {
                node.insert("type".into(), json!("integer"));
                node.insert("minimum".into(), json!(min));
                node.insert("maximum".into(), json!(max));
            }
            Kind::Float { min, max } => {
                node.insert("type".into(), json!("number"));
                node.insert("minimum".into(), json!(min));
                node.insert("maximum".into(), json!(max));
            }
            Kind::Str => {
                node.insert("type".into(), json!("string"));
            }
            Kind::Path => {
                node.insert("type".into(), json!("string"));
                node.insert("x-path".into(), json!(true));
            }
            Kind::Enum(allowed) => {
                node.insert("type".into(), json!("string"));
                node.insert("enum".into(), json!(allowed));
            }
        }
        node.insert("description".into(), json!(p.doc));
        node.insert("default".into(), p.default.to_json());
        node.insert(
            "x-scope".into(),
            json!(match p.scope {
                Scope::Shared => "shared",
                Scope::GuiLocal => "gui-local",
            }),
        );
        if let Some(key) = p.gui_key {
            node.insert("x-gui-key".into(), json!(key));
        }
        if let Some(opt) = p.term_option {
            node.insert("x-term-option".into(), json!(opt));
        }
        if p.refit {
            node.insert("x-refit".into(), json!(true));
        }
        if p.restart_required {
            node.insert("x-restart-required".into(), json!(true));
        }
        if p.project_allowed {
            node.insert("x-project-allowed".into(), json!(true));
        }
        sections
            .entry(p.section())
            .or_default()
            .insert(p.leaf().to_string(), Json::Object(node));
    }

    let mut properties = JsonMap::new();
    properties.insert(
        "schema_version".into(),
        json!({
            "type": "integer",
            "description": "Config schema version. clash migrates older documents on load.",
            "default": SCHEMA_VERSION,
        }),
    );
    for (section, props) in sections {
        // A nested table (`trackers.jira`) is an object inside its parent's.
        let mut level = &mut properties;
        for part in section.split('.') {
            let node = level.entry(part.to_string()).or_insert_with(|| {
                json!({
                    "type": "object",
                    "properties": {},
                    // Unknown keys are preserved on save, so the schema must
                    // not call them invalid.
                    "additionalProperties": true,
                })
            });
            level = node["properties"]
                .as_object_mut()
                .expect("section node is an object");
        }
        level.extend(props);
    }
    properties.insert(
        "ides".into(),
        json!({
            "type": "array",
            "description": "Editors offered when opening a project or a scratch note.",
            "items": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "command": { "type": "string" },
                    "description": { "type": "string" },
                    "terminal": { "type": "boolean", "default": false },
                },
                "required": ["name", "command"],
            },
        }),
    );

    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "clash configuration",
        "type": "object",
        "properties": Json::Object(properties),
        "additionalProperties": true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// An agent setting offers every harness and nothing else, so a new
    /// harness is a row edit away from being pickable (docs/harnesses.md).
    #[test]
    fn the_agent_settings_offer_every_harness() {
        use crate::application::harness::ALL;
        use crate::domain::entities::AgentKind;
        let ids: Vec<&str> = ALL.iter().map(|k| k.as_str()).collect();
        for (path, extra, default) in [
            ("general.default_agent", None, AgentKind::default().as_str()),
            ("insights.agent", None, AgentKind::default().as_str()),
            ("workflows.agent", Some("ask"), "ask"),
        ] {
            let p = prop(path).unwrap();
            let Kind::Enum(values) = p.kind else {
                panic!("{path} is not an enum")
            };
            let want: Vec<&str> = extra.into_iter().chain(ids.iter().copied()).collect();
            assert_eq!(values, want.as_slice(), "{path}");
            assert_eq!(p.default, Val::Str(default), "{path}");
        }
    }

    /// The `--defaults` dump and a generated settings row both print the doc
    /// string, so an empty one ships a blank row.
    #[test]
    fn every_prop_has_a_doc_string() {
        for p in PROPS {
            assert!(!p.doc.trim().is_empty(), "{} has no doc string", p.path);
            assert!(
                p.doc.ends_with('.') || p.doc.ends_with(')'),
                "{}: doc should read as a sentence: {:?}",
                p.path,
                p.doc
            );
        }
    }

    /// A default that its own schema rejects would make a fresh install fail
    /// `--validate`.
    #[test]
    fn every_default_satisfies_its_own_constraints() {
        for p in PROPS {
            let value = p.default.to_toml();
            assert!(
                check_value(p, &value).is_none(),
                "{}: default {:?} fails its own check: {:?}",
                p.path,
                value,
                check_value(p, &value)
            );
        }
    }

    #[test]
    fn paths_and_gui_keys_are_unique() {
        let mut paths = HashSet::new();
        let mut gui_keys = HashSet::new();
        for p in PROPS {
            assert!(paths.insert(p.path), "duplicate path {}", p.path);
            if let Some(k) = p.gui_key {
                assert!(gui_keys.insert(k), "duplicate gui key {}", k);
            }
            assert!(
                p.path.contains('.'),
                "{} must live in a section, not at the root",
                p.path
            );
        }
    }

    /// Decision 2, pinned. The GUI settings blob had exactly these 28 keys;
    /// every one must be accounted for — 7 migrated to `config.toml`, 21 kept
    /// GUI-local. A key added to the GUI without a schema entry fails here
    /// instead of silently reverting to a default at runtime.
    #[test]
    fn all_28_legacy_gui_keys_are_accounted_for() {
        const SHARED: &[&str] = &[
            "defaultCwd",
            "confirmKill",
            "refreshSecs",
            "termShell",
            "tuiTerminal",
            "notifications",
            "titleAttention",
        ];
        const GUI_LOCAL: &[&str] = &[
            "theme",
            "fontSize",
            "fontFamily",
            "fontWeight",
            "fontWeightBold",
            "lineHeight",
            "letterSpacing",
            "scrollback",
            "cursorStyle",
            "cursorInactiveStyle",
            "cursorWidth",
            "cursorBlink",
            "minimumContrast",
            "brightBold",
            "scrollSpeed",
            "smoothScroll",
            "copyOnSelect",
            "rightClickWord",
            "optionMeta",
            "bellToast",
            "linkOpen",
        ];
        assert_eq!(SHARED.len() + GUI_LOCAL.len(), 28);
        // GUI-local keys added after the migration — never in the legacy blob,
        // listed so the "nothing else claims a GUI key" check below stays a
        // deliberate decision.
        const ADDED_LOCAL: &[&str] = &[
            "layout",
            "railStack",
            "workflowView",
            "browserSignins",
            "browserAgents",
            "browserEngine",
            "browserChromeProfile",
            "backdropLive",
            "showExternal",
            "themeFollow",
            "themeDark",
            "themeLight",
            "tbNewTab",
            "tbStashAll",
            "tbPanes",
            "tbFiles",
            "tbDetails",
            "tbUsage",
            "tbResources",
            "tbShortcuts",
            "tbUsageFigure",
        ];
        for key in ADDED_LOCAL {
            let p = prop_by_gui_key(key).unwrap_or_else(|| panic!("{} has no schema entry", key));
            assert_eq!(p.scope, Scope::GuiLocal, "{} should be GUI-local", key);
        }

        for key in SHARED {
            let p = prop_by_gui_key(key).unwrap_or_else(|| panic!("{} has no schema entry", key));
            assert_eq!(p.scope, Scope::Shared, "{} should be shared", key);
        }
        for key in GUI_LOCAL {
            let p = prop_by_gui_key(key).unwrap_or_else(|| panic!("{} has no schema entry", key));
            assert_eq!(p.scope, Scope::GuiLocal, "{} should be GUI-local", key);
        }
        // And nothing else claims a GUI key — a new blob key must be added to
        // one of the lists above deliberately.
        let known: HashSet<&str> = SHARED
            .iter()
            .chain(GUI_LOCAL)
            .chain(ADDED_LOCAL)
            .copied()
            .collect();
        for p in PROPS {
            if let Some(k) = p.gui_key {
                assert!(
                    known.contains(k),
                    "{} maps to unlisted gui key {}",
                    p.path,
                    k
                );
            }
        }
    }

    /// The blast-radius limit from the plan: a cloned repo must never be able
    /// to change how binaries are launched.
    #[test]
    fn project_layer_cannot_override_claude_bin() {
        assert!(!prop("general.claude_bin").unwrap().project_allowed);
        for p in PROPS {
            if p.project_allowed {
                assert_eq!(
                    p.section(),
                    "paths",
                    "{} is project-overridable but not a path",
                    p.path
                );
            }
        }
    }

    /// Only keys that change cell metrics may ask for a refit — that flag is
    /// what keeps a config-reload burst from refitting every pane (Issue 14).
    #[test]
    fn refit_is_limited_to_cell_metric_keys() {
        let refit: Vec<&str> = PROPS.iter().filter(|p| p.refit).map(|p| p.path).collect();
        assert_eq!(
            refit,
            vec![
                "terminal.font_size",
                "terminal.font_family",
                "terminal.line_height",
                "terminal.letter_spacing",
            ]
        );
    }

    #[test]
    fn defaults_toml_round_trips_and_validates_clean() {
        let text = defaults_toml();
        let table: toml::Table = toml::from_str(&text).expect("defaults must parse");
        let issues = validate_table(&table);
        assert!(
            issues.is_empty(),
            "defaults must validate clean: {:?}",
            issues
        );
        // Every shared prop is present, so the dump really is complete.
        for p in shared_props() {
            assert!(
                super::super::layers::get_path(&table, p.path).is_some(),
                "{} missing from --defaults",
                p.path
            );
        }
    }

    #[test]
    fn defaults_table_matches_the_schema() {
        let table = defaults_table();
        for p in shared_props() {
            let got = super::super::layers::get_path(&table, p.path).expect(p.path);
            assert_eq!(*got, p.default.to_toml(), "{}", p.path);
        }
        // GUI-local props never land in config.toml.
        for p in PROPS.iter().filter(|p| p.scope == Scope::GuiLocal) {
            assert!(
                super::super::layers::get_path(&table, p.path).is_none(),
                "{} is GUI-local and must not be written to config.toml",
                p.path
            );
        }
    }

    #[test]
    fn json_schema_carries_frontend_hints() {
        let schema = json_schema();
        let font = &schema["properties"]["terminal"]["properties"]["font_size"];
        assert_eq!(font["type"], "integer");
        assert_eq!(font["minimum"], 9);
        assert_eq!(font["x-term-option"], "fontSize");
        assert_eq!(font["x-refit"], true);
        assert_eq!(font["x-scope"], "gui-local");
        let bin = &schema["properties"]["general"]["properties"]["claude_bin"];
        assert_eq!(bin["x-restart-required"], true);
        assert_eq!(bin["default"], "claude");
        // Unknown keys survive a save, so the schema must not reject them.
        assert_eq!(schema["additionalProperties"], true);
    }

    #[test]
    fn check_value_rejects_out_of_range_and_wrong_types() {
        let p = prop("sessions.refresh_secs").unwrap();
        assert!(check_value(p, &toml::Value::Integer(2)).is_none());
        assert!(check_value(p, &toml::Value::Integer(0)).is_some());
        assert!(check_value(p, &toml::Value::Integer(31)).is_some());
        assert!(check_value(p, &toml::Value::String("2".into())).is_some());

        let theme = prop("appearance.theme").unwrap();
        assert!(check_value(theme, &toml::Value::String("nord".into())).is_none());
        assert!(check_value(theme, &toml::Value::String("neon".into())).is_some());

        // An integer literal is accepted where a float is expected.
        let lh = prop("terminal.line_height").unwrap();
        assert!(check_value(lh, &toml::Value::Integer(1)).is_none());
        assert!(check_value(lh, &toml::Value::Float(1.4)).is_none());
        assert!(check_value(lh, &toml::Value::Float(2.5)).is_some());
    }

    #[test]
    fn validate_flags_unknown_keys_as_warnings_not_errors() {
        let table: toml::Table = toml::from_str(
            r#"
            [sessions]
            refresh_secs = 3
            nonsense = true
            [future_section]
            whatever = 1
        "#,
        )
        .unwrap();
        let issues = validate_table(&table);
        assert_eq!(issues.len(), 2, "{:?}", issues);
        assert!(issues.iter().all(|i| i.severity == Severity::Warning));
        assert_eq!(issues[0].path, "future_section.whatever");
        assert_eq!(issues[1].path, "sessions.nonsense");
    }

    #[test]
    fn validate_reports_bad_values_as_errors() {
        let table: toml::Table = toml::from_str("[sessions]\nrefresh_secs = 99\n").unwrap();
        let issues = validate_table(&table);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Error);
        assert!(issues[0].message.contains("between 1 and 30"));
    }

    /// Later phases own `[keymap]` and `[actions]`; flagging them now would
    /// teach users that `--validate` output is noise.
    #[test]
    fn reserved_sections_are_not_flagged() {
        let table: toml::Table = toml::from_str(
            r#"
            schema_version = 2
            [keymap]
            "session.reload" = "cmd+r"
            [[ides]]
            name = "VS Code"
            command = "code"
        "#,
        )
        .unwrap();
        assert!(validate_table(&table).is_empty());
    }
}
