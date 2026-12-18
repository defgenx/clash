// The Usage view: what the agents did, computed by clash from their own
// records, under one time control (Live · Day · N days) and the filter menus.
// Shared by the desktop's Insights page and the phone's Insights tab. The
// model is insights-usage.js; the host given to `create` reads the data —
// `UsageView.HOST` names what it must give, and a test pins both pages to it
// (docs/insights.md → Usage).
(function () {
  "use strict";

  /// The host. `read({ days } | { day }, filter)` → a UsageReport;
  /// `readLive(filter)` → a LiveUsage, or null to keep what is shown;
  /// `defaultDays()` — the period the view opens on; `listed(id)` — whether
  /// a session can be opened; `openSession(id, name)`.
  const HOST = ["read", "readLive", "defaultDays", "listed", "openSession"];
  /// Optional: `status(text, tone, title)` — the page's own status line;
  /// `overlay(open)` — a filter menu opened (true) or closed (false);
  /// `sheet(title, fill, closed)` — the page's bottom sheet: it calls
  /// `fill(node)` once, `closed()` however it closes, and returns a function
  /// closing it; given, the filters live there, behind one button;
  /// `pullToRefresh` — true when the page reads again itself (no Refresh).

  const LIVE_MS = 5000;
  const SPREAD_HEADS = ["Lowest", "Median", "Average", "90% under", "Highest"];
  const SPREAD_SHORT = ["low", "median", "avg", "90%", "high"];
  const W = window;

  function el(tag, cls, text) {
    const n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text != null) n.textContent = text;
    return n;
  }
  function button(label, cls, onclick) {
    const b = el("button", cls, label);
    b.type = "button";
    if (onclick) b.onclick = onclick;
    return b;
  }
  const measureWords = (m) => (m === "cost" ? "cost at list prices" : "tokens");

  function create(host) {
    for (const k of HOST) if (typeof host[k] !== "function") throw new Error(`UsageView host lacks ${k}`);
    const st = {
      range: Math.round(Number(host.defaultDays())) || 14, // "live" | "day" | days
      day: "",
      filter: W.usageFilterOf({}),
      report: null,
      key: "",
      loading: null,
      error: "",
      live: null,
      liveError: "",
      liveBusy: false,
      timer: null,
      menu: "", // the dimension whose filter menu is open
    };
    let sheet = null; // { node, close, sig } while the filter sheet is open
    let root = null;
    let bar = null;
    let body = null;
    let barSig = "";
    let bodySig = "";
    let stopped = true;
    let outside = null;

    const today = () => W.usageLocalDate(Date.now());
    const ask = () => (st.range === "day" ? { day: st.day } : { days: st.range });
    const askKey = () => JSON.stringify([ask(), W.usageFilterKey(st.filter)]);
    // The last facets read stay while a new read runs, so the filters do not blink out.
    let lastFacets = {};
    const facets = () => {
      const f = st.range === "live" ? st.live && st.live.facets : st.report && st.report.facets;
      if (f) lastFacets = f;
      return f || lastFacets;
    };

    /// Build into `r` (the view owns it from now on) and read.
    function mount(r) {
      root = r;
      stopped = false;
      barSig = "";
      bodySig = "";
      root.replaceChildren();
      bar = el("div", "usage-toolbar");
      body = el("div", "usage-body");
      root.append(bar, body);
      paint();
      load();
    }

    /// Read the report for the range and filter shown; one read at a time,
    /// the last asked wins. `force` reads again what is already shown.
    function load(force = false) {
      if (st.range === "live") return pollLive();
      const key = askKey();
      if (!force && st.key === key && (st.loading || st.report)) return st.loading || Promise.resolve();
      st.key = key;
      st.error = "";
      const read = (async () => {
        try {
          const r = await host.read(ask(), W.usageFilterOf(st.filter));
          if (st.loading === read) st.report = r;
        } catch (e) {
          if (st.loading === read) st.error = `${e}`;
        }
      })().finally(() => {
        if (st.loading !== read) return;
        st.loading = null;
        paint();
      });
      st.loading = read;
      paint();
      return read;
    }

    function setRange(id) {
      st.menu = "";
      if (id === "live") st.range = "live";
      else if (id === "day") {
        st.range = "day";
        st.day = st.day || today();
      } else st.range = Math.round(Number(id)) || 14;
      if (st.range !== "live") stopLive();
      load();
      paint();
    }

    function setDay(date) {
      if (!date) return;
      st.range = "day";
      st.day = date;
      st.menu = "";
      stopLive();
      load();
      paint();
    }

    function setFilter(filter) {
      st.filter = W.usageFilterOf(filter);
      if (st.range === "live") {
        st.live = null;
        pollLive();
      } else load();
      paint();
    }

    // ── Live ─────────────────────────────────────────────────────────

    const liveWanted = () => !stopped && st.range === "live";

    function stopLive() {
      clearTimeout(st.timer);
      st.timer = null;
    }

    /// Read the last hour now, then every LIVE_MS while it is shown: one
    /// read at a time, none while the page is hidden.
    async function pollLive() {
      stopLive();
      if (!liveWanted() || st.liveBusy) return;
      if (!document.hidden) {
        st.liveBusy = true;
        const key = W.usageFilterKey(st.filter);
        try {
          const live = await host.readLive(W.usageFilterOf(st.filter));
          if (live && key === W.usageFilterKey(st.filter)) {
            st.live = live;
            st.liveError = "";
          }
        } catch (e) {
          st.liveError = `${e}`;
        } finally {
          st.liveBusy = false;
        }
        // The filter changed during the read: read again for the new one.
        if (key !== W.usageFilterKey(st.filter)) return pollLive();
        paint();
      }
      stopLive();
      if (liveWanted()) st.timer = setTimeout(pollLive, LIVE_MS);
    }

    /// Stop every read and close the menu; `mount` starts again.
    function stop() {
      stopped = true;
      stopLive();
      closeMenu();
      closeFilters();
    }

    // ── Painting ─────────────────────────────────────────────────────

    function paint() {
      if (!root || stopped) return;
      paintStatus();
      paintBar();
      paintBody();
      paintSheet();
    }

    function paintStatus() {
      if (!host.status) return;
      if (st.range === "live") {
        const v = W.usageLive(st.live);
        return host.status(v ? `Live · ${v.read}` : "Live · reading the last hour…", st.liveError ? "failed" : "running", st.liveError);
      }
      if (st.loading) return host.status("Reading transcripts…", "running", "");
      if (st.error) return host.status("Could not read the usage", "failed", st.error);
      host.status(st.range === "day" ? W.usageDayStep(st.day, today()).title : W.usageHeadline(st.report), "", "");
    }

    // The toolbar: a row with the time control, the day's arrows and
    // Refresh, then the filter panel.
    function paintBar() {
      const groups = W.usageFilterBar(facets(), st.filter, st.range === "live" ? "cost" : W.usageMeasure(st.report));
      const chips = W.usageFilterChips(facets(), st.filter);
      const step = st.range === "day" ? W.usageDayStep(st.day, today()) : null;
      const sig = JSON.stringify([st.range, step, groups, chips, st.menu, !!st.loading, host.defaultDays()]);
      if (sig === barSig) return;
      barSig = sig;
      bar.replaceChildren();
      const time = el("div", "usage-time-row");
      const seg = el("div", "keeper-seg usage-range");
      for (const r of W.usageRanges(host.defaultDays())) {
        const on = String(r.id) === String(st.range);
        const b = button("", "keeper-seg-btn" + (on ? " on" : ""), () => setRange(r.id));
        b.title = r.title;
        if (r.id === "live") b.append(el("span", "usage-live-dot" + (on ? "" : " off")));
        b.append(document.createTextNode(r.label));
        seg.append(b);
      }
      time.append(seg);
      if (step) {
        const nav = el("span", "usage-daynav");
        const arrow = (date, label, title) => {
          const b = button(label, "usage-step", () => setDay(date));
          b.title = title;
          b.disabled = !date;
          return b;
        };
        nav.append(arrow(step.prev, "‹", "The day before"), el("b", "usage-daynav-day", step.title), arrow(step.next, "›", "The day after"));
        time.append(nav);
      }
      if (st.range !== "live" && !host.pullToRefresh) {
        time.append(el("span", "spacer"));
        const refresh = button("Refresh", "act-btn usage-refresh", () => load(true));
        refresh.title = "Read the agents' records again";
        refresh.disabled = !!st.loading;
        time.append(refresh);
      }
      bar.append(time);
      if (!groups.length && !chips.length) return;
      bar.append(host.sheet ? filterStrip(chips) : filterPanel(groups, chips));
    }

    /// With a sheet: one button opening the filters, then what is kept.
    function filterStrip(chips) {
      const strip = el("div", "usage-fstrip");
      const open = button("", "usage-fbtn" + (chips.length ? " on" : ""), openFilters);
      open.title = "Keep only some agents, models, projects…";
      open.append(el("span", "usage-fbtn-icon"), document.createTextNode("Filters"));
      if (chips.length) open.append(el("b", "usage-fbtn-count", String(chips.length)));
      strip.append(open);
      for (const c of chips) {
        const chip = button(`${c.label} ×`, "usage-chip", () => setFilter(W.usageFilterToggle(st.filter, c.dim, c.key)));
        chip.title = "Take this filter off";
        strip.append(chip);
      }
      return strip;
    }

    function openFilters() {
      if (sheet || !host.sheet) return;
      sheet = { node: null, close: null, sig: "" };
      const mine = sheet;
      const close = host.sheet(
        "Filters",
        (node) => {
          mine.node = node;
          paintSheet();
        },
        () => {
          if (sheet === mine) sheet = null;
        }
      );
      if (sheet === mine) mine.close = close;
    }

    function closeFilters() {
      const s = sheet;
      sheet = null;
      if (s && s.close) s.close();
    }

    /// The filter sheet: per dimension its label, then its values — pills
    /// while they are few, else a row each with its cost — and at its foot
    /// Clear filters and Done.
    function paintSheet() {
      if (!sheet || !sheet.node) return;
      const groups = W.usageFilterBar(facets(), st.filter, st.range === "live" ? "cost" : W.usageMeasure(st.report));
      const sig = JSON.stringify([groups, !!st.loading]);
      if (sig === sheet.sig) return;
      sheet.sig = sig;
      const node = sheet.node;
      node.replaceChildren();
      node.classList.toggle("ins-stale", !!st.loading);
      if (!groups.length) node.append(el("p", "usage-note", "Nothing to filter on in this range."));
      for (const g of groups) {
        const sec = el("section", "usage-fsec" + (g.active ? " active" : ""));
        const head = el("div", "usage-fsec-head");
        head.append(el("span", "usage-filter-label", g.label), el("span", "usage-fsec-summary", g.summary));
        sec.append(head);
        if (g.pills) {
          const values = el("div", "usage-filter-values");
          for (const b of pillButtons(g)) values.append(b);
          sec.append(values);
        } else {
          const list = el("div", "usage-fsec-list");
          for (const b of menuRows(g)) list.append(b);
          sec.append(list);
        }
        node.append(sec);
      }
      const foot = el("div", "usage-fsheet-foot");
      const clear = button("Clear filters", "act-btn usage-clear", () => setFilter({}));
      clear.disabled = W.usageFilterEmpty(st.filter);
      const done = button("Done", "act-btn primary", closeFilters);
      foot.append(clear, done);
      node.append(foot);
    }

    /// The filter panel: per dimension its label, then its values as pills
    /// while they are few, else a button opening its menu; under it, what is
    /// kept, one chip per value, and Clear filters.
    function filterPanel(groups, chips) {
      const panel = el("div", "usage-filters");
      const row = el("div", "usage-filter-bar");
      for (const g of groups) {
        const box = el("div", "usage-filter" + (g.active ? " active" : ""));
        const values = el("span", "usage-filter-values");
        box.append(el("span", "usage-filter-label", g.label), values);
        if (g.pills) values.append(...pillButtons(g));
        else values.append(dropdown(g));
        row.append(box);
      }
      panel.append(row);
      if (chips.length) {
        const kept = el("div", "usage-chips");
        kept.append(el("span", "usage-chips-label", "Only"));
        for (const c of chips) {
          const chip = button(`${c.label} ×`, "usage-chip", () => setFilter(W.usageFilterToggle(st.filter, c.dim, c.key)));
          chip.title = "Take this filter off";
          kept.append(chip);
        }
        const clear = button("Clear filters", "act-btn small usage-clear", () => setFilter({}));
        clear.title = "Show everything again";
        kept.append(clear);
        panel.append(kept);
      }
      return panel;
    }

    /// A few values as pills: All, then one per value, each kept or let go.
    function pillButtons(g) {
      const keys = g.options.map((o) => String(o.key));
      const cur = W.usageFilterOf(st.filter)[g.dim];
      const all = button("All", "usage-pill" + (g.active ? "" : " on"), () => setFilter(W.usageFilterSet(st.filter, g.dim, [])));
      all.title = `Every ${g.label.toLowerCase()}`;
      const out = [all];
      for (const o of g.options) {
        const k = String(o.key);
        const pill = button(o.label, "usage-pill" + (o.on ? " on" : ""), () => setFilter(W.usageFilterSet(st.filter, g.dim, o.on ? cur.filter((x) => x !== k) : [...cur, k], keys)));
        pill.title = [o.value, o.on ? "click to stop filtering on it" : "click to keep it"].filter(Boolean).join(" — ");
        out.push(pill);
      }
      return out;
    }

    /// A dimension with many values: its button and, when open, its menu.
    function dropdown(g) {
      const wrap = el("div", "usage-dd-wrap");
      const b = button("", "usage-dd" + (g.active ? " on" : "") + (st.menu === g.dim ? " open" : ""), () => (st.menu === g.dim ? closeMenu() : openMenu(g.dim)));
      b.title = `Keep only some ${g.label.toLowerCase()} values`;
      b.setAttribute("aria-haspopup", "true");
      b.setAttribute("aria-expanded", st.menu === g.dim ? "true" : "false");
      b.append(el("b", "usage-dd-value", g.summary), el("span", "usage-dd-caret"));
      wrap.append(b);
      if (st.menu === g.dim) wrap.append(menu(g));
      return wrap;
    }

    function menu(g) {
      const box = el("div", "usage-menu");
      box.setAttribute("role", "menu");
      box.append(el("div", "usage-menu-head", g.label));
      for (const r of menuRows(g)) box.append(r);
      return box;
    }

    /// A many-valued dimension's rows: Every …, then each value ticked on or
    /// off, with its cost against the costliest.
    function menuRows(g) {
      const keys = g.options.map((o) => String(o.key));
      const all = button("", "usage-menu-row all" + (g.active ? "" : " on"), () => setFilter(W.usageFilterSet(st.filter, g.dim, [])));
      all.append(el("span", "usage-menu-check", g.active ? "" : "✓"), el("span", "usage-menu-label", `Every ${g.label.toLowerCase()}`));
      const out = [all];
      const top = Math.max(0, ...((facets()[g.dim] || []).map((f) => Number(f.cost) || 0)));
      for (const o of g.options) {
        const k = String(o.key);
        const cur = W.usageFilterOf(st.filter)[g.dim];
        const row = button("", "usage-menu-row" + (o.on ? " on" : ""), () => setFilter(W.usageFilterSet(st.filter, g.dim, o.on ? cur.filter((x) => x !== k) : [...cur, k], keys)));
        row.setAttribute("role", "menuitemcheckbox");
        row.setAttribute("aria-checked", o.on ? "true" : "false");
        const facet = (facets()[g.dim] || []).find((f) => String(f.key) === k);
        if (top > 0 && facet) row.style.setProperty("--share-n", String(Math.round(((Number(facet.cost) || 0) / top) * 1000) / 1000));
        row.append(el("span", "usage-menu-check", o.on ? "✓" : ""), el("span", "usage-menu-label", o.label), el("span", "usage-menu-value", o.value));
        out.push(row);
      }
      return out;
    }

    function openMenu(dim) {
      const was = !!st.menu;
      st.menu = dim;
      if (!was && host.overlay) host.overlay(true);
      if (!outside) {
        // A press outside the open menu and its button closes it; so does Esc.
        outside = {
          down: (e) => {
            const wrap = e.target && e.target.closest ? e.target.closest(".usage-dd-wrap") : null;
            if (!wrap || !bar.contains(wrap)) closeMenu();
          },
          key: (e) => {
            if (e.key === "Escape") closeMenu();
          },
        };
        document.addEventListener("pointerdown", outside.down, true);
        document.addEventListener("keydown", outside.key, true);
      }
      paint();
    }

    function closeMenu() {
      if (outside) {
        document.removeEventListener("pointerdown", outside.down, true);
        document.removeEventListener("keydown", outside.key, true);
        outside = null;
      }
      if (!st.menu) return;
      st.menu = "";
      if (host.overlay) host.overlay(false);
      paint();
    }

    function paintBody() {
      const listed = st.range === "live" ? ((st.live && st.live.sessions) || []).map((s) => host.listed(s.id)) : [];
      const sig =
        st.range === "live"
          ? JSON.stringify(["live", st.live, st.liveError, listed])
          : JSON.stringify([st.range, st.day, st.report, st.error, !!st.loading, sessionIds().map((id) => host.listed(id))]);
      if (sig === bodySig) return;
      bodySig = sig;
      body.replaceChildren();
      body.classList.toggle("ins-stale", !!st.loading && !!st.report);
      if (st.range === "live") return paintLive();
      if (st.error) body.append(note(`The usage could not be read: ${st.error}`));
      const r = st.report;
      if (!r) {
        if (st.loading) body.append(waiting(st.range === "day" ? "Reading the day…" : `Reading the last ${st.range} days…`));
        return;
      }
      if (W.usageEmpty(r)) {
        const filtered = !W.usageFilterEmpty(st.filter);
        const when = st.range === "day" ? "that day" : `the last ${st.range} days`;
        body.append(
          empty(
            filtered ? "Nothing matches the filter" : "Nothing in this period",
            filtered ? `No session of ${when} matches what the filter keeps. Take a filter off, or pick another range.` : `No agent session wrote anything in ${when}. Pick another range, or come back after some work.`
          )
        );
        return;
      }
      body.append(tiles(W.usageTiles(r)));
      body.append(st.range === "day" ? hoursBox(r) : daysBox(r));
      body.append(spreadBox(r));
      const grid = el("div", "usage-grid");
      for (const t of W.usageTables(r)) grid.append(tableBox(t.title, t.hint, t.rows));
      const tools = W.usageTools(r);
      if (tools.length) grid.append(tableBox("Tools agents used most", "calls", tools));
      body.append(grid);
      if (st.range !== "day") body.append(rhythmBox(r));
      const lists = el("div", "usage-grid");
      for (const l of W.usageSessions(r)) lists.append(sessionsBox(l.title, "", l.rows));
      body.append(lists);
      const unpriced = W.usageUnpriced(r);
      body.append(
        el(
          "p",
          "usage-note",
          [
            "Cost is what the tokens are worth at each model's public API price: on a subscription you pay the plan's flat fee instead. Working time counts the stretches where a session kept writing, pauses over five minutes left out.",
            unpriced,
          ]
            .filter(Boolean)
            .join(" ")
        )
      );
    }

    function sessionIds() {
      const r = st.report;
      return ["costliest", "cheapest", "longest"].flatMap((k) => ((r && r[k]) || []).map((s) => s.id));
    }

    function paintLive() {
      if (st.liveError) body.append(note(`The last hour could not be read: ${st.liveError}`));
      const v = W.usageLive(st.live);
      if (!v) {
        body.append(waiting("Reading the last hour…"));
        return;
      }
      body.append(tiles(v.tiles));
      const box = el("div", "usage-box usage-chart");
      box.append(head("Minute by minute", `${measureWords(v.measure)} · highest ${v.max} · ${v.read}`), columns(v.bars, "minutes"));
      body.append(box);
      if (v.empty) {
        body.append(el("p", "usage-note", "No model call in the last hour. This view fills in as soon as an agent works."));
        return;
      }
      body.append(sessionsBox("Spending now", "sessions with a model call in the last hour, latest first", v.sessions));
    }

    // ── Parts ────────────────────────────────────────────────────────

    const note = (text) => el("div", "team-note warn ins-failed", text);
    function waiting(text) {
      const box = el("div", "usage-waiting");
      if (typeof W.loaderMarkup === "function") box.innerHTML = W.loaderMarkup(text, { rows: 3 });
      else box.textContent = text;
      return box;
    }
    function empty(title, text) {
      const box = el("div", "usage-empty");
      box.append(el("b", "", title), el("p", "", text));
      return box;
    }
    function head(title, hint) {
      const h = el("div", "ins-group");
      h.append(el("b", "", title));
      if (hint) h.append(el("span", "", hint));
      return h;
    }
    function tiles(list) {
      const row = el("div", "usage-tiles");
      for (const t of list) {
        const tile = el("div", `usage-tile tile-${t.id}`);
        tile.title = t.title || "";
        tile.append(el("span", "usage-tile-label", t.label), el("b", "usage-tile-value", t.value));
        if (t.hint) tile.append(el("span", "usage-tile-hint", t.hint));
        row.append(tile);
      }
      return row;
    }
    /// A row of columns: `bars` each a height (0–1), a tick and a hover
    /// line; with `onPick`, a column is a button that passes its bar.
    function columns(bars, cls, onPick = null) {
      const plot = el("div", `usage-cols ${cls}`);
      for (const b of bars) {
        const col = el(onPick ? "button" : "div", "usage-col" + (b.now ? " now" : ""));
        col.title = b.title;
        if (onPick) {
          col.type = "button";
          col.onclick = () => onPick(b);
        }
        const bar = el("span", "usage-col-bar" + (b.height ? "" : " none"));
        bar.style.height = `${Math.round(b.height * 100)}%`;
        col.append(bar, el("span", "usage-col-tick", b.tick));
        plot.append(col);
      }
      return plot;
    }
    function daysBox(r) {
      const d = W.usageDays(r);
      const box = el("div", "usage-box usage-chart");
      box.append(head("Day by day", `${measureWords(d.measure)} · highest ${d.max} · a day opens its hours`), columns(d.bars, "days", (b) => setDay(b.date)));
      return box;
    }
    function hoursBox(r) {
      const h = W.usageHours(r, st.day);
      const box = el("div", "usage-box usage-chart");
      box.append(head("Hour by hour", `${measureWords(h.measure)} · ${h.total} · ${h.peak}`), columns(h.bars, "hours24"));
      return box;
    }
    function spreadBox(r) {
      const box = el("div", "usage-box");
      box.append(head("Per session", "sessions that called a model"));
      const table = el("div", "usage-spread");
      const heads = el("div", "usage-spread-row heads");
      for (const h of ["", ...SPREAD_HEADS]) heads.append(el("span", "usage-spread-head", h));
      table.append(heads);
      // Each value names its column, for the narrow layout that drops the heads.
      for (const row of W.usageSpread(r)) {
        const line = el("div", "usage-spread-row");
        line.append(el("span", "usage-spread-label", row.label));
        [row.min, row.median, row.avg, row.p90, row.max].forEach((v, i) => {
          const cell = el("span", "usage-spread-value" + (i === 1 ? " median" : ""), v);
          cell.dataset.h = SPREAD_SHORT[i];
          line.append(cell);
        });
        table.append(line);
      }
      box.append(table);
      return box;
    }
    function rhythmBox(r) {
      const rh = W.usageRhythm(r);
      const box = el("div", "usage-box");
      box.append(head("When you work", rh.busiest));
      const pair = el("div", "usage-rhythm");
      pair.append(columns(rh.hours, "hours"), columns(rh.weekdays, "weekdays"));
      box.append(pair);
      return box;
    }
    /// One breakdown: a row per entry, its bar against the largest; a row a
    /// filter can name keeps only that value on a click, or lets it go.
    function tableBox(title, hint, rows) {
      const box = el("div", "usage-box");
      box.append(head(title, hint));
      const f = W.usageFilterOf(st.filter);
      for (const r of rows) {
        const on = !!r.filter && f[r.filter.dim].includes(r.filter.key);
        const row = el(r.filter ? "button" : "div", "usage-row" + (on ? " on" : ""));
        row.title = [r.label, r.facts, r.filter ? (on ? "click to stop filtering on it" : "click to keep only this") : ""].filter(Boolean).join(" — ");
        if (r.filter) {
          row.type = "button";
          row.onclick = () => setFilter(W.usageFilterToggle(f, r.filter.dim, r.filter.key));
        }
        row.style.setProperty("--share", `${Math.round(r.bar * 1000) / 10}%`);
        row.append(el("span", "usage-row-label", r.label), el("span", "usage-row-value", r.value));
        if (r.share) row.append(el("span", "usage-row-share", r.share));
        if (r.facts) row.append(el("span", "usage-row-facts", r.facts));
        box.append(row);
      }
      return box;
    }
    /// A list of sessions; one the host can open opens on a click.
    function sessionsBox(title, hint, rows) {
      const box = el("div", "usage-box");
      box.append(head(title, hint));
      for (const r of rows) {
        const listed = host.listed(r.id);
        const row = el(listed ? "button" : "div", "usage-session" + (r.hot ? " hot" : ""));
        if (listed) {
          row.type = "button";
          row.title = "Open this session";
          row.onclick = () => host.openSession(r.id, r.name);
        }
        const top = el("span", "usage-session-top");
        top.append(el("span", "usage-session-name", r.name), el("span", "usage-row-value", r.value));
        row.append(top, el("span", "usage-row-facts", [r.facts, r.when].filter(Boolean).join(" · ")));
        box.append(row);
      }
      return box;
    }

    return {
      mount,
      stop,
      paint,
      /// Read again what is shown (Refresh, or a page coming back).
      refresh: (force = true) => load(force),
      /// Where the view stands, for a host that keeps it.
      state: () => ({ range: st.range, day: st.day, filter: W.usageFilterOf(st.filter), menu: st.menu, live: liveWanted() }),
      setRange,
      setDay,
      setFilter,
      openMenu,
      closeMenu,
      openFilters,
      closeFilters,
    };
  }

  window.UsageView = { create, HOST };
})();
