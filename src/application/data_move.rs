//! Moving clash's data folder out of Claude Code's: `~/.claude/clash` →
//! `~/.clash`. The pure half — what to do, given what is on disk; the moves
//! are `infrastructure::data_move`. Nothing is ever deleted: what cannot be
//! merged is set aside next to the old name.

/// What a path is on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Missing,
    /// A folder (for the new name, a link to one counts).
    Dir,
    /// A file, socket or anything else that is not a folder.
    File,
    /// The old name is already a link to the new folder.
    LinkToNew,
    /// The old name is a link to somewhere else (a folder the user moved).
    Link,
}

/// What to do with the old folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// Nothing to move, or already moved.
    Nothing,
    /// Rename the old folder to the new name, then link the old name to it.
    Rename,
    /// Both are folders: move what the new one lacks, entry by entry.
    Merge,
    /// The old name links elsewhere: the new name links to the same place.
    LinkNew,
    /// Both names hold something that cannot be merged: leave both alone.
    Blocked,
}

pub fn plan(old: Kind, new: Kind) -> Plan {
    match (old, new) {
        (Kind::Dir, Kind::Missing) => Plan::Rename,
        (Kind::Dir, Kind::Dir) => Plan::Merge,
        (Kind::Link, Kind::Missing) => Plan::LinkNew,
        (Kind::Dir | Kind::Link, _) => Plan::Blocked,
        _ => Plan::Nothing,
    }
}

/// One entry of a merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// The new folder lacks it: move it there.
    Move,
    /// Both hold a folder of that name: merge the two.
    Descend,
    /// Both hold it and they cannot be merged: it stays in the old folder.
    Keep,
}

pub fn entry(old: Kind, new: Kind) -> Entry {
    match (old, new) {
        (_, Kind::Missing) => Entry::Move,
        (Kind::Dir, Kind::Dir) => Entry::Descend,
        _ => Entry::Keep,
    }
}

/// The name the rest of a merge is kept under, beside the old folder, so the
/// old name can become a link and nothing is lost.
pub fn left_name(old_name: &str, secs: u64) -> String {
    format!("{old_name}.left-{secs}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_moves_when_the_new_name_is_free() {
        assert_eq!(plan(Kind::Dir, Kind::Missing), Plan::Rename);
    }

    #[test]
    fn both_folders_merge() {
        assert_eq!(plan(Kind::Dir, Kind::Dir), Plan::Merge);
    }

    #[test]
    fn a_moved_folder_is_left_alone() {
        assert_eq!(plan(Kind::LinkToNew, Kind::Dir), Plan::Nothing);
        assert_eq!(plan(Kind::Missing, Kind::Missing), Plan::Nothing);
        assert_eq!(plan(Kind::Missing, Kind::Dir), Plan::Nothing);
    }

    #[test]
    fn a_folder_the_user_moved_elsewhere_is_followed_not_moved() {
        assert_eq!(plan(Kind::Link, Kind::Missing), Plan::LinkNew);
        assert_eq!(plan(Kind::Link, Kind::Dir), Plan::Blocked);
    }

    #[test]
    fn a_file_in_the_way_blocks() {
        assert_eq!(plan(Kind::Dir, Kind::File), Plan::Blocked);
        assert_eq!(plan(Kind::File, Kind::Missing), Plan::Nothing);
    }

    #[test]
    fn a_merge_moves_what_is_missing_descends_into_folders_and_keeps_clashes() {
        assert_eq!(entry(Kind::File, Kind::Missing), Entry::Move);
        assert_eq!(entry(Kind::Dir, Kind::Missing), Entry::Move);
        assert_eq!(entry(Kind::Link, Kind::Missing), Entry::Move);
        assert_eq!(entry(Kind::Dir, Kind::Dir), Entry::Descend);
        assert_eq!(entry(Kind::File, Kind::File), Entry::Keep);
        assert_eq!(entry(Kind::Dir, Kind::File), Entry::Keep);
        assert_eq!(entry(Kind::File, Kind::Dir), Entry::Keep);
    }

    #[test]
    fn what_is_left_is_named_beside_the_old_folder() {
        assert_eq!(left_name("clash", 1700000000), "clash.left-1700000000");
    }
}
