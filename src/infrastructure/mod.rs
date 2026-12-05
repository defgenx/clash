/// A keeper's runs from its transcripts (docs/keepers.md → Following a keeper).
pub mod activity;
pub mod agent;
pub mod app;
/// The embedded browser's sign-ins from your own browser — GUI-only, like
/// `explorer`, so the binary's private-`mod` build would flag it.
#[allow(dead_code)]
pub mod browser_signins;
pub mod clipboard;
pub mod config;
/// What `application::connections` judges, and each connection's check.
pub mod connections;
pub mod daemon;
pub mod detached;
/// Terminal file drops are stored only by the GUI (lib crate) — same
/// dead-code allowance as `gh`/`forge`.
#[allow(dead_code)]
pub mod drops;
pub mod env_path;
pub mod error;
pub mod event;
/// Files-panel IO, consumed only through the lib crate (GUI commands) — same
/// dead-code allowance as `gh`/`forge`.
#[allow(dead_code)]
pub mod explorer;
/// Forge implementations are consumed only through the lib crate (GUI Tauri
/// commands), like `domain::forge` — same dead-code allowance, same exit
/// condition (a TUI with PR features).
#[allow(dead_code)]
pub mod forge;
pub mod fs;
/// gh integration is consumed only through the lib crate (GUI PR commands);
/// the binary's private-`mod` compilation would otherwise flag it as dead.
#[allow(dead_code)]
pub mod gh;
pub mod git;
/// Refs, log and blame for the GUI's diff viewer and Files panel — same
/// dead-code allowance as `gh`/`forge`.
#[allow(dead_code)]
pub mod git_log;
pub mod hermes;
pub mod hooks;
pub mod ide;
/// The CLI reads the digest, runs and outcomes; acting on a suggestion and
/// automatic runs are the GUI's (lib crate) — same allowance as `gh`/`forge`.
#[allow(dead_code)]
pub mod insights;
/// Same allowance as `jira`: Jev advises the GUI's workflows only.
#[allow(dead_code)]
pub mod jev;
/// Jira transport is consumed only through the lib crate (the GUI share
/// command) — same dead-code allowance as `gh`/`forge`.
#[allow(dead_code)]
pub mod jira;
pub mod keeper_driver;
pub mod keepers;
/// Same allowance as `jira`: the Linear share transport is GUI-only.
#[allow(dead_code)]
pub mod linear;
pub mod logging;
/// Agent CLIs' model catalogs, for the GUI's keeper editor (keepers are
/// edited only there) — same dead-code allowance as `gh`/`forge`.
#[allow(dead_code)]
pub mod model_catalog;
/// Same allowance as `jira`: the remote page's tunnel is run by the GUI.
#[allow(dead_code)]
pub mod ngrok;
pub mod omp;
pub mod process_scan;
/// Where proposed keepers and teams wait (`application::proposals`).
/// `remove` serves only the GUI's commands — same allowance as `insights`.
#[allow(dead_code)]
pub mod proposals;
/// Same allowance as `jira`: read for Jev, which the GUI runs.
#[allow(dead_code)]
pub mod provider_keys;
/// The tracker clients' shared POST (`jira`, `linear`); GUI-only like them.
#[allow(dead_code)]
pub mod secure_post;
pub mod session_refresh;
/// The skills an agent can run, for the GUI's keeper editor — same
/// dead-code allowance as `model_catalog`.
#[allow(dead_code)]
pub mod skill_catalog;
pub mod skills;
/// Same allowance as `ngrok`: the own-server tunnel is run by the GUI.
#[allow(dead_code)]
pub mod ssh_tunnel;
/// Deleting presets and reading Claude Code's settings for the Settings row
/// are the GUI's — same allowance as `gh`/`forge`.
#[allow(dead_code)]
pub mod teams;
pub mod tui;
pub mod update;
/// Webhook transport is consumed only through the lib crate (GUI share and
/// notify commands) — same dead-code allowance as `gh`/`forge`.
#[allow(dead_code)]
pub mod webhook;
pub mod windowing;
/// Workspace items are driven by the GUI in v1 — same dead-code allowance
/// as `gh`/`forge`.
#[allow(dead_code)]
pub mod workspace;
pub mod worktree_cleanup;
