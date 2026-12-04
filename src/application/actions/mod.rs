pub mod agent;
pub mod keeper;
pub mod navigation;
pub mod scratch;
pub mod table;
pub mod task;
pub mod team;
pub mod ui;

pub use agent::AgentAction;
pub use keeper::{KeeperAction, KeeperFile};
pub use navigation::NavAction;
pub use scratch::ScratchAction;
pub use table::TableAction;
pub use task::TaskAction;
pub use team::TeamAction;
pub use ui::UiAction;

/// Top-level action enum with nested domain actions.
#[derive(Debug, Clone)]
pub enum Action {
    Nav(NavAction),
    Table(TableAction),
    Team(TeamAction),
    Task(TaskAction),
    Agent(AgentAction),
    Scratch(ScratchAction),
    Keeper(KeeperAction),
    Ui(UiAction),
    /// No-op, used when an event doesn't map to an action.
    Noop,
}
