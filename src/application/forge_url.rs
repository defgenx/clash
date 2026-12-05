//! Pure parsers for forge URLs — git remotes and pull-request / issue links.
//! Every caller that reads a host, an `owner/repo` or a PR number out of a
//! URL goes through here.

use crate::domain::forge::ForgeKind;

/// A git remote split into its host and repository path, over the spellings
/// git accepts: `https://[user@]host[:port]/…`, `ssh://[user@]host[:port]/…`,
/// `git://…` and the scp-like `user@host:path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    /// Lowercased, without userinfo or port.
    pub host: String,
    /// The port of an `http(s)` remote — the one its web pages are served on.
    pub web_port: Option<String>,
    /// The repository path, without leading/trailing `/` or `.git`.
    pub path: String,
}

pub fn parse_remote(url: &str) -> Option<Remote> {
    let url = url.trim();
    let (scheme, rest) = match url.split_once("://") {
        Some((s, r)) => (Some(s.to_ascii_lowercase()), r),
        None => (None, url),
    };
    let (authority, path) = match scheme {
        Some(_) => rest.split_once('/').unwrap_or((rest, "")),
        // scp-like: `[user@]host:path`; a plain path has no host.
        None => {
            let (a, p) = rest.split_once(':')?;
            if a.contains('/') {
                return None;
            }
            (a, p)
        }
    };
    let hostport = authority.rsplit('@').next()?;
    let (host, port) = match hostport.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (hostport, None),
    };
    if host.is_empty() {
        return None;
    }
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let web = matches!(scheme.as_deref(), Some("http" | "https"));
    Some(Remote {
        host: host.to_ascii_lowercase(),
        web_port: port.filter(|p| web && !p.is_empty()).map(str::to_string),
        path: path.trim_end_matches('/').to_string(),
    })
}

/// The host of a git remote, lowercased.
pub fn remote_host(url: &str) -> Option<String> {
    parse_remote(url).map(|r| r.host)
}

/// `owner/repo` of any remote: the path's last two segments.
pub fn remote_slug(url: &str) -> Option<String> {
    let r = parse_remote(url)?;
    let parts: Vec<&str> = r.path.split('/').filter(|p| !p.is_empty()).collect();
    match parts.as_slice() {
        [.., owner, name] => Some(format!("{owner}/{name}")),
        _ => None,
    }
}

/// `owner/repo` of a github.com remote; `None` for any other host.
pub fn github_slug(url: &str) -> Option<String> {
    let host = remote_host(url)?;
    (host == "github.com" || host == "www.github.com")
        .then(|| remote_slug(url))
        .flatten()
}

/// The repository's web page: `https://host[:port]/owner/repo`.
pub fn web_url(url: &str) -> Option<String> {
    let r = parse_remote(url)?;
    if r.path.is_empty() {
        return None;
    }
    let port = r.web_port.map(|p| format!(":{p}")).unwrap_or_default();
    Some(format!("https://{}{port}/{}", r.host, r.path))
}

/// The forge for a remote host. Unknown hosts map to GitHub, so a GitHub
/// Enterprise host keeps working; only hosts recognizably another forge map
/// to `None` until it has an implementation (`infrastructure::forge`).
pub fn kind_for_host(host: &str) -> ForgeKind {
    let h = host.to_ascii_lowercase();
    if h.contains("gitlab") || h.contains("bitbucket") {
        ForgeKind::None
    } else {
        ForgeKind::GitHub
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    Pull,
    Issue,
}

/// A pull-request or issue link: `[http(s)://][www.]host/owner/repo/(pull|issues)/<n>`,
/// anything after the number ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForgeLink {
    /// As written, without `www.`.
    pub host: String,
    pub owner: String,
    pub repo: String,
    pub kind: LinkKind,
    pub number: u64,
}

impl ForgeLink {
    /// `owner/repo`.
    pub fn slug(&self) -> String {
        format!("{}/{}", self.owner, self.repo)
    }
}

pub fn parse_link(url: &str) -> Option<ForgeLink> {
    let rest = url.trim();
    let rest = rest
        .strip_prefix("https://")
        .or_else(|| rest.strip_prefix("http://"))
        .unwrap_or(rest);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let mut parts = rest.split('/');
    let host = parts.next()?;
    let owner = parts.next()?;
    let repo = parts.next()?;
    let kind = match parts.next()? {
        "pull" => LinkKind::Pull,
        "issues" => LinkKind::Issue,
        _ => return None,
    };
    let digits: String = parts
        .next()?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    let name = |x: &str| {
        !x.is_empty()
            && x.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    if !name(host) || !name(owner) || !name(repo) {
        return None;
    }
    Some(ForgeLink {
        host: host.to_string(),
        owner: owner.to_string(),
        repo: repo.to_string(),
        kind,
        number: digits.parse().ok()?,
    })
}

/// `owner/repo` and number of a github.com pull request. Lenient about the
/// scheme, `www.` and trailing sub-pages (`/files`, `#discussion_r1`); refuses
/// an issue link and any other host — a GitHub Enterprise URL is `None`, so
/// callers fall back to the directory's own remote.
pub fn parse_pr_url(url: &str) -> Option<(String, u64)> {
    parse_link(url)
        .filter(|l| l.kind == LinkKind::Pull && l.host.eq_ignore_ascii_case("github.com"))
        .map(|l| (l.slug(), l.number))
}

/// A PR URL reduced to `host/owner/repo/pull/<n>`, lowercased, so a trailing
/// slash, a `/files` tab or a case difference still names the same PR. Any
/// other string is only trimmed and lowercased.
pub fn pr_key(url: &str) -> String {
    match parse_link(url).filter(|l| l.kind == LinkKind::Pull) {
        Some(l) => {
            format!("{}/{}/{}/pull/{}", l.host, l.owner, l.repo, l.number).to_ascii_lowercase()
        }
        None => url.trim().trim_end_matches('/').to_ascii_lowercase(),
    }
}

/// `repo#42` from a PR URL; the URL itself when it is not one.
pub fn pr_label(url: &str) -> String {
    match parse_link(url).filter(|l| l.kind == LinkKind::Pull) {
        Some(l) => format!("{}#{}", l.repo, l.number),
        None => url.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remotes_parse_in_every_git_spelling() {
        for (url, host, slug) in [
            (
                "https://github.com/acme/clash.git",
                "github.com",
                "acme/clash",
            ),
            ("http://github.com/acme/clash/", "github.com", "acme/clash"),
            ("git@github.com:acme/clash.git", "github.com", "acme/clash"),
            (
                "ssh://git@github.com/acme/clash.git",
                "github.com",
                "acme/clash",
            ),
            (
                "https://token@github.com/acme/clash",
                "github.com",
                "acme/clash",
            ),
            (
                "ssh://git@gitlab.example.com:2222/g/p.git",
                "gitlab.example.com",
                "g/p",
            ),
            (
                "git@gitlab.com:group/sub/project.git",
                "gitlab.com",
                "sub/project",
            ),
            ("GIT@GitHub.COM:o/r.git", "github.com", "o/r"),
        ] {
            assert_eq!(remote_host(url).as_deref(), Some(host), "{url}");
            assert_eq!(remote_slug(url).as_deref(), Some(slug), "{url}");
        }
        assert_eq!(remote_host(""), None);
        assert_eq!(remote_host("/srv/git/repo.git"), None);
        assert_eq!(remote_slug("nonsense"), None);
    }

    #[test]
    fn host_mapping_is_conservative() {
        assert_eq!(kind_for_host("github.com"), ForgeKind::GitHub);
        assert_eq!(kind_for_host("gitlab.com"), ForgeKind::None);
        assert_eq!(kind_for_host("gitlab.corp.example"), ForgeKind::None);
        assert_eq!(kind_for_host("bitbucket.org"), ForgeKind::None);
        assert_eq!(kind_for_host("git.corp.example"), ForgeKind::GitHub);
    }

    #[test]
    fn a_github_slug_needs_github() {
        assert_eq!(github_slug("git@github.com:o/r").as_deref(), Some("o/r"));
        assert_eq!(
            github_slug("https://GitHub.com/o/r").as_deref(),
            Some("o/r")
        );
        assert_eq!(github_slug("git@gitlab.com:o/r.git"), None);
        assert_eq!(github_slug("https://github.com/owner"), None);
        assert_eq!(github_slug("/local/bare/repo.git"), None);
    }

    #[test]
    fn web_urls_drop_credentials_and_ssh_ports() {
        for (url, web) in [
            (
                "git@github.com:owner/repo.git",
                "https://github.com/owner/repo",
            ),
            (
                "https://github.com/owner/repo.git",
                "https://github.com/owner/repo",
            ),
            (
                "ssh://git@gitlab.com/owner/repo.git",
                "https://gitlab.com/owner/repo",
            ),
            (
                "https://token@ghe.corp:8443/o/r",
                "https://ghe.corp:8443/o/r",
            ),
            ("ssh://git@ghe.corp:2222/o/r.git", "https://ghe.corp/o/r"),
        ] {
            assert_eq!(web_url(url).as_deref(), Some(web), "{url}");
        }
        assert_eq!(web_url("/local/bare/repo.git"), None);
    }

    #[test]
    fn pr_urls_parse_leniently_and_only_on_github() {
        let want = Some(("acme/clash".to_string(), 42));
        for url in [
            "https://github.com/acme/clash/pull/42",
            "https://github.com/acme/clash/pull/42/",
            "https://github.com/acme/clash/pull/42#discussion_r1",
            "https://github.com/acme/clash/pull/42?diff=split",
            "https://github.com/acme/clash/pull/42/files",
            "https://github.com/acme/clash/pull/42/commits/abc123",
            "github.com/acme/clash/pull/42",
            "www.github.com/acme/clash/pull/42",
            "http://www.github.com/acme/clash/pull/42",
            "  https://github.com/acme/clash/pull/42  ",
        ] {
            assert_eq!(parse_pr_url(url), want, "{url}");
        }
        for url in [
            "https://github.com/acme/clash/issues/42",
            "https://gitlab.com/acme/clash/pull/42",
            "https://github.com/acme/clash/pull/abc",
            "https://ghe.corp/acme/clash/pull/42",
        ] {
            assert_eq!(parse_pr_url(url), None, "{url}");
        }
    }

    #[test]
    fn links_name_their_kind_and_repository() {
        let l = parse_link("https://ghe.corp/o/r/issues/7)").unwrap();
        assert_eq!(
            (l.kind, l.slug().as_str(), l.number),
            (LinkKind::Issue, "o/r", 7)
        );
        assert!(parse_link("https://github.com/o/r/tree/main").is_none());
        assert!(parse_link("https://git hub.com/o/r/pull/1").is_none());
    }

    #[test]
    fn pr_keys_and_labels() {
        assert_eq!(
            pr_key("https://GitHub.com/Acme/API/pull/12/files"),
            pr_key("github.com/acme/api/pull/12/")
        );
        assert_eq!(pr_key(" Not a PR/ "), "not a pr");
        assert_eq!(pr_label("https://github.com/acme/api/pull/12"), "api#12");
        assert_eq!(pr_label("whatever"), "whatever");
    }
}
