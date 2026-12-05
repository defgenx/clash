//! Forge implementations and detection.
//!
//! [`GithubForge`] wraps the existing `gh` CLI transport
//! ([`crate::infrastructure::gh`]) behind the [`Forge`] port; [`NoForge`]
//! makes a forge-less repo explicit — every change-request operation reports
//! itself as unsupported instead of failing deep inside a tool that was never
//! going to work.
//!
//! Detection reads the host of `git remote get-url origin`. The rule is
//! deliberately conservative: an *unknown* host maps to GitHub, because
//! before the port existed everything went through `gh` and a GitHub
//! Enterprise setup (custom host + `gh` configured for it) worked — detection
//! must not regress it. Only hosts that are recognizably another forge
//! (gitlab, bitbucket) map to [`ForgeKind::None`] until they have an
//! implementation. The `workflows.forge` config setting overrides everything.

use std::path::Path;
use std::sync::Arc;

use crate::application::forge_url::{kind_for_host, remote_host};
use crate::domain::forge::{ChangeState, ChangeView, Forge, ForgeError, ForgeKind};
use crate::infrastructure::gh::{self, GhError, GhPrView};

/// GitHub via the `gh` CLI.
pub struct GithubForge;

/// No supported forge. The pipeline minus the PR stages is fully usable.
pub struct NoForge;

/// The implementation for a detected/overridden kind.
pub fn forge_of(kind: ForgeKind) -> Arc<dyn Forge> {
    match kind {
        ForgeKind::GitHub => Arc::new(GithubForge),
        ForgeKind::None => Arc::new(NoForge),
    }
}

fn err_from_gh(e: GhError) -> ForgeError {
    match e {
        GhError::NotInstalled => ForgeError::NotInstalled("gh"),
        GhError::NotAuthenticated(m) => ForgeError::NotAuthenticated(m),
        other => ForgeError::Other(other.to_string()),
    }
}

fn view_from_gh(v: GhPrView) -> ChangeView {
    ChangeView {
        health: gh::pr_health(&v),
        state: ChangeState::parse(&v.state),
        url: v.url,
        number: v.number,
        draft: v.is_draft,
        title: v.title,
        head_ref: v.head_ref_name,
        base_ref: v.base_ref_name,
    }
}

impl Forge for GithubForge {
    fn kind(&self) -> ForgeKind {
        ForgeKind::GitHub
    }

    fn view(
        &self,
        dir: &Path,
        selector: &str,
        repo: Option<&str>,
    ) -> Result<ChangeView, ForgeError> {
        gh::pr_view_scoped(dir, selector, repo)
            .map(view_from_gh)
            .map_err(err_from_gh)
    }

    fn create_draft(
        &self,
        dir: &Path,
        title: &str,
        body: &str,
        base: Option<&str>,
    ) -> Result<ChangeView, ForgeError> {
        gh::pr_create_draft(dir, title, body, base)
            .map(view_from_gh)
            .map_err(err_from_gh)
    }

    fn mark_ready(&self, dir: &Path, number: u64, repo: Option<&str>) -> Result<(), ForgeError> {
        gh::pr_ready(dir, number, repo).map_err(err_from_gh)
    }

    fn comment(
        &self,
        dir: &Path,
        number: u64,
        repo: Option<&str>,
        body: &str,
    ) -> Result<(), ForgeError> {
        gh::pr_comment(dir, number, repo, body).map_err(err_from_gh)
    }

    fn change_diff(
        &self,
        dir: &Path,
        number: u64,
        repo: Option<&str>,
    ) -> Result<String, ForgeError> {
        gh::pr_diff(dir, number, repo).map_err(err_from_gh)
    }

    fn unanswered_review_comments(
        &self,
        dir: &Path,
        number: u64,
        repo: Option<&str>,
    ) -> Result<u64, ForgeError> {
        gh::pr_unanswered_review_comments(dir, number, repo).map_err(err_from_gh)
    }
}

fn unsupported() -> ForgeError {
    ForgeError::Unsupported(
        "this repository has no supported forge — change-request features are \
         disabled (set `workflows.forge` in Settings to override)"
            .to_string(),
    )
}

impl Forge for NoForge {
    fn kind(&self) -> ForgeKind {
        ForgeKind::None
    }

    fn view(&self, _: &Path, _: &str, _: Option<&str>) -> Result<ChangeView, ForgeError> {
        Err(unsupported())
    }

    fn create_draft(
        &self,
        _: &Path,
        _: &str,
        _: &str,
        _: Option<&str>,
    ) -> Result<ChangeView, ForgeError> {
        Err(unsupported())
    }

    fn mark_ready(&self, _: &Path, _: u64, _: Option<&str>) -> Result<(), ForgeError> {
        Err(unsupported())
    }

    fn comment(&self, _: &Path, _: u64, _: Option<&str>, _: &str) -> Result<(), ForgeError> {
        Err(unsupported())
    }

    fn change_diff(&self, _: &Path, _: u64, _: Option<&str>) -> Result<String, ForgeError> {
        Err(unsupported())
    }

    fn unanswered_review_comments(
        &self,
        _: &Path,
        _: u64,
        _: Option<&str>,
    ) -> Result<u64, ForgeError> {
        Err(unsupported())
    }
}

// ── Detection ───────────────────────────────────────────────────────────

/// Detect the forge of a repository from its `origin` remote. Blocking (one
/// local `git remote get-url` — no network); callers cache per directory. A
/// repo with no origin degrades to GitHub, same rule as an unknown host.
pub fn detect(dir: &Path) -> ForgeKind {
    let out = std::process::Command::new("git")
        .args(["remote", "get-url", "origin"])
        .current_dir(dir)
        .output();
    match out {
        Ok(o) if o.status.success() => {
            let url = String::from_utf8_lossy(&o.stdout);
            remote_host(url.trim()).map_or(ForgeKind::GitHub, |h| kind_for_host(&h))
        }
        _ => ForgeKind::GitHub,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_forge_refuses_every_operation_and_offers_the_override() {
        let f = NoForge;
        assert_eq!(f.kind(), ForgeKind::None);
        let err = f.view(Path::new("."), "", None).unwrap_err();
        assert!(matches!(err, ForgeError::Unsupported(_)));
        assert!(err.to_string().contains("workflows.forge"), "{err}");
    }

    #[test]
    fn gh_errors_map_to_forge_errors() {
        assert!(matches!(
            err_from_gh(GhError::NotInstalled),
            ForgeError::NotInstalled("gh")
        ));
        assert!(matches!(
            err_from_gh(GhError::NotAuthenticated("x".into())),
            ForgeError::NotAuthenticated(_)
        ));
    }

    #[test]
    fn gh_views_normalize_their_state() {
        let v = view_from_gh(GhPrView {
            url: "https://github.com/o/r/pull/7".into(),
            number: 7,
            is_draft: true,
            state: "MERGED".into(),
            ..GhPrView::default()
        });
        assert_eq!(v.state, ChangeState::Merged);
        assert!(v.draft);
        assert_eq!(v.number, 7);
    }
}
