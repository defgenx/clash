// Pure model of the Resources dialog: the memory bar, the tree of projects,
// terminals and processes, what each row offers, and the Disk space list with
// what a pick frees. No DOM and no IO: app.js renders it (*Resources* section),
// gui/tests/resources.test.js exercises it. What is safe to stop or free is
// the backend's call (`application::resources`, `application::disk_space`).
(function () {
  /// "1.2 GB", "340 MB", "12 KB"; empty when unmeasured.
  function resSize(b) {
    if (b == null) return "";
    if (b === 0) return "0 KB";
    if (b >= 1 << 30) return `${(b / (1 << 30)).toFixed(1)} GB`;
    if (b >= 1 << 20) return `${Math.round(b / (1 << 20))} MB`;
    return `${Math.max(1, Math.ceil(b / 1024))} KB`;
  }

  /// A size in the fewest characters, for a folded badge: "1.2G", "340M".
  function resSizeShort(b) {
    if (!b) return "0";
    if (b >= 1 << 30) return `${(b / (1 << 30)).toFixed(1)}G`;
    if (b >= 1 << 20) return `${Math.round(b / (1 << 20))}M`;
    return `${Math.max(1, Math.ceil(b / 1024))}K`;
  }

  /// "16%", or "<1%" for a process that uses some but not a whole percent.
  function resCpu(c) {
    if (!c) return "0%";
    return c < 1 ? "<1%" : `${Math.round(c)}%`;
  }

  /// The bar over the tree: clash, agents and other terminals as shares of
  /// the machine's memory (of their sum when it is unknown).
  function resourcesBar(s) {
    const parts = [
      { key: "clash", label: "clash", bytes: s.clashBytes },
      { key: "agents", label: "Agents", bytes: s.agentsBytes },
      { key: "terminals", label: "Other terminals", bytes: s.terminalsBytes },
    ];
    const used = parts.reduce((n, p) => n + p.bytes, 0);
    const of = s.totalBytes || used || 1;
    return {
      used: s.totalBytes ? `${resSize(used)} of ${resSize(s.totalBytes)}` : resSize(used),
      parts: parts.map((p) => ({ ...p, size: resSize(p.bytes), pct: Math.min(100, (p.bytes / of) * 100) })),
    };
  }

  /// The groups and their rows sorted by memory (`mem`) or CPU (`cpu`),
  /// heaviest first; processes keep the backend's order (heaviest memory).
  function resourcesTree(s, sort = "mem") {
    const key = sort === "cpu" ? (x) => x.cpu : (x) => x.bytes;
    const by = (a, b) => key(b) - key(a) || String(a.label || a.name).localeCompare(String(b.label || b.name));
    return [...(s.groups || [])]
      .map((g) => ({ ...g, rows: [...g.rows].sort(by) }))
      .sort(by);
  }

  /// What a terminal row offers: an agent can be opened, stashed (stopped,
  /// kept resumable) or reloaded; a shell closed, and shown when it has a
  /// tab (`tabOpen`); a terminal whose child is gone only closed.
  function resourceRowActions(row, tabOpen = false) {
    if (row.dead) return [{ act: "close", label: "Close", title: "Its process is gone: close the terminal" }];
    if (!row.agent) {
      return [
        ...(tabOpen ? [{ act: "open", label: "Open", title: "Show this terminal" }] : []),
        { act: "close", label: "Close", title: "Close this terminal and everything it runs" },
      ];
    }
    return [
      { act: "open", label: "Open", title: "Show this session" },
      { act: "stash", label: "Stash", title: "Stop it and free its memory; it stays resumable" },
      { act: "reload", label: "Reload", title: "Restart it on the newest agent binary" },
    ];
  }

  /// The one line under a row's name: what it belongs to and its state.
  function resourceRowLine(row) {
    const bits = [];
    if (row.detail) bits.push(row.detail);
    if (row.dead) bits.push("exited");
    else if (!row.agent) bits.push("terminal");
    const n = row.procs.length + row.more;
    if (n > 1) bits.push(`${n} processes`);
    return bits.join(" · ");
  }

  // ── Live: the topbar pulse, history, a session's own share ────────

  /// Samples kept per series: two minutes at the 3 s poll.
  const RES_HISTORY = 40;

  const sumCpu = (s) => (s.clashCpu || 0) + (s.groups || []).reduce((n, g) => n + (g.cpu || 0), 0);

  /// What clash runs, now, as shares of the machine: CPU of all its cores
  /// (a process's CPU is 100 per core it keeps busy), memory of its RAM,
  /// and how loaded the machine is overall. `tone` is calm | busy | hot.
  function resPulse(s) {
    const bytes = (s.clashBytes || 0) + (s.agentsBytes || 0) + (s.terminalsBytes || 0);
    const cores = s.cpus || 1;
    const cpu = sumCpu(s);
    const cpuPct = Math.min(100, cpu / cores);
    const machinePct = Math.min(100, (s.machineCpu || 0) / cores);
    const memPct = s.totalBytes ? Math.min(100, (bytes / s.totalBytes) * 100) : 0;
    const level = Math.max(cpuPct, memPct);
    const pct = (n) => (n > 0 && n < 1 ? "<1%" : `${Math.round(n)}%`);
    return {
      bytes,
      cpu,
      cpuPct,
      machinePct,
      memPct,
      tone: level >= 75 ? "hot" : level >= 40 ? "busy" : "calm",
      cpuText: pct(cpuPct),
      memText: resSize(bytes),
      memShort: resSizeShort(bytes),
      cores: s.cpus || 0,
      title:
        `clash and what it runs: ${pct(cpuPct)} CPU${s.cpus ? ` of ${s.cpus} cores` : ""}, ` +
        `${resSize(bytes)}${s.totalBytes ? ` of ${resSize(s.totalBytes)}` : ""} memory · the machine: ${pct(machinePct)} CPU`,
    };
  }

  /// `hist` with `s` appended at `at`: the totals and one series per live
  /// terminal, `max` samples each; a terminal gone from `s` is dropped.
  function resRecord(hist, s, at, max = RES_HISTORY) {
    const h = hist || { totals: [], rows: {} };
    const p = resPulse(s);
    const totals = [...h.totals, { at, cpu: p.cpuPct, mem: p.bytes, machine: p.machinePct }].slice(-max);
    const rows = {};
    for (const g of s.groups || [])
      for (const r of g.rows) if (!r.dead) rows[r.id] = [...(h.rows[r.id] || []), { at, cpu: r.cpu, mem: r.bytes }].slice(-max);
    return { totals, rows };
  }

  /// An SVG path drawing `values` across `w`×`h`, scaled to `max` (or their
  /// own peak); `area` closes it along the bottom. Empty under two points.
  function sparkPath(values, w, h, max = 0, area = false) {
    if (!values || values.length < 2) return "";
    const top = Math.max(max, ...values) || 1;
    const step = w / (values.length - 1);
    const pts = values.map((v, i) => `${(i * step).toFixed(1)},${(h - 1 - (Math.max(0, v) / top) * (h - 2)).toFixed(1)}`);
    const line = `M${pts.join(" L")}`;
    return area ? `${line} L${w},${h} L0,${h} Z` : line;
  }

  /// The terminal `id` runs in `s`, or null.
  function resRowOf(s, id) {
    for (const g of (s && s.groups) || []) for (const r of g.rows) if (r.id === id) return r;
    return null;
  }

  /// A session's own share for its Inspector card: its CPU (100 per core,
  /// the ring full at one core) and memory (of the machine's), its heaviest
  /// processes and its recent series. Null when clash runs nothing for it.
  function sessionResView(s, hist, id) {
    const r = resRowOf(s, id);
    if (!r || r.dead) return null;
    const series = (hist && hist.rows[id]) || [];
    const n = r.procs.length + r.more;
    return {
      cpuText: resCpu(r.cpu),
      memText: resSize(r.bytes),
      cpuRing: Math.min(100, r.cpu),
      memRing: s.totalBytes ? Math.min(100, (r.bytes / s.totalBytes) * 100) : 0,
      memOf: s.totalBytes ? `of ${resSize(s.totalBytes)}` : "",
      cpuOf: r.cpu > 100 ? `${(r.cpu / 100).toFixed(1)} cores` : "of one core",
      procs: r.procs.slice(0, 4).map((p) => ({ name: p.name, pid: p.pid, size: resSize(p.bytes), cpu: resCpu(p.cpu), share: r.bytes ? (p.bytes / r.bytes) * 100 : 0 })),
      count: n === 1 ? "1 process" : `${n} processes`,
      cpuSeries: series.map((x) => x.cpu),
      memSeries: series.map((x) => x.mem),
    };
  }

  /// The sidebar footer's count: sessions running a process (they hold CPU
  /// and memory) against all of them.
  function sessionCounts(sessions) {
    const all = (sessions || []).length;
    const active = (sessions || []).filter((s) => s.is_running).length;
    return {
      all,
      active,
      text: `${active} active · ${all} session${all === 1 ? "" : "s"}`,
      title: `${active} running a process (holding CPU and memory), ${all - active} stashed or finished`,
    };
  }

  const SECTIONS = [
    { kind: "worktree", title: "Worktrees", hint: "Clean, pushed and used by nothing; branches stay." },
    { kind: "build", title: "Build output", hint: "Folders git ignores; rebuilt or reinstalled when next needed." },
    { kind: "cache", title: "Package caches", hint: "Downloaded again when a project needs them." },
    { kind: "docker", title: "Docker", hint: "Build cache, dangling images, stopped containers. Never volumes." },
  ];

  const WT = "worktree:";

  /// Worktree candidates (`worktree_cleanup_preview`) as spots.
  function worktreeSpots(preview) {
    if (!preview) return [];
    const root = String(preview.root || "").replace(/\/+$/, "");
    return (preview.candidates || []).map((c) => ({
      id: WT + c.path,
      kind: "worktree",
      label: root && c.path.startsWith(root + "/") ? c.path.slice(root.length + 1) : c.path,
      path: c.path,
      bytes: c.bytes,
      upTo: false,
      removable: c.removable,
      reason: [c.branch || "detached", c.reason].filter(Boolean).join(" · "),
    }));
  }

  /// "3.4 GB", or "1.2 GB, up to 4.0 GB" when a picked cleaner frees only part.
  function spaceAmount(spots) {
    const sure = spots.filter((s) => !s.upTo).reduce((n, s) => n + (s.bytes || 0), 0);
    const most = spots.reduce((n, s) => n + (s.bytes || 0), 0);
    if (most > sure) return sure ? `${resSize(sure)}, up to ${resSize(most)}` : `up to ${resSize(most)}`;
    return resSize(most) || "0 KB";
  }

  /// The Disk space list: one section per kind, removable spots first and
  /// heaviest first, those that must stay shown with why and never tickable;
  /// and what the picked ones free.
  function spaceModel(spots, picked) {
    const sections = SECTIONS.map((s) => ({
      ...s,
      items: spots
        .filter((x) => x.kind === s.kind)
        .sort((a, b) => Number(b.removable) - Number(a.removable) || (b.bytes || 0) - (a.bytes || 0))
        .map((x) => ({
          ...x,
          size: x.upTo && x.bytes != null ? `up to ${resSize(x.bytes)}` : resSize(x.bytes),
          checked: x.removable && picked.has(x.id),
        })),
    })).filter((s) => s.items.length);
    const chosen = spots.filter((x) => x.removable && picked.has(x.id));
    const free = spots.filter((x) => x.removable);
    return {
      sections,
      empty: spots.length ? null : "Nothing to free: no build output, caches or Docker leftovers were found.",
      count: chosen.length,
      amount: spaceAmount(chosen),
      available: spaceAmount(free),
    };
  }

  const DAY = 86400000;
  /// Build output or a cache nobody wrote to for this long is "stale".
  const STALE_DAYS = 30;
  const words = () => (typeof module !== "undefined" && module.exports ? require("./status-info.js") : window);

  const isStale = (x, now) => x.touched != null && now - x.touched > STALE_DAYS * DAY;
  const most = (xs) => xs.reduce((n, x) => n + (x.bytes || 0), 0);
  /// The folder kind of a build spot: `target`, `node_modules`.
  const folderOf = (x) => String(x.label || "").split("/").pop();

  /// The Disk space list as shown: `spaceModel` plus, per row, its share of
  /// the biggest spot, its age and whether it is stale; per section, which of
  /// its tickable rows are picked (`all` | `some` | `none`) and their ids.
  /// `query` keeps the rows whose label, path or reason holds it.
  function spaceView(spots, picked, { now = Date.now(), query = "" } = {}) {
    const q = query.trim().toLowerCase();
    const shown = q ? spots.filter((x) => [x.label, x.path, x.reason].some((t) => String(t || "").toLowerCase().includes(q))) : spots;
    const base = spaceModel(shown, picked);
    const top = Math.max(1, ...spots.map((x) => x.bytes || 0));
    const sections = base.sections.map((sec) => {
      const ids = sec.items.filter((x) => x.removable).map((x) => x.id);
      const on = ids.filter((id) => picked.has(id)).length;
      const kind = spots.filter((x) => x.kind === sec.kind && x.removable);
      return {
        ...sec,
        ids,
        pick: !ids.length || !on ? "none" : on === ids.length ? "all" : "some",
        total: spaceAmount(kind),
        items: sec.items.map((x) => ({
          ...x,
          share: Math.round(((x.bytes || 0) / top) * 1000) / 10,
          stale: isStale(x, now),
          age: x.touched != null ? `${x.kind === "build" ? "built" : "used"} ${words().agoWords(x.touched, now)}` : "",
        })),
      };
    });
    const empty = base.empty && q ? `Nothing matches “${query.trim()}”.` : base.empty;
    return { ...spaceModel(spots, picked), sections, empty, hidden: spots.length - shown.length };
  }

  /// One-click picks over the tickable spots, each with what it frees and
  /// whether it is fully picked already: everything, the stale ones, the
  /// biggest few, and each kind of build folder found in several
  /// repositories. A pick that would pick the same as an earlier one is left
  /// out.
  function spaceQuickPicks(spots, picked, now = Date.now()) {
    const free = spots.filter((x) => x.removable && (x.bytes || 0) > 0);
    const out = [];
    const seen = new Set();
    const add = (key, label, xs, hint) => {
      const ids = xs.map((x) => x.id);
      const sig = [...ids].sort().join("\n");
      if (!ids.length || seen.has(sig)) return;
      seen.add(sig);
      out.push({ key, label, hint, ids, amount: spaceAmount(xs), on: ids.every((id) => picked.has(id)) });
    };
    add("all", "Everything safe", free, "Every spot clash may free");
    add("stale", `Untouched ${STALE_DAYS}+ days`, free.filter((x) => isStale(x, now)), "Projects and caches nothing wrote to for a month");
    add("biggest", "The 5 biggest", [...free].sort((a, b) => (b.bytes || 0) - (a.bytes || 0)).slice(0, 5), "Where most of the space is");
    const folders = new Map();
    for (const x of free.filter((x) => x.kind === "build")) folders.set(folderOf(x), [...(folders.get(folderOf(x)) || []), x]);
    [...folders]
      .filter(([, xs]) => xs.length > 1)
      .sort((a, b) => most(b[1]) - most(a[1]))
      .forEach(([name, xs]) => add(`dir:${name}`, `Every ${name} (${xs.length})`, xs, `${name} in ${xs.length} repositories`));
    return out;
  }

  /// `ids` added to the pick, or taken out when all of them are in it.
  function spaceToggle(picked, ids) {
    const next = new Set(picked);
    const all = ids.length && ids.every((id) => next.has(id));
    for (const id of ids) all ? next.delete(id) : next.add(id);
    return next;
  }

  /// A shift-click: every id of `order` between `from` and `to` (inclusive),
  /// set to `on`.
  function spaceRange(picked, order, from, to, on) {
    const [a, b] = [order.indexOf(from), order.indexOf(to)].sort((x, y) => x - y);
    if (a < 0) return new Set(picked);
    const next = new Set(picked);
    for (const id of order.slice(a, b + 1)) on ? next.add(id) : next.delete(id);
    return next;
  }

  /// The disk the workspace is on as a bar: what is used by everything else,
  /// what clash can free per kind (and how much of it is picked), what is
  /// free; and the free space once the pick is freed. Null without a volume.
  function spaceVolume(volume, spots, picked) {
    if (!volume || !volume.total) return null;
    const { total, free } = volume;
    const used = Math.max(0, total - free);
    const pct = (b) => Math.round((b / total) * 1000) / 10;
    let room = used;
    const segments = SECTIONS.map((s) => {
      const xs = spots.filter((x) => x.kind === s.kind && x.removable);
      const bytes = Math.min(room, most(xs));
      room -= bytes;
      const on = Math.min(bytes, most(xs.filter((x) => picked.has(x.id))));
      return { kind: s.kind, title: s.title, pct: pct(bytes), pickedPct: pct(on), size: resSize(bytes) };
    }).filter((s) => s.pct > 0);
    const chosen = spots.filter((x) => x.removable && picked.has(x.id));
    const sure = chosen.filter((x) => !x.upTo).reduce((n, x) => n + (x.bytes || 0), 0);
    const freePct = pct(free);
    return {
      line: `${resSize(used)} used of ${resSize(total)}`,
      free: resSize(free),
      freePct,
      otherPct: pct(room),
      segments,
      tone: freePct < 10 ? "hot" : freePct < 20 ? "busy" : "",
      after: chosen.length ? resSize(free + (sure || most(chosen))) : null,
      gain: chosen.length ? spaceAmount(chosen) : null,
      afterPct: chosen.length ? pct(free + (sure || most(chosen))) : null,
    };
  }

  /// What clash can free as one bar, by kind: each kind's share of it and
  /// how much of that kind is picked.
  function spaceBreakdown(spots, picked) {
    const free = spots.filter((x) => x.removable);
    const all = most(free);
    if (!all) return [];
    const pct = (b) => Math.round((b / all) * 1000) / 10;
    return SECTIONS.map((s) => {
      const xs = free.filter((x) => x.kind === s.kind);
      return { kind: s.kind, title: s.title, pct: pct(most(xs)), pickedPct: pct(most(xs.filter((x) => picked.has(x.id)))), size: resSize(most(xs)) };
    }).filter((s) => s.pct > 0);
  }

  /// At most three sentences on where the space is, for the top of the list.
  function spaceInsights(spots, now = Date.now()) {
    const free = spots.filter((x) => x.removable && (x.bytes || 0) > 0);
    const all = most(free);
    if (!all) return [];
    const out = [];
    const stale = free.filter((x) => isStale(x, now));
    if (stale.length) out.push(`${stale.length} ${stale.length === 1 ? "spot" : "spots"} nothing touched in ${STALE_DAYS}+ days hold ${resSize(most(stale))}: projects you are not working on.`);
    const top = [...free].sort((a, b) => (b.bytes || 0) - (a.bytes || 0)).slice(0, 3);
    const share = Math.round((most(top) / all) * 100);
    if (free.length > 4 && share >= 50) out.push(`The ${top.length} biggest — ${top.map((x) => x.label).join(", ")} — are ${share}% of what can be freed.`);
    const dirs = new Map();
    for (const x of free.filter((x) => x.kind === "build")) dirs.set(folderOf(x), (dirs.get(folderOf(x)) || 0) + (x.bytes || 0));
    const [dir, bytes] = [...dirs].sort((a, b) => b[1] - a[1])[0] || [];
    if (dir && bytes / all >= 0.3 && dirs.size > 1) out.push(`${dir} folders alone are ${resSize(bytes)}.`);
    return out.slice(0, 3);
  }

  /// Time the scan has been running, its pauses left out.
  function scanElapsedMs({ started = 0, pausedMs = 0, pausedAt = 0 } = {}, now = Date.now()) {
    if (!started) return 0;
    return Math.max(0, now - started - pausedMs - (pausedAt ? now - pausedAt : 0));
  }

  /// The picked ids split by who frees them: worktree paths for
  /// `worktree_cleanup_run`, the rest for `disk_space_run`.
  function spaceSplit(ids) {
    return {
      worktrees: ids.filter((i) => i.startsWith(WT)).map((i) => i.slice(WT.length)),
      spots: ids.filter((i) => !i.startsWith(WT)),
    };
  }

  /// What a run reports: one toast, and the failures spelled out (null when
  /// none). `wt` is `worktree_cleanup_run`'s answer, `out` `disk_space_run`'s.
  function spaceReport(wt, out, spots) {
    const byId = new Map(spots.map((s) => [s.id, s]));
    const wtFreed = (wt ? wt.removed : []).map((p) => byId.get(WT + p)?.bytes || 0);
    const freed = [...wtFreed, ...(out ? out.freed : []).map(([, b]) => b || 0)].reduce((n, b) => n + b, 0);
    const done = (wt ? wt.removed.length : 0) + (out ? out.freed.length : 0);
    const failed = [
      ...(wt ? wt.failed.map(([p, e]) => [byId.get(WT + p)?.label || p, e]) : []),
      ...(wt ? wt.kept.map(([p, why]) => [byId.get(WT + p)?.label || p, why || "changed since the scan, kept"]) : []),
      ...(out ? out.failed.map(([id, e]) => [byId.get(id)?.label || id, e]) : []),
    ];
    const bits = [`Freed ${resSize(freed) || "0 KB"} from ${done} ${done === 1 ? "place" : "places"}`];
    if (failed.length) bits.push(`${failed.length} not freed`);
    return {
      toast: bits.join(" · "),
      failures: failed.length ? "Some could not be freed:\n\n" + failed.map(([l, e]) => `${l}: ${e}`).join("\n") : null,
    };
  }

  /// The scan's stages in the order the backend runs them
  /// (`infrastructure::disk_space::ScanStep`), then the worktree check,
  /// which runs beside them.
  const SCAN_STAGES = [
    { key: "repos", label: "Repositories in your workspace", unit: "repositories" },
    { key: "builds", label: "Build folders", unit: "folders" },
    { key: "caches", label: "Package caches", unit: "caches" },
    { key: "docker", label: "Docker leftovers", unit: "" },
  ];

  /// What the Disk space tab shows while it measures: one row per stage
  /// (`done`, `running` or `waiting`, with a detail and a percentage when the
  /// size is known), the worktree check, and the time spent. `steps` is the
  /// latest `disk-scan` event per stage; `worktrees` is true once that check
  /// answered; `paused` names the scan paused.
  function scanProgress(steps, { worktrees = false, elapsedMs = 0, paused = false } = {}) {
    const at = SCAN_STAGES.reduce((n, s, i) => (steps[s.key] ? i : n), 0);
    const rows = SCAN_STAGES.map((s, i) => {
      const st = steps[s.key];
      const finished = i < at || (st && st.total > 0 && st.done >= st.total && s.key === "docker");
      if (finished) {
        const n = st && st.total;
        return { key: s.key, label: s.label, state: "done", detail: n && s.unit ? `${n} ${s.unit}` : "done", pct: 100 };
      }
      if (i > at) return { key: s.key, label: s.label, state: "waiting", detail: "", pct: null };
      let detail;
      if (!st) detail = "starting…";
      else if (s.key === "docker") detail = "asking Docker…";
      else if (!st.total) detail = st.label ? `finding ${st.label}…` : "starting…";
      else detail = `${Math.min(st.done, st.total)} of ${st.total} ${s.unit}${st.label ? ` · ${st.label}` : ""}`;
      const pct = st && s.key !== "docker" && st.total > 0 ? Math.min(100, Math.round((st.done / st.total) * 100)) : null;
      return { key: s.key, label: s.label, state: "running", detail, pct };
    });
    rows.push({
      key: "worktrees",
      label: "Worktrees",
      state: worktrees ? "done" : "running",
      detail: worktrees ? "done" : "asking git…",
      pct: worktrees ? 100 : null,
    });
    const secs = Math.floor(elapsedMs / 1000);
    return {
      rows,
      paused,
      title: paused ? "Paused" : "Measuring what can be freed…",
      elapsed: secs < 60 ? `${secs} s` : `${Math.floor(secs / 60)} min ${secs % 60} s`,
    };
  }

  /// A free run of `spots`, one place at a time so the tab can say where it
  /// is: each item `waiting` → `running` → `done` | `failed` | `kept`.
  function freeJob(spots, now = Date.now()) {
    return {
      started: now,
      stopping: false,
      items: spots.map((s) => ({ id: s.id, label: s.label, bytes: s.bytes || 0, state: "waiting", freed: 0, note: "" })),
    };
  }

  /// `item`'s line in `worktree_cleanup_run`'s answer (`wt`, worktree items)
  /// or `disk_space_run`'s (`out`), folded onto it; an answer that does not
  /// name it leaves it failed rather than freed.
  function freeSettle(item, wt, out) {
    const wtPath = item.id.startsWith(WT) ? item.id.slice(WT.length) : null;
    const key = wtPath ?? item.id;
    const pair = (xs) => (xs || []).find(([k]) => k === key);
    const failed = pair(wtPath ? wt && wt.failed : out && out.failed);
    const kept = wtPath && pair(wt && wt.kept);
    const freed = wtPath ? wt && wt.removed.includes(wtPath) : pair(out && out.freed);
    if (failed) Object.assign(item, { state: "failed", note: failed[1] });
    else if (kept) Object.assign(item, { state: "kept", note: kept[1] || "changed since the scan, kept" });
    // An unmeasurable clean (`null`) frees an unknown amount: 0, as the toast counts it.
    else if (freed) Object.assign(item, { state: "done", freed: wtPath ? item.bytes : freed[1] || 0 });
    else Object.assign(item, { state: "failed", note: "no answer for it" });
    return item;
  }

  /// What the Disk space tab shows while it frees: the amount, how far it
  /// is (by bytes, so one big folder is not one step of ten), the time spent
  /// and a row per place.
  function freeProgress(job, now = Date.now()) {
    const total = job.items.reduce((n, i) => n + i.bytes, 0);
    const over = job.items.filter((i) => i.state !== "waiting" && i.state !== "running");
    const doneBytes = over.reduce((n, i) => n + i.bytes, 0);
    const freed = job.items.reduce((n, i) => n + (i.freed || 0), 0);
    const secs = Math.floor(Math.max(0, now - job.started) / 1000);
    const rows = job.items.map((i) => ({
      id: i.id,
      label: i.label,
      state: i.state === "waiting" || i.state === "running" ? i.state : i.state === "done" ? "done" : "failed",
      detail:
        i.state === "running" ? (i.bytes ? `deleting ${resSize(i.bytes)}…` : "deleting…")
        : i.state === "done" ? (i.freed ? `freed ${resSize(i.freed)}` : "done")
        : i.state === "waiting" ? (job.stopping ? "skipped" : i.bytes ? resSize(i.bytes) : "")
        : i.note,
    }));
    return {
      title: job.stopping ? "Stopping after this one…" : `Freeing ${resSize(total) || "space"}…`,
      count: `${over.length} of ${job.items.length}`,
      freed: freed ? `${resSize(freed)} freed so far` : "",
      pct: total ? Math.min(100, Math.round((doneBytes / total) * 100)) : Math.round((over.length / Math.max(1, job.items.length)) * 100),
      elapsed: secs < 60 ? `${secs} s` : `${Math.floor(secs / 60)} min ${secs % 60} s`,
      rows,
    };
  }

  const api = {
    SCAN_STAGES,
    freeJob,
    freeSettle,
    freeProgress,
    scanProgress,
    resSize,
    resCpu,
    RES_HISTORY,
    resPulse,
    resRecord,
    sparkPath,
    resRowOf,
    sessionResView,
    sessionCounts,
    resourcesBar,
    resourcesTree,
    resourceRowActions,
    resourceRowLine,
    worktreeSpots,
    spaceModel,
    spaceView,
    spaceQuickPicks,
    spaceToggle,
    spaceRange,
    spaceVolume,
    spaceBreakdown,
    spaceInsights,
    scanElapsedMs,
    STALE_DAYS,
    spaceSplit,
    spaceReport,
  };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
