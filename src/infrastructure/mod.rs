pub mod agent;
pub mod app;
pub mod clipboard;
pub mod config;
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
/// Same allowance as `jira`: Jev advises the GUI's workflows only.
#[allow(dead_code)]
pub mod jev;
/// Jira transport is consumed only through the lib crate (the GUI share
/// command) — same dead-code allowance as `gh`/`forge`.
#[allow(dead_code)]
pub mod jira;
/// Same allowance as `jira`: keepers are run by the GUI in v1; the TUI only
/// relaunches their sessions.
#[allow(dead_code)]
pub mod keepers;
/// Same allowance as `jira`: the Linear share transport is GUI-only.
#[allow(dead_code)]
pub mod linear;
pub mod logging;
/// Same allowance as `jira`: the remote page's tunnel is run by the GUI.
#[allow(dead_code)]
pub mod ngrok;
pub mod omp;
pub mod process_scan;
/// Same allowance as `jira`: read for Jev, which the GUI runs.
#[allow(dead_code)]
pub mod provider_keys;
/// The tracker clients' shared POST (`jira`, `linear`); GUI-only like them.
#[allow(dead_code)]
pub mod secure_post;
pub mod session_refresh;
pub mod skills;
/// Slack Web API for keepers (Socket Mode address, replies); GUI-driven.
#[allow(dead_code)]
pub mod slack;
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
