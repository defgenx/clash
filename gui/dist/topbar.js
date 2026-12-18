// The top bar's items, each shown or hidden by one setting
// (appearance.topbar_* in config/schema.rs; docs/gui.md → The top bar).
// Pure: the page applies the answer (app/settings.js syncTopbar).
(function () {
  "use strict";

  /// In the bar's order. `key` is the GUI setting, `els` the elements it shows.
  const TOPBAR_ITEMS = [
    { id: "new_tab", key: "tbNewTab", label: "New tab", els: ["new-term-btn"] },
    { id: "stash_all", key: "tbStashAll", label: "Stash all", els: ["stash-all-btn"] },
    { id: "panes", key: "tbPanes", label: "Split and close pane", els: ["split-btn", "unsplit-btn"] },
    { id: "files", key: "tbFiles", label: "Files", els: ["files-btn"] },
    { id: "details", key: "tbDetails", label: "Details panel", els: ["details-btn"] },
    { id: "usage", key: "tbUsage", label: "Live usage", els: ["usage-btn"] },
    { id: "resources", key: "tbResources", label: "Memory and CPU", els: ["resources-btn"] },
    { id: "shortcuts", key: "tbShortcuts", label: "Keyboard shortcuts", els: ["shortcuts-btn"] },
  ];

  /// What the usage pill can show, in the menu's order.
  const USAGE_FIGURES = [
    { id: "hour", label: "The last hour" },
    { id: "pace", label: "The pace, per hour" },
    { id: "recent", label: "The last 5 minutes" },
  ];

  /// Whether `item` shows under `settings`: anything but an explicit false.
  const topbarShown = (settings, item) => !settings || settings[item.key] !== false;

  /// Which separators show, from the bar's children in order: each a
  /// separator (`sep`) or an item and whether it shows. A separator shows
  /// only between two shown items with no shown separator already between.
  function topbarSeparators(children) {
    const out = [];
    let before = false; // a shown item since the last shown separator
    for (let i = 0; i < children.length; i++) {
      const c = children[i];
      if (!c.sep) {
        if (c.shown) before = true;
        continue;
      }
      const after = children.slice(i + 1).some((n) => !n.sep && n.shown);
      const show = before && after;
      out.push(show);
      if (show) before = false;
    }
    return out;
  }

  window.TopbarItems = { TOPBAR_ITEMS, USAGE_FIGURES, topbarShown, topbarSeparators };
})();
