// Tab strip order — pure, no DOM, no IPC.
//
// The strip lists `state.open` in its Map order, which holds the tabs of every
// workspace; the strip shows only the active workspace's. Reordering therefore
// moves a key within the full list, relative to a *visible* neighbour, and the
// hidden tabs keep their places.
//
// Loaded before app.js (plain script) and tested by gui/tests/tab_order.test.js.
(function (global) {
  /// The tab a drop at `x` lands in front of: the first tab whose midpoint is
  /// right of `x`, or null for the end of the strip. `tabs` is the visible
  /// strip, left to right, as [{ id, left, width }].
  function dropBefore(tabs, x) {
    const hit = tabs.find((t) => x < t.left + t.width / 2);
    return hit ? hit.id : null;
  }

  /// `keys` with `id` moved in front of `before` (null = to the end), or null
  /// when that is where it already is.
  function moveKey(keys, id, before) {
    if (!keys.includes(id) || before === id) return null;
    const rest = keys.filter((k) => k !== id);
    const at = before === null ? rest.length : rest.indexOf(before);
    if (at < 0) return null;
    const out = [...rest.slice(0, at), id, ...rest.slice(at)];
    return out.every((k, i) => k === keys[i]) ? null : out;
  }

  /// `keys` in the persisted order `saved`: the saved ones first, in that
  /// order, then the rest as they are (tabs opened since, or whose id moved).
  function applyOrder(keys, saved) {
    const have = new Set(keys);
    const first = [...new Set(saved || [])].filter((k) => have.has(k));
    const placed = new Set(first);
    return [...first, ...keys.filter((k) => !placed.has(k))];
  }

  /// View tabs rebuilt at boot from their key alone; every other view tab
  /// (a file preview, a diff…) closes with the app. `restoreViewTab` in app.js
  /// has a branch for each entry.
  const RESTORED_VIEWS = [
    "view:wfboard",
    "view:wfprs",
    "view:skills",
    "view:keepers",
    "view:insights",
    "view:teams",
    "view:inbox",
    "view:machines",
  ];
  const RESTORED_VIEW_PREFIXES = ["view:workflow:", "view:keeper:", "view:team:", "view:conv:", "view:subs:"];
  /// The prefixes whose tab shows one session: it comes back only with it.
  const SESSION_VIEW_PREFIXES = ["view:team:", "view:conv:", "view:subs:"];

  function restorableView(id) {
    return (
      typeof id === "string" &&
      (RESTORED_VIEWS.includes(id) || RESTORED_VIEW_PREFIXES.some((p) => id.startsWith(p)))
    );
  }

  function sessionView(id) {
    return SESSION_VIEW_PREFIXES.some((p) => id.startsWith(p));
  }

  /// The tabs of the saved strip `saved` that no pane shows (`shown`), in
  /// strip order: open at the last quit, they come back behind the panes.
  function backgroundTabs(saved, shown) {
    return [...new Set(saved || [])].filter((id) => typeof id === "string" && id && !shown.has(id));
  }

  const api = {
    dropBefore,
    moveKey,
    applyOrder,
    RESTORED_VIEWS,
    RESTORED_VIEW_PREFIXES,
    restorableView,
    sessionView,
    backgroundTabs,
  };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else global.TabOrder = api;
})(typeof window !== "undefined" ? window : globalThis);
