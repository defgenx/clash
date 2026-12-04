// The Settings modal's pure half: the nav's groups, what a search matches and
// marks, what a deep link names, and the keyboard's next result. The DOM half
// is the *Settings modal* section of app.js.
(function () {
  /// A query's words, lowercased. Every word must match.
  function settingsTokens(query) {
    return String(query || "")
      .toLowerCase()
      .split(/\s+/)
      .filter(Boolean);
  }

  /// Whether `haystack` (a row's page, heading, text and config key) holds
  /// every token.
  function settingMatches(haystack, tokens) {
    if (!tokens.length) return true;
    const h = String(haystack || "").toLowerCase();
    return tokens.every((t) => h.includes(t));
  }

  /// Where the tokens occur in `text`, as sorted, merged [start, end) ranges.
  function settingsMarkRanges(text, tokens) {
    const lower = String(text || "").toLowerCase();
    const found = [];
    for (const t of tokens) {
      for (let i = lower.indexOf(t); i !== -1; i = lower.indexOf(t, i + t.length)) found.push([i, i + t.length]);
    }
    found.sort((a, b) => a[0] - b[0] || b[1] - a[1]);
    const out = [];
    for (const r of found) {
      const last = out[out.length - 1];
      if (last && r[0] <= last[1]) last[1] = Math.max(last[1], r[1]);
      else out.push([r[0], r[1]]);
    }
    return out;
  }

  /// The nav: pages in document order, grouped by their `group`, groups in
  /// order of their first page.
  function settingsNavGroups(pages) {
    const groups = [];
    for (const p of pages) {
      let g = groups.find((x) => x.group === p.group);
      if (!g) groups.push((g = { group: p.group, pages: [] }));
      g.pages.push(p);
    }
    return groups;
  }

  /// What `openSettings(target)` opens: a page by id, or the page holding the
  /// row whose config key is `target` (`keyPages`: key → page id). Null when
  /// it names neither.
  function settingsTarget(target, pages, keyPages) {
    if (!target) return null;
    if (pages.some((p) => p.id === target)) return { page: target, key: null };
    const page = keyPages[target];
    return page ? { page, key: target } : null;
  }

  /// The result ↑/↓ moves to, wrapping; -1 when there is none.
  function settingsStep(current, delta, count) {
    if (!count) return -1;
    if (current < 0) return delta > 0 ? 0 : count - 1;
    return (((current + delta) % count) + count) % count;
  }

  /// "Automation › Insights": where a search hit lives.
  function settingsCrumb(page) {
    return page.group ? `${page.group} › ${page.label}` : page.label;
  }

  const api = { settingsTokens, settingMatches, settingsMarkRanges, settingsNavGroups, settingsTarget, settingsStep, settingsCrumb };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
