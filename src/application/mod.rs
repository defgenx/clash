pub mod actions;
/// A session's runs from its transcript (docs/keepers.md → Following a keeper).
pub mod activity;
pub mod autonomy;
/// Everything clash talks to, as one list (Settings → Connections,
/// `clash connections`). The check parsers serve the GUI's tests too.
#[allow(dead_code)]
pub mod connections;
/// Same allowance as `workflow`: the decision queue is driven by the GUI in v1.
#[allow(dead_code)]
pub mod decisions;
/// The embedded browser's design mode is GUI-only — same allowance as `workflow`.
#[allow(dead_code)]
pub mod design_pick;
pub mod diff;
pub mod effects;
/// Same allowance as `workflow`: drill-down explanations are GUI-only in v1.
#[allow(dead_code)]
pub mod explain_tree;
/// Consumed only through the lib crate (the GUI's Files panel); the binary's
/// private-`mod` compilation would otherwise flag it as dead code.
#[allow(dead_code)]
pub mod explorer;
/// Same allowance as `workflow`: the GUI's keeper form offers these.
#[allow(dead_code)]
pub mod harness;
/// Same allowance as `infrastructure::insights`: part of it serves only the
/// GUI's commands.
#[allow(dead_code)]
pub mod insights;
/// Same allowance as `workflow`: Jev advises the GUI's workflows in v1.
#[allow(dead_code)]
pub mod jev;
/// Same allowance as `workflow`: keepers are run by the GUI in v1.
#[allow(dead_code)]
pub mod keeper;
/// Keepers as bots: calls from sessions, hook-event wakes, and acting on
/// other sessions (docs/keepers.md → Sessions and keepers).
#[allow(dead_code)]
pub mod keeper_bus;
/// Calls from outside the machine for keepers: signatures, GitHub and
/// tracker payloads, and replies (docs/keepers.md → From outside).
#[allow(dead_code)]
pub mod keeper_ingress;
pub mod keeper_report;
pub mod nav;
/// Same allowance as `remote`.
#[allow(dead_code)]
pub mod pair_guard;
/// Same allowance as `workflow`: PR stacks are consumed by the GUI in v1.
#[allow(dead_code)]
pub mod pr_stack;
pub mod prompt_queue;
/// Keepers and team presets a session proposes; a human creates them.
pub mod proposals;
pub mod reducer;
/// Same allowance as `workflow`: the phone remote is served by the GUI.
#[allow(dead_code)]
pub mod remote;
/// Same allowance as `remote`.
#[allow(dead_code)]
pub mod remote_workflow;
/// Same allowance as `workflow`: review rounds are launched by the GUI in v1
/// (the TUI only relaunches them, through `RoundModels`).
#[allow(dead_code)]
pub mod review_size;
pub mod skill_template;
pub mod state;
pub mod store;
/// Same allowance as `workflow`: the preset editor (templates, adopt) and the
/// install decisions are the GUI's commands.
#[allow(dead_code)]
pub mod teams;
pub mod text;
pub mod time_words;
/// Same allowance as `workflow`: ticket trackers are used by the GUI's
/// workflow and share commands in v1.
#[allow(dead_code)]
pub mod trackers;
/// Same allowance as `remote`: the tunnel is run by the GUI.
#[allow(dead_code)]
pub mod tunnel;
/// Same allowance as `workflow`: multi-wave items are driven by the GUI in v1.
#[allow(dead_code)]
pub mod waves;
/// Pure workflow logic is consumed only through the lib crate in v1 (GUI
/// Tauri commands); the binary's private-`mod` compilation would otherwise
/// flag it as dead code. Remove the `allow` once the TUI grows its read-only
/// workflows view. (Diff parsing lives in `diff`, which the TUI does use.)
#[allow(dead_code)]
pub mod workflow;
/// Same allowance: check runs are driven by the GUI's Tauri commands in v1.
#[allow(dead_code)]
pub mod workflow_run;
/// Same allowance as `workflow`: consumed only through the lib crate (GUI
/// share/export commands) in v1.
#[allow(dead_code)]
pub mod workflow_share;
/// Same allowance as `workflow`: workspace items are driven by the GUI in v1.
#[allow(dead_code)]
pub mod workspace;
pub mod worktree_cleanup;
