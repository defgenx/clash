//! Self-update functionality — checks for and installs new versions from GitHub releases.

use std::path::{Path, PathBuf};

/// clash's GitHub repository (`owner/repo`): releases, and the issues Insights proposes.
pub const REPO: &str = "defgenx/clash";
const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Result of checking for updates.
#[derive(Debug, Clone)]
pub enum UpdateCheck {
    /// A newer version is available.
    Available {
        version: String,
        download_url: String,
    },
    /// Already on the latest version.
    UpToDate,
}

/// Check GitHub for the latest release version.
/// Returns `None` on network errors (silent fail for background checks).
///
/// Reads the redirect target of `github.com/REPO/releases/latest`
/// rather than the REST API — the API caps unauthenticated callers at
/// 60 requests/hour/IP and was returning 403s for users behind a busy
/// NAT. The HTML site has no such limit.
pub async fn check_for_update() -> Option<UpdateCheck> {
    let tag = fetch_latest_tag(&format!("https://github.com/{}/releases/latest", REPO)).await?;
    Some(update_to(&tag))
}

/// The check an asked-for update installs from: the newest of the
/// `releases/latest` redirect and the releases API, as either can still
/// name the previous release for a while after a new one is published
/// (docs/gui.md → Updates). `None` only when both fail.
async fn check_before_install() -> Option<UpdateCheck> {
    let redirect = format!("https://github.com/{}/releases/latest", REPO);
    let (latest, listed) = tokio::join!(fetch_latest_tag(&redirect), fetch_listed_tag());
    let tag = newest_tag([latest, listed])?;
    Some(update_to(&tag))
}

/// `Available` when `tag` is newer than this build.
fn update_to(tag: &str) -> UpdateCheck {
    let latest = tag.strip_prefix('v').unwrap_or(tag);
    if is_newer(latest, CURRENT_VERSION) {
        UpdateCheck::Available {
            version: latest.to_string(),
            download_url: build_download_url(tag),
        }
    } else {
        UpdateCheck::UpToDate
    }
}

/// The newest published release that has this platform's archive, from
/// the releases API. Only called when the user asks to update: the API
/// allows 60 unauthenticated calls an hour per IP. The `t` parameter keeps
/// the API's 60-second edge cache from answering.
async fn fetch_listed_tag() -> Option<String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let url = format!(
        "https://api.github.com/repos/{}/releases?per_page=10&t={}",
        REPO, stamp
    );
    let output = tokio::process::Command::new("curl")
        .args([
            "-sSf",
            "--connect-timeout",
            "10",
            "--max-time",
            "30",
            "-H",
            "Accept: application/vnd.github+json",
            &url,
        ])
        .output()
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let body = String::from_utf8(output.stdout).ok()?;
    newest_listed_release(&body, &format!("clash-{}.tar.gz", current_target()))
}

/// The newest `vX.Y.Z` tag of a releases-API list that is published, not a
/// prerelease, and carries `asset`. Pure so it can be unit-tested.
fn newest_listed_release(json: &str, asset: &str) -> Option<String> {
    let list: Vec<serde_json::Value> = serde_json::from_str(json).ok()?;
    let tags = list
        .iter()
        .filter(|r| r["draft"] == false && r["prerelease"] == false)
        .filter(|r| {
            r["assets"]
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x["name"] == asset))
        })
        .filter_map(|r| r["tag_name"].as_str().map(str::to_string));
    newest_tag(tags.map(Some))
}

/// The highest version among `tags` that look like `vX.Y.Z`.
fn newest_tag(tags: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    tags.into_iter()
        .flatten()
        .filter(|t| {
            let v = t.strip_prefix('v').unwrap_or(t);
            let parts: Vec<&str> = v.split('.').collect();
            parts.len() == 3
                && parts
                    .iter()
                    .all(|p| !p.is_empty() && p.parse::<u32>().is_ok())
        })
        .max_by_key(|t| version_key(t.strip_prefix('v').unwrap_or(t)))
}

/// Send a HEAD to `releases/latest` and return the tag from the
/// `Location:` header (e.g. `…/releases/tag/v1.2.3` → `"v1.2.3"`).
async fn fetch_latest_tag(url: &str) -> Option<String> {
    // -I = HEAD, -s/-S = silent except errors, no -L so the 302 is the
    // *response we receive*, not a thing curl chases. No -f either:
    // 302 is the success case here.
    let output = tokio::process::Command::new("curl")
        .args(["-sSI", "--connect-timeout", "10", "--max-time", "30", url])
        .output()
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let body = String::from_utf8(output.stdout).ok()?;
    parse_latest_tag_from_headers(&body)
}

/// Pull the tag basename out of a `Location:` header in raw HTTP
/// response headers. Pure so it can be unit-tested without curl.
fn parse_latest_tag_from_headers(headers: &str) -> Option<String> {
    let location = headers.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.trim().eq_ignore_ascii_case("location") {
            Some(value.trim().to_string())
        } else {
            None
        }
    })?;
    let tag = location.rsplit('/').next()?.trim();
    if tag.is_empty() {
        None
    } else {
        Some(tag.to_string())
    }
}

/// Perform the update from the CLI (blocking, returns result).
pub async fn perform_update_cli() -> Result<String, String> {
    let check = check_before_install()
        .await
        .ok_or_else(|| "Failed to check for updates (network error)".to_string())?;

    match check {
        UpdateCheck::UpToDate => Err(format!(
            "Already on the latest version ({})",
            CURRENT_VERSION
        )),
        UpdateCheck::Available {
            version,
            download_url,
        } => {
            install_update(&download_url, &version, None).await?;
            Ok(version)
        }
    }
}

/// Perform the update with TUI progress reporting.
/// Sends progress phases through `tx` so the TUI can display them.
pub async fn perform_update(
    tx: tokio::sync::mpsc::UnboundedSender<crate::application::state::UpdatePhase>,
) {
    use crate::application::state::UpdatePhase;

    let _ = tx.send(UpdatePhase::Checking);

    let check = match check_before_install().await {
        Some(c) => c,
        None => {
            let _ = tx.send(UpdatePhase::Failed {
                message: "Network error while checking for updates".to_string(),
            });
            return;
        }
    };

    match check {
        UpdateCheck::UpToDate => {
            let _ = tx.send(UpdatePhase::Failed {
                message: format!("Already on the latest version ({})", CURRENT_VERSION),
            });
        }
        UpdateCheck::Available {
            version,
            download_url,
        } => {
            let _ = tx.send(UpdatePhase::Downloading {
                version: version.clone(),
            });

            if let Err(msg) = install_update(&download_url, &version, Some(&tx)).await {
                let _ = tx.send(UpdatePhase::Failed { message: msg });
                return;
            }

            let _ = tx.send(UpdatePhase::Done { version });
        }
    }
}

/// Download the release tarball and replace both binaries.
///
/// Works the same whether invoked from `clash` (TUI/CLI) or `clash-gui`:
/// the binary we are running as is the "own" binary, the other one is the
/// "sibling". Each is installed at its *canonical* existing location —
/// symlinks (e.g. `/usr/local/bin/clash-gui` → `Clash.app/Contents/MacOS/`)
/// are resolved so the real file behind them is replaced and the link
/// survives. Previously the symlink itself was clobbered with a plain
/// binary, leaving the macOS app bundle permanently stale.
///
/// When `tx` is provided (TUI path), progress phases are reported through it;
/// the CLI and GUI paths pass `None`/`Some` as appropriate. Paths are handed
/// to `curl`/`tar` as `OsStr` arguments directly — no lossy UTF-8 conversion.
async fn install_update(
    download_url: &str,
    version: &str,
    tx: Option<&tokio::sync::mpsc::UnboundedSender<crate::application::state::UpdatePhase>>,
) -> Result<(), String> {
    let current_exe = std::env::current_exe()
        .map_err(|e| format!("Cannot determine current binary path: {}", e))?;
    // Resolve symlinks so a launch through a PATH symlink updates the real
    // file (inside the .app bundle) instead of replacing the link.
    let current_exe = std::fs::canonicalize(&current_exe).unwrap_or(current_exe);

    let (own_name, sibling_name) = binary_names(&current_exe);
    let own_target = resolve_install_target(&current_exe, own_name)?;

    let work = UpdateDir::create().map_err(|e| format!("Failed to create temp dir: {}", e))?;
    let tmpdir = work.0.clone();

    let tarball = tmpdir.join("clash.tar.gz");

    // Download
    let status = tokio::process::Command::new("curl")
        .args([
            "-fsSL",
            "--connect-timeout",
            "10",
            "--max-time",
            "600",
            "-o",
        ])
        .arg(&tarball)
        .arg(download_url)
        .status()
        .await
        .map_err(|e| format!("Download failed: {}", e))?;

    if !status.success() {
        return Err("Download failed (curl returned non-zero)".to_string());
    }

    if let Some(tx) = tx {
        let _ = tx.send(crate::application::state::UpdatePhase::Extracting);
    }

    // Extract
    let status = tokio::process::Command::new("tar")
        .arg("xzf")
        .arg(&tarball)
        .arg("-C")
        .arg(&tmpdir)
        .status()
        .await
        .map_err(|e| format!("Extraction failed: {}", e))?;

    if !status.success() {
        return Err("Extraction failed (tar returned non-zero)".to_string());
    }

    let new_own = tmpdir.join(own_name);
    if !new_own.exists() {
        return Err(format!("{} not found in archive", own_name));
    }

    if let Some(tx) = tx {
        let _ = tx.send(crate::application::state::UpdatePhase::Installing);
    }

    replace_binary(&new_own, &own_target)?;
    refresh_bundle_metadata(&own_target, version);

    // Install the sibling binary wherever it already lives (canonicalized);
    // older releases (< v1.37) ship no clash-gui — skip quietly. A sibling
    // install failure must not fail the update that already landed.
    let new_sibling = tmpdir.join(sibling_name);
    if new_sibling.exists() {
        let sibling_target = resolve_sibling_target(&own_target, sibling_name);
        match replace_binary(&new_sibling, &sibling_target) {
            Ok(()) => refresh_bundle_metadata(&sibling_target, version),
            Err(e) => {
                tracing::warn!(
                    "{} updated, but {} install failed: {}",
                    own_name,
                    sibling_name,
                    e
                )
            }
        }
    }

    Ok(())
}

/// A fresh owner-only folder for one update, removed when dropped (every
/// failure included). Its name is unguessable and it must not exist yet: in a
/// shared temp dir, a fixed name could be taken over by another user between
/// the extract and the install.
struct UpdateDir(std::path::PathBuf);

impl UpdateDir {
    fn create() -> std::io::Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        let path = std::env::temp_dir().join(format!("clash-update-{}", uuid::Uuid::now_v7()));
        std::fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for UpdateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Which release binary the running process is, and which one rides along.
/// Anything not named `clash-gui` is treated as the TUI binary.
fn binary_names(current_exe: &Path) -> (&'static str, &'static str) {
    let is_gui = current_exe
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("clash-gui"));
    if is_gui {
        ("clash-gui", "clash")
    } else {
        ("clash", "clash-gui")
    }
}

/// Determine where to install the updated binary.
///
/// If the directory containing the current executable is writable, install
/// over the current executable. Otherwise fall back to `~/.local/bin/<name>`
/// (created if needed).
fn resolve_install_target(current_exe: &Path, name: &str) -> Result<PathBuf, String> {
    if let Some(dir) = current_exe.parent() {
        if is_dir_writable(dir) {
            return Ok(current_exe.to_path_buf());
        }
    }

    // Fall back to ~/.local/bin
    let home = std::env::var("HOME").map_err(|_| "HOME not set".to_string())?;
    let fallback_dir = PathBuf::from(home).join(".local").join("bin");
    std::fs::create_dir_all(&fallback_dir)
        .map_err(|e| format!("Failed to create {}: {}", fallback_dir.display(), e))?;
    Ok(fallback_dir.join(name))
}

/// Where the sibling binary should be installed.
///
/// Prefer the sibling's *existing* install, resolved through symlinks:
/// next to the own binary first, then anywhere on PATH. When the sibling
/// was never installed, place it next to the own binary — unless the own
/// binary lives inside a macOS .app bundle (dropping a CLI binary into
/// `Contents/MacOS` would be invisible to the shell), in which case it
/// goes to `~/.local/bin`.
fn resolve_sibling_target(own_target: &Path, sibling_name: &str) -> PathBuf {
    if let Some(dir) = own_target.parent() {
        let candidate = dir.join(sibling_name);
        if candidate.exists() {
            return std::fs::canonicalize(&candidate).unwrap_or(candidate);
        }
    }

    if let Ok(output) = std::process::Command::new("which")
        .arg(sibling_name)
        .output()
    {
        if output.status.success() {
            let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !path.is_empty() {
                let candidate = PathBuf::from(path);
                return std::fs::canonicalize(&candidate).unwrap_or(candidate);
            }
        }
    }

    let fresh_dir = match (bundle_root(own_target), own_target.parent()) {
        (Some(_), _) | (None, None) => {
            let home = std::env::var("HOME").unwrap_or_default();
            PathBuf::from(home).join(".local").join("bin")
        }
        (None, Some(dir)) => dir.to_path_buf(),
    };
    let _ = std::fs::create_dir_all(&fresh_dir);
    fresh_dir.join(sibling_name)
}

/// The `.app` bundle root a binary lives in, if any
/// (`…/Clash.app/Contents/MacOS/clash-gui` → `…/Clash.app`).
fn bundle_root(binary: &Path) -> Option<PathBuf> {
    let macos_dir = binary.parent()?;
    let contents = macos_dir.parent()?;
    let root = contents.parent()?;
    if macos_dir.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && root.extension()? == "app"
    {
        Some(root.to_path_buf())
    } else {
        None
    }
}

/// After replacing a binary that lives inside a macOS .app bundle, bring the
/// bundle metadata along: bump `CFBundleVersion`/`CFBundleShortVersionString`
/// in Info.plist (so Finder and the GUI's own version display agree with the
/// binary) and re-sign the whole bundle, since the plist edit invalidates
/// the old seal. Best-effort: a failure here never fails the update.
fn refresh_bundle_metadata(binary: &Path, version: &str) {
    #[cfg(target_os = "macos")]
    {
        let Some(root) = bundle_root(binary) else {
            return;
        };
        let plist = root.join("Contents").join("Info.plist");
        if plist.exists() {
            for key in ["CFBundleVersion", "CFBundleShortVersionString"] {
                let _ = std::process::Command::new("plutil")
                    .args(["-replace", key, "-string", version])
                    .arg(&plist)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
            }
        }
        let _ = std::process::Command::new("codesign")
            .args(["--force", "--deep", "--sign", "-"])
            .arg(&root)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (binary, version);
    }
}

/// Check whether a directory is writable by the current user.
fn is_dir_writable(dir: &std::path::Path) -> bool {
    let probe = dir.join(".clash-write-probe");
    if std::fs::write(&probe, b"").is_ok() {
        let _ = std::fs::remove_file(&probe);
        true
    } else {
        false
    }
}

/// Replace the running binary with the new one.
///
/// On macOS, overwriting a binary in-place invalidates its code signature
/// (the kernel kills the process with SIGKILL "Code Signature Invalid").
/// We must remove the old file first so the replacement gets a fresh inode,
/// then ad-hoc re-sign on macOS.
fn replace_binary(new: &PathBuf, target: &PathBuf) -> Result<(), String> {
    // Remove existing binary first to get a fresh inode (critical for macOS codesigning)
    let _ = std::fs::remove_file(target);

    // Try direct rename first
    if std::fs::rename(new, target).is_ok() {
        set_permissions_and_sign(target);
        return Ok(());
    }

    // If rename fails (cross-device), try copy
    if std::fs::copy(new, target).is_ok() {
        set_permissions_and_sign(target);
        return Ok(());
    }

    Err(format!("Cannot write to {}", target.display()))
}

/// Set executable permissions and ad-hoc codesign on macOS.
fn set_permissions_and_sign(path: &PathBuf) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755));
    }
    codesign(path);
}

/// Ad-hoc codesign a binary on macOS (no-op on other platforms).
fn codesign(path: &Path) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
    }
}

/// Build the platform-specific download URL for a given tag.
fn build_download_url(tag: &str) -> String {
    let target = current_target();
    format!(
        "https://github.com/{}/releases/download/{}/clash-{}.tar.gz",
        REPO, tag, target
    )
}

/// Detect the current platform's Rust target triple.
fn current_target() -> &'static str {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "x86_64-unknown-linux-gnu"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        "aarch64-unknown-linux-gnu"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "x86_64-apple-darwin"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "aarch64-apple-darwin"
    }
    #[cfg(not(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
    )))]
    {
        "unknown"
    }
}

/// Compare semver strings. Returns true if `latest` is newer than `current`.
fn is_newer(latest: &str, current: &str) -> bool {
    version_key(latest) > version_key(current)
}

/// `1.2.3` → `(1, 2, 3)`; a missing or malformed part counts as 0.
fn version_key(s: &str) -> (u32, u32, u32) {
    let mut parts = s.split('.');
    let mut next = || parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    (next(), next(), next())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_folder_is_private_fresh_and_removed() {
        use std::os::unix::fs::PermissionsExt;
        let a = UpdateDir::create().unwrap();
        let b = UpdateDir::create().unwrap();
        assert_ne!(a.0, b.0);
        let mode = std::fs::metadata(&a.0).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        let path = a.0.clone();
        std::fs::write(path.join("clash"), "x").unwrap();
        drop(a);
        assert!(!path.exists());
    }

    #[test]
    fn test_is_newer() {
        assert!(is_newer("1.2.0", "1.1.0"));
        assert!(is_newer("2.0.0", "1.9.9"));
        assert!(is_newer("1.1.1", "1.1.0"));
        assert!(!is_newer("1.1.0", "1.1.0"));
        assert!(!is_newer("1.0.0", "1.1.0"));
        assert!(!is_newer("0.9.0", "1.0.0"));
    }

    #[test]
    fn test_binary_names() {
        assert_eq!(
            binary_names(Path::new("/usr/local/bin/clash")),
            ("clash", "clash-gui")
        );
        assert_eq!(
            binary_names(Path::new(
                "/Applications/Clash.app/Contents/MacOS/clash-gui"
            )),
            ("clash-gui", "clash")
        );
        // Anything unexpected is treated as the TUI binary.
        assert_eq!(
            binary_names(Path::new("/tmp/clash-debug")),
            ("clash", "clash-gui")
        );
    }

    #[test]
    fn test_bundle_root() {
        assert_eq!(
            bundle_root(Path::new(
                "/Applications/Clash.app/Contents/MacOS/clash-gui"
            )),
            Some(PathBuf::from("/Applications/Clash.app"))
        );
        assert_eq!(bundle_root(Path::new("/usr/local/bin/clash")), None);
        assert_eq!(
            bundle_root(Path::new("/Applications/Clash.app/Contents/clash-gui")),
            None
        );
    }

    #[test]
    fn test_build_download_url() {
        let url = build_download_url("v1.2.0");
        assert!(url.contains("defgenx/clash"));
        assert!(url.contains("v1.2.0"));
        assert!(url.ends_with(".tar.gz"));
    }

    #[test]
    fn test_parse_latest_tag_from_headers() {
        let headers = "HTTP/2 302\n\
            date: Wed, 20 May 2026 11:55:49 GMT\n\
            location: https://github.com/defgenx/clash/releases/tag/v1.35.3\n\
            content-length: 0\n";
        assert_eq!(
            parse_latest_tag_from_headers(headers),
            Some("v1.35.3".to_string())
        );
    }

    #[test]
    fn test_parse_latest_tag_case_insensitive() {
        // Some proxies upper-case header names.
        let headers = "HTTP/2 302\nLOCATION: https://github.com/foo/bar/releases/tag/v2.0.0\n";
        assert_eq!(
            parse_latest_tag_from_headers(headers),
            Some("v2.0.0".to_string())
        );
    }

    #[test]
    fn the_newest_of_the_redirect_and_the_api_is_installed() {
        // Right after a release the redirect can still name the one before.
        let pick = newest_tag([Some("v1.305.2".into()), Some("v1.306.0".into())]);
        assert_eq!(pick.as_deref(), Some("v1.306.0"));
        let pick = newest_tag([Some("v1.10.0".into()), Some("v1.9.9".into())]);
        assert_eq!(pick.as_deref(), Some("v1.10.0"), "compared as numbers");
        assert_eq!(
            newest_tag([None, Some("v2.0.0".into())]).as_deref(),
            Some("v2.0.0")
        );
        assert_eq!(newest_tag([Some("nightly".into()), None]), None);
        assert_eq!(newest_tag([None, None]), None);
    }

    #[test]
    fn the_api_list_counts_only_published_releases_with_this_archive() {
        let asset = "clash-aarch64-apple-darwin.tar.gz";
        let json = r#"[
            {"tag_name": "v1.307.0", "draft": true, "prerelease": false, "assets": [{"name": "clash-aarch64-apple-darwin.tar.gz"}]},
            {"tag_name": "v1.306.1", "draft": false, "prerelease": true, "assets": [{"name": "clash-aarch64-apple-darwin.tar.gz"}]},
            {"tag_name": "v1.306.0", "draft": false, "prerelease": false, "assets": [{"name": "clash-x86_64-unknown-linux-gnu.tar.gz"}]},
            {"tag_name": "v1.305.2", "draft": false, "prerelease": false, "assets": [{"name": "clash-aarch64-apple-darwin.tar.gz"}]}
        ]"#;
        assert_eq!(
            newest_listed_release(json, asset).as_deref(),
            Some("v1.305.2")
        );
        assert_eq!(
            newest_listed_release(r#"{"message": "API rate limit exceeded"}"#, asset),
            None
        );
        assert_eq!(newest_listed_release("not json", asset), None);
    }

    #[test]
    fn test_parse_latest_tag_no_location() {
        let headers = "HTTP/2 200\ncontent-type: text/html\n";
        assert_eq!(parse_latest_tag_from_headers(headers), None);
    }

    #[test]
    fn test_parse_latest_tag_empty_trailing_segment() {
        // Trailing slash would yield empty basename — must return None
        // rather than a phantom version string.
        let headers = "HTTP/2 302\nlocation: https://github.com/foo/bar/releases/tag/\n";
        assert_eq!(parse_latest_tag_from_headers(headers), None);
    }
}
