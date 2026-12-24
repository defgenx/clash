// The search over every past conversation, as both pages show it: when a
// query is long enough, what was read, and one result's row
// (`docs/gui.md` → *Search all conversations*).
(function () {
  "use strict";
  const node = typeof module !== "undefined" && module.exports;
  const words = () => (node ? require("./status-info.js") : window);
  const agents = () => (node ? require("./agents.js") : window);

  /// Letters a query needs: `MIN_LETTERS` in application/conversation_search.rs.
  const SEARCH_MIN_LETTERS = 3;
  const searchable = (query) => String(query || "").replace(/\s/g, "").length >= SEARCH_MIN_LETTERS;

  /// `text` cut where one of the query's words is, letter case aside:
  /// `[{ text, hit }]`.
  function markWords(text, query) {
    const parts = String(query || "").split(/\s+/).filter(Boolean).sort((a, b) => b.length - a.length);
    if (!parts.length) return text ? [{ text, hit: false }] : [];
    const any = parts.map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|");
    // Splitting on one group leaves what it matched at the odd places.
    return String(text || "")
      .split(new RegExp(`(${any})`, "gi"))
      .map((t, i) => ({ text: t, hit: i % 2 === 1 }))
      .filter((p) => p.text);
  }

  /// The line under a finished search. `report`: `SearchReport`.
  function foundSummary(report) {
    const { found, searched, total } = report;
    const read = searched < total ? `the ${searched} most recent of ${total} conversations` : `${total} conversation${total === 1 ? "" : "s"}`;
    return `${found.length ? `Found in ${found.length}` : "Nothing found"} · ${read} read`;
  }

  /// One result (`Found`) as a button. `name`: what its session is called
  /// here, when it is listed.
  function foundRow(f, query, name) {
    const el = (tag, cls, text) => Object.assign(document.createElement(tag), { className: cls, textContent: text || "" });
    const badge = agents().agentBadge(f.agent);
    const row = el("button", "conv-find-row");
    row.type = "button";
    const top = el("span", "conv-find-top");
    top.append(el("span", "agent-badge", badge.short), el("span", "conv-find-title", name || f.title || f.id.slice(0, 8)));
    const folder = f.cwd.replace(/\/+$/, "").split("/").pop();
    if (folder) top.append(el("span", "conv-find-where", folder));
    top.append(el("span", "conv-find-when", f.at ? words().agoWords(f.at) : ""));
    const said = el("span", "conv-find-said");
    said.append(el("span", "conv-find-who", f.you ? "You: " : `${badge.name}: `));
    said.append(...markWords(f.snippet, query).map((p) => el(p.hit ? "mark" : "span", "", p.text)));
    row.append(top, said);
    return row;
  }

  const api = { SEARCH_MIN_LETTERS, searchable, markWords, foundSummary, foundRow };
  if (node) module.exports = api;
  else Object.assign(window, api);
})();
