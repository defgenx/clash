use clash::{application, domain, infrastructure};

use clap::{Parser, Subcommand};
use color_eyre::eyre::Result;
use crossterm::style::Stylize;

const VERSION_INFO: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    " (",
    env!("GIT_HASH"),
    " ",
    env!("BUILD_DATE"),
    ")"
);

/// clash — Terminal UI for Claude Code Sessions
#[derive(Parser, Debug)]
#[command(version = VERSION_INFO, about)]
struct Args {
    /// Path to Claude data directory (default: ~/.claude)
    #[arg(long)]
    data_dir: Option<std::path::PathBuf>,

    /// Path to claude CLI binary (overrides config.toml; default: "claude")
    #[arg(long)]
    claude_bin: Option<String>,

    /// Enable debug logging (writes verbose logs to clash.log)
    #[arg(long)]
    debug: bool,

    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Run the daemon (session persistence server)
    Daemon,
    /// Update clash to the latest version
    Update,
    /// Attach to a running session (used by new-window spawning)
    Attach {
        /// The session ID to attach to
        session_id: String,
    },
    /// Inspect configuration (default: show the effective config)
    Config(ConfigArgs),
    /// Git worktrees under the workspace folder
    Worktrees {
        #[command(subcommand)]
        action: WorktreesCmd,
    },
    /// Memory and CPU of each running clash and the processes its terminals run
    Resources {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Disk space clash can free: build output, package caches, Docker
    /// leftovers (worktrees: `clash worktrees clean`). Lists only.
    Space {
        /// Folder to scan (default: workflows.workspace_dir)
        #[arg(long)]
        root: Option<std::path::PathBuf>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Everything clash talks to, and whether each is set up
    Connections {
        /// Check each one for real (gh, the trackers, Claude Code's MCP
        /// servers); a webhook is never posted to
        #[arg(long)]
        test: bool,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Keepers: list them, or hand one a job from this session
    Keeper {
        #[command(subcommand)]
        action: KeeperCmd,
    },
    /// Insights: what you keep doing, and what would do it for you
    Insights {
        #[command(subcommand)]
        action: InsightsCmd,
    },
    /// Teams: presets, starting one, and the commands members use
    Team {
        #[command(subcommand)]
        action: TeamCmd,
    },
    /// Drive a tab of the desktop app's browser: read, click, type, look
    /// (docs/gui.md → Agents in the browser)
    Browser(BrowserArgs),
}

#[derive(clap::Args, Debug)]
struct BrowserArgs {
    /// The tab to act on (default: the one this session used last, else
    /// the one it opened, else the one on screen)
    #[arg(long, global = true)]
    tab: Option<String>,
    /// Print the answer as JSON
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    action: BrowserCmd,
}

#[derive(Subcommand, Debug)]
enum BrowserCmd {
    /// The browser tabs, and which one the human is looking at
    Tabs,
    /// Open a page in a new tab (it stays in the background)
    Open { url: String },
    /// Load a page in the tab
    Goto { url: String },
    /// Go back in the tab's history
    Back,
    /// Go forward in the tab's history
    Forward,
    /// Reload the page
    Reload,
    /// Close a tab this session opened
    Close,
    /// The page's outline: headings, links, buttons and fields, each with
    /// the ref other commands take
    Read {
        /// Only what is in the viewport
        #[arg(long)]
        viewport: bool,
    },
    /// The page's text, or one element's
    Text {
        /// A ref or CSS selector (default: the whole page)
        target: Option<String>,
    },
    /// Elements whose name or text contains these words
    Find {
        #[arg(required = true, num_args = 1..)]
        query: Vec<String>,
    },
    /// Click an element (a ref or CSS selector), or a point with --at
    Click {
        target: Option<String>,
        /// X,Y in page pixels (screenshot pixels at 100% zoom)
        #[arg(long)]
        at: Option<String>,
        /// Double-click
        #[arg(long)]
        double: bool,
    },
    /// Set a field's value: text, a <select> option, or true/false for a
    /// checkbox
    Fill { target: String, value: String },
    /// Type text where the focus is (`-` reads stdin)
    Type {
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
    },
    /// Press a key: Enter, Tab, Escape, ArrowDown, Meta+a…
    Key { key: String },
    /// Scroll: down (default), up, top, bottom, or to an element
    Scroll { to: Option<String> },
    /// Wait for the page to load, or for text, a selector or a URL
    Wait {
        /// Until this text is on the page
        #[arg(long)]
        text: Option<String>,
        /// Until this text is gone
        #[arg(long)]
        gone: Option<String>,
        /// Until an element matches this selector
        #[arg(long)]
        selector: Option<String>,
        /// Until the URL contains this
        #[arg(long)]
        url: Option<String>,
        /// Give up after this many seconds
        #[arg(long, default_value_t = 10)]
        timeout: u64,
    },
    /// Run JavaScript in the page and print its value (`-` reads stdin)
    Eval { code: String },
    /// The page's console since it loaded
    Console {
        /// Errors only
        #[arg(long)]
        errors: bool,
        /// Empty it after reading
        #[arg(long)]
        clear: bool,
    },
    /// Serve these commands as MCP tools over stdio, for an agent CLI's
    /// MCP servers (docs/gui.md → Browser tools in every agent)
    Mcp,
    /// Save a picture of what the tab shows and print its path
    Screenshot {
        /// Where to save the PNG (default: clash's browser-shots folder)
        #[arg(long)]
        out: Option<std::path::PathBuf>,
    },
}

#[derive(Subcommand, Debug)]
enum TeamCmd {
    /// Presets, their scope and export state
    List {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Export a preset's roles as Claude Code subagent files
    /// (`.claude/agents/<id>-<role>.md`); a team never needs them
    Install {
        id: String,
        /// Overwrite role files edited since clash wrote them
        #[arg(long, conflicts_with = "keep")]
        overwrite: bool,
        /// Keep role files edited since clash wrote them
        #[arg(long)]
        keep: bool,
    },
    /// Remove a preset's exported role files (edited ones stay)
    Uninstall { id: String },
    /// Save a draft preset from a project's `.claude/agents/*.md`
    Adopt { project: std::path::PathBuf },
    /// Propose a preset from a JSON draft (`-` reads stdin); it is created
    /// only when you save it from the desktop app (docs/teams.md)
    Propose { file: std::path::PathBuf },
    /// Ask the desktop app to start a preset's team: it waits in the inbox
    /// until you start it there (docs/teams.md)
    Request {
        id: String,
        /// What the team should do
        #[arg(required = true, trailing_var_arg = true)]
        text: Vec<String>,
        /// Where the lead works (default: this directory)
        #[arg(long)]
        cwd: Option<std::path::PathBuf>,
        /// Why a team, in a line
        #[arg(long, default_value = "")]
        why: String,
    },
    /// Start a preset's team in the running clash and attach to its lead
    Start {
        id: String,
        /// The preset prompt to ask (default: its first)
        #[arg(long)]
        prompt: Option<String>,
        /// Working directory (default: the preset's project)
        #[arg(long)]
        cwd: Option<String>,
    },
    /// The team this session belongs to: members, tasks and results
    Board,
    /// Message a member, `all` of them, or `you` (the human)
    Send {
        to: String,
        #[arg(required = true, trailing_var_arg = true)]
        text: Vec<String>,
    },
    /// The team's task board
    Task {
        #[command(subcommand)]
        action: TeamTaskCmd,
    },
}

#[derive(Subcommand, Debug)]
enum TeamTaskCmd {
    /// Add a task; its owner hears of it once the tasks it waits on are done
    Add {
        subject: String,
        /// The member who does it
        #[arg(long)]
        to: Option<String>,
        /// What, where and why
        #[arg(long, default_value = "")]
        detail: String,
        /// Task ids it waits on, comma-separated
        #[arg(long, value_delimiter = ',')]
        after: Vec<u32>,
    },
    /// Give a task to a member
    Assign { id: u32, to: String },
    /// Begin a task
    Start { id: u32 },
    /// Finish a task: runs the team's check for its owner first
    Done {
        id: u32,
        /// What you did, and where
        #[arg(long, default_value = "")]
        result: String,
    },
}

#[derive(Subcommand, Debug)]
enum InsightsCmd {
    /// Build the digest of your recent conversations and print it (no
    /// agent, nothing written)
    Digest {
        /// Days of history (default: insights.days)
        #[arg(long)]
        days: Option<u32>,
        /// Print the digest as JSON
        #[arg(long)]
        json: bool,
    },
    /// What your sessions spent: tokens, estimated cost and time by agent
    /// CLI, provider, billing, model and project (no agent, nothing written)
    Usage {
        /// Days of history, up to 90 (default: insights.days)
        #[arg(long)]
        days: Option<u32>,
        /// One day, hour by hour (YYYY-MM-DD, within the last 90 days)
        #[arg(long, conflicts_with_all = ["days", "live"])]
        day: Option<String>,
        /// The last hour, minute by minute, and the sessions spending now
        #[arg(long)]
        live: bool,
        /// Only these agent CLIs (claude, omp, hermes), comma-separated
        #[arg(long, value_delimiter = ',')]
        agent: Vec<String>,
        /// Only this billing: subscription, api, unknown
        #[arg(long, value_delimiter = ',')]
        billing: Vec<String>,
        /// Only these providers (anthropic, openrouter…)
        #[arg(long, value_delimiter = ',')]
        provider: Vec<String>,
        /// Only these model ids
        #[arg(long, value_delimiter = ',')]
        model: Vec<String>,
        /// Only these projects, as the report names them (`~/src/app`)
        #[arg(long, value_delimiter = ',')]
        project: Vec<String>,
        /// Only this kind of work: you, workflow, keeper, keeper-started,
        /// team, insights, outside
        #[arg(long, value_delimiter = ',')]
        kind: Vec<String>,
        /// Only these GUI workspaces, by name
        #[arg(long, value_delimiter = ',')]
        workspace: Vec<String>,
        /// Print the report as JSON
        #[arg(long)]
        json: bool,
    },
    /// Build a run and start the analyst in this terminal
    Run,
    /// End a running run: its analyst stopped, the run failed ("ended by you")
    End {
        /// The run's id (`YYYYMMDD-HHMM`, as `clash insights run` prints it)
        run_id: String,
    },
    /// The suggestions still waiting for you
    List {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Close a suggestion for good (its id is `kind:key`, see `list`)
    Dismiss {
        id: String,
        /// Why — the next run reads it
        #[arg(long, default_value = "")]
        reason: String,
        /// It is already done another way
        #[arg(long)]
        done: bool,
    },
}

#[derive(Subcommand, Debug)]
enum KeeperCmd {
    /// Every keeper: id, name and what it is for
    List {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Ask a keeper to do something; its reply comes back to this session
    /// as a follow-up
    Call {
        /// The keeper's id (see `clash keeper list`)
        id: String,
        /// What you ask it
        #[arg(required = true, trailing_var_arg = true)]
        text: Vec<String>,
        /// Who is asking, in a few words (default: this session's name)
        #[arg(long, default_value = "")]
        from: String,
    },
    /// Propose a keeper from a JSON draft (`-` reads stdin); it is created
    /// only when you save it from the desktop app (docs/keepers.md)
    Propose { file: std::path::PathBuf },
    /// A keeper records that it handled something: a key (one word) and a
    /// note. `-` as the key reads `key note` lines from stdin
    Mark {
        key: String,
        note: Vec<String>,
        /// The keeper (default: the one this session belongs to)
        #[arg(long)]
        keeper: Option<String>,
    },
    /// A keeper proposes a standing rule for its charter; it becomes one
    /// only when you accept it in the desktop app
    Rule {
        text: Vec<String>,
        /// Why, in a few words
        #[arg(long, default_value = "")]
        why: String,
        #[arg(long)]
        keeper: Option<String>,
    },
    /// Whether a keeper marked a key, and the note it left
    Seen {
        key: String,
        #[arg(long)]
        keeper: Option<String>,
    },
    /// Drop a keeper's mark
    Forget {
        key: String,
        #[arg(long)]
        keeper: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
enum WorktreesCmd {
    /// Remove every worktree that is clean, pushed and unused (dry run
    /// unless --yes). Branches are kept.
    Clean {
        /// Actually remove them
        #[arg(long)]
        yes: bool,
        /// Folder to scan (default: workflows.workspace_dir)
        #[arg(long)]
        root: Option<std::path::PathBuf>,
    },
}

/// `clash config` — everything you need to answer "why is this setting not
/// applying" without guessing, plus the schema for editor completion.
#[derive(Parser, Debug)]
#[command(group = clap::ArgGroup::new("mode").multiple(false))]
struct ConfigArgs {
    /// Print the config file path and exit
    #[arg(long, group = "mode")]
    path: bool,
    /// Print the merged config, annotated with the layer each value came from
    #[arg(long, group = "mode")]
    show_effective: bool,
    /// Print the full annotated default config, ready to copy lines from
    #[arg(long, group = "mode")]
    defaults: bool,
    /// Check the config file and report problems (exit 1 on an error)
    #[arg(long, group = "mode")]
    validate: bool,
    /// Print the JSON Schema (point taplo / Even Better TOML at it)
    #[arg(long, group = "mode")]
    schema: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    color_eyre::install()?;

    // No-op when launched from a shell; repairs launchd's minimal PATH
    // (no ~/.local/bin → `claude` spawns fail) in app-bundle launches.
    infrastructure::env_path::adopt_login_shell_path();

    let args = Args::parse();

    let log_file = infrastructure::logging::open_log_file()
        .ok_or_else(|| color_eyre::eyre::eyre!("cannot open clash.log"))?;
    let max_level = if args.debug {
        tracing::Level::DEBUG
    } else {
        tracing::Level::INFO
    };
    tracing_subscriber::fmt()
        .with_writer(log_file)
        .with_ansi(false)
        .with_target(false)
        .with_max_level(max_level)
        .init();

    match args.command {
        Some(Cmd::Daemon) => {
            tracing::info!("Starting clash daemon");
            let socket_path = infrastructure::daemon::client::DaemonClient::default_socket_path();
            let server = infrastructure::daemon::server::DaemonServer::new(socket_path);
            server.run().await?;
            return Ok(());
        }
        Some(Cmd::Update) => {
            return run_update().await;
        }
        Some(Cmd::Attach { session_id }) => {
            return infrastructure::windowing::attach::run_attach_client(session_id).await;
        }
        Some(Cmd::Config(args)) => {
            return run_config(args);
        }
        Some(Cmd::Worktrees {
            action: WorktreesCmd::Clean { yes, root },
        }) => {
            return run_worktrees_clean(yes, root);
        }
        Some(Cmd::Resources { json }) => {
            return run_resources(json).await;
        }
        Some(Cmd::Space { root, json }) => {
            return run_space(root, json);
        }
        Some(Cmd::Connections { test, json }) => {
            return run_connections(test, json);
        }
        Some(Cmd::Keeper { action }) => {
            return run_keeper(action);
        }
        Some(Cmd::Insights { action }) => {
            return run_insights(action).await;
        }
        Some(Cmd::Team { action }) => {
            return run_team(action).await;
        }
        Some(Cmd::Browser(args)) => {
            return run_browser(args);
        }
        None => {}
    }

    // Ensure terminal is restored on panic
    let default_panic = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        default_panic(info);
    }));

    // One shared handle, not an owned copy per call site: a live reload has to
    // be observable by everything that reads config.
    let config = infrastructure::config::ConfigHandle::load();
    let settings = config.get();
    let data_dir = args.data_dir.unwrap_or_else(|| settings.claude_dir());
    // CLI flag wins over config.toml's claude_bin (which defaults to "claude")
    let claude_bin = args
        .claude_bin
        .unwrap_or_else(|| settings.general.claude_bin.clone());

    tracing::info!("clash starting, data_dir={:?}", data_dir);

    // Start the daemon server in-process as a background task.
    // This replaces the old approach of spawning a separate `clash daemon` process.
    // When Clash exits, the daemon shuts down with it — no orphan processes.
    // Per-instance socket (daemon-<pid>.sock): multiple clash apps may run
    // simultaneously, each owning its own sessions.
    let socket_path = infrastructure::daemon::client::DaemonClient::instance_socket_path();
    let daemon_server = infrastructure::daemon::server::DaemonServer::new(socket_path);
    let daemon_shutdown = daemon_server.shutdown_handle();
    let daemon_task = tokio::spawn(async move {
        if let Err(e) = daemon_server.run().await {
            tracing::error!("Daemon server error: {}", e);
        }
    });
    // Brief wait for the daemon to bind the socket
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let mut terminal = ratatui::init();
    {
        use std::io::Write;
        // Use .ok() — if these fail, we must not skip restore_terminal()
        let _ = std::io::stdout().write_all(b"\x1b[?1000h\x1b[?1006h");
        let _ = std::io::stdout().flush();
    }
    let mut app = infrastructure::app::App::new(data_dir, claude_bin, args.debug, config);

    // Race the TUI against OS signals so we always restore the terminal
    let result = tokio::select! {
        result = app.run(&mut terminal) => result,
        _ = shutdown_signal() => {
            tracing::info!("Signal received, shutting down");
            Ok(())
        },
    };
    restore_terminal();

    // Graceful shutdown: signal daemon to stop, wait briefly
    daemon_shutdown.notify_one();
    if tokio::time::timeout(std::time::Duration::from_secs(2), daemon_task)
        .await
        .is_err()
    {
        tracing::warn!("Daemon did not shut down within 2s, exiting anyway");
    }

    result
}

/// Wait for any OS shutdown signal (SIGINT, SIGTERM, SIGHUP).
async fn shutdown_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    let mut sigterm = signal(SignalKind::terminate()).expect("register SIGTERM");
    let mut sighup = signal(SignalKind::hangup()).expect("register SIGHUP");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = sigterm.recv() => {}
        _ = sighup.recv() => {}
    }
}

/// Fully restore the terminal to a clean state.
///
/// Resets everything that Clash or an attached session (Claude Code) may have
/// changed. Attached sessions write escape sequences directly to the terminal,
/// so modes they enable (bracketed paste, focus reporting, extra mouse modes,
/// Kitty keyboard protocol, cursor shape) persist beyond detach and must be
/// cleaned up here.
fn restore_terminal() {
    use clash::infrastructure::tui::terminal_reset::{FINAL_RESET, MODES_RESET};
    use std::io::Write;

    // Reset mode toggles while still on the alternate screen. Covers both
    // modes Clash enables and modes an attached Claude Code session may have.
    let _ = std::io::stdout().write_all(MODES_RESET);
    let _ = std::io::stdout().flush();

    // Leave alternate screen + disable raw mode.
    ratatui::restore();

    // Clear + reset visual state on the main screen so attach-session output
    // doesn't linger and the cursor shape/visibility/attrs are sane.
    let _ = std::io::stdout().write_all(FINAL_RESET);
    let _ = std::io::stdout().flush();
}

/// `clash resources`: for each running clash (found by its daemon socket),
/// its own memory and CPU and every terminal's processes.
async fn run_resources(json: bool) -> Result<()> {
    use application::resources as pure;
    use infrastructure::daemon::client::DaemonClient;
    let procs = infrastructure::resources::processes().map_err(|e| color_eyre::eyre::eyre!(e))?;
    let total = infrastructure::resources::memory_total();
    let mut all = Vec::new();
    for path in DaemonClient::discover_socket_paths() {
        let Some(pid) = path.file_name().and_then(|n| n.to_str()).and_then(|n| {
            n.strip_prefix("daemon-")?
                .strip_suffix(".sock")?
                .parse::<u32>()
                .ok()
        }) else {
            continue;
        };
        let mut client = DaemonClient::new(path);
        if client.connect().await.is_err() {
            continue;
        }
        let infos = client.list_sessions().await.unwrap_or_default();
        let terminals: Vec<pure::Terminal> =
            infos.iter().map(|i| pure::terminal_from(i, None)).collect();
        all.push((
            pid,
            pure::Snapshot {
                cpus: infrastructure::resources::cpus(),
                ..pure::snapshot(&procs, &terminals, pid, total)
            },
        ));
    }
    if json {
        let list: Vec<_> = all
            .iter()
            .map(|(pid, s)| serde_json::json!({ "pid": pid, "snapshot": s }))
            .collect();
        println!("{}", serde_json::to_string_pretty(&list)?);
    } else if all.is_empty() {
        println!("No clash is running.");
    } else {
        for (pid, s) in &all {
            println!("clash pid {pid}");
            print!("{}", pure::render_text(s));
            println!();
        }
    }
    Ok(())
}

/// `clash space`: what the GUI's Disk space tab lists, as text.
fn run_space(root: Option<std::path::PathBuf>, json: bool) -> Result<()> {
    let cfg = infrastructure::config::ConfigHandle::load().get();
    let root = cleanup_root(&cfg, root)?;
    let spots = infrastructure::disk_space::scan(
        &root,
        Vec::new(),
        &|_| {},
        &infrastructure::connections::RunControl::default(),
    )
    .map_err(|e| color_eyre::eyre::eyre!(e))?;
    if json {
        println!("{}", serde_json::to_string_pretty(&spots)?);
    } else {
        print!("{}", application::disk_space::render_text(&spots));
    }
    Ok(())
}

/// `clash connections`: the Settings → Connections list as text. The remote
/// page and its tunnel are the desktop app's, so they show as configured.
fn run_connections(test: bool, json: bool) -> Result<()> {
    use infrastructure::connections;
    let cfg = infrastructure::config::ConfigHandle::load().get();
    let live = connections::Live::default();
    if test {
        for c in connections::status(&cfg, &live) {
            if c.testable && c.state != application::connections::State::Off {
                connections::test(&cfg, c.id, false);
            }
        }
    }
    let rows = connections::status(&cfg, &live);
    if json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
    } else {
        print!("{}", application::connections::render_text(&rows));
    }
    let failing = rows
        .iter()
        .any(|c| c.state == application::connections::State::Failing);
    if failing {
        std::process::exit(1);
    }
    Ok(())
}

/// `clash browser …`: one request to the desktop app, its answer printed.
/// A refusal or failure goes to stderr with exit code 1.
fn run_browser(args: BrowserArgs) -> Result<()> {
    use application::browser_agent::{self as ba, History, Op, Request};
    let stdin_or = |s: String| -> Result<String> {
        if s == "-" {
            let mut buf = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf)?;
            Ok(buf)
        } else {
            Ok(s)
        }
    };
    let fail = |e: String| -> ! {
        eprintln!("clash browser: {e}");
        std::process::exit(1)
    };
    let target = |s: &str| ba::parse_target(s).unwrap_or_else(|e| fail(e));
    let mut shot_out = None;
    let op = match args.action {
        BrowserCmd::Mcp => return Ok(infrastructure::browser_mcp::serve()?),
        BrowserCmd::Tabs => Op::Tabs,
        BrowserCmd::Open { url } => Op::Open { url },
        BrowserCmd::Goto { url } => Op::Goto { url },
        BrowserCmd::Back => Op::History { go: History::Back },
        BrowserCmd::Forward => Op::History {
            go: History::Forward,
        },
        BrowserCmd::Reload => Op::History {
            go: History::Reload,
        },
        BrowserCmd::Close => Op::Close,
        BrowserCmd::Read { viewport } => Op::Read { viewport },
        BrowserCmd::Text { target: t } => Op::Text {
            target: t.as_deref().map(target),
        },
        BrowserCmd::Find { query } => Op::Find {
            query: query.join(" "),
        },
        BrowserCmd::Click {
            target: t,
            at,
            double,
        } => {
            let target = match (t, at) {
                (_, Some(at)) => ba::parse_point(&at).unwrap_or_else(|e| fail(e)),
                (Some(t), None) => target(&t),
                (None, None) => fail("click what? give a ref, a selector or --at X,Y".into()),
            };
            Op::Click { target, double }
        }
        BrowserCmd::Fill { target: t, value } => Op::Fill {
            target: target(&t),
            value: stdin_or(value)?,
        },
        BrowserCmd::Type { text } => Op::Type {
            text: stdin_or(text.join(" "))?,
        },
        BrowserCmd::Key { key } => Op::Key { key },
        BrowserCmd::Scroll { to } => Op::Scroll {
            to: ba::parse_scroll(to.as_deref().unwrap_or("")).unwrap_or_else(|e| fail(e)),
        },
        BrowserCmd::Wait {
            text,
            gone,
            selector,
            url,
            timeout,
        } => Op::Wait {
            text,
            gone,
            selector,
            url,
            secs: timeout,
        },
        BrowserCmd::Eval { code } => Op::Eval {
            code: stdin_or(code)?,
        },
        BrowserCmd::Console { errors, clear } => Op::Console { errors, clear },
        BrowserCmd::Screenshot { out } => {
            shot_out = Some(out);
            Op::Screenshot
        }
    };
    let mut req = Request {
        v: ba::PROTOCOL,
        session: std::env::var("CLASH_SESSION_ID").unwrap_or_default(),
        tab: args.tab,
        op,
    };
    if let Err(e) = req.validate() {
        fail(e);
    }
    let (text, data) = infrastructure::browser_agent::send(&req)
        .and_then(|reply| reply.into_result())
        .unwrap_or_else(|e| fail(e));
    if let Some(out) = shot_out {
        let saved =
            infrastructure::browser_agent::save_shot(&data, out).unwrap_or_else(|e| fail(e));
        if args.json {
            println!(
                "{}",
                serde_json::json!({ "path": saved.path, "width": saved.width, "height": saved.height })
            );
        } else {
            println!(
                "{} ({}×{} page pixels)",
                saved.path.display(),
                saved.width,
                saved.height
            );
        }
        return Ok(());
    }
    if args.json {
        println!("{}", serde_json::to_string_pretty(&data)?);
    } else {
        print!("{text}");
    }
    Ok(())
}

fn run_keeper(action: KeeperCmd) -> Result<()> {
    use infrastructure::keeper_driver as driver;
    let root = infrastructure::keepers::root();
    match action {
        KeeperCmd::List { json } => {
            let all = driver::cli_list(&root);
            if json {
                println!("{}", serde_json::to_string_pretty(&all)?);
            } else if all.is_empty() {
                println!("No keepers.");
            } else {
                for k in &all {
                    let paused = if k.paused {
                        " (paused)"
                    } else if k.holding {
                        " (holding calls)"
                    } else {
                        ""
                    };
                    let about = if k.about.is_empty() {
                        String::new()
                    } else {
                        format!(" — {}", k.about)
                    };
                    println!("{}\t{}{paused}{about}", k.id, k.name);
                }
            }
        }
        KeeperCmd::Propose { file } => propose(&file, application::proposals::keeper_draft)?,
        KeeperCmd::Mark { key, note, keeper } => {
            let id = ledger_keeper(&root, keeper);
            let lines = if key == "-" {
                let mut s = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
                application::keeper_ledger::parse_lines(&s)
            } else {
                vec![(key, note.join(" "))]
            };
            let now = infrastructure::clock::now_ms();
            let done = infrastructure::keepers::update_ledger(&root, &id, |l| {
                lines
                    .iter()
                    .try_for_each(|(k, n)| application::keeper_ledger::mark(l, k, n, now))
            })?;
            if let Err(e) = done {
                eprintln!("Not marked: {e}");
                std::process::exit(1);
            }
            println!("Marked {}.", lines.len());
        }
        KeeperCmd::Rule { text, why, keeper } => {
            let id = ledger_keeper(&root, keeper);
            match infrastructure::keeper_driver::propose_rule(&root, &id, &text.join(" "), &why) {
                Ok(()) => println!(
                    "Proposed. It is not a rule yet: it joins your charter when the human accepts it in clash."
                ),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        KeeperCmd::Seen { key, keeper } => {
            let id = ledger_keeper(&root, keeper);
            let l = infrastructure::keepers::load_ledger(&root, &id);
            println!(
                "{}",
                application::keeper_ledger::seen_line(
                    l.marks.get(key.trim()),
                    infrastructure::clock::now_ms()
                )
            );
        }
        KeeperCmd::Forget { key, keeper } => {
            let id = ledger_keeper(&root, keeper);
            let had = infrastructure::keepers::update_ledger(&root, &id, |l| {
                l.marks.remove(key.trim()).is_some()
            })?;
            println!("{}", if had { "Forgotten." } else { "not seen" });
        }
        KeeperCmd::Call { id, text, from } => {
            let env = |k: &str| std::env::var(k).unwrap_or_default();
            let session = env("CLASH_SESSION_ID");
            let cfg = infrastructure::config::ConfigHandle::load().get();
            let name = driver::cli_call(
                &root,
                &id,
                &text.join(" "),
                &from,
                &session,
                &env("CLASH_KEEPER_ID"),
                cfg.keepers.daily_calls,
            )
            .unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(1);
            });
            if !cfg.keepers.enabled {
                println!("Called {name}, but keepers are off: it waits until they are on.");
            } else if session.is_empty() {
                println!("Called {name}.");
            } else {
                println!("Called {name}. Its reply comes back to this session as a follow-up.");
            }
        }
    }
    Ok(())
}

/// The keeper a mark command is about: `--keeper`, else the one this
/// session belongs to. Exits when there is none, or no such keeper.
fn ledger_keeper(root: &std::path::Path, named: Option<String>) -> String {
    let id = named.unwrap_or_else(|| std::env::var("CLASH_KEEPER_ID").unwrap_or_default());
    if id.is_empty() {
        eprintln!("No keeper: run this from a keeper's session, or name one with --keeper <id>.");
        std::process::exit(1);
    }
    if infrastructure::keepers::checked_id(&id).is_err()
        || infrastructure::keepers::load(root, &id).is_none()
    {
        eprintln!("No keeper '{id}' (see `clash keeper list`).");
        std::process::exit(1);
    }
    id
}

/// `clash keeper propose` / `clash team propose`: check the draft, name who
/// proposes it from the registry, and file it for the desktop app to review.
fn propose(
    file: &std::path::Path,
    parse: fn(&str) -> Result<application::proposals::Proposal, String>,
) -> Result<()> {
    let text = if file.as_os_str() == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
        s
    } else {
        std::fs::read_to_string(file)?
    };
    let p = parse(&text).unwrap_or_else(|e| {
        eprintln!("Not proposed: {e}");
        std::process::exit(1);
    });
    file_proposal(p)
}

/// File a proposal under its proposer (this session, its keeper, or you).
fn file_proposal(mut p: application::proposals::Proposal) -> Result<()> {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let (sid, by) = infrastructure::keeper_driver::proposer(
        &infrastructure::keepers::root(),
        &env("CLASH_SESSION_ID"),
        &env("CLASH_KEEPER_ID"),
    );
    p.by_session = sid;
    p.by = by;
    p.at = infrastructure::clock::now_ms();
    let root = infrastructure::proposals::root();
    infrastructure::proposals::file(&root, p.clone()).unwrap_or_else(|e| {
        eprintln!("Not proposed: {e}");
        std::process::exit(1);
    });
    if p.kind == "start" {
        println!(
            "Asked to start the {} team. Nothing runs until you start it from the clash desktop app (it shows in the inbox and the TEAMS section).",
            p.name()
        );
    } else {
        println!(
            "Proposed {} \"{}\". Nothing runs until you review and create it in the clash desktop app (it shows in the inbox and the {} section).",
            p.kind,
            p.name(),
            if p.kind == "team" { "TEAMS" } else { "KEEPERS" }
        );
    }
    for n in &p.notes {
        println!("  note: {n}");
    }
    Ok(())
}

async fn run_insights(action: InsightsCmd) -> Result<()> {
    use application::insights as ins;
    use infrastructure::insights as store;
    let cfg = infrastructure::config::ConfigHandle::load().get();
    let root = store::root();
    let now = infrastructure::clock::now_ms;
    match action {
        InsightsCmd::Digest { days, json } => {
            let started = std::time::Instant::now();
            let digest = store::digest(&cfg, days.unwrap_or(cfg.insights.days), now());
            if json {
                println!("{}", serde_json::to_string_pretty(&digest)?);
            } else {
                print!("{}", ins::summary_text(&digest));
                eprintln!("(built in {:.1}s)", started.elapsed().as_secs_f64());
            }
        }
        InsightsCmd::Usage {
            days,
            day,
            live,
            agent,
            billing,
            provider,
            model,
            project,
            kind,
            workspace,
            json,
        } => {
            let started = std::time::Instant::now();
            let filter = application::usage::Filter {
                agent,
                billing,
                provider,
                model,
                project,
                kind,
                workspace,
            };
            if live {
                let live = infrastructure::usage::live(&cfg, now(), &filter);
                if json {
                    println!("{}", serde_json::to_string_pretty(&live)?);
                } else {
                    print!("{}", application::usage::live_text(&live, &filter));
                }
                return Ok(());
            }
            let report = match day {
                Some(day) => infrastructure::usage::report_day(&cfg, &day, now(), &filter)
                    .map_err(|e| color_eyre::eyre::eyre!(e))?,
                None => infrastructure::usage::report(
                    &cfg,
                    days.unwrap_or(cfg.insights.days),
                    now(),
                    &filter,
                ),
            };
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{}", application::usage::summary_text(&report));
                eprintln!("(built in {:.1}s)", started.elapsed().as_secs_f64());
            }
        }
        InsightsCmd::Run => {
            let agent = domain::entities::AgentKind::parse(&cfg.insights.agent);
            let run = store::start_run(&cfg, agent, now())?;
            let launch = store::launch(&cfg, &root, &run);
            // Registered so the GUI can reopen the analyst to discuss the run.
            store::register_session(&root, &run);
            println!(
                "Run {} — the analyst starts in {}",
                run.id,
                store::run_dir(&root, &run.id).display()
            );
            let mut cmd = std::process::Command::new(&launch.bin);
            infrastructure::daemon::session::agent_command(
                &mut cmd,
                &run.session_id,
                &launch.bin,
                &launch.args,
                &launch.env,
            );
            let status = cmd.current_dir(&root).status();
            let settled = match &status {
                Err(e) => {
                    let why = format!("could not start {}: {e}", launch.bin);
                    store::fail_run(&root, &run.id, &why, now())?;
                    println!("Run {} failed: {why}", run.id);
                    None
                }
                Ok(_) => store::finish_run(&root, &run.id, now())?,
            };
            match settled {
                Some(r) if r.status == ins::RunStatus::Finished => {
                    let open = store::open(&root);
                    let mine = open.iter().filter(|o| o.run_id == r.id).count();
                    println!(
                        "Run {} finished: {mine} new suggestion(s). See `clash insights list`.",
                        r.id
                    );
                }
                Some(r) => println!("Run {} failed: {}", r.id, r.note),
                None => {}
            }
        }
        InsightsCmd::End { run_id } => {
            let run = store::end_run(&root, &run_id, now()).unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(1);
            });
            store::stop_elsewhere(&run).await;
            infrastructure::hooks::write_session_status(&run.session_id, "idle");
            match run.status {
                ins::RunStatus::Finished => println!(
                    "Run {} had finished: see `clash insights list`. Its analyst is stopped.",
                    run.id
                ),
                _ => println!("Ended run {}.", run.id),
            }
        }
        InsightsCmd::List { json } => {
            let open = store::open(&root);
            if json {
                println!("{}", serde_json::to_string_pretty(&open)?);
            } else if open.is_empty() {
                println!("No open suggestions.");
            } else {
                for o in &open {
                    println!(
                        "{}\t{} — {}",
                        o.identity, o.suggestion.title, o.suggestion.why
                    );
                }
            }
        }
        InsightsCmd::Dismiss { id, reason, done } => {
            let kind = if done {
                ins::OutcomeKind::Done
            } else {
                ins::OutcomeKind::Dismissed
            };
            let o = store::record_outcome(&root, &id, kind, &reason, now()).unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(1);
            });
            println!(
                "Closed {}{}.",
                o.id,
                if o.title.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", o.title)
                }
            );
        }
    }
    Ok(())
}

/// `clash team …` (`docs/teams.md` → CLI).
async fn run_team(action: TeamCmd) -> Result<()> {
    use infrastructure::teams as store;
    let fail = |e: String| -> ! {
        eprintln!("{e}");
        std::process::exit(1);
    };
    let root = store::root();
    let cfg = infrastructure::config::ConfigHandle::load().get();
    let claude_dir = cfg.claude_dir();
    let load =
        |id: &str| store::load(&root, id).unwrap_or_else(|| fail(format!("no team preset {id}")));
    match action {
        TeamCmd::List { json } => {
            let all = store::listing(&root, &claude_dir);
            if json {
                println!("{}", serde_json::to_string_pretty(&all)?);
            } else if all.is_empty() {
                println!("No team presets.");
            } else {
                for l in &all {
                    let scope = match l.preset.scope {
                        application::teams::Scope::User => "user".to_string(),
                        application::teams::Scope::Project => l.preset.project.clone(),
                    };
                    println!(
                        "{}\t{} — {} role(s), {scope}, {}",
                        l.preset.id,
                        l.preset.name,
                        l.preset.roles.len(),
                        l.install.label()
                    );
                }
            }
        }
        TeamCmd::Install {
            id,
            overwrite,
            keep,
        } => {
            let choice = (overwrite || keep).then_some(overwrite);
            let r = store::install(
                &root,
                &claude_dir,
                &load(&id),
                &[],
                store::Extra::AsPreset,
                choice,
            )
            .unwrap_or_else(|e| fail(e));
            if r.needs_decision {
                println!("Edited since clash wrote them:");
                r.edited.iter().for_each(|f| println!("  {f}"));
                fail("Nothing written: pass --keep or --overwrite.".into());
            }
            r.written.iter().for_each(|f| println!("wrote   {f}"));
            r.removed.iter().for_each(|f| println!("removed {f}"));
            r.kept.iter().for_each(|f| println!("kept    {f} (edited)"));
            if r.written.is_empty() && r.removed.is_empty() {
                println!("Up to date.");
            }
        }
        TeamCmd::Uninstall { id } => {
            let r = store::uninstall(&root, &claude_dir, &load(&id)).unwrap_or_else(|e| fail(e));
            r.removed.iter().for_each(|f| println!("removed {f}"));
            r.kept.iter().for_each(|f| println!("kept    {f} (edited)"));
        }
        TeamCmd::Propose { file } => propose(&file, application::proposals::team_draft)?,
        TeamCmd::Request { id, text, cwd, why } => {
            if store::load(&root, &id.trim().to_ascii_lowercase()).is_none() {
                fail(format!(
                    "no team preset {id} — `clash team list` shows them"
                ));
            }
            let dir = match cwd {
                Some(d) => d,
                None => std::env::current_dir()?,
            };
            let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
            let p = application::proposals::start_draft(
                &id,
                &dir.to_string_lossy(),
                &text.join(" "),
                &why,
            )
            .unwrap_or_else(|e| fail(e));
            file_proposal(p)?;
        }
        TeamCmd::Adopt { project } => {
            let project = std::fs::canonicalize(&project).unwrap_or(project);
            let a = store::adopt(&project).unwrap_or_else(|e| fail(e));
            if store::load(&root, &a.preset.id).is_some() {
                fail(format!("a preset {} exists already", a.preset.id));
            }
            let p = store::save(&root, &a.preset).unwrap_or_else(|e| fail(e));
            println!("Saved preset {} ({} role(s)).", p.id, p.roles.len());
            a.notes.iter().for_each(|n| println!("  {n}"));
        }
        TeamCmd::Start { id, prompt, cwd } => {
            let agents = infrastructure::agent::Agents::from_config(&cfg);
            let prepared = store::prepare(&agents, &id, cwd.as_deref()).unwrap_or_else(|e| fail(e));
            let first = prepared
                .prompt(prompt.as_deref(), None)
                .unwrap_or_else(|e| fail(e));
            let sid = uuid::Uuid::now_v7().to_string();
            // Members start in the clash whose daemon holds the lead.
            let mut daemon = None;
            for path in infrastructure::daemon::client::DaemonClient::discover_socket_paths() {
                let mut c = infrastructure::daemon::client::DaemonClient::new(path);
                if c.connect().await.is_ok() {
                    daemon = Some(c);
                    break;
                }
            }
            let Some(mut daemon) = daemon else {
                fail(
                    "a team runs inside clash: open the desktop app or `clash`, then start it \
                     again (or ask for it with `clash team request`)"
                        .into(),
                );
            };
            let run = infrastructure::team_runs::begin(
                &prepared.preset,
                &sid,
                &prepared.cwd,
                infrastructure::team_runs::Begin::default(),
            )
            .unwrap_or_else(|e| fail(e));
            let launch = infrastructure::team_runs::lead_launch(&agents, &sid, &run, &first);
            let name = store::lead_name(&prepared.preset);
            infrastructure::hooks::registry::register_lead(
                &sid,
                &name,
                &prepared.cwd,
                run.members[0].kind(),
                &id,
                None,
            );
            infrastructure::hooks::save_session_name(&sid, &name, Some(&prepared.cwd));
            infrastructure::hooks::write_session_status(&sid, "starting");
            let (cols, rows) = crossterm::terminal::size().unwrap_or((120, 40));
            let spawned = daemon
                .create_session(
                    &sid,
                    &launch.bin,
                    &launch.args,
                    Some(&prepared.cwd),
                    Some(name),
                    cols,
                    rows,
                    launch.env,
                    launch.raw_startup,
                )
                .await;
            if let Err(e) = spawned {
                // It may have run anyway (a reply that timed out).
                let _ = daemon.kill_session(&sid).await;
                infrastructure::hooks::registry::unregister(&sid);
                infrastructure::team_runs::discard(&sid);
                fail(format!("could not start the lead: {e}"));
            }
            drop(daemon);
            return infrastructure::windowing::attach::run_attach_client(sid).await;
        }
        TeamCmd::Board => {
            let (run, me) = my_team();
            print!("{}", application::team_run::board_text(&run, &me));
        }
        TeamCmd::Send { to, text } => {
            let (run, me) = my_team();
            let now = infrastructure::clock::now_ms();
            team_edit(&run, |r| {
                application::team_run::send(r, &me, &to, &text.join(" "), now)
            });
            println!("Sent.");
        }
        TeamCmd::Task { action } => {
            use application::team_run as tr;
            let (run, me) = my_team();
            let now = infrastructure::clock::now_ms();
            match action {
                TeamTaskCmd::Add {
                    subject,
                    to,
                    detail,
                    after,
                } => {
                    let owner = to.unwrap_or_default();
                    let id = team_edit(&run, |r| {
                        tr::add_task(r, &me, &subject, &detail, &owner, &after, now)
                    });
                    println!("Task #{id} added.");
                }
                TeamTaskCmd::Assign { id, to } => {
                    team_edit(&run, |r| tr::assign(r, &me, id, &to, now));
                    println!("Task #{id} is {to}'s.");
                }
                TeamTaskCmd::Start { id } => {
                    team_edit(&run, |r| tr::start_task(r, &me, id, now));
                    println!("Task #{id} started.");
                }
                TeamTaskCmd::Done { id, result } => {
                    if run.task(id).is_none() {
                        fail(format!("no task #{id}"));
                    }
                    // The check runs before the lock: it may take minutes.
                    if let Err(why) = infrastructure::team_runs::run_gate(&run, id, &me) {
                        eprintln!("{why}");
                        std::process::exit(2);
                    }
                    team_edit(&run, |r| tr::complete_task(r, &me, id, &result, now));
                    println!("Task #{id} done.");
                }
            }
        }
    }
    Ok(())
}

/// The team run this session belongs to, and its member name there, from
/// `CLASH_SESSION_ID` — the id clash gives every agent session it starts.
fn my_team() -> (application::team_run::TeamRun, String) {
    let sid = std::env::var("CLASH_SESSION_ID").unwrap_or_default();
    match infrastructure::team_runs::find_by_session(&infrastructure::team_runs::root(), &sid) {
        Some(found) => found,
        None => {
            eprintln!(
                "This session is in no clash team (CLASH_SESSION_ID={}).",
                if sid.is_empty() { "unset" } else { &sid }
            );
            std::process::exit(1);
        }
    }
}

/// Apply one `clash team` command to `run` under its lock; exit 1 with the
/// refusal.
fn team_edit<T>(
    run: &application::team_run::TeamRun,
    f: impl FnOnce(&mut application::team_run::TeamRun) -> Result<T, String>,
) -> T {
    let root = infrastructure::team_runs::root();
    let out = match infrastructure::team_runs::update(&root, &run.id, f) {
        Ok(Some(r)) => r,
        Ok(None) => Err("that team's run is gone".to_string()),
        Err(e) => Err(e.to_string()),
    };
    out.unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    })
}

/// The folder a cleanup scans: `--root`, else `workflows.workspace_dir`.
fn cleanup_root(
    cfg: &infrastructure::config::Config,
    root: Option<std::path::PathBuf>,
) -> Result<std::path::PathBuf> {
    if let Some(root) = root {
        return Ok(root);
    }
    let Some(root) = cfg.workspace_root() else {
        color_eyre::eyre::bail!(
            "no workspace folder: set workflows.workspace_dir, or pass --root <dir>"
        );
    };
    if let Some(why) = infrastructure::workspace::workspace_refusal(&root) {
        color_eyre::eyre::bail!("workflows.workspace_dir: {why} (or pass --root <dir>)");
    }
    Ok(root)
}

/// `clash worktrees clean`: the same check and removal as the GUI's
/// "Clean up worktrees…" (`infrastructure::worktree_cleanup`).
fn run_worktrees_clean(yes: bool, root: Option<std::path::PathBuf>) -> Result<()> {
    use infrastructure::worktree_cleanup as wc;
    let cfg = infrastructure::config::ConfigHandle::load().get();
    let root = cleanup_root(&cfg, root)?;
    let guards = wc::guards(&cfg.workflows_dir(), Vec::new());
    let cands = wc::scan(&root, &guards, true);
    let human =
        |b: Option<u64>| b.map_or_else(|| "-".to_string(), application::disk_space::human_bytes);
    let freed: u64 = cands
        .iter()
        .filter(|c| c.removable)
        .filter_map(|c| c.bytes)
        .sum();
    for c in &cands {
        let tag = if c.removable { "remove" } else { "keep  " };
        let branch = c.branch.as_deref().unwrap_or("(detached)");
        println!(
            "{tag} {:>6}  {}  [{branch}] — {}",
            human(c.bytes),
            c.path,
            c.reason
        );
    }
    let n = cands.iter().filter(|c| c.removable).count();
    println!();
    if !yes {
        println!(
            "{n} to remove, {} kept — would free {}. Dry run: re-run with --yes.",
            cands.len() - n,
            human(Some(freed))
        );
        return Ok(());
    }
    let out = wc::run(&cands, &guards);
    for (path, e) in &out.failed {
        eprintln!("failed  {path}: {e}");
    }
    let freed: u64 = cands
        .iter()
        .filter(|c| out.removed.contains(&c.path))
        .filter_map(|c| c.bytes)
        .sum();
    println!(
        "removed {}, kept {}, failed {} — freed about {}.",
        out.removed.len(),
        out.kept.len(),
        out.failed.len(),
        human(Some(freed))
    );
    Ok(())
}

/// Run the `clash config` subcommand.
///
/// Everything here is read-only; nothing writes config. `--validate` is the
/// only mode that can fail the process, so it is usable in a pre-commit hook.
fn run_config(args: ConfigArgs) -> Result<()> {
    use infrastructure::config::{schema, Config, ConfigHandle};

    if args.path {
        println!("{}", Config::config_path().display());
        return Ok(());
    }
    if args.defaults {
        print!("{}", schema::defaults_toml());
        return Ok(());
    }
    if args.schema {
        println!("{}", serde_json::to_string_pretty(&schema::json_schema())?);
        return Ok(());
    }

    let handle = ConfigHandle::load();

    if args.validate {
        let path = handle.config_path();
        if let Some(error) = handle.error() {
            println!("{} {}", "✗".red(), error);
            std::process::exit(1);
        }
        let issues = handle.issues();
        if issues.is_empty() {
            println!("{} {} is valid", "✓".green(), path.display());
            return Ok(());
        }
        let errors = issues
            .iter()
            .filter(|i| i.severity == schema::Severity::Error)
            .count();
        for issue in &issues {
            let mark = match issue.severity {
                schema::Severity::Error => "✗".red(),
                schema::Severity::Warning => "!".yellow(),
            };
            println!("{} {}: {}", mark, issue.path, issue.message);
        }
        if errors > 0 {
            std::process::exit(1);
        }
        println!(
            "\n{} unknown keys are preserved on save — clash just doesn't read them.",
            "note:".dark_grey()
        );
        return Ok(());
    }

    // Default (and `--show-effective`): the merged config with provenance.
    print!("{}", handle.effective_toml());
    if let Some(error) = handle.error() {
        eprintln!("\n{} {}", "✗".red(), error);
        eprintln!("  Values above are defaults; writes are blocked until this is fixed.");
        std::process::exit(1);
    }
    Ok(())
}

/// Run the CLI update command.
async fn run_update() -> Result<()> {
    println!("clash v{}", env!("CARGO_PKG_VERSION"));
    println!("Checking for updates...");

    match infrastructure::update::perform_update_cli().await {
        Ok(version) => {
            println!("{} Updated to v{}!", "✓".green(), version);
            println!("  Restart clash to use the new version.");
            Ok(())
        }
        Err(msg) => {
            println!("{}", msg);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_team_request_takes_the_rest_of_the_line_as_its_text() {
        let a = Args::try_parse_from([
            "clash",
            "team",
            "request",
            "--cwd",
            "/w",
            "review-panel",
            "Review",
            "PR",
            "12",
        ])
        .unwrap();
        let Some(Cmd::Team {
            action: TeamCmd::Request { id, text, cwd, why },
        }) = a.command
        else {
            panic!("{:?}", a.command)
        };
        assert_eq!(id, "review-panel");
        assert_eq!(text.join(" "), "Review PR 12");
        assert_eq!(cwd.as_deref(), Some(std::path::Path::new("/w")));
        assert!(why.is_empty());
        assert!(Args::try_parse_from(["clash", "team", "request", "review-panel"]).is_err());
    }
}
