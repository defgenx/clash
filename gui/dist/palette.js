// The command palette's content and ranking (pure). What each command runs is
// PALETTE_RUN in gui/dist/app/palette.js: a command here needs a runner there.
(function () {
  const PALETTE_COMMANDS = [
    { id: "new-session", title: "New session", keys: "⌘T" },
    { id: "new-shell", title: "New shell terminal", keys: "⇧⌘T" },
    { id: "new-browser", title: "New browser tab", keys: "⇧⌘B" },
    { id: "new-workflow", title: "New workflow item" },
    { id: "new-workspace", title: "New workspace", keys: "⌘N" },
    { id: "inbox", title: "Open the Inbox", keys: "⌘I" },
    { id: "insights", title: "Open Insights and usage" },
    { id: "board", title: "Open the workflow board" },
    { id: "prs", title: "Open the pull requests dashboard" },
    { id: "keepers", title: "Open Keepers" },
    { id: "teams", title: "Open Teams" },
    { id: "skills", title: "Open Skills" },
    { id: "machines", title: "Open Machines" },
    { id: "tui", title: "Launch the TUI" },
    { id: "settings", title: "Open Settings", keys: "⌘," },
    { id: "resources", title: "Memory, CPU and disk space" },
    { id: "files", title: "Show or hide the Files panel", keys: "⌘E" },
    { id: "find-file", title: "Find a file by name", keys: "⌘P" },
    { id: "search-files", title: "Search in files", keys: "⇧⌘F" },
    { id: "search-conversations", title: "Search all conversations", keys: "⌥⌘F" },
    { id: "split", title: "Split: add a pane", keys: "⌘D" },
    { id: "unsplit", title: "Close the focused pane", keys: "⇧⌘D" },
    { id: "zoom", title: "Zoom the focused pane", keys: "⇧⌘↩" },
    { id: "sidebar", title: "Show or hide the sidebar", keys: "⌘B" },
    { id: "clear-terminal", title: "Clear the terminal", keys: "⌘K" },
    { id: "reload-session", title: "Reload the focused session", keys: "⌘R" },
    { id: "shortcuts", title: "Keyboard shortcuts", keys: "⌘/" },
  ];

  // How many rows the list shows.
  const PALETTE_LIMIT = 60;

  const folder = (p) => String(p || "").replace(/\/+$/, "").split("/").pop() || "";

  /// Everything the palette can run or open, commands first: `{ id, kind,
  /// title, detail, keys, ref }`, `ref` being what the runner needs.
  function paletteEntries({ sessions = [], workflows = [], keepers = [], workspaces = [] } = {}) {
    const out = PALETTE_COMMANDS.map((c) => ({ id: `command:${c.id}`, kind: "command", title: c.title, detail: "", keys: c.keys || "", ref: c.id }));
    for (const s of sessions) {
      if (!s || !s.id || s.source === "Wild") continue;
      const where = folder(s.cwd || s.project_path);
      out.push({
        id: `session:${s.id}`,
        kind: "session",
        title: s.name || s.id.slice(0, 8),
        detail: [s.is_running ? String(s.status || "").toLowerCase() : "stashed", where].filter(Boolean).join(" · "),
        keys: "",
        ref: s.id,
      });
    }
    for (const w of workflows) {
      if (!w || !w.slug) continue;
      const meta = w.meta || {};
      out.push({
        id: `workflow:${w.project}/${w.slug}`,
        kind: "workflow",
        title: meta.title || w.slug,
        detail: [String(meta.status || "").replace(/-/g, " "), w.project].filter(Boolean).join(" · "),
        keys: "",
        ref: `${w.project}/${w.slug}`,
      });
    }
    for (const v of keepers) {
      const k = v && v.keeper;
      if (!k || !k.id) continue;
      out.push({ id: `keeper:${k.id}`, kind: "keeper", title: k.name || k.id, detail: "", keys: "", ref: k.id });
    }
    workspaces.forEach((w, i) => {
      out.push({ id: `workspace:${i}`, kind: "workspace", title: (w && w.name) || `Workspace ${i + 1}`, detail: "", keys: i < 9 ? `⌘${i + 1}` : "", ref: i });
    });
    return out;
  }

  /// How well `text` answers `query`, or null when it does not: every word of
  /// the query must be in the text, as a run of letters or, failing that, in
  /// order. A word at the start of the text or of one of its words counts more.
  function paletteScore(query, text) {
    const hay = String(text || "").toLowerCase();
    const words = String(query || "").toLowerCase().split(/\s+/).filter(Boolean);
    let score = 0;
    for (const w of words) {
      const at = hay.indexOf(w);
      if (at === 0) score += 100;
      else if (at > 0 && /[^a-z0-9]/.test(hay[at - 1])) score += 60;
      else if (at > 0) score += 30;
      else {
        let i = 0;
        for (const ch of hay) if (ch === w[i]) i++;
        if (i < w.length) return null;
        score += 5;
      }
    }
    return score - hay.length / 100;
  }

  /// The rows for a query, best first; with no query, everything in its own order.
  function paletteRank(entries, query, limit = PALETTE_LIMIT) {
    const q = String(query || "").trim();
    if (!q) return entries.slice(0, limit);
    return entries
      .map((e, i) => {
        const title = paletteScore(q, e.title);
        const rest = paletteScore(q, `${e.kind} ${e.detail}`);
        const score = title !== null ? title + 20 : rest;
        return { e, i, score };
      })
      .filter((x) => x.score !== null)
      .sort((a, b) => b.score - a.score || a.i - b.i)
      .slice(0, limit)
      .map((x) => x.e);
  }

  /// The row to select after an arrow key: it stops at both ends.
  function paletteStep(index, delta, count) {
    if (count <= 0) return 0;
    return Math.min(count - 1, Math.max(0, index + delta));
  }

  const KIND_LABELS = { command: "Command", session: "Session", workflow: "Workflow", keeper: "Keeper", workspace: "Workspace", search: "Search" };

  const api = { PALETTE_COMMANDS, PALETTE_LIMIT, KIND_LABELS, paletteEntries, paletteScore, paletteRank, paletteStep };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
