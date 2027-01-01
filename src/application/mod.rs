pub mod actions;
/// A session's runs from its transcript (docs/keepers.md → Following a keeper).
pub mod activity;
pub mod agent_browser;
pub mod agent_console;
pub mod autonomy;
pub mod browser_agent;
pub mod browser_chrome;
pub mod browser_mcp;
pub mod commands;
/// Everything clash talks to, as one list (Settings → Connections,
/// `clash connections`). The check parsers serve the GUI's tests too.
pub mod connections;
pub mod conversation_input;
pub mod conversation_search;
pub mod decisions;
pub mod design_pick;
pub mod diff;
pub mod disk_space;
pub mod effects;
pub mod explain_tree;
pub mod explorer;
pub mod forge_url;
pub mod harness;
pub mod ids;
pub mod insights;
pub mod jev;
pub mod keeper;
/// Keepers as bots: calls from sessions, hook-event wakes, and acting on
/// other sessions (docs/keepers.md → Sessions and keepers).
pub mod keeper_bus;
/// Calls from outside the machine for keepers: signatures, GitHub and
/// tracker payloads, and replies (docs/keepers.md → From outside).
pub mod keeper_ingress;
pub mod keeper_ledger;
pub mod keeper_report;
pub mod nav;
pub mod pair_guard;
pub mod pr_stack;
pub mod prompt_queue;
/// Keepers and team presets a session proposes; a human creates them.
pub mod proposals;
pub mod reducer;
pub mod registry;
pub mod remote;
pub mod remote_helper;
pub mod remote_workflow;
pub mod resources;
pub mod review_size;
pub mod saved_prompts;
pub mod session_list;
pub mod session_work;
pub mod skill_admin;
pub mod skill_template;
pub mod slash_commands;
pub mod state;
pub mod store;
pub mod task_list;
pub mod team_run;
pub mod teams;
pub mod text;
pub mod time_words;
pub mod trackers;
pub mod tunnel;
pub mod tunnel_services;
/// Usage statistics over every agent CLI's sessions (docs/insights.md → Usage).
pub mod usage;
pub mod usage_limit;
pub mod waves;
pub mod web_push;
pub mod wild;
pub mod workflow;
pub mod workflow_queue;
pub mod workflow_run;
pub mod workflow_share;
pub mod workspace;
pub mod worktree;
pub mod worktree_cleanup;
