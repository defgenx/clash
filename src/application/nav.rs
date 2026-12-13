//! Navigation stack with breadcrumb support.

/// All view kinds in the application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewKind {
    Scratch,
    Sessions,
    SessionDetail,
    Diff,
    Subagents,
    SubagentDetail,
    Keepers,
    KeeperDetail,
    TeamDetail,
}

impl ViewKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Scratch => "Scratches",
            Self::Sessions => "Sessions",
            Self::SessionDetail => "Session",
            Self::Diff => "Diff",
            Self::Subagents => "Subagents",
            Self::SubagentDetail => "Subagent",
            Self::Keepers => "Keepers",
            Self::KeeperDetail => "Keeper",
            Self::TeamDetail => "Team",
        }
    }

    /// Machine-readable key for serialization (used in UI state persistence).
    pub fn key(&self) -> &'static str {
        match self {
            Self::Scratch => "scratch",
            Self::Sessions => "sessions",
            Self::SessionDetail => "session_detail",
            Self::Diff => "diff",
            Self::Subagents => "subagents",
            Self::SubagentDetail => "subagent_detail",
            Self::Keepers => "keepers",
            Self::KeeperDetail => "keeper_detail",
            // Not `team_detail`: older builds saved that key for a team name.
            Self::TeamDetail => "session_team",
        }
    }

    /// Parse from a serialized key string.
    pub fn from_key(s: &str) -> Option<Self> {
        match s {
            "scratch" => Some(Self::Scratch),
            "sessions" => Some(Self::Sessions),
            "session_detail" => Some(Self::SessionDetail),
            "diff" => Some(Self::Diff),
            "subagents" => Some(Self::Subagents),
            "subagent_detail" => Some(Self::SubagentDetail),
            "keepers" => Some(Self::Keepers),
            "keeper_detail" => Some(Self::KeeperDetail),
            "session_team" => Some(Self::TeamDetail),
            _ => None,
        }
    }
}

/// An entry in the navigation stack.
#[derive(Debug, Clone)]
pub struct NavEntry {
    pub view: ViewKind,
    /// Optional context (e.g., session id, keeper id).
    pub context: Option<String>,
}

/// Navigation stack with breadcrumb support.
#[derive(Debug)]
pub struct NavigationStack {
    stack: Vec<NavEntry>,
}

impl Default for NavigationStack {
    fn default() -> Self {
        Self::new()
    }
}

impl NavigationStack {
    pub fn new() -> Self {
        Self {
            stack: vec![NavEntry {
                view: ViewKind::Sessions,
                context: None,
            }],
        }
    }

    /// Get the current view.
    pub fn current(&self) -> &NavEntry {
        self.stack
            .last()
            .expect("Navigation stack should never be empty")
    }

    /// Push a new view onto the stack.
    pub fn push(&mut self, view: ViewKind, context: Option<String>) {
        self.stack.push(NavEntry { view, context });
    }

    /// Pop the current view. Returns false if at root.
    pub fn pop(&mut self) -> bool {
        if self.stack.len() > 1 {
            self.stack.pop();
            true
        } else {
            false
        }
    }

    /// Get breadcrumb trail as strings.
    pub fn breadcrumbs(&self) -> Vec<String> {
        self.stack
            .iter()
            .map(|entry| {
                if let Some(ctx) = &entry.context {
                    format!("{} > {}", entry.view.label(), ctx)
                } else {
                    entry.view.label().to_string()
                }
            })
            .collect()
    }

    /// Get the context for a parent view.
    pub fn context_for(&self, view: ViewKind) -> Option<&str> {
        self.stack
            .iter()
            .find(|e| e.view == view)
            .and_then(|e| e.context.as_deref())
    }

    /// Get a reference to the internal stack entries.
    pub fn entries(&self) -> &[NavEntry] {
        &self.stack
    }

    /// Restore the navigation stack from a list of (view, context) pairs.
    pub fn restore_from(&mut self, entries: Vec<(ViewKind, Option<String>)>) {
        if entries.is_empty() {
            return;
        }
        self.stack = entries
            .into_iter()
            .map(|(view, context)| NavEntry { view, context })
            .collect();
    }

    /// Pop the views of session `id` (its detail, subagents, diff) off the
    /// top of the stack, as when that session is dropped.
    pub fn leave_session(&mut self, id: &str) {
        while self.stack.len() > 1 {
            let top = self.current();
            let shows_it = matches!(
                top.view,
                ViewKind::SessionDetail | ViewKind::Subagents | ViewKind::Diff
            ) && top.context.as_deref() == Some(id);
            if !shows_it {
                break;
            }
            self.stack.pop();
        }
    }

    /// Get the current session ID from nav context.
    pub fn current_session(&self) -> Option<&str> {
        for entry in self.stack.iter().rev() {
            if entry.view == ViewKind::SessionDetail
                || entry.view == ViewKind::Subagents
                || entry.view == ViewKind::Diff
            {
                if let Some(ref ctx) = entry.context {
                    return Some(ctx.as_str());
                }
            }
        }
        self.context_for(ViewKind::SessionDetail)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn leaving_a_session_pops_only_its_own_views() {
        let mut nav = NavigationStack::new();
        nav.push(ViewKind::Keepers, None);
        nav.push(ViewKind::Sessions, None);
        nav.leave_session("s1");
        assert_eq!(nav.current().view, ViewKind::Sessions, "a list view stays");

        nav.push(ViewKind::SessionDetail, Some("s1".to_string()));
        nav.push(ViewKind::Diff, Some("s1".to_string()));
        nav.leave_session("s2");
        assert_eq!(
            nav.current().view,
            ViewKind::Diff,
            "another session's views stay"
        );
        nav.leave_session("s1");
        assert_eq!(nav.current().view, ViewKind::Sessions);
        assert_eq!(nav.entries().len(), 3);
    }

    use super::*;

    #[test]
    fn test_initial_state() {
        let nav = NavigationStack::new();
        assert_eq!(nav.current().view, ViewKind::Sessions);
        assert_eq!(nav.breadcrumbs().len(), 1);
    }

    #[test]
    fn test_push_pop() {
        let mut nav = NavigationStack::new();
        nav.push(ViewKind::SessionDetail, Some("s1".to_string()));
        assert_eq!(nav.current().view, ViewKind::SessionDetail);
        assert_eq!(nav.breadcrumbs().len(), 2);

        assert!(nav.pop());
        assert_eq!(nav.current().view, ViewKind::Sessions);
    }

    #[test]
    fn test_pop_at_root() {
        let mut nav = NavigationStack::new();
        assert!(!nav.pop());
    }

    #[test]
    fn test_breadcrumbs() {
        let mut nav = NavigationStack::new();
        nav.push(ViewKind::SessionDetail, Some("s1".to_string()));
        nav.push(ViewKind::Subagents, None);
        let crumbs = nav.breadcrumbs();
        assert_eq!(crumbs.len(), 3);
        assert_eq!(crumbs[0], "Sessions");
        assert_eq!(crumbs[1], "Session > s1");
    }
}
