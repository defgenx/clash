pub mod agent;
pub mod keeper;
pub mod navigation;
pub mod scratch;
pub mod table;
pub mod ui;

pub use agent::AgentAction;
pub use keeper::{KeeperAction, KeeperFile};
pub use navigation::NavAction;
pub use scratch::ScratchAction;
pub use table::TableAction;
pub use ui::UiAction;

/// Top-level action enum with nested domain actions.
#[derive(Debug, Clone)]
pub enum Action {
    Nav(NavAction),
    Table(TableAction),
    Agent(AgentAction),
    Scratch(ScratchAction),
    Keeper(KeeperAction),
    Ui(UiAction),
    /// No-op, used when an event doesn't map to an action.
    Noop,
}
