//! Agents in your own browser, pure half: which browser `clash browser`
//! drives (clash's tabs, or a Chrome-family browser over the DevTools
//! protocol), where that browser says its debugging port is, how a
//! separate profile is started, and its tab list as clash's.
//! Contract: `docs/gui.md` → *Agents in the browser* → *In your Chrome*.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::application::browser_agent::TabInfo;

/// `browser.engine`: the browser `clash browser` drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Engine {
    /// Your Chrome-family browser when one is installed, else clash's tabs.
    #[default]
    Auto,
    Chrome,
    Clash,
}

impl Engine {
    pub fn parse(s: &str) -> Self {
        match s.trim() {
            "chrome" => Engine::Chrome,
            "clash" => Engine::Clash,
            _ => Engine::Auto,
        }
    }

    /// Whether Chrome is driven, given whether a Chrome-family browser is
    /// installed.
    pub fn uses_chrome(self, installed: bool) -> bool {
        match self {
            Engine::Chrome => true,
            Engine::Clash => false,
            Engine::Auto => installed,
        }
    }
}

/// `browser.chrome_profile`: your everyday profile (Chrome's remote
/// debugging turned on by you), or a separate one clash starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Profile {
    #[default]
    Yours,
    Separate,
}

impl Profile {
    pub fn parse(s: &str) -> Self {
        match s.trim() {
            "separate" => Profile::Separate,
            _ => Profile::Yours,
        }
    }
}

/// A Chrome-family browser: its name, its user data folder (relative to
/// the home folder) and where its binary is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Browser {
    pub name: &'static str,
    pub data_dir: &'static str,
    pub binaries: &'static [&'static str],
}

/// The browsers clash looks for, in this order (the first one present is
/// the one a separate profile is started with).
pub fn browsers(macos: bool) -> &'static [Browser] {
    const MAC: &[Browser] = &[
        Browser {
            name: "Google Chrome",
            data_dir: "Library/Application Support/Google/Chrome",
            binaries: &["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"],
        },
        Browser {
            name: "Brave",
            data_dir: "Library/Application Support/BraveSoftware/Brave-Browser",
            binaries: &["/Applications/Brave Browser.app/Contents/MacOS/Brave Browser"],
        },
        Browser {
            name: "Microsoft Edge",
            data_dir: "Library/Application Support/Microsoft Edge",
            binaries: &["/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"],
        },
        Browser {
            name: "Chromium",
            data_dir: "Library/Application Support/Chromium",
            binaries: &["/Applications/Chromium.app/Contents/MacOS/Chromium"],
        },
        Browser {
            name: "Vivaldi",
            data_dir: "Library/Application Support/Vivaldi",
            binaries: &["/Applications/Vivaldi.app/Contents/MacOS/Vivaldi"],
        },
    ];
    const LINUX: &[Browser] = &[
        Browser {
            name: "Google Chrome",
            data_dir: ".config/google-chrome",
            binaries: &[
                "/usr/bin/google-chrome",
                "/usr/bin/google-chrome-stable",
                "/opt/google/chrome/chrome",
            ],
        },
        Browser {
            name: "Brave",
            data_dir: ".config/BraveSoftware/Brave-Browser",
            binaries: &[
                "/usr/bin/brave-browser",
                "/usr/bin/brave",
                "/opt/brave.com/brave/brave",
            ],
        },
        Browser {
            name: "Microsoft Edge",
            data_dir: ".config/microsoft-edge",
            binaries: &["/usr/bin/microsoft-edge", "/usr/bin/microsoft-edge-stable"],
        },
        Browser {
            name: "Chromium",
            data_dir: ".config/chromium",
            binaries: &[
                "/usr/bin/chromium",
                "/usr/bin/chromium-browser",
                "/snap/bin/chromium",
            ],
        },
        Browser {
            name: "Vivaldi",
            data_dir: ".config/vivaldi",
            binaries: &["/usr/bin/vivaldi", "/usr/bin/vivaldi-stable"],
        },
    ];
    if macos {
        MAC
    } else {
        LINUX
    }
}

/// The file a Chrome with remote debugging on writes in its data folder.
pub const PORT_FILE: &str = "DevToolsActivePort";

/// `DevToolsActivePort`: the port on its first line, the browser
/// endpoint's path on its second → the websocket URL to connect to.
pub fn endpoint(port_file: &str) -> Option<String> {
    let mut lines = port_file.lines().map(str::trim);
    let port: u16 = lines.next()?.parse().ok()?;
    if port == 0 {
        return None;
    }
    let path = lines
        .next()
        .filter(|p| p.starts_with("/devtools/browser/"))?;
    if path.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    Some(format!("ws://127.0.0.1:{port}{path}"))
}

/// The separate profile's folder: `<clash data>/chrome-profile`.
pub fn separate_profile(clash_data: &Path) -> PathBuf {
    clash_data.join("chrome-profile")
}

/// How clash starts a browser on the separate profile: its own data
/// folder, a debugging port the browser picks (written to
/// [`PORT_FILE`]), no first-run screens.
pub fn launch_args(profile: &Path) -> Vec<String> {
    vec![
        format!("--user-data-dir={}", profile.display()),
        "--remote-debugging-port=0".into(),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
    ]
}

/// One entry of the DevTools `Target.getTargets` answer.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Target {
    pub target_id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
    pub title: String,
}

/// Whether a target is a tab an agent may use: a page, not DevTools.
pub fn is_tab(t: &Target) -> bool {
    t.kind == "page" && !t.url.starts_with("devtools://")
}

/// Short tab ids for a browser's long target ids: one number each, kept
/// for as long as clash runs, so `--tab 3` means one tab.
#[derive(Debug, Default)]
pub struct TabIds {
    ids: Vec<String>,
}

impl TabIds {
    pub fn short(&mut self, target: &str) -> String {
        let n = match self.ids.iter().position(|t| t == target) {
            Some(i) => i,
            None => {
                self.ids.push(target.to_string());
                self.ids.len() - 1
            }
        };
        (n + 1).to_string()
    }

    pub fn target(&self, short: &str) -> Option<&str> {
        let n: usize = short.trim().parse().ok()?;
        self.ids.get(n.checked_sub(1)?).map(String::as_str)
    }
}

/// The browser's tabs as clash lists them. `visible`: the target ids whose
/// page is the shown tab of a window; the first is taken as the one the
/// human looks at. `opened_by` names the session that opened a target.
pub fn tab_list(
    targets: &[Target],
    ids: &mut TabIds,
    browser: &str,
    visible: &[String],
    opened_by: impl Fn(&str) -> Option<String>,
) -> Vec<TabInfo> {
    let first_visible = visible.first();
    targets
        .iter()
        .filter(|t| is_tab(t))
        .map(|t| TabInfo {
            tab: ids.short(&t.target_id),
            url: t.url.clone(),
            title: t.title.clone(),
            workspace: browser.to_string(),
            visible: visible.contains(&t.target_id),
            focused: first_visible == Some(&t.target_id),
            opened_by: opened_by(&t.target_id),
        })
        .collect()
}

/// Why no browser can be driven at all.
pub const NONE_INSTALLED: &str =
    "no Chrome-family browser (Chrome, Brave, Edge, Chromium, Vivaldi) is installed";

/// What to do when your own browser is not reachable.
pub fn not_reachable(browser: &str) -> String {
    format!(
        "{browser} is not open with remote debugging on. Ask the human to open {browser} and turn it on at \
         chrome://inspect/#remote-debugging (once), or to switch Settings → General → Browser they use \
         to “Your Chrome, a profile for agents”."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_follows_the_setting_and_what_is_installed() {
        assert!(Engine::parse("auto").uses_chrome(true));
        assert!(!Engine::parse("auto").uses_chrome(false));
        assert!(!Engine::parse("").uses_chrome(false));
        assert!(Engine::parse("chrome").uses_chrome(false));
        assert!(!Engine::parse("clash").uses_chrome(true));
        assert_eq!(Profile::parse("separate"), Profile::Separate);
        assert_eq!(Profile::parse("anything"), Profile::Yours);
    }

    #[test]
    fn the_port_file_gives_the_browser_endpoint() {
        assert_eq!(
            endpoint("9222\n/devtools/browser/4b1c-77\n").as_deref(),
            Some("ws://127.0.0.1:9222/devtools/browser/4b1c-77")
        );
        assert_eq!(endpoint("9222"), None);
        assert_eq!(endpoint("0\n/devtools/browser/x"), None);
        assert_eq!(endpoint("x\n/devtools/browser/x"), None);
        assert_eq!(endpoint("9222\n/evil path"), None);
        assert_eq!(endpoint("9222\n/devtools/browser/a b"), None);
    }

    #[test]
    fn a_separate_profile_has_its_own_folder_and_a_port_chrome_picks() {
        let p = separate_profile(Path::new("/home/me/.clash"));
        assert_eq!(p, PathBuf::from("/home/me/.clash/chrome-profile"));
        let args = launch_args(&p);
        assert_eq!(args[0], "--user-data-dir=/home/me/.clash/chrome-profile");
        assert!(args.contains(&"--remote-debugging-port=0".to_string()));
        for b in browsers(true).iter().chain(browsers(false)) {
            assert!(
                !b.binaries.is_empty() && !b.data_dir.starts_with('/'),
                "{}",
                b.name
            );
        }
        assert_eq!(browsers(true)[0].name, "Google Chrome");
    }

    #[test]
    fn tabs_get_short_ids_that_last() {
        let mut ids = TabIds::default();
        assert_eq!(ids.short("AAA"), "1");
        assert_eq!(ids.short("BBB"), "2");
        assert_eq!(ids.short("AAA"), "1");
        assert_eq!(ids.target("2"), Some("BBB"));
        assert_eq!(ids.target("0"), None);
        assert_eq!(ids.target("9"), None);
        assert_eq!(ids.target("x"), None);
    }

    #[test]
    fn the_tab_list_keeps_pages_only() {
        let t = |id: &str, kind: &str, url: &str| Target {
            target_id: id.into(),
            kind: kind.into(),
            url: url.into(),
            title: format!("T{id}"),
        };
        let targets = [
            t("A", "page", "https://a.io/"),
            t("W", "service_worker", "https://a.io/sw.js"),
            t("D", "page", "devtools://devtools/bundled/inspector.html"),
            t("B", "page", "https://b.io/"),
        ];
        let mut ids = TabIds::default();
        let tabs = tab_list(&targets, &mut ids, "Google Chrome", &["B".into()], |id| {
            (id == "A").then(|| "s1".to_string())
        });
        assert_eq!(tabs.len(), 2);
        assert_eq!(
            (tabs[0].tab.as_str(), tabs[0].opened_by.as_deref()),
            ("1", Some("s1"))
        );
        assert!(!tabs[0].focused && !tabs[0].visible);
        assert_eq!(tabs[1].tab, "2");
        assert!(tabs[1].focused && tabs[1].visible);
        assert_eq!(tabs[1].workspace, "Google Chrome");
        assert!(not_reachable("Google Chrome").contains("chrome://inspect/#remote-debugging"));
    }
}
