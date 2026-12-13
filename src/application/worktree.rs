//! Which git worktree a folder is, read from its `.git` file. Pure; the file
//! is read by `infrastructure::fs::FsBackend::detect_worktree`.

/// A linked worktree, as its `.git` file names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeInfo {
    /// The worktree's name under the repository's `worktrees/`.
    pub name: String,
    /// The repository's folder name, when the path gives one.
    pub parent_project: Option<String>,
}

/// The worktree a `.git` file (`gitdir: /repo/.git/worktrees/wt`) points
/// to. `None` for anything else, a submodule's `gitdir: …/.git/modules/x`
/// included: only a path through a repository's `worktrees/` is a worktree.
pub fn parse_gitdir_content(content: &str) -> Option<WorktreeInfo> {
    let gitdir = content.trim().strip_prefix("gitdir:")?.trim();
    let (git_dir, name) = gitdir.rsplit_once("/worktrees/")?;
    let name = name.trim_end_matches('/');
    if name.is_empty() || name.contains('/') {
        return None;
    }
    // `<repo>/.git` for a normal repository, `<repo>.git` for a bare one.
    let repo = match git_dir.strip_suffix("/.git") {
        Some(repo) => repo.rsplit('/').next(),
        None => git_dir
            .rsplit('/')
            .next()
            .map(|d| d.trim_end_matches(".git")),
    };
    Some(WorktreeInfo {
        name: name.to_string(),
        parent_project: repo
            .filter(|r| !r.is_empty() && *r != "." && *r != "..")
            .map(str::to_string),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(content: &str) -> Option<(String, Option<String>)> {
        parse_gitdir_content(content).map(|i| (i.name, i.parent_project))
    }

    #[test]
    fn a_worktree_names_itself_and_its_repository() {
        let wt =
            |name: &str, repo: Option<&str>| Some((name.to_string(), repo.map(str::to_string)));
        assert_eq!(
            parsed("gitdir: /Users/user/repos/clash/.git/worktrees/wt-abc12345"),
            wt("wt-abc12345", Some("clash"))
        );
        assert_eq!(
            parsed("gitdir: /home/dev/my-org/my-project/.git/worktrees/feature\n"),
            wt("feature", Some("my-project"))
        );
        assert_eq!(
            parsed("gitdir: /project/.git/worktrees/wt-1"),
            wt("wt-1", Some("project"))
        );
        assert_eq!(
            parsed("gitdir: /srv/app.git/worktrees/hotfix"),
            wt("hotfix", Some("app"))
        );
        // A relative path (`worktree.useRelativePaths`) names no repository.
        assert_eq!(parsed("gitdir: ../.git/worktrees/feat"), wt("feat", None));
    }

    #[test]
    fn anything_but_a_worktree_is_none() {
        assert_eq!(
            parsed("gitdir: /Users/user/repos/parent/.git/modules/child"),
            None
        );
        assert_eq!(parsed(""), None);
        assert_eq!(parsed("not a gitdir reference"), None);
        assert_eq!(parsed("gitdir: "), None);
        assert_eq!(parsed("gitdir: /repo/.git/worktrees/"), None);
    }
}
