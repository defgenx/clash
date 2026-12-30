//! What differs between the agent CLIs a clash session can run, as one
//! interface: its slash-command built-ins, how it takes input while it works,
//! the named keys that interrupt it or cycle its mode, and where its
//! custom commands live. The send decision (`conversation_input`), the `/`
//! menu (`slash_commands`) and the capabilities the Conversation composer
//! drives its controls from all ask the console, never the agent's name, so a
//! CLI that lacks a capability keeps the trait's default and a new CLI is one
//! more implementation (`docs/gui.md` → *Conversation and subagents*).

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::application::remote::DialogShape;
use crate::domain::entities::AgentKind;

/// The status line at the foot of a screen, as its ` · ` separated parts.
/// `None` when the last line is not one (a dialog covers it).
pub(crate) fn status_parts(lines: &[String]) -> Option<Vec<&str>> {
    let last = lines.iter().rev().find(|l| !l.trim().is_empty())?;
    let parts: Vec<&str> = last.split(" · ").map(str::trim).collect();
    (parts.len() >= 3).then_some(parts)
}

/// How a mode switch reaches the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModeVia {
    /// A name from `application::remote::key_bytes`.
    Key(&'static str),
    /// A slash command of the console, sent as a message.
    Command(&'static str),
}

impl ModeVia {
    /// The key it is, when it is one.
    pub fn key(self) -> Option<&'static str> {
        match self {
            Self::Key(key) => Some(key),
            Self::Command(_) => None,
        }
    }
}

/// What changes an agent's mode, with the words its button uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ModeSwitch {
    #[serde(flatten)]
    pub via: ModeVia,
    /// The keys that run it from the composer: modifiers then a
    /// `KeyboardEvent.code`, joined by `+`. The agent's own where it has one.
    pub chord: &'static str,
    pub label: &'static str,
    pub title: &'static str,
    /// The modes it goes through, for the menu.
    pub modes: &'static [ModeChoice],
}

/// One mode of an agent, as the mode menu lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ModeChoice {
    /// As `mode_on_screen` names it.
    pub name: &'static str,
    pub label: &'static str,
    pub detail: &'static str,
    /// The flags that start a session in it; `None` when the CLI has none.
    #[serde(skip)]
    pub start: Option<&'static [&'static str]>,
}

/// Whether the mode key is pressed once more on the way to `want`: `seen` are
/// the modes the screen named so far, oldest first. It ends on `want`, on a
/// press that changed nothing, and once the cycle is back where it began (this
/// session does not offer `want`).
pub fn press_mode_again(seen: &[String], want: &str) -> bool {
    let Some(now) = seen.last() else {
        return false;
    };
    now != want && !seen[..seen.len() - 1].contains(now)
}

/// How a session's model is changed from its prompt: `/<command> <model>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ModelSwitch {
    /// The slash command, without the slash.
    pub command: &'static str,
}

/// How a session's reasoning effort is set from its prompt:
/// `/<command> <level>`, one of `levels` (the bare command opens a picker in
/// the agent's terminal, which the conversation never shows).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct EffortSwitch {
    /// The slash command, without the slash.
    pub command: &'static str,
    /// The levels it takes, lowest first; any special word last.
    pub levels: &'static [&'static str],
}

/// How an agent takes a message sent while it works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interjection {
    /// It does not: the message waits for the agent's prompt.
    Never,
    /// Typed text is taken as it is (Claude Code).
    Typed,
    /// Only through a slash command that takes the text as its argument.
    Command(&'static str),
}

impl Interjection {
    pub fn is_taken(self) -> bool {
        self != Self::Never
    }

    /// The word the frontend reads the strategy by.
    pub fn via(self) -> Option<&'static str> {
        match self {
            Self::Never => None,
            Self::Typed => Some("type"),
            Self::Command(_) => Some("command"),
        }
    }

    /// The text to paste for `message`, or `None` when the agent takes none.
    pub fn apply(self, message: &str) -> Option<String> {
        match self {
            Self::Never => None,
            Self::Typed => Some(message.to_string()),
            Self::Command(command) => Some(format!("{command} {message}")),
        }
    }
}

/// How a panel that takes the keyboard from the input box (settings, a model
/// picker) is told apart, for `conversation_input::screen_panel`.
#[derive(Debug, Clone, Copy)]
pub enum PanelShape {
    /// Drawn under a full-width rule of one of these characters.
    Ruled(&'static [char]),
    /// Drawn in a titled box (`╭─ Settings ─╮ … ╰─╯`): one no input box
    /// follows, or one holding a row this recognises.
    Boxed(fn(&str) -> bool),
}

/// How the text typed in the agent's input box is put aside while clash sends
/// a message (`session_ops::set_draft_aside`).
#[derive(Debug, Clone, Copy)]
pub struct DraftAside {
    /// The keys that clear the box, in order, each pressed for as long as it
    /// leaves less text.
    pub put: &'static [&'static [u8]],
    /// What brings the text back once the message went; `None` for an agent
    /// that does it by itself.
    pub back: Option<DraftBack>,
}

/// The key that brings a draft back, and whether the screen says it would
/// bring back that one text and nothing else.
#[derive(Debug, Clone, Copy)]
pub struct DraftBack {
    pub key: &'static [u8],
    pub ready: fn(&[String]) -> bool,
}

/// What the frontend may offer for a session of one agent
/// (`caps` on `get_session_turns`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub label: &'static str,
    /// Typed input is taken while the agent works.
    pub interject: bool,
    /// How: `"type"` (typed as is) or `"command"` (through a slash command);
    /// `null` where it is not taken.
    pub interject_via: Option<&'static str>,
    pub mode: Option<ModeSwitch>,
    /// How its model is switched, when it can be.
    pub model_switch: Option<ModelSwitch>,
    /// How its reasoning effort is set, when it can be.
    pub effort_switch: Option<EffortSwitch>,
    /// The named key that interrupts the agent's turn.
    pub stop_key: &'static str,
    /// Milliseconds after a stop during which a second one is refused, where
    /// pressing it again does more than stop.
    pub stop_guard_ms: Option<u64>,
    /// The `source`s its `/` menu can hold.
    pub command_sources: Vec<&'static str>,
    /// Its panels are read off the screen (`AgentConsole::panel`).
    pub screen_panels: bool,
    /// Its commands print on the terminal what no transcript records.
    pub prints_answers: bool,
}

pub trait AgentConsole: Sync {
    fn label(&self) -> &'static str;

    /// The slash commands the CLI's own registry or documentation names:
    /// `(name, description)`.
    fn builtins(&self) -> &'static [(&'static str, &'static str)];

    /// What its input reads as a line break rather than a send (the
    /// terminal's Shift+Enter).
    fn newline(&self) -> &'static str {
        "\x1b\r"
    }

    /// How a message is taken mid-turn. Where it is not, it waits for the
    /// agent's prompt.
    fn interjection(&self) -> Interjection {
        Interjection::Never
    }

    /// Its own commands run when submitted, even mid-turn, though other
    /// typed text waits for its prompt.
    fn commands_mid_turn(&self) -> bool {
        self.interjection() == Interjection::Typed
    }

    /// The characters a dialog draws before the highlighted option
    /// (`remote::screen_prompt` reads a numbered list as a question only with
    /// one, or a question line above it).
    fn choice_markers(&self) -> &'static [char] {
        &['❯']
    }

    /// How its panels are told from its input box. `None`: it has none.
    fn panel(&self) -> Option<PanelShape> {
        None
    }

    /// Whether its commands answer on the terminal only, below the
    /// conversation, so that the screen is read for what they added.
    fn prints_answers(&self) -> bool {
        true
    }

    /// How the text in its input box is put aside while a message goes.
    /// Without it, a message lands after that text.
    fn draft_aside(&self) -> Option<DraftAside> {
        None
    }

    /// How the agent draws its dialogs, for `remote::screen_prompt`.
    fn dialog(&self) -> DialogShape {
        DialogShape::of(self.choice_markers())
    }

    /// The mode the screen says the agent is in, for a console that switches
    /// one (`mode`). `None` when the screen does not say.
    fn mode_on_screen(&self, _lines: &[String]) -> Option<String> {
        None
    }

    /// The same name for the mode its transcript records (`activity::Conversation::mode`).
    fn mode_named(&self, _recorded: &str) -> Option<&'static str> {
        None
    }

    /// The named key that interrupts the current turn.
    fn stop_key(&self) -> &'static str {
        "esc"
    }

    /// How long a second press of the stop key is refused after the first,
    /// when a second press means something else (it exits).
    fn stop_guard_ms(&self) -> Option<u64> {
        None
    }

    /// What switches the agent's mode, when it has one.
    fn mode(&self) -> Option<ModeSwitch> {
        None
    }

    /// The slash command that switches the session's model, when it has one.
    fn model_switch(&self) -> Option<ModelSwitch> {
        None
    }

    /// The slash command that sets the session's reasoning effort, when it has one.
    fn effort_switch(&self) -> Option<EffortSwitch> {
        None
    }

    /// Folders of custom command files (`name.md`, a subfolder a namespace),
    /// for a session in `cwd` of an agent whose own folder is `agent_dir`.
    fn command_folders(&self, _agent_dir: &Path, _cwd: &str) -> Vec<PathBuf> {
        Vec::new()
    }

    /// Whether custom commands are files (`command_folders` lists where).
    fn command_files(&self) -> bool {
        false
    }

    /// Whether enabled plugins add commands and skills of their own.
    fn plugins(&self) -> bool {
        false
    }

    fn capabilities(&self) -> Capabilities {
        let mut command_sources = vec!["builtin"];
        if self.command_files() {
            command_sources.push("command");
        }
        command_sources.push("skill");
        if self.plugins() {
            command_sources.push("plugin");
        }
        Capabilities {
            label: self.label(),
            interject: self.interjection().is_taken(),
            interject_via: self.interjection().via(),
            mode: self.mode(),
            model_switch: self.model_switch(),
            effort_switch: self.effort_switch(),
            stop_key: self.stop_key(),
            stop_guard_ms: self.stop_guard_ms(),
            command_sources,
            screen_panels: self.panel().is_some(),
            prints_answers: self.prints_answers(),
        }
    }
}

/// The console of `kind` (`Harness::console`).
pub fn console(kind: AgentKind) -> &'static dyn AgentConsole {
    crate::application::harness::of(kind).console()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::harness::ALL;
    use crate::application::remote::key_bytes;

    #[test]
    fn claude_codes_mode_is_read_from_its_footer() {
        let screen = |last: &str| vec!["some output".to_string(), last.to_string()];
        let read = |last: &str| console(AgentKind::Claude).mode_on_screen(&screen(last));
        assert_eq!(
            read("  ⏵⏵ auto mode on (shift+tab to cycle) · esc to interrupt").as_deref(),
            Some("auto mode")
        );
        assert_eq!(
            read("  ⏸ plan mode on (shift+tab to cycle)").as_deref(),
            Some("plan mode")
        );
        // Manual mode names no key, nor does any mode on a narrow screen.
        assert_eq!(
            read("  ⏸ manual mode on · ← for agents").as_deref(),
            Some("manual mode")
        );
        assert_eq!(
            read("  ⏵⏵ accept edits on · ← for ag…").as_deref(),
            Some("accept edits")
        );
        assert_eq!(read("  ⏵⏵ auto mode on").as_deref(), Some("auto mode"));
        assert_eq!(read("  ? for shortcuts").as_deref(), Some("manual mode"));
        assert_eq!(read("│ 2. No │"), None, "a dialog covers the footer");
        assert_eq!(console(AgentKind::Omp).mode_on_screen(&screen("x")), None);
    }

    #[test]
    fn omp_and_hermes_modes_are_read_from_their_status_lines() {
        let screen = |last: &str| vec!["some output".to_string(), last.to_string()];
        let omp = |last: &str| console(AgentKind::Omp).mode_on_screen(&screen(last));
        assert_eq!(
            omp(" π · 🖥 host · ◉ GLM 5.3 · 🗺 Plan · 🗑 …/modes · 🆔 01a2").as_deref(),
            Some("plan mode")
        );
        assert_eq!(
            omp(" π · 🖥 host · ◉ GLM 5.3 · 🗺 Plan ⏸ · 🗑 …/modes").as_deref(),
            Some("plan paused")
        );
        assert_eq!(
            omp(" π · 🖥 host · ◉ GLM 5.3 · 🗑 …/My Plan · 🆔 01a2").as_deref(),
            Some("default"),
            "a folder named Plan is not the mode"
        );
        assert_eq!(omp("    ❯ 2 Notify me"), None, "no status line on screen");
        let hermes = |last: &str| console(AgentKind::Hermes).mode_on_screen(&screen(last));
        assert_eq!(
            hermes(" ☤ opus · ctx -- · 20s · ⚠ YOLO · …/modes  / commands · @ files").as_deref(),
            Some("YOLO")
        );
        assert_eq!(
            hermes(" ☤ opus · ctx -- · 54s · …/modes  / commands · @ files").as_deref(),
            Some("asks first")
        );
    }

    #[test]
    fn every_console_switches_its_mode_by_a_key_or_a_command_it_has() {
        for kind in ALL {
            let c = console(kind);
            let mode = c.mode().expect("every console has a mode");
            match mode.via {
                ModeVia::Key(key) => assert!(key_bytes(key).is_some(), "{kind:?}"),
                ModeVia::Command(name) => {
                    assert!(c.builtins().iter().any(|(n, _)| *n == name), "{kind:?}")
                }
            }
            let code = mode.chord.rsplit('+').next().unwrap();
            assert!(code == "Tab" || code.starts_with("Key"), "{kind:?}");
            assert!(
                mode.chord.contains("shift+"),
                "{kind:?}: never a key that types"
            );
        }
    }

    #[test]
    fn the_mode_key_is_pressed_until_the_mode_or_a_full_turn() {
        let again = |seen: &[&str], want: &str| {
            press_mode_again(
                &seen.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                want,
            )
        };
        assert!(again(&["auto"], "plan"));
        assert!(again(&["auto", "manual"], "plan"));
        assert!(!again(&["auto", "manual", "plan"], "plan"), "there");
        assert!(!again(&["auto", "manual", "auto"], "plan"), "not offered");
        assert!(!again(&["auto", "auto"], "plan"), "the key did nothing");
        assert!(!again(&[], "plan"), "no mode on screen");
    }

    #[test]
    fn a_mode_menu_lists_what_the_screen_can_name() {
        for kind in ALL {
            let modes = console(kind).mode().unwrap().modes;
            assert!(modes.len() > 1, "{kind:?}");
        }
        let claude = console(AgentKind::Claude);
        let listed = |name: &str| claude.mode().unwrap().modes.iter().any(|m| m.name == name);
        for recorded in ["default", "manual", "acceptEdits", "plan", "auto"] {
            assert!(
                claude.mode_named(recorded).is_some_and(listed),
                "{recorded}"
            );
        }
        assert_eq!(claude.mode_named("something new"), None);
    }

    #[test]
    fn every_key_a_console_names_is_one_a_device_may_press() {
        for kind in ALL {
            let c = console(kind);
            assert!(key_bytes(c.stop_key()).is_some(), "{kind:?} stop key");
        }
    }

    #[test]
    fn every_agent_sets_its_effort_by_a_command_with_a_level() {
        let commands = ALL.map(|kind| console(kind).effort_switch().map(|e| e.command));
        assert_eq!(
            commands,
            [Some("effort"), Some("effort"), Some("reasoning")]
        );
        for kind in ALL {
            let e = console(kind).effort_switch().unwrap();
            assert!(!e.levels.is_empty(), "{kind:?}");
            for level in e.levels {
                assert!(
                    level.chars().all(|c| c.is_ascii_lowercase()),
                    "{kind:?} {level}"
                );
            }
        }
        // OMP's Shift+Tab cycles its thinking blind; its mode key is another.
        assert_ne!(
            console(AgentKind::Omp).mode().map(|m| m.via),
            Some(ModeVia::Key("shift-tab"))
        );
    }

    #[test]
    fn claude_code_keeps_everything_it_can_do() {
        let c = console(AgentKind::Claude).capabilities();
        assert!(c.interject);
        assert_eq!(c.stop_key, "esc");
        assert_eq!(c.mode.map(|m| m.via), Some(ModeVia::Key("shift-tab")));
        assert_eq!(c.command_sources, ["builtin", "command", "skill", "plugin"]);
        let folders = console(AgentKind::Claude).command_folders(Path::new("/c"), "/w");
        assert_eq!(
            folders,
            [
                PathBuf::from("/c/commands"),
                PathBuf::from("/w/.claude/commands")
            ]
        );
    }

    #[test]
    fn the_others_default_what_they_lack() {
        for kind in [AgentKind::Omp, AgentKind::Hermes] {
            let c = console(kind).capabilities();
            assert_eq!(c.command_sources, ["builtin", "skill"], "{kind:?}");
            assert!(!console(kind).command_files(), "{kind:?}");
            assert!(console(kind)
                .command_folders(Path::new("/c"), "/w")
                .is_empty());
        }
        assert_eq!(
            console(AgentKind::Hermes).capabilities().interject_via,
            Some("command")
        );
        assert_eq!(
            console(AgentKind::Claude).capabilities().interject_via,
            Some("type")
        );
        assert_eq!(
            console(AgentKind::Omp).capabilities().interject_via,
            Some("type")
        );
        // Only Hermes exits on a second Ctrl+C.
        for kind in ALL {
            assert_eq!(
                console(kind).capabilities().stop_guard_ms.is_some(),
                kind == AgentKind::Hermes
            );
        }
        assert_eq!(console(AgentKind::Omp).capabilities().stop_key, "esc");
        assert_eq!(console(AgentKind::Hermes).capabilities().stop_key, "ctrl-c");
        assert_eq!(
            console(AgentKind::Hermes)
                .capabilities()
                .mode
                .map(|m| m.via),
            Some(ModeVia::Command("yolo"))
        );
    }

    #[test]
    fn a_model_switch_names_a_command_the_console_lists() {
        for kind in ALL {
            let c = console(kind);
            let switch = c.model_switch().expect("every console switches models");
            assert!(
                c.builtins().iter().any(|(name, _)| *name == switch.command),
                "{kind:?}"
            );
        }
        let v = serde_json::to_value(console(AgentKind::Omp).capabilities()).unwrap();
        assert_eq!(v["modelSwitch"]["command"], "model");
    }

    #[test]
    fn capabilities_serialize_the_way_the_composer_reads_them() {
        let v = serde_json::to_value(console(AgentKind::Omp).capabilities()).unwrap();
        for field in [
            "label",
            "interject",
            "interjectVia",
            "mode",
            "modelSwitch",
            "effortSwitch",
            "stopKey",
            "stopGuardMs",
            "commandSources",
            "screenPanels",
            "printsAnswers",
        ] {
            assert!(v.get(field).is_some(), "{field}");
        }
        assert_eq!(v["effortSwitch"]["command"], "effort");
        assert_eq!(v["effortSwitch"]["levels"][0], "off");
        let claude = serde_json::to_value(console(AgentKind::Claude).capabilities()).unwrap();
        assert_eq!(claude["mode"]["key"], "shift-tab");
    }

    #[test]
    fn an_interjection_is_the_text_or_the_command_that_takes_it() {
        assert_eq!(Interjection::Never.apply("hi"), None);
        assert_eq!(Interjection::Typed.apply("hi"), Some("hi".into()));
        assert_eq!(
            console(AgentKind::Hermes).interjection().apply("hi"),
            Some("/steer hi".into())
        );
    }

    /// What every agent's terminal offers, its conversation offers too.
    #[test]
    fn every_console_takes_a_message_mid_turn_and_keeps_your_draft() {
        for kind in ALL {
            let c = console(kind);
            assert!(c.interjection().is_taken(), "{kind:?}");
            assert!(c.commands_mid_turn(), "{kind:?}");
            assert!(c.capabilities().screen_panels, "{kind:?}");
            assert!(!c.draft_aside().unwrap().put.is_empty(), "{kind:?}");
        }
    }

    #[test]
    fn a_console_with_command_files_names_folders_for_them() {
        for kind in ALL {
            let c = console(kind);
            assert_eq!(
                c.command_files(),
                !c.command_folders(Path::new("/c"), "/w").is_empty(),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn every_console_names_a_selection_marker() {
        for kind in ALL {
            assert!(!console(kind).choice_markers().is_empty(), "{kind:?}");
        }
    }

    #[test]
    fn every_agent_is_listed_once() {
        let mut labels: Vec<&str> = ALL.iter().map(|k| console(*k).label()).collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), ALL.len());
    }
}
