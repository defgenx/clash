// The keyboard shortcuts sheet's content (pure). The same keys are the table in
// docs/gui.md → Keyboard shortcuts: change both.
(function () {
  // `mod` rows follow the platform: ⌘ on a Mac, Ctrl elsewhere.
  const SHORTCUT_GROUPS = [
    {
      title: "Sessions and tabs",
      rows: [
        { keys: ["⌘T"], what: "New session" },
        { keys: ["⇧⌘T"], what: "New shell terminal" },
        { keys: ["⇧⌘B"], what: "New browser tab" },
        { keys: ["⌘W"], what: "Close the tab (a session is stashed)" },
        { keys: ["⌘R"], what: "Reload the focused session" },
        { keys: ["⌘K"], what: "Clear the terminal that has the keyboard" },
      ],
    },
    {
      title: "Workspaces and panes",
      rows: [
        { keys: ["⌘N"], what: "New workspace" },
        { keys: ["⌘1–9"], what: "Switch workspace" },
        { keys: ["⇧⌘R"], what: "Rename the workspace" },
        { keys: ["⇧⌘W"], what: "Close the workspace" },
        { keys: ["⌘D"], what: "Split: add a pane" },
        { keys: ["⇧⌘D"], what: "Close the focused pane" },
        { keys: ["⇧⌘↩"], what: "Zoom the focused pane" },
        { keys: ["⌥⌘←", "⌥⌘→"], what: "Focus the previous / next pane" },
        { keys: ["⌘B"], what: "Show or hide the sidebar" },
      ],
    },
    {
      title: "Find and open",
      rows: [
        { keys: ["⇧⌘P", "⌘K"], what: "Command palette (⌘K clears a focused terminal)" },
        { keys: ["⌘F", "/"], what: "Search sessions" },
        { keys: ["⌘P"], what: "Find a file by name" },
        { keys: ["⇧⌘F"], what: "Search in files" },
        { keys: ["⌘E"], what: "Files panel" },
        { keys: ["⌘I"], what: "Inbox" },
        { keys: ["⌘,"], what: "Settings" },
        { keys: ["?", "⌘/"], what: "This list" },
      ],
    },
    {
      title: "Editor",
      rows: [
        { keys: ["⌘S"], what: "Save", mod: true },
        { keys: ["⌘F"], what: "Find and replace in the file", mod: true },
        { keys: ["⌘G", "⇧⌘G"], what: "Next / previous match", mod: true },
        { keys: ["⌘L"], what: "Go to line", mod: true },
        { keys: ["⌘-click", "F12"], what: "Go to definition", mod: true },
        { keys: ["⌃-"], what: "Back to where the jump left from" },
        { keys: ["⌘/"], what: "Comment or uncomment the lines", mod: true },
        { keys: ["⇧⌘D"], what: "Duplicate the lines", mod: true },
        { keys: ["⇧⌘K"], what: "Delete the lines", mod: true },
        { keys: ["⌥↑", "⌥↓"], what: "Move the lines up / down" },
        { keys: ["⌘Z", "⇧⌘Z"], what: "Undo / redo", mod: true },
      ],
    },
    {
      title: "Files panel and diffs",
      rows: [
        { keys: ["↑", "↓"], what: "Move in the list" },
        { keys: ["↩"], what: "Open the file or result" },
        { keys: ["F7", "⇧F7"], what: "Next / previous change in a diff" },
      ],
    },
    {
      title: "Inbox",
      rows: [
        { keys: ["j", "k"], what: "Move down / up" },
        { keys: ["↩"], what: "Open, or run the main action" },
        { keys: ["z"], what: "Snooze or put off" },
        { keys: ["f"], what: "Send a follow-up" },
        { keys: ["1–9"], what: "Answer a question in the stream" },
      ],
    },
    {
      title: "Browser tab",
      rows: [
        { keys: ["⌘L"], what: "Address bar" },
        { keys: ["⌘+", "⌘-", "⌘0"], what: "Zoom in / out / reset" },
        { keys: ["⌘R"], what: "Reload the page" },
      ],
    },
    {
      title: "Dialogs and composers",
      rows: [
        { keys: ["↩", "Esc"], what: "Confirm / cancel a dialog" },
        { keys: ["⌘↩"], what: "Send from a composer" },
      ],
    },
  ];

  /// A key as this platform types it.
  function platformKey(key, mod, mac) {
    return mod && !mac ? key.replace("⌘", "Ctrl+") : key;
  }

  /// The groups to show for a search: a row matches on its action, its keys or
  /// its group's title; a group with no match is left out.
  function shortcutGroups(query = "", mac = true) {
    const q = String(query || "").trim().toLowerCase();
    const out = [];
    for (const g of SHORTCUT_GROUPS) {
      const whole = !q || g.title.toLowerCase().includes(q);
      const rows = g.rows
        .map((r) => ({ what: r.what, keys: r.keys.map((k) => platformKey(k, r.mod, mac)) }))
        .filter((r) => whole || r.what.toLowerCase().includes(q) || r.keys.some((k) => k.toLowerCase().includes(q)));
      if (rows.length) out.push({ title: g.title, rows });
    }
    return out;
  }

  /// Whether a key event is "/". On layouts where "/" is a shifted key (AZERTY:
  /// ⇧ and ":"), a modifier makes the event carry the unshifted character.
  function slashKey(e) {
    return e.key === "/" || (e.shiftKey && e.key === ":");
  }

  const api = { SHORTCUT_GROUPS, platformKey, shortcutGroups, slashKey };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
