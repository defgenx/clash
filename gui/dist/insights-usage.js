// Insights › Usage: the figures of `insights_usage` as the page shows them
// (docs/insights.md → Usage). Pure: no DOM, no IPC. The wiring is the
// *Usage* section of app/insights.js.
(function () {
  const PERIODS = [7, 14, 30, 60, 90];
  const WEEKDAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

  const num = (v) => (Number.isFinite(Number(v)) ? Number(v) : 0);
  const plural = (n, word) => `${n.toLocaleString("en-US")} ${word}${n === 1 ? "" : "s"}`;

  /// Dollars: cents under $100, whole dollars above.
  function usageMoney(v) {
    const n = num(v);
    if (n > 0 && n < 0.01) return "under $0.01";
    return n >= 100 ? `$${Math.round(n).toLocaleString("en-US")}` : `$${n.toFixed(2)}`;
  }

  /// A count of tokens or calls: 950, 12.4K, 3.1M, 1.25B.
  function usageCount(v) {
    const n = num(v);
    if (n < 1000) return String(Math.round(n));
    if (n < 1e6) return `${(n / 1e3).toFixed(1)}K`;
    if (n < 1e9) return `${(n / 1e6).toFixed(1)}M`;
    return `${(n / 1e9).toFixed(2)}B`;
  }

  function usageDuration(ms) {
    const min = Math.floor(num(ms) / 60000);
    if (min <= 0) return num(ms) > 0 ? "under a minute" : "0 min";
    if (min < 60) return `${min} min`;
    return `${Math.floor(min / 60)} h ${String(min % 60).padStart(2, "0")} min`;
  }

  const percent = (share) => {
    const p = num(share) * 100;
    return p > 0 && p < 1 ? "<1%" : `${Math.round(p)}%`;
  };

  /// The periods the picker offers, with the one in use among them.
  function usagePeriods(current) {
    const days = Math.round(num(current));
    const all = days > 0 && !PERIODS.includes(days) ? [...PERIODS, days].sort((a, b) => a - b) : PERIODS;
    return all.map((d) => ({ days: d, label: `${d} days`, on: d === days }));
  }

  /// The one time control: the live hour, one day, or the last N days
  /// (`usagePeriods`, so a period off the presets keeps its button).
  function usageRanges(days) {
    return [
      { id: "live", label: "Live", title: "The last hour, minute by minute, read every few seconds" },
      { id: "day", label: "Day", title: "One day, hour by hour" },
      ...usagePeriods(days).map((p) => ({ id: p.days, label: `${p.days} d`, title: `The last ${p.label}, day by day` })),
    ];
  }

  /// A local date moved by `by` days.
  function shiftDate(date, by) {
    const d = new Date(`${date}T12:00:00`);
    if (Number.isNaN(d.getTime())) return "";
    d.setDate(d.getDate() + by);
    return localDate(d.getTime());
  }

  /// The day view's arrows: the day before (none past `maxDays` ago) and
  /// the day after (none past today), and how the day reads.
  function usageDayStep(date, today, maxDays = 90) {
    const oldest = shiftDate(today, -(maxDays - 1));
    const prev = shiftDate(date, -1);
    const next = shiftDate(date, 1);
    return {
      date,
      title: date === today ? `Today, ${dayWords(date, { weekday: "short", day: "numeric", month: "short" })}` : dayWords(date, { weekday: "short", day: "numeric", month: "short" }),
      prev: prev && prev >= oldest ? prev : "",
      next: next && next <= today ? next : "",
    };
  }

  /// What bars and shares measure: cost, or tokens when nothing is priced.
  function usageMeasure(report) {
    return num(report && report.totals && report.totals.cost) > 0 ? "cost" : "tokens";
  }

  function tokensOf(t) {
    return num(t && t.input) + num(t && t.output) + num(t && t.cacheRead) + num(t && t.cacheWrite);
  }

  /// The headline figures: one tile each, a value and what qualifies it.
  function usageTiles(report) {
    const t = (report && report.totals) || {};
    const cost = num(t.cost);
    const sub = num(t.subagentCost);
    const tiles = [
      { id: "sessions", label: "Sessions", value: num(t.sessions).toLocaleString("en-US"), hint: `on ${plural(num(t.activeDays), "day")}` },
      { id: "prompts", label: "Prompts", value: num(t.prompts).toLocaleString("en-US"), hint: num(t.sessions) ? `${(num(t.prompts) / num(t.sessions)).toFixed(1)} a session` : "" },
      { id: "time", label: "Working time", value: usageDuration(t.activeMs), hint: num(t.activeDays) ? `${usageDuration(num(t.activeMs) / num(t.activeDays))} a working day` : "" },
      { id: "tokens", label: "Tokens", value: usageCount(tokensOf(t.tokens)), hint: `${plural(num(t.requests), "request")} · ${percent(t.cacheHit)} read from cache` },
      {
        id: "cost",
        label: "Cost at list prices",
        value: usageMoney(cost),
        hint: cost > 0 && sub > 0 ? `${usageMoney(sub)} (${percent(sub / cost)}) by subagents` : "",
        title: "What these tokens cost at each model's public API price. A subscription is billed its flat fee instead.",
      },
    ];
    const bill = usageBilling(report);
    if (bill) tiles.push({ id: "billing", label: "Paid through", value: bill.value, hint: bill.hint, title: bill.title });
    return tiles;
  }

  /// Subscription against API keys, as one figure and its remainder.
  function usageBilling(report) {
    const rows = (report && report.byBilling) || [];
    if (!rows.length) return null;
    const measure = usageMeasure(report);
    const of = (key) => rows.find((r) => r.key === key);
    const amount = (r) => (r ? (measure === "cost" ? num(r.cost) : num(r.tokens)) : 0);
    const total = rows.reduce((sum, r) => sum + amount(r), 0);
    if (!total) return null;
    const top = [...rows].sort((a, b) => amount(b) - amount(a))[0];
    const api = of("api");
    const rest = rows.filter((r) => r !== top && amount(r) > 0).map((r) => `${r.label} ${percent(amount(r) / total)}`);
    return {
      value: percent(amount(top) / total),
      hint: [top.label, api && api !== top && measure === "cost" ? `${usageMoney(api.cost)} billed to API keys` : "", ...rest.filter((x) => !api || api === top || !x.startsWith(api.label))].filter(Boolean).join(" · "),
      title: "Subscription: the agent was signed in to a plan. API: an API key, billed per token. Not recorded: the transcript does not say.",
    };
  }

  /// Per-session spread: one row per measure, lowest to highest.
  function usageSpread(report) {
    const p = (report && report.perSession) || {};
    const row = (id, label, d, fmt) => {
      const v = d || {};
      return { id, label, min: fmt(v.min), median: fmt(v.median), avg: fmt(v.avg), p90: fmt(v.p90), max: fmt(v.max) };
    };
    return [
      row("cost", "Cost", p.cost, usageMoney),
      row("tokens", "Tokens", p.tokens, usageCount),
      row("time", "Working time", p.activeMs, usageDuration),
      row("prompts", "Prompts", p.prompts, (v) => String(Math.round(num(v) * 10) / 10)),
    ];
  }

  /// `dim`: the filter a row of the table narrows to (application::usage::Filter).
  const TABLES = [
    { id: "agent", key: "byAgent", dim: "agent", title: "By agent CLI", hint: "which harness ran the sessions" },
    { id: "provider", key: "byProvider", dim: "provider", title: "By provider", hint: "who served the models" },
    { id: "billing", key: "byBilling", dim: "billing", title: "Subscription or API", hint: "how the tokens were paid for" },
    { id: "model", key: "byModel", dim: "model", title: "By model", hint: "" },
    { id: "project", key: "byProject", dim: "project", title: "By project", hint: "worktrees count with their repository" },
    { id: "kind", key: "byKind", dim: "kind", title: "By kind of work", hint: "who started the session" },
    { id: "job", key: "byJob", title: "Workflow rounds by job", hint: "" },
    { id: "item", key: "byItem", title: "By workflow item", hint: "what each feature cost, every round added up" },
    { id: "workspace", key: "byWorkspace", dim: "workspace", title: "By workspace", hint: "the sessions each workspace holds today" },
  ];

  // ── Filters ─────────────────────────────────────────────────────────

  /// The filter's dimensions, in the panel's order; `pills` are shown
  /// inline while they are few, the others open a menu. The same keys as
  /// application::usage::Filter.
  const FILTER_DIMS = [
    { dim: "billing", label: "Billing", pills: true },
    { dim: "agent", label: "Agent CLI", pills: true },
    { dim: "provider", label: "Provider" },
    { dim: "model", label: "Model" },
    { dim: "project", label: "Project" },
    { dim: "kind", label: "Kind of work" },
    { dim: "workspace", label: "Workspace" },
  ];
  const PILLS_MAX = 4;

  /// A filter with every dimension present, each a list of keys.
  function usageFilterOf(filter) {
    const out = {};
    for (const { dim } of FILTER_DIMS) {
      const v = filter && filter[dim];
      out[dim] = Array.isArray(v) ? v.map(String) : [];
    }
    return out;
  }

  const usageFilterEmpty = (filter) => FILTER_DIMS.every(({ dim }) => !usageFilterOf(filter)[dim].length);

  /// The filter with `keys` for `dim`; every value listed is the same as none.
  function usageFilterSet(filter, dim, keys, all = []) {
    const out = usageFilterOf(filter);
    const list = [...new Set((keys || []).map(String))];
    out[dim] = all.length && all.every((k) => list.includes(String(k))) ? [] : list;
    return out;
  }

  /// One value of `dim` added to or taken off the filter.
  function usageFilterToggle(filter, dim, key) {
    const cur = usageFilterOf(filter)[dim];
    const k = String(key);
    return usageFilterSet(filter, dim, cur.includes(k) ? cur.filter((x) => x !== k) : [...cur, k]);
  }

  /// A stable spelling of a filter, for caches and repaint signatures.
  const usageFilterKey = (filter) => JSON.stringify(usageFilterOf(filter));

  /// The filter menus: one per dimension worth filtering on (two values or
  /// more, or one already chosen), each with its options and how they read.
  function usageFilterBar(facets, filter, measure = "cost") {
    const f = usageFilterOf(filter);
    const out = [];
    for (const d of FILTER_DIMS) {
      const values = (facets && facets[d.dim]) || [];
      const chosen = f[d.dim];
      if (values.length < 2 && !chosen.length) continue;
      const options = values.map((v) => ({
        key: v.key,
        label: v.label || v.key || "—",
        on: chosen.includes(String(v.key)),
        value: measure === "cost" && num(v.cost) > 0 ? usageMoney(v.cost) : `${usageCount(v.tokens)} tokens`,
      }));
      // A chosen value the window no longer holds is still shown, to be taken off.
      for (const k of chosen) if (!options.some((o) => String(o.key) === k)) options.push({ key: k, label: k || "—", on: true, value: "" });
      const names = options.filter((o) => o.on).map((o) => o.label);
      out.push({
        dim: d.dim,
        label: d.label,
        pills: !!d.pills && options.length <= PILLS_MAX,
        active: chosen.length > 0,
        summary: !names.length ? "All" : names.length === 1 ? names[0] : `${names.length} of ${options.length}`,
        options,
      });
    }
    return out;
  }

  /// The filters in force, one chip per value, labelled as the facets name them.
  function usageFilterChips(facets, filter) {
    const f = usageFilterOf(filter);
    const chips = [];
    for (const d of FILTER_DIMS) {
      for (const key of f[d.dim]) {
        const facet = ((facets && facets[d.dim]) || []).find((x) => String(x.key) === key);
        chips.push({ dim: d.dim, key, label: `${d.label}: ${(facet && facet.label) || key || "—"}` });
      }
    }
    return chips;
  }

  /// One breakdown row: its bar (share of the table's largest) and its facts.
  function tableRow(r, measure, top) {
    const amount = measure === "cost" ? num(r.cost) : num(r.tokens);
    const facts = [plural(num(r.sessions), "session"), `${usageCount(r.tokens)} tokens`];
    if (num(r.activeMs) > 0) facts.push(usageDuration(r.activeMs));
    return {
      key: r.key,
      label: r.label || r.key,
      value: measure === "cost" ? usageMoney(r.cost) : usageCount(r.tokens),
      share: percent(r.share),
      bar: top > 0 ? Math.max(amount / top, amount > 0 ? 0.01 : 0) : 0,
      facts: facts.join(" · "),
    };
  }

  /// The breakdowns that have rows, each sorted as the backend ranked it.
  function usageTables(report) {
    const measure = usageMeasure(report);
    const out = [];
    for (const t of TABLES) {
      const rows = (report && report[t.key]) || [];
      if (!rows.length) continue;
      const top = Math.max(...rows.map((r) => (measure === "cost" ? num(r.cost) : num(r.tokens))));
      out.push({
        id: t.id,
        title: t.title,
        hint: t.hint,
        dim: t.dim || "",
        // The folded "N more" row is no value a filter can name.
        rows: rows.map((r) => ({ ...tableRow(r, measure, top), filter: t.dim && r.key !== "other" ? { dim: t.dim, key: String(r.key) } : null })),
      });
    }
    return out;
  }

  /// Tools by calls, with a bar against the most used.
  function usageTools(report) {
    const tools = (report && report.tools) || [];
    const top = Math.max(0, ...tools.map((t) => num(t.count)));
    return tools.map((t) => ({ label: t.name, value: num(t.count).toLocaleString("en-US"), bar: top ? num(t.count) / top : 0 }));
  }

  /// The window day by day: a column per day, scaled to the highest.
  function usageDays(report) {
    const days = (report && report.days) || [];
    const measure = usageMeasure(report);
    const amount = (d) => (measure === "cost" ? num(d.cost) : num(d.tokens));
    const max = Math.max(0, ...days.map(amount));
    const fmt = measure === "cost" ? usageMoney : usageCount;
    const step = Math.max(1, Math.ceil(days.length / 10));
    return {
      measure,
      max: fmt(max),
      bars: days.map((d, i) => {
        const date = new Date(`${d.date}T12:00:00`);
        const day = Number.isNaN(date.getTime()) ? d.date : date.toLocaleDateString("en-US", { weekday: "short", day: "numeric", month: "short" });
        return {
          date: d.date,
          height: max ? amount(d) / max : 0,
          tick: i % step === 0 || i === days.length - 1 ? String(d.date).slice(5) : "",
          title: num(d.sessions)
            ? `${day}: ${fmt(amount(d))} · ${plural(num(d.sessions), "session")} · ${usageDuration(d.activeMs)}`
            : `${day}: nothing`,
        };
      }),
    };
  }

  /// The local calendar date of an instant, `2026-12-18`, as the report's days.
  function localDate(ms) {
    const d = new Date(num(ms));
    return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
  }

  const dayWords = (date, opts = { weekday: "long", day: "numeric", month: "long" }) => {
    const d = new Date(`${date}T12:00:00`);
    return Number.isNaN(d.getTime()) ? date : d.toLocaleDateString("en-US", opts);
  };

  /// The day the hourly view opens on: the asked one if the window has it,
  /// else the latest day anything happened, else the window's last.
  function usageHourDay(report, asked) {
    const days = ((report && report.days) || []).map((d) => d.date);
    if (asked && days.includes(asked)) return asked;
    const worked = ((report && report.days) || []).filter((d) => num(d.sessions) > 0);
    return (worked.length ? worked[worked.length - 1].date : days[days.length - 1]) || "";
  }

  /// One day, hour by hour: 24 columns from the report's `hourly`.
  function usageHours(report, asked) {
    const date = usageHourDay(report, asked);
    const measure = usageMeasure(report);
    const amount = (h) => (measure === "cost" ? num(h.cost) : num(h.tokens));
    const fmt = measure === "cost" ? usageMoney : usageCount;
    const slots = Array.from({ length: 24 }, () => ({ cost: 0, tokens: 0, requests: 0, sessions: 0, activeMs: 0 }));
    for (const h of (report && report.hourly) || []) {
      if (localDate(h.at) !== date) continue;
      const s = slots[new Date(num(h.at)).getHours()];
      for (const k of ["cost", "tokens", "requests", "sessions", "activeMs"]) s[k] = k === "sessions" ? Math.max(s[k], num(h[k])) : s[k] + num(h[k]);
    }
    const max = Math.max(0, ...slots.map(amount));
    const total = slots.reduce((sum, s) => sum + amount(s), 0);
    const peak = slots.reduce((best, s, i) => (amount(s) > (best ? amount(slots[best.i]) : 0) ? { i } : best), null);
    const hh = (i) => `${String(i).padStart(2, "0")}:00`;
    return {
      date,
      title: dayWords(date),
      measure,
      total: fmt(total),
      peak: peak ? `busiest ${hh(peak.i)}–${hh(peak.i + 1)}, ${fmt(amount(slots[peak.i]))}` : "nothing that day",
      bars: slots.map((s, i) => ({
        tick: i % 3 === 0 ? String(i).padStart(2, "0") : "",
        height: max ? amount(s) / max : 0,
        title: s.requests
          ? `${hh(i)}: ${fmt(amount(s))} · ${usageCount(s.tokens)} tokens · ${plural(s.requests, "request")} · ${plural(s.sessions, "session")}`
          : `${hh(i)}: nothing`,
      })),
    };
  }

  /// Seconds or minutes since: "just now", "40 s ago", "12 min ago".
  function usageAgo(ms) {
    const s = Math.max(0, Math.round(num(ms) / 1000));
    if (s < 5) return "just now";
    if (s < 60) return `${s} s ago`;
    const m = Math.round(s / 60);
    return m < 60 ? `${m} min ago` : `${Math.floor(m / 60)} h ago`;
  }

  /// The live view (application::usage::LiveUsage): the pace now, the last
  /// hour minute by minute, and the sessions spending.
  function usageLive(live) {
    if (!live) return null;
    const recent = live.recent || {};
    const hour = live.lastHour || {};
    const measure = num(hour.cost) > 0 ? "cost" : "tokens";
    const fmt = measure === "cost" ? usageMoney : usageCount;
    const amount = (m) => (measure === "cost" ? num(m.cost) : num(m.tokens));
    const minutes = live.minutes || [];
    const max = Math.max(0, ...minutes.map(amount));
    const clock = (ms) => new Date(num(ms)).toLocaleTimeString("en-US", { hour: "2-digit", minute: "2-digit", hour12: false });
    const last = minutes.length - 1;
    // The pace is the last five minutes at that rate for an hour.
    const pace = measure === "cost" ? `${usageMoney(num(recent.cost) * 12)} an hour` : `${usageCount(num(recent.tokens) / 5)} tokens a minute`;
    return {
      measure,
      empty: !num(hour.requests),
      tiles: [
        { id: "recent", label: "Last 5 minutes", value: fmt(amount(recent)), hint: `${usageCount(recent.tokens)} tokens · ${plural(num(recent.requests), "request")}` },
        { id: "pace", label: "Pace", value: num(recent.requests) ? pace : "idle", hint: num(recent.requests) ? "if the last 5 minutes went on for an hour" : "no model call in the last 5 minutes" },
        { id: "hour", label: "Last hour", value: fmt(amount(hour)), hint: `${usageCount(hour.tokens)} tokens · ${plural(num(hour.requests), "request")}` },
        { id: "sessions", label: "Spending now", value: String(num(recent.sessions)), hint: `${plural(num(hour.sessions), "session")} in the last hour` },
      ],
      bars: minutes.map((m, i) => ({
        tick: i === 0 ? clock(m.at) : i === last ? "now" : i % 15 === 0 ? clock(m.at) : "",
        height: max ? amount(m) / max : 0,
        now: i === last,
        title: num(m.requests) ? `${clock(m.at)}: ${fmt(amount(m))} · ${usageCount(m.tokens)} tokens · ${plural(num(m.requests), "request")}` : `${clock(m.at)}: nothing`,
      })),
      max: fmt(max),
      sessions: (live.sessions || []).map((s) => ({
        id: s.id,
        name: s.name || s.id,
        value: fmt(amount(s)),
        hot: num(s.recentTokens) > 0,
        facts: [s.model, s.billing, s.project, `${usageCount(s.tokens)} tokens`, num(s.recentTokens) ? `${fmt(measure === "cost" ? s.recentCost : s.recentTokens)} in the last 5 min` : ""]
          .filter(Boolean)
          .join(" · "),
        when: usageAgo(num(live.at) - num(s.lastAt)),
      })),
      read: `read at ${new Date(num(live.at)).toLocaleTimeString("en-US", { hour12: false })}`,
    };
  }

  /// The top bar's live usage pill: one figure (`hour`, `pace` or `recent`,
  /// topbar.js USAGE_FIGURES), the last 30 minutes as a spark (0–1), and its
  /// tone — `on` while an agent called a model in the last 5 minutes, `idle`
  /// when nothing did in the last hour.
  function usagePulse(live, figure = "hour") {
    const v = usageLive(live);
    if (!v) return null;
    const recent = live.recent || {};
    const hour = live.lastHour || {};
    const cost = v.measure === "cost";
    const amount = (m) => (cost ? num(m.cost) : num(m.tokens));
    const fmt = cost ? usageMoney : usageCount;
    const spending = num(recent.requests) > 0;
    const rate = cost ? usageMoney(num(recent.cost) * 12) : usageCount(num(recent.tokens) / 5);
    const figures = {
      hour: { value: fmt(amount(hour)), unit: "1 h" },
      pace: spending ? { value: rate, unit: cost ? "/h" : "/min" } : { value: "idle", unit: "" },
      recent: { value: fmt(amount(recent)), unit: "5 min" },
    };
    const f = figures[figure] || figures.hour;
    const tile = (id) => v.tiles.find((t) => t.id === id).value;
    const sessions = num(recent.sessions);
    return {
      value: f.value,
      unit: f.unit,
      tone: spending ? "on" : num(hour.requests) ? "" : "idle",
      spark: v.bars.slice(-30).map((b) => b.height),
      title: [`Last hour ${tile("hour")}`, `last 5 minutes ${tile("recent")}`, `pace ${tile("pace")}`, sessions ? `${plural(sessions, "session")} spending now` : "no session spending now"].join(" · "),
    };
  }

  /// When you work: columns by hour of day and by weekday, on working time
  /// (cost when no time was recorded).
  function usageRhythm(report) {
    const build = (slots, label) => {
      const list = slots || [];
      const timed = list.some((s) => num(s.activeMs) > 0);
      const amount = (s) => (timed ? num(s.activeMs) : num(s.cost));
      const max = Math.max(0, ...list.map(amount));
      return list.map((s, i) => ({
        tick: label(i),
        height: max ? amount(s) / max : 0,
        title: `${label(i, true)}: ${usageDuration(s.activeMs)} · ${usageMoney(s.cost)}`,
      }));
    };
    const hours = build(report && report.hours, (i, long) => (long ? `${String(i).padStart(2, "0")}:00` : i % 3 === 0 ? String(i).padStart(2, "0") : ""));
    const weekdays = build(report && report.weekdays, (i) => WEEKDAYS[i] || "");
    const peak = (bars) => bars.reduce((best, b, i) => (b.height > (best ? best.height : 0) ? { ...b, i } : best), null);
    const h = peak(hours);
    const w = peak(weekdays);
    return {
      hours,
      weekdays,
      busiest: [h ? `${String(h.i).padStart(2, "0")}:00 is your busiest hour` : "", w ? `${WEEKDAYS[w.i]} your busiest day` : ""].filter(Boolean).join(", "),
    };
  }

  /// A session of the costliest / cheapest / longest lists.
  function sessionRow(r) {
    return {
      id: r.id,
      name: r.name || r.id,
      value: usageMoney(r.cost),
      facts: [r.project, r.kind, r.model, `${usageCount(r.tokens)} tokens`, usageDuration(r.activeMs), plural(num(r.prompts), "prompt")].filter(Boolean).join(" · "),
      when: r.last ? new Date(r.last).toLocaleDateString("en-US", { day: "numeric", month: "short" }) : "",
    };
  }

  function usageSessions(report) {
    const lists = [
      { id: "costliest", title: "Costliest sessions", rows: (report && report.costliest) || [] },
      { id: "cheapest", title: "Cheapest sessions", rows: (report && report.cheapest) || [] },
      { id: "longest", title: "Longest sessions", rows: (report && report.longest) || [] },
    ];
    return lists
      .filter((l) => l.rows.length)
      .map((l) => ({
        id: l.id,
        title: l.title,
        rows: l.rows.map((r) => (l.id === "longest" ? { ...sessionRow(r), value: usageDuration(r.activeMs) } : sessionRow(r))),
      }));
  }

  /// Models with no known price: their tokens are counted, their cost is not.
  function usageUnpriced(report) {
    const list = (report && report.unpriced) || [];
    if (!list.length) return "";
    return `Not in the cost: ${list.map((u) => `${u.model} (${usageCount(u.tokens)} tokens)`).join(", ")} — no list price is known for ${list.length === 1 ? "it" : "them"}.`;
  }

  /// The line under the title: the window read, or why there is nothing.
  function usageHeadline(report) {
    const w = report && report.window;
    if (!w) return "";
    const d = (s) => {
      const date = new Date(`${s}T12:00:00`);
      return Number.isNaN(date.getTime()) ? s : date.toLocaleDateString("en-US", { day: "numeric", month: "short" });
    };
    return `${d(w.from)} to ${d(w.to)}`;
  }

  const usageEmpty = (report) => !num(report && report.totals && report.totals.sessions);

  const api = {
    usageMoney,
    usageCount,
    usageDuration,
    usagePeriods,
    usageRanges,
    usageDayStep,
    usageLocalDate: localDate,
    usageMeasure,
    usageTiles,
    usageBilling,
    usageSpread,
    usageTables,
    usageTools,
    usageDays,
    usageHours,
    usageHourDay,
    usageLive,
    usageAgo,
    usageFilterOf,
    usageFilterEmpty,
    usageFilterSet,
    usageFilterToggle,
    usageFilterKey,
    usageFilterBar,
    usageFilterChips,
    usagePulse,
    usageRhythm,
    usageSessions,
    usageUnpriced,
    usageHeadline,
    usageEmpty,
  };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
