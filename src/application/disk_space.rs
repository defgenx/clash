//! Disk space clash can free on its own: build output git ignores in the
//! workspace's repositories, package caches, and Docker leftovers. Pure: what
//! a spot is, how its id reads back, the exact command that frees it, and
//! when it must be left alone. Worktrees are `worktree_cleanup`'s. IO in
//! `infrastructure::disk_space`; `docs/gui.md` → *Resources and disk space*.

use serde::Serialize;

/// Build output folders clash may clear, and only where git ignores them.
/// The *Release disk space* keeper's allow rules carry the same list
/// (`keeper::CLEAN_COMMANDS`, checked by a test).
pub const BUILD_DIRS: &[&str] = &[
    "target",
    "node_modules",
    "dist",
    "build",
    ".next",
    ".turbo",
    "coverage",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cache {
    Npm,
    Pnpm,
    Yarn,
    Brew,
    Go,
}

impl Cache {
    pub const ALL: [Cache; 5] = [Cache::Npm, Cache::Pnpm, Cache::Yarn, Cache::Brew, Cache::Go];

    pub fn key(self) -> &'static str {
        match self {
            Cache::Npm => "npm",
            Cache::Pnpm => "pnpm",
            Cache::Yarn => "yarn",
            Cache::Brew => "brew",
            Cache::Go => "go",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Cache::Npm => "npm cache",
            Cache::Pnpm => "pnpm store",
            Cache::Yarn => "Yarn cache",
            Cache::Brew => "Homebrew downloads and old versions",
            Cache::Go => "Go build cache",
        }
    }

    /// Its cleaner frees only part of what it holds.
    pub fn partial(self) -> bool {
        matches!(self, Cache::Pnpm | Cache::Brew)
    }

    /// What clearing it costs afterwards.
    pub fn after(self) -> &'static str {
        match self {
            Cache::Npm | Cache::Yarn => "packages download again when next installed",
            Cache::Pnpm => "removes only packages no project uses",
            Cache::Brew => "keeps what is installed",
            Cache::Go => "the next build compiles from scratch",
        }
    }

    /// The command that prints where its cache is; its first word is the
    /// tool itself.
    pub fn locate(self) -> &'static [&'static str] {
        match self {
            Cache::Npm => &["npm", "config", "get", "cache"],
            Cache::Pnpm => &["pnpm", "store", "path"],
            Cache::Yarn => &["yarn", "cache", "dir"],
            Cache::Brew => &["brew", "--cache"],
            Cache::Go => &["go", "env", "GOCACHE"],
        }
    }

    fn parse(key: &str) -> Option<Cache> {
        Cache::ALL.into_iter().find(|c| c.key() == key)
    }
}

/// The Docker leftovers clash prunes; never volumes, which hold data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Docker {
    BuildCache,
    Images,
    Containers,
}

impl Docker {
    pub const ALL: [Docker; 3] = [Docker::BuildCache, Docker::Images, Docker::Containers];

    pub fn key(self) -> &'static str {
        match self {
            Docker::BuildCache => "builder",
            Docker::Images => "images",
            Docker::Containers => "containers",
        }
    }

    /// Its `Type` in `docker system df`.
    pub fn df_type(self) -> &'static str {
        match self {
            Docker::BuildCache => "Build Cache",
            Docker::Images => "Images",
            Docker::Containers => "Containers",
        }
    }

    /// Docker's "reclaimable" counts every unused image, and the prune takes
    /// only the dangling ones.
    pub fn partial(self) -> bool {
        self == Docker::Images
    }

    pub fn label(self) -> &'static str {
        match self {
            Docker::BuildCache => "Docker build cache",
            Docker::Images => "Docker dangling images",
            Docker::Containers => "Docker stopped containers",
        }
    }

    fn parse(key: &str) -> Option<Docker> {
        Docker::ALL.into_iter().find(|d| d.key() == key)
    }
}

/// One thing a run can free.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Clean {
    Build { repo: String, dir: String },
    Cache(Cache),
    Docker(Docker),
}

impl Clean {
    /// The id a scan lists and a run is asked for.
    pub fn id(&self) -> String {
        match self {
            Clean::Build { repo, dir } => format!("build:{dir}:{repo}"),
            Clean::Cache(c) => format!("cache:{}", c.key()),
            Clean::Docker(d) => format!("docker:{}", d.key()),
        }
    }

    /// An id back; anything clash did not list reads as nothing. The build
    /// folder comes first because a path may hold a colon.
    pub fn parse(id: &str) -> Option<Clean> {
        let (kind, rest) = id.split_once(':')?;
        match kind {
            "build" => {
                let (dir, repo) = rest.split_once(':')?;
                (BUILD_DIRS.contains(&dir) && repo.starts_with('/')).then(|| Clean::Build {
                    repo: repo.to_string(),
                    dir: dir.to_string(),
                })
            }
            "cache" => Cache::parse(rest).map(Clean::Cache),
            "docker" => Docker::parse(rest).map(Clean::Docker),
            _ => None,
        }
    }

    /// The exact command that frees it. A build folder goes through
    /// `git clean -X`, which removes only what git ignores.
    pub fn argv(&self) -> Vec<String> {
        let v: Vec<&str> = match self {
            Clean::Build { repo, dir } => {
                return ["git", "-C", repo, "clean", "-fdX", "--", dir]
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
            }
            Clean::Cache(Cache::Npm) => vec!["npm", "cache", "clean", "--force"],
            Clean::Cache(Cache::Pnpm) => vec!["pnpm", "store", "prune"],
            Clean::Cache(Cache::Yarn) => vec!["yarn", "cache", "clean"],
            Clean::Cache(Cache::Brew) => vec!["brew", "cleanup"],
            Clean::Cache(Cache::Go) => vec!["go", "clean", "-cache"],
            Clean::Docker(Docker::BuildCache) => vec!["docker", "builder", "prune", "-f"],
            Clean::Docker(Docker::Images) => vec!["docker", "image", "prune", "-f"],
            Clean::Docker(Docker::Containers) => vec!["docker", "container", "prune", "-f"],
        };
        v.into_iter().map(str::to_string).collect()
    }
}

/// One row of the scan.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Spot {
    pub id: String,
    /// `build`, `cache` or `docker`.
    pub kind: String,
    pub label: String,
    pub path: String,
    pub bytes: Option<u64>,
    /// `bytes` is what it holds, and freeing it gives back only part.
    pub up_to: bool,
    pub removable: bool,
    /// Why it stays, or what freeing it costs.
    pub reason: String,
    /// When it last changed (epoch ms): the folder or one of its entries.
    /// None where nothing on disk says (Docker).
    pub touched: Option<u64>,
}

/// Build output smaller than this is not worth a row.
pub const MIN_LISTED: u64 = 1 << 20;

/// What a list of spots can give back: (sure, at most).
pub fn totals(spots: &[Spot]) -> (u64, u64) {
    let free = spots.iter().filter(|s| s.removable);
    let sure = free
        .clone()
        .filter(|s| !s.up_to)
        .filter_map(|s| s.bytes)
        .sum();
    let most = free.filter_map(|s| s.bytes).sum();
    (sure, most)
}

/// Why a build folder must stay, if it must: a running session works in its
/// repository, or git does not ignore it (then it is source, not output).
pub fn build_refusal(ignored: bool, in_use: Option<&str>) -> Option<String> {
    if let Some(who) = in_use {
        return Some(format!("in use by {who}"));
    }
    (!ignored).then(|| "not ignored by git: kept".to_string())
}

/// The running session working in `repo`, if any: `busy` is (name, folder).
pub fn in_use<'a>(repo: &str, busy: &'a [(String, String)]) -> Option<&'a str> {
    busy.iter()
        .find(|(_, cwd)| crate::application::worktree_cleanup::path_within(cwd, repo))
        .map(|(name, _)| name.as_str())
}

/// Docker's sizes ("1.234GB", "512kB", "0B"), in decimal units as Docker
/// prints them.
pub fn parse_docker_size(s: &str) -> Option<u64> {
    let s = s.trim();
    let split = s.find(|c: char| c.is_ascii_alphabetic())?;
    let (num, unit) = s.split_at(split);
    let n: f64 = num.trim().parse().ok()?;
    let mult = match unit.to_ascii_uppercase().as_str() {
        "B" => 1.0,
        "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    Some((n * mult) as u64)
}

/// What `docker system df --format '{{json .}}'` says each part can give back.
pub fn docker_reclaimable(out: &str, part: Docker) -> Option<u64> {
    out.lines().find_map(|line| {
        let v: serde_json::Value = serde_json::from_str(line).ok()?;
        if v.get("Type")?.as_str()? != part.df_type() {
            return None;
        }
        let rec = v.get("Reclaimable")?.as_str()?;
        parse_docker_size(rec.split_whitespace().next()?)
    })
}

/// "1.2 GB", "340 MB", "12 KB".
pub fn human_bytes(b: u64) -> String {
    const KB: u64 = 1 << 10;
    const MB: u64 = 1 << 20;
    const GB: u64 = 1 << 30;
    if b >= GB {
        format!("{:.1} GB", b as f64 / GB as f64)
    } else if b >= MB {
        format!("{} MB", b / MB)
    } else {
        format!("{} KB", b.div_ceil(KB))
    }
}

/// `clash space`: one line per spot, then what can go in all.
pub fn render_text(spots: &[Spot]) -> String {
    let mut out = String::new();
    for s in spots {
        let tag = if s.removable { "free" } else { "keep" };
        let size = match s.bytes {
            Some(b) if s.up_to => format!("≤ {}", human_bytes(b)),
            Some(b) => human_bytes(b),
            None => "-".into(),
        };
        out.push_str(&format!("{tag} {size:>10}  {} — {}\n", s.label, s.reason));
    }
    let (sure, most) = totals(spots);
    out.push_str(&format!("\n{} can be freed", human_bytes(sure)));
    if most > sure {
        out.push_str(&format!(", up to {}", human_bytes(most)));
    }
    out.push_str(".\n");
    out
}

/// How much a run freed: what was there before minus what is left.
pub fn freed(before: Option<u64>, after: Option<u64>) -> Option<u64> {
    Some(before?.saturating_sub(after.unwrap_or(0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_read_back_and_nothing_else_does() {
        for c in [
            Clean::Build {
                repo: "/w/my:repo".into(),
                dir: "node_modules".into(),
            },
            Clean::Cache(Cache::Go),
            Clean::Docker(Docker::Images),
        ] {
            assert_eq!(Clean::parse(&c.id()), Some(c));
        }
        assert_eq!(Clean::parse("build:src:/w/repo"), None, "only build output");
        assert_eq!(Clean::parse("build:target:relative"), None);
        assert_eq!(Clean::parse("docker:volumes"), None, "volumes hold data");
        assert_eq!(Clean::parse("rm:-rf"), None);
    }

    #[test]
    fn a_build_folder_is_cleared_by_git_and_only_its_ignored_files() {
        let c = Clean::Build {
            repo: "/w/r".into(),
            dir: "target".into(),
        };
        assert_eq!(
            c.argv(),
            ["git", "-C", "/w/r", "clean", "-fdX", "--", "target"]
        );
        assert!(Clean::Docker(Docker::BuildCache)
            .argv()
            .contains(&"-f".to_string()));
        for d in Docker::ALL {
            assert!(!Clean::Docker(d).argv().iter().any(|a| a.contains("volume")));
        }
    }

    #[test]
    fn a_build_folder_stays_while_used_or_tracked() {
        let busy = vec![("Spec 26".to_string(), "/w/r/sub".to_string())];
        assert_eq!(in_use("/w/r", &busy), Some("Spec 26"));
        assert_eq!(in_use("/w/r2", &busy), None);
        assert_eq!(
            build_refusal(true, Some("Spec 26")).unwrap(),
            "in use by Spec 26"
        );
        assert!(build_refusal(false, None).unwrap().contains("not ignored"));
        assert_eq!(build_refusal(true, None), None);
    }

    #[test]
    fn docker_sizes_and_reclaimable_parse() {
        assert_eq!(parse_docker_size("1.5GB"), Some(1_500_000_000));
        assert_eq!(parse_docker_size("512kB"), Some(512_000));
        assert_eq!(parse_docker_size("0B"), Some(0));
        assert_eq!(parse_docker_size("lots"), None);
        let out = r#"{"Active":"2","Reclaimable":"3.2GB (60%)","Size":"5.3GB","TotalCount":"9","Type":"Images"}
{"Active":"0","Reclaimable":"812MB","Size":"812MB","TotalCount":"40","Type":"Build Cache"}"#;
        assert_eq!(docker_reclaimable(out, Docker::Images), Some(3_200_000_000));
        assert_eq!(
            docker_reclaimable(out, Docker::BuildCache),
            Some(812_000_000)
        );
        assert_eq!(docker_reclaimable(out, Docker::Containers), None);
    }

    #[test]
    fn sizes_and_the_text_list_read_plainly() {
        assert_eq!(human_bytes(3 << 29), "1.5 GB");
        assert_eq!(human_bytes(340 << 20), "340 MB");
        assert_eq!(human_bytes(1), "1 KB");
        let spot = |label: &str, bytes, removable, up_to| Spot {
            id: String::new(),
            kind: "build".into(),
            label: label.into(),
            path: String::new(),
            bytes,
            up_to,
            removable,
            reason: "why".into(),
            touched: None,
        };
        let spots = [
            spot("a/target", Some(2 << 30), true, false),
            spot("a/node_modules", Some(5 << 30), false, false),
            spot("pnpm store", Some(1 << 30), true, true),
            spot("a/dist", None, true, false),
        ];
        assert_eq!(totals(&spots), (2 << 30, 3 << 30));
        let text = render_text(&spots);
        assert!(text.contains("free     2.0 GB  a/target — why"));
        assert!(text.contains("free   ≤ 1.0 GB  pnpm store"));
        assert!(text.contains("keep     5.0 GB  a/node_modules"));
        assert!(text.contains("free          -  a/dist"));
        assert!(text.ends_with("2.0 GB can be freed, up to 3.0 GB.\n"));
    }

    #[test]
    fn freed_is_what_went() {
        assert_eq!(freed(Some(10), Some(4)), Some(6));
        assert_eq!(freed(Some(10), None), Some(10));
        assert_eq!(freed(None, Some(4)), None);
        assert_eq!(freed(Some(3), Some(4)), Some(0));
    }

    #[test]
    fn the_release_disk_space_keeper_may_clear_the_same_folders() {
        for dir in BUILD_DIRS {
            let rule = format!("Bash(git -C * clean -fdX -- {dir})");
            assert!(
                crate::application::keeper::CLEAN_COMMANDS.contains(&rule.as_str()),
                "{rule} missing from keeper::CLEAN_COMMANDS"
            );
        }
    }
}
