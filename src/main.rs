mod adapters;
mod application;
mod domain;
mod infrastructure;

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

/// clash — Terminal UI for Claude Code Sessions & Agent Teams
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
    /// Build a run and start the analyst in this terminal
    Run,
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
        Some(Cmd::Keeper { action }) => {
            return run_keeper(action);
        }
        Some(Cmd::Insights { action }) => {
            return run_insights(action);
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
    use crate::infrastructure::tui::terminal_reset::{FINAL_RESET, MODES_RESET};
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

/// `clash worktrees clean`: the same check and removal as the GUI's
/// "Clean up worktrees…" (`infrastructure::worktree_cleanup`).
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
                    let paused = if k.paused { " (paused)" } else { "" };
                    let about = if k.about.is_empty() {
                        String::new()
                    } else {
                        format!(" — {}", k.about)
                    };
                    println!("{}\t{}{paused}{about}", k.id, k.name);
                }
            }
        }
        KeeperCmd::Call { id, text, from } => {
            let env = |k: &str| std::env::var(k).unwrap_or_default();
            let session = env("CLASH_SESSION_ID");
            let name = driver::cli_call(
                &root,
                &id,
                &text.join(" "),
                &from,
                &session,
                &env("CLASH_KEEPER_ID"),
            )
            .unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(1);
            });
            let cfg = infrastructure::config::ConfigHandle::load().get();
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

fn run_insights(action: InsightsCmd) -> Result<()> {
    use application::insights as ins;
    use infrastructure::insights as store;
    let cfg = infrastructure::config::ConfigHandle::load().get();
    let root = store::root();
    let now = infrastructure::keepers::now_ms;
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
        InsightsCmd::Run => {
            let agent = domain::entities::AgentKind::parse(&cfg.insights.agent);
            let run = store::start_run(&cfg, agent, now())?;
            let dir = store::run_dir(&root, &run.id);
            let launch = store::launch(&cfg, &root, &run);
            // Registered so the GUI can reopen the analyst to discuss the run.
            infrastructure::hooks::registry::register(
                &run.session_id,
                &format!("Insights {}", run.id),
                &dir.to_string_lossy(),
                None,
                agent,
                None,
                &Default::default(),
            );
            println!("Run {} — the analyst starts in {}", run.id, dir.display());
            let status = std::process::Command::new(&launch.bin)
                .args(&launch.args)
                .envs(&launch.env)
                .current_dir(&dir)
                .status();
            if let Err(e) = &status {
                eprintln!("could not start {}: {e}", launch.bin);
            }
            match store::finish_run(&root, &run.id, now())? {
                Some(r) if r.status == ins::RunStatus::Finished => {
                    let open = store::open(&root);
                    let mine = open.iter().filter(|o| o.run == r.id).count();
                    println!(
                        "Run {} finished: {mine} new suggestion(s). See `clash insights list`.",
                        r.id
                    );
                }
                Some(r) => println!("Run {} failed: {}", r.id, r.note),
                None => {}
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
                    println!("{}\t{} — {}", o.id, o.suggestion.title, o.suggestion.why);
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

fn run_worktrees_clean(yes: bool, root: Option<std::path::PathBuf>) -> Result<()> {
    use infrastructure::worktree_cleanup as wc;
    let cfg = infrastructure::config::ConfigHandle::load().get();
    let Some(root) = root.or_else(|| cfg.workspace_root()) else {
        color_eyre::eyre::bail!(
            "no workspace folder: set workflows.workspace_dir, or pass --root <dir>"
        );
    };
    let guards = wc::guards(&cfg.workflows_dir(), Vec::new());
    let cands = wc::scan(&root, &guards, true);
    let human = |b: Option<u64>| match b {
        Some(b) if b >= 1 << 30 => format!("{:.1}G", b as f64 / (1u64 << 30) as f64),
        Some(b) => format!("{}M", b >> 20),
        None => "-".to_string(),
    };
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
