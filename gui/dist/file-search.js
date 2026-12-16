// Search in files and go to definition: what the Files panel lists and
// where a jump lands. Pure, no DOM; the matching itself is the backend's
// (`application::explorer`). Behaviour: docs/gui.md → Files.
//
// Loaded before the app scripts (plain script, no build step) and unit-tested
// with `node --test gui/tests/*.test.js`.
(function () {
  const SEARCH_MIN_CHARS = 2;
  const SEARCH_LIMIT = 500;

  const esc = (s) =>
    String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

  /// A hit's row id; a file header's id is its path.
  const hitKey = (hit) => `${hit.rel}:${hit.line}`;

  /// The rows of a result: one header per file, then its hits. Hits arrive
  /// grouped by file.
  function searchRows(hits) {
    const rows = [];
    let head = null;
    for (const hit of hits || []) {
      if (!head || head.rel !== hit.rel) {
        head = { id: hit.rel, rel: hit.rel, name: hit.rel.split("/").pop(), header: true, count: 0 };
        rows.push(head);
      }
      head.count++;
      rows.push({ id: hitKey(hit), rel: hit.rel, name: head.name, hit });
    }
    return rows;
  }

  /// A hit's excerpt as markup, the match marked.
  function hitMarkup(hit) {
    const t = String(hit.text || "");
    const a = Math.max(0, Math.min(hit.start, t.length));
    const b = Math.max(a, Math.min(hit.end, t.length));
    return `${esc(t.slice(0, a))}<mark>${esc(t.slice(a, b))}</mark>${esc(t.slice(b))}`;
  }

  const plural = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;

  /// The line above the results. `search` is the panel's search state.
  function searchSummary(search) {
    const q = String(search.query || "");
    if (search.busy && !search.result) return "Searching…";
    if (q.trim().length < SEARCH_MIN_CHARS) return `Type at least ${SEARCH_MIN_CHARS} characters`;
    const r = search.result;
    if (!r) return "";
    const lead = search.note ? `${search.note} — ` : "";
    if (!r.hits.length) return `${lead}no results${r.partial ? " in the part searched" : ""}`;
    const cut = r.capped ? `first ${r.hits.length} of many` : plural(r.hits.length, "result");
    const part = r.partial ? " · large folder, partly searched" : "";
    return `${lead}${cut} in ${plural(r.files, "file")}${part}`;
  }

  /// The arguments of `explorer_search` for the panel's search state.
  function searchArgs(root, search) {
    return {
      root,
      query: search.query,
      caseSensitive: search.caseSensitive ? true : null,
      wholeWord: !!search.wholeWord,
      definition: false,
      from: null,
      limit: SEARCH_LIMIT,
    };
  }

  /// What a go-to-definition does with its answer. `here` is where the name
  /// was clicked (`{ rel, line }`). One declaration elsewhere is a jump;
  /// several are listed; a click on the declaration itself, or a name nothing
  /// declares, lists where it is used.
  function definitionPlan(word, result, here) {
    const hits = (result && result.hits) || [];
    const defs = hits.filter((h) => h.definition);
    const own = (h) => !!here && h.rel === here.rel && h.line === here.line;
    const others = defs.filter((h) => !own(h));
    if (others.length === 1) return { kind: "jump", hit: others[0] };
    if (others.length > 1) {
      return { kind: "list", note: `${others.length} definitions of ${word}`, result: { ...result, hits: defs } };
    }
    if (defs.length) return { kind: "uses", note: `Uses of ${word}` };
    if (hits.length) return { kind: "list", note: `No definition of ${word} found, its uses`, result };
    return { kind: "none" };
  }

  /// The folder a definition is looked up in, and the file's path under it:
  /// the panel's root when the file is inside it, else the file's own folder.
  function definitionScope(panelRoot, abs) {
    const root = String(panelRoot || "").replace(/\/+$/, "");
    if (root && abs.startsWith(`${root}/`)) return { root, rel: abs.slice(root.length + 1) };
    const cut = abs.lastIndexOf("/");
    return { root: abs.slice(0, cut) || "/", rel: abs.slice(cut + 1) };
  }

  // How many places "back" remembers.
  const JUMP_LIMIT = 50;

  /// Record where a jump left from; the newest is last. A repeat of the last
  /// place is not recorded twice.
  function pushJump(stack, place) {
    const last = stack[stack.length - 1];
    if (last && last.abs === place.abs && last.start === place.start) return stack;
    const next = [...stack, place];
    return next.length > JUMP_LIMIT ? next.slice(next.length - JUMP_LIMIT) : next;
  }

  const api = {
    SEARCH_MIN_CHARS,
    SEARCH_LIMIT,
    hitKey,
    searchRows,
    hitMarkup,
    searchSummary,
    searchArgs,
    definitionPlan,
    definitionScope,
    pushJump,
  };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
