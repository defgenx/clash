//! Keepers and team presets a session proposed (`clash keeper propose`,
//! `clash team propose`): listed for review, removed once created or
//! declined. Creating goes through the ordinary editors and their save
//! commands, so a proposal is only ever a pre-filled form. Contract:
//! `docs/keepers.md` → *Proposed by a session*.

use clash::application::proposals::Proposal;
use clash::infrastructure::proposals as store;

#[tauri::command]
pub(crate) fn list_proposals() -> Vec<Proposal> {
    store::list(&store::root())
}

#[tauri::command]
pub(crate) fn remove_proposal(id: String) -> Result<(), String> {
    store::remove(&store::root(), &id)
}
