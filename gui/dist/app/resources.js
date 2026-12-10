// ── Resources ───────────────────────────────────────────────────
// The Resources dialog (topbar, Settings → Tools): memory and CPU per
// terminal with every process it runs, and the disk space clash can free.
// Model in resources.js; what may be stopped or freed is the backend's call.
// `docs/gui.md` → *Resources and disk space*.

const RES_POLL_MS = 3000;
/// The open dialog's state, or null.
let resOpen = null;

/// The one sampler behind every resources view — the topbar pulse, the
/// dialog's Memory tab and the Inspector's card — so they all read the same
/// snapshot: `snap`, its history (resources.js resRecord), the last error.
const resLive = { snap: null, hist: null, error: null, timer: null, busy: false, subs: new Set() };

/// Call `fn(resLive)` after every sample, sampling now; returns the unwatch.
function resWatch(fn) {
  resLive.subs.add(fn);
  if (resLive.snap) fn(resLive);
  resSample();
  return () => resLive.subs.delete(fn);
}

/// Take a sample now, then every RES_POLL_MS while anything watches; a
/// hidden window skips its turn.
async function resSample() {
  clearTimeout(resLive.timer);
  if (!resLive.subs.size) return;
  if (resLive.busy) return;
  if (!document.hidden) {
    resLive.busy = true;
    try {
      const snap = await invoke("resources_snapshot");
      resLive.snap = snap;
      resLive.hist = resRecord(resLive.hist, snap, Date.now());
      resLive.error = null;
    } catch (e) {
      resLive.error = String(e);
    }
    resLive.busy = false;
    for (const fn of [...resLive.subs]) {
      try {
        fn(resLive);
      } catch (e) {
        dlog(`resources view: ${e}`);
      }
    }
  }
  clearTimeout(resLive.timer);
  if (resLive.subs.size) resLive.timer = setTimeout(resSample, RES_POLL_MS);
}

/// A ring gauge, `pct` full, `label` inside and `sub` under it.
function resRingHtml(pct, label, sub, cls) {
  const r = 27;
  const c = 2 * Math.PI * r;
  const off = c * (1 - Math.max(0, Math.min(100, pct)) / 100);
  return (
    `<div class="res-ring ${cls}"><svg viewBox="0 0 64 64" aria-hidden="true">` +
    `<circle class="track" cx="32" cy="32" r="${r}"/>` +
    `<circle class="fill" cx="32" cy="32" r="${r}" stroke-dasharray="${c.toFixed(2)}" stroke-dashoffset="${off.toFixed(2)}"/>` +
    `</svg><b>${escapeHtml(label)}</b>${sub ? `<span>${escapeHtml(sub)}</span>` : ""}</div>`
  );
}

/// A sparkline of `values`, an area under a line; `max` pins its scale.
function resSparkHtml(values, { w = 120, h = 28, max = 0, cls = "" } = {}) {
  const line = sparkPath(values, w, h, max);
  if (!line) return `<svg class="res-spark ${cls} empty" viewBox="0 0 ${w} ${h}" preserveAspectRatio="none" aria-hidden="true"><path class="line" d="M0,${h - 1} L${w},${h - 1}"/></svg>`;
  return (
    `<svg class="res-spark ${cls}" viewBox="0 0 ${w} ${h}" preserveAspectRatio="none" aria-hidden="true">` +
    `<path class="area" d="${sparkPath(values, w, h, max, true)}"/><path class="line" d="${line}"/></svg>`
  );
}

/// The Inspector's Resources card: what the shown session's terminal holds
/// now — CPU and memory gauges, their last two minutes, its heaviest
/// processes. Hidden while clash runs nothing for it (stashed, finished).
function paintDetailsResources() {
  const box = $("d-res");
  if (!box) return;
  const v = resLive.snap ? sessionResView(resLive.snap, resLive.hist, state.detailsFor) : null;
  box.classList.toggle("hidden", !v);
  if (!v) return;
  const gauge = (ring, of, spark) => `<div class="res-card-g">${ring}<div class="res-card-gt"><span class="res-dim">${escapeHtml(of)}</span>${spark}</div></div>`;
  box.innerHTML =
    `<div class="res-card-head"><h4>Resources</h4><span class="res-live" title="Measured every ${RES_POLL_MS / 1000} s">live</span><span class="spacer"></span><span class="res-dim">${escapeHtml(v.count)}</span></div>` +
    `<div class="res-card-gauges">` +
    gauge(resRingHtml(v.cpuRing, v.cpuText, "CPU", "cpu"), v.cpuOf, resSparkHtml(v.cpuSeries, { w: 120, h: 24, max: 100, cls: "cpu" })) +
    gauge(resRingHtml(v.memRing, v.memText, "RAM", "mem"), v.memOf, resSparkHtml(v.memSeries, { w: 120, h: 24, cls: "mem" })) +
    `</div><div class="res-card-procs">` +
    v.procs
      .map(
        (p) =>
          `<div class="res-card-proc" title="pid ${p.pid}"><span class="n">${escapeHtml(p.name)}</span>` +
          `<span class="bar" style="--share:${p.share.toFixed(1)}%"></span><span class="v">${escapeHtml(p.size)}</span><span class="v dim">${escapeHtml(p.cpu)}</span></div>`
      )
      .join("") +
    `</div>`;
  const more = document.createElement("button");
  more.className = "act-btn small";
  more.textContent = "All resources…";
  more.title = "Memory and CPU of every terminal, and disk space";
  more.onclick = () => openResources("memory");
  box.appendChild(more);
}

/// The topbar's pulse: clash's CPU and memory, live, a click from the dialog.
function paintResPulse(live) {
  const btn = $("resources-btn");
  if (!btn || !live.snap) return;
  const p = resPulse(live.snap);
  const cpu = (live.hist ? live.hist.totals : []).map((t) => t.cpu);
  btn.className = `res-pulse ${p.tone}`;
  btn.title = `${p.title} — click for memory, CPU and disk space`;
  // Folded to its icon and the two figures, RAM first; their labels and
  // the spark open on hover (style.css).
  btn.innerHTML =
    `<span class="res-pulse-ic">${svgIcon("activity", 12)}</span>` +
    `<b class="res-pulse-fig">${escapeHtml(p.memShort)}</b>` +
    `<span class="res-pulse-more lab"><i>RAM</i></span>` +
    `<span class="res-pulse-more">${resSparkHtml(cpu, { w: 34, h: 14, max: 10, cls: "res-pulse-spark" })}</span>` +
    `<b class="res-pulse-fig">${escapeHtml(p.cpuText)}</b>` +
    `<span class="res-pulse-more lab"><i>CPU</i></span>`;
  paintResPulseScan();
}

/// Open the dialog on `tab` (`memory` or `disk`), or switch the open one.
function openResources(tab = "memory") {
  if (resOpen) return resShowTab(resOpen, tab);
  hideBrowserWebviews();
  const backdrop = document.createElement("div");
  backdrop.className = "dialog-backdrop";
  const box = document.createElement("div");
  box.className = "dialog-box res-dialog";
  const tabs = document.createElement("div");
  tabs.className = "res-tabs";
  const body = document.createElement("div");
  body.className = "res-body";
  const foot = document.createElement("div");
  foot.className = "modal-actions res-foot";
  const res = {
    tab: null,
    sort: "mem",
    folded: new Set(),
    expanded: new Set(),
    snap: null,
    error: null,
    timer: null,
    seq: 0,
    backdrop,
    tabs,
    body,
    foot,
  };
  for (const [id, label] of [["memory", "Memory and CPU"], ["disk", "Disk space"]]) {
    const b = document.createElement("button");
    b.className = "wf-subtab";
    b.dataset.tab = id;
    b.textContent = label;
    b.onclick = () => resShowTab(res, id);
    tabs.appendChild(b);
  }
  box.append(tabs, body, foot);
  backdrop.appendChild(box);
  document.body.appendChild(backdrop);
  wireBackdropDismiss(backdrop, () => resClose(res));
  res.onKey = (e) => {
    // Only when no other dialog sits above this one.
    if (e.key !== "Escape" || [...document.querySelectorAll(".dialog-backdrop")].pop() !== backdrop) return;
    e.stopPropagation();
    resClose(res);
  };
  document.addEventListener("keydown", res.onKey, true);
  resOpen = res;
  resShowTab(res, tab);
}

function resClose(res) {
  if (res.unwatch) res.unwatch();
  document.removeEventListener("keydown", res.onKey, true);
  res.backdrop.remove();
  if (resOpen === res) resOpen = null;
  fitAll();
}

function resShowTab(res, tab) {
  res.tab = tab;
  for (const b of res.tabs.children) b.classList.toggle("active", b.dataset.tab === tab);
  if (res.unwatch) res.unwatch();
  res.unwatch = null;
  res.body.scrollTop = 0;
  if (tab === "disk") {
    paintResDisk(res);
    // A scan still running is shown, not restarted; a failed one is tried again.
    if (!diskScan.scanning && (!diskScan.scan || diskScan.error)) resScanDisk();
  } else {
    paintResMemory(res);
    res.unwatch = resWatch(() => resOpen === res && res.tab === "memory" && paintResMemory(res));
  }
}

function resNote(text) {
  const p = document.createElement("p");
  p.className = "res-note";
  p.textContent = text;
  return p;
}

function resButton(label, onclick, cls = "") {
  const b = document.createElement("button");
  if (cls) b.className = cls;
  b.textContent = label;
  b.onclick = onclick;
  return b;
}

function paintResMemory(res) {
  const { body } = res;
  const top = body.scrollTop;
  body.replaceChildren();
  if (!resLive.snap) {
    body.appendChild(resNote(resLive.error ? `Could not read the processes: ${resLive.error}` : "Reading the processes…"));
  } else {
    body.append(resHeroEl(resLive), resMeterEl(resLive.snap), resTreeEl(res));
    if (resLive.error) body.appendChild(resNote(`Not refreshed: ${resLive.error}`));
  }
  body.scrollTop = top;
  res.foot.replaceChildren(resButton("Close", () => resClose(res)));
}

/// Two gauges — CPU of every core, memory of the machine's — and the last
/// two minutes of each, the machine's own load drawn behind clash's.
function resHeroEl(live) {
  const p = resPulse(live.snap);
  const totals = live.hist ? live.hist.totals : [];
  const hero = document.createElement("div");
  hero.className = `res-hero ${p.tone}`;
  const card = (ring, title, line, spark) =>
    `<div class="res-hero-card">${ring}<div class="res-hero-text"><span class="res-hero-title">${escapeHtml(title)}</span>` +
    `<span class="res-dim">${escapeHtml(line)}</span>${spark}</div></div>`;
  hero.innerHTML =
    card(
      resRingHtml(p.cpuPct, p.cpuText, "CPU", "cpu"),
      "Processor",
      `${p.cores ? `of ${p.cores} cores` : "of the machine"} · the machine at ${Math.round(p.machinePct)}%`,
      `<div class="res-spark-stack">${resSparkHtml(totals.map((t) => t.machine), { w: 220, h: 34, max: 100, cls: "machine" })}${resSparkHtml(totals.map((t) => t.cpu), { w: 220, h: 34, max: 100, cls: "cpu" })}</div>`
    ) +
    card(
      resRingHtml(p.memPct, p.memText, "RAM", "mem"),
      "Memory",
      live.snap.totalBytes ? `${Math.round(p.memPct)}% of ${resSize(live.snap.totalBytes)}` : "of the machine",
      resSparkHtml(totals.map((t) => t.mem), { w: 220, h: 34, max: live.snap.totalBytes || 0, cls: "mem" })
    );
  return hero;
}

/// The memory bar and its legend.
function resMeterEl(snap) {
  const bar = resourcesBar(snap);
  const wrap = document.createElement("div");
  wrap.className = "res-mem";
  const head = document.createElement("div");
  head.className = "res-mem-head";
  head.innerHTML = `<span>Where the memory goes</span><span class="res-dim">${escapeHtml(bar.used)}</span>`;
  const legend = document.createElement("div");
  legend.className = "res-legend";
  const meter = document.createElement("div");
  meter.className = "res-meter";
  for (const p of bar.parts) {
    const key = document.createElement("span");
    key.className = "res-key";
    key.innerHTML = `<i class="res-dot res-${p.key}"></i>${escapeHtml(p.label)} <b>${escapeHtml(p.size || "0 KB")}</b>`;
    legend.appendChild(key);
    const seg = document.createElement("span");
    seg.className = `res-seg res-${p.key}`;
    seg.style.width = `${p.pct}%`;
    meter.appendChild(seg);
  }
  wrap.append(head, legend, meter);
  return wrap;
}

/// The header with the two sort buttons, then one block per project.
function resTreeEl(res) {
  const table = document.createElement("div");
  table.className = "res-table";
  const head = document.createElement("div");
  head.className = "res-line res-colhead";
  const name = document.createElement("span");
  name.className = "res-name";
  name.textContent = "Name";
  const trend = document.createElement("span");
  trend.className = "res-trend";
  trend.textContent = "Last 2 min";
  head.append(name, trend);
  for (const [key, label] of [["cpu", "CPU"], ["mem", "Memory"]]) {
    const b = resButton(res.sort === key ? `↓ ${label}` : label, () => {
      res.sort = key;
      paintResMemory(res);
    }, `res-sort${res.sort === key ? " on" : ""}`);
    b.title = `Sort by ${label.toLowerCase()}`;
    head.appendChild(b);
  }
  table.appendChild(head);
  const groups = resourcesTree(resLive.snap, res.sort);
  res.peak = Math.max(1, ...groups.flatMap((g) => g.rows.map((r) => r.bytes)));
  if (!groups.length) table.appendChild(resNote("No terminal is running in this clash."));
  for (const g of groups) table.appendChild(resGroupEl(res, g));
  return table;
}

function resGroupEl(res, g) {
  const box = document.createElement("div");
  box.className = "res-group";
  const folded = res.folded.has(g.label);
  const line = document.createElement("div");
  line.className = "res-line res-group-line";
  const caret = resButton(folded ? "▸" : "▾", () => {
    if (folded) res.folded.delete(g.label);
    else res.folded.add(g.label);
    paintResMemory(res);
  }, "res-caret");
  caret.title = folded ? "Show its terminals" : "Hide its terminals";
  const name = document.createElement("span");
  name.className = "res-name";
  name.textContent = g.label;
  line.append(caret, name, resTrendEl(null), resNum(resCpu(g.cpu)), resNum(resSize(g.bytes)));
  box.appendChild(line);
  if (!folded) for (const r of g.rows) box.appendChild(resRowEl(res, r));
  return box;
}

function resNum(text) {
  const n = document.createElement("span");
  n.className = "res-num";
  n.textContent = text;
  return n;
}

function resRowEl(res, r) {
  const box = document.createElement("div");
  box.className = "res-row";
  const open = res.expanded.has(r.id);
  const line = document.createElement("div");
  line.className = "res-line res-row-line";
  const caret = resButton(open ? "▾" : "▸", () => {
    if (open) res.expanded.delete(r.id);
    else res.expanded.add(r.id);
    paintResMemory(res);
  }, "res-caret");
  caret.title = open ? "Hide its processes" : "Show its processes";
  caret.disabled = !r.procs.length;
  const name = document.createElement("span");
  name.className = "res-name";
  const session = state.sessions.find((s) => s.id === r.id);
  const ring = r.dead ? "stashed" : session ? statusInfo(session).cls : "running";
  const sub = resourceRowLine(r);
  name.innerHTML =
    `<span class="status-ring ${ring}"></span>` +
    `<span class="res-label">${escapeHtml(r.name)}</span>` +
    (sub ? `<span class="res-dim">${escapeHtml(sub)}</span>` : "");
  const acts = document.createElement("span");
  acts.className = "res-acts";
  for (const a of resourceRowActions(r, state.open.has(r.id))) {
    const b = resButton(a.label, () => busyButton(b, () => resRowAct(res, r, a.act)), "act-btn res-act");
    b.title = a.title;
    acts.appendChild(b);
  }
  const mem = resNum(r.dead ? "" : resSize(r.bytes));
  mem.classList.add("res-bar");
  mem.style.setProperty("--share", `${r.dead ? 0 : Math.round((r.bytes / (res.peak || 1)) * 100)}%`);
  line.append(caret, name, acts, resTrendEl(r.dead ? null : (resLive.hist && resLive.hist.rows[r.id]) || []), resNum(r.dead ? "" : resCpu(r.cpu)), mem);
  box.appendChild(line);
  if (open) {
    for (const p of r.procs) box.appendChild(resProcEl(res, p));
    if (r.more) {
      const more = resNote(`… and ${r.more} more`);
      more.classList.add("res-more");
      box.appendChild(more);
    }
  }
  return box;
}

function resProcEl(res, p) {
  const line = document.createElement("div");
  line.className = "res-line res-proc-line";
  const name = document.createElement("span");
  name.className = "res-name";
  name.innerHTML = `<span class="res-label">${escapeHtml(p.name)}</span><span class="res-dim">pid ${p.pid}${p.root ? " · the session" : ""}</span>`;
  const acts = document.createElement("span");
  acts.className = "res-acts";
  if (!p.root) {
    const b = resButton("Stop", () => busyButton(b, () => resStopProcess(res, p)), "act-btn res-act");
    b.title = "Stop this process (SIGTERM); the session keeps running";
    acts.appendChild(b);
  }
  line.append(name, acts, resNum(resCpu(p.cpu)), resNum(resSize(p.bytes)));
  return line;
}

/// A row's CPU over the last samples; `null` leaves the column blank.
function resTrendEl(series) {
  const el = document.createElement("span");
  el.className = "res-trend";
  if (series) el.innerHTML = resSparkHtml(series.map((x) => x.cpu), { w: 64, h: 18, max: 25, cls: "cpu" });
  return el;
}

async function resRowAct(res, r, act) {
  if (act === "open") {
    resClose(res);
    return openSession(r.id);
  }
  if (act === "stash") await stashSessionById(r.id);
  else if (act === "reload") await reloadSessionInteractive(state.sessions.find((s) => s.id === r.id));
  else if (act === "close") {
    const what = r.agent ? `session "${r.name}"` : `terminal "${r.name}"`;
    if (!(await uiConfirm(`Close ${what}? Everything it runs stops.`, "Close"))) return;
    await invoke("kill_session", { sessionId: r.id }).catch((e) => uiAlert(`Not closed: ${e}`));
    dropTerminal(r.id);
    refreshSessions();
  }
  resSample();
}

async function resStopProcess(res, p) {
  if (!(await uiConfirm(`Stop ${p.name} (pid ${p.pid})? It gets SIGTERM; the session it runs in keeps going.`, "Stop"))) return;
  try {
    await invoke("resources_stop_process", { pid: p.pid });
    flashToast(`Stopped ${p.name}`);
  } catch (e) {
    uiAlert(`Not stopped: ${e}`);
  }
  resSample();
}

/// The disk scan, kept apart from the dialog: it runs on when the dialog is
/// closed or sent to the background, can be paused and stopped, and
/// reopening shows its progress or its result. `docs/gui.md` → *Resources
/// and disk space*.
const diskScan = {
  token: 0,
  scanning: false,
  paused: false,
  pausedMs: 0,
  pausedAt: 0,
  stopped: false,
  scan: null,
  volume: null,
  error: null,
  steps: {},
  worktrees: false,
  started: 0,
  finished: 0,
  clock: null,
  // The free run in flight (`freeJob`), with its own one-second clock.
  free: null,
  freeClock: null,
  picked: new Set(),
  query: "",
  // The last row ticked by hand, where a shift-click range starts.
  anchor: null,
};

/// Repaint the Disk space tab, when it is the one on screen.
function resDiskRepaint() {
  if (resOpen && resOpen.tab === "disk") paintResDisk(resOpen);
}

/// The scan's state moved: the tab and the topbar's scan badge follow.
function resDiskChanged() {
  resDiskRepaint();
  paintResPulseScan();
}

listen("disk-scan", (event) => {
  const p = event.payload;
  if (!diskScan.scanning || diskScan.token !== p.token) return;
  diskScan.steps[p.stage] = p;
  resDiskRepaint();
}).catch((e) => console.error("disk-scan listen failed:", e));

/// Measure what can be freed: the disk scan and the worktree preview, each
/// step shown as it happens (`scanProgress`). One scan at a time.
async function resScanDisk() {
  if (diskScan.scanning) return resDiskRepaint();
  const token = ++diskScan.token;
  Object.assign(diskScan, {
    scanning: true,
    paused: false,
    pausedMs: 0,
    pausedAt: 0,
    stopped: false,
    error: null,
    steps: {},
    worktrees: false,
    started: Date.now(),
  });
  // The elapsed time moves even while a step takes long.
  diskScan.clock = setInterval(() => diskScan.paused || resDiskRepaint(), 1000);
  resDiskChanged();
  try {
    const [scan, wt] = await Promise.all([
      invoke("disk_space_scan", { root: null, token }),
      invoke("worktree_cleanup_preview", { root: null })
        .catch(() => null)
        .then((wt) => {
          if (diskScan.token === token) diskScan.worktrees = true;
          resDiskRepaint();
          return wt;
        }),
    ]);
    diskScan.scan = { root: scan.root, spots: [...worktreeSpots(wt), ...scan.spots] };
    diskScan.volume = scan.volume || null;
    diskScan.finished = Date.now();
    diskScan.picked = new Set([...diskScan.picked].filter((id) => diskScan.scan.spots.some((s) => s.id === id && s.removable)));
  } catch (e) {
    if (String(e) === "stopped") diskScan.stopped = true;
    else diskScan.error = String(e);
  }
  clearInterval(diskScan.clock);
  Object.assign(diskScan, { clock: null, scanning: false, paused: false, pausedAt: 0 });
  paintResPulseScan();
  if (resOpen && resOpen.tab === "disk") return paintResDisk(resOpen);
  if (diskScan.stopped) return;
  // Finished with the tab closed: say so, since nothing else shows it.
  flashToast(diskScan.error
    ? "Disk space: could not measure. Open Resources → Disk space for why."
    : `Disk space measured: ${spaceModel(diskScan.scan.spots, new Set()).available} can be freed.`);
}

/// Pause, resume or stop the scan in flight (`disk_space_scan_control`).
async function resScanControl(action) {
  if (!diskScan.scanning) return;
  if (action === "pause" && !diskScan.paused) Object.assign(diskScan, { paused: true, pausedAt: Date.now() });
  if (action === "resume" && diskScan.paused) {
    diskScan.pausedMs += Date.now() - diskScan.pausedAt;
    Object.assign(diskScan, { paused: false, pausedAt: 0 });
  }
  resDiskChanged();
  try {
    await invoke("disk_space_scan_control", { token: diskScan.token, action });
  } catch (e) {
    flashToast(`Disk scan: ${e}`);
  }
}

/// Close the dialog and leave the scan running; it says when it is done.
function resScanBackground() {
  if (resOpen) resClose(resOpen);
  flashToast("The disk scan goes on in the background — the ◷ on the topbar shows it.");
}

/// The topbar pulse's badge while a scan runs with the tab closed: a click
/// on it opens the Disk space tab.
function paintResPulseScan() {
  const btn = $("resources-btn");
  if (!btn) return;
  btn.querySelector(".res-pulse-scan")?.remove();
  if (!diskScan.scanning && !diskScan.free) return;
  const b = document.createElement("span");
  if (diskScan.free) {
    b.className = "res-pulse-scan";
    b.title = "Freeing disk space — click to see it";
    b.innerHTML = `<span class="res-spin small" aria-hidden="true"></span><i>free</i>`;
    return btn.appendChild(b);
  }
  b.className = `res-pulse-scan${diskScan.paused ? " paused" : ""}`;
  b.title = diskScan.paused ? "Disk scan paused — click to see it" : "Measuring disk space — click to see it";
  b.innerHTML = diskScan.paused ? `${svgIcon("pause", 10)}<i>disk</i>` : `<span class="res-spin small" aria-hidden="true"></span><i>disk</i>`;
  btn.appendChild(b);
}

function resIconButton(icon, label, onclick, cls = "") {
  const b = resButton("", onclick, cls);
  b.innerHTML = `${icon}<span>${escapeHtml(label)}</span>`;
  return b;
}

/// The scan's progress: a spinner and the time spent, then one row per stage.
function resScanProgressEl() {
  const p = scanProgress(diskScan.steps, {
    worktrees: diskScan.worktrees,
    elapsedMs: scanElapsedMs(diskScan),
    paused: diskScan.paused,
  });
  const box = document.createElement("div");
  box.className = `res-scan${p.paused ? " paused" : ""}`;
  const head = document.createElement("div");
  head.className = "res-scan-head";
  head.innerHTML =
    (p.paused ? `<span class="res-scan-paused">${svgIcon("pause", 13)}</span>` : `<span class="res-spin" aria-hidden="true"></span>`) +
    `<b>${escapeHtml(p.title)}</b><span class="res-dim">${escapeHtml(p.elapsed)}</span>`;
  box.appendChild(head);
  for (const r of p.rows) {
    const row = document.createElement("div");
    row.className = `res-scan-row ${r.state}`;
    const mark = r.state === "done" ? "✓" : r.state === "running" ? "" : "·";
    row.innerHTML =
      `<span class="res-scan-mark">${mark}</span>` +
      `<span class="res-scan-label">${escapeHtml(r.label)}</span>` +
      `<span class="res-scan-detail">${escapeHtml(r.detail)}</span>`;
    if (r.state === "running") {
      const bar = document.createElement("div");
      bar.className = `res-scan-bar${r.pct === null ? " busy" : ""}`;
      const fill = document.createElement("span");
      if (r.pct !== null) fill.style.width = `${r.pct}%`;
      bar.appendChild(fill);
      row.appendChild(bar);
    }
    box.appendChild(row);
  }
  box.appendChild(resNote(p.paused
    ? "Paused: the folder being measured is frozen where it was. Resume to go on, or stop to keep the last list."
    : "Every repository in your workspace is read, so this can take a minute. Send it to the background and keep working: clash tells you when it is done."));
  return box;
}

/// The free run's progress: the amount, a bar by bytes, the time spent, then
/// one row per place, the one being deleted marked like a scan stage.
function resFreeProgressEl() {
  const p = freeProgress(diskScan.free);
  const box = document.createElement("div");
  box.className = "res-scan res-free";
  const head = document.createElement("div");
  head.className = "res-scan-head";
  head.innerHTML =
    `<span class="res-spin" aria-hidden="true"></span><b>${escapeHtml(p.title)}</b>` +
    `<span class="res-dim">${escapeHtml([p.count, p.freed, p.elapsed].filter(Boolean).join(" · "))}</span>`;
  const bar = document.createElement("div");
  bar.className = "res-scan-bar res-free-bar";
  const fill = document.createElement("span");
  fill.style.width = `${p.pct}%`;
  bar.appendChild(fill);
  box.append(head, bar);
  for (const r of p.rows) {
    const row = document.createElement("div");
    row.className = `res-scan-row ${r.state}`;
    const mark = r.state === "done" ? "✓" : r.state === "failed" ? "✕" : r.state === "running" ? "" : "·";
    row.innerHTML =
      `<span class="res-scan-mark">${mark}</span>` +
      `<span class="res-scan-label">${escapeHtml(r.label)}</span>` +
      `<span class="res-scan-detail" title="${escapeHtml(r.detail)}">${escapeHtml(r.detail)}</span>`;
    box.appendChild(row);
  }
  box.appendChild(resNote("Each place is checked again just before it is deleted, so anything a session started using since the scan is kept. Send this to the background and keep working: clash tells you when it is done."));
  return box;
}

/// The top of the list: what can be freed, the disk to scale (everything
/// else, what clash can free, what is free), what clash can free by kind
/// with the picked part solid, and the free space once the pick is freed.
function resDiskHeroEl(res, m) {
  const vol = spaceVolume(diskScan.volume, diskScan.scan.spots, diskScan.picked);
  const box = document.createElement("div");
  box.className = `res-vol ${vol ? vol.tone : ""}`;
  const top = document.createElement("div");
  top.className = "res-vol-top";
  top.innerHTML =
    `<div class="res-vol-big"><b>${escapeHtml(m.available)}</b><span>can be freed</span></div>` +
    `<span class="res-dim">${escapeHtml(diskScan.scan.root)} · measured ${escapeHtml(agoWords(diskScan.finished))}</span>`;
  top.appendChild(resButton("Measure again", () => resScanDisk(), "act-btn res-act"));
  box.appendChild(top);
  const bar = (label, aria, parts) => {
    const row = document.createElement("div");
    row.className = "res-vol-row";
    const name = document.createElement("span");
    name.className = "res-vol-name";
    name.textContent = label;
    const el = document.createElement("div");
    el.className = "res-vol-bar";
    el.setAttribute("role", "img");
    el.setAttribute("aria-label", aria);
    for (const [cls, pct, title, picked] of parts) {
      const s = document.createElement("span");
      s.className = cls;
      s.style.width = `${pct}%`;
      s.title = title;
      if (picked !== undefined) {
        const on = document.createElement("i");
        on.style.width = pct ? `${Math.min(100, (picked / pct) * 100)}%` : "0";
        s.appendChild(on);
      }
      el.appendChild(s);
    }
    row.append(name, el);
    return row;
  };
  if (vol) {
    box.appendChild(bar("This disk", `${vol.line}, ${vol.free} free`, [
      ["other", vol.otherPct, "Used by everything else"],
      ...vol.segments.map((g) => [`seg k-${g.kind}`, g.pct, `${g.title}: ${g.size} clash can free`, g.pickedPct]),
      ["free", vol.freePct, `${vol.free} free`],
    ]));
  }
  const kinds = spaceBreakdown(diskScan.scan.spots, diskScan.picked);
  if (kinds.length) {
    box.appendChild(bar("Can be freed", `What can be freed, by kind`, kinds.map((g) => [`seg k-${g.kind}`, g.pct, `${g.title}: ${g.size}`, g.pickedPct])));
  }
  const legend = document.createElement("div");
  legend.className = "res-vol-legend";
  legend.innerHTML =
    kinds.map((g) => `<span><i class="k-${g.kind}"></i>${escapeHtml(g.title)} <b>${escapeHtml(g.size)}</b></span>`).join("") +
    (vol ? `<span class="res-dim">${escapeHtml(vol.line)} · <b>${escapeHtml(vol.free)}</b> free</span>` : "");
  box.appendChild(legend);
  if (!vol) return box;
  const after = document.createElement("div");
  after.className = "res-vol-after";
  after.innerHTML = vol.after
    ? `Freeing the ${m.count} picked gives back <b>${escapeHtml(vol.gain)}</b>: <b>${escapeHtml(vol.after)}</b> free (${Math.round(vol.afterPct)}% of the disk, from ${Math.round(vol.freePct)}%).`
    : vol.tone === "hot"
      ? `Only ${Math.round(vol.freePct)}% of this disk is free. A pick below is a good place to start.`
      : "Tick what to free, or use a pick below: the bars show what goes.";
  box.appendChild(after);
  return box;
}

/// The one-click picks and the filter.
function resDiskToolsEl(res) {
  const box = document.createElement("div");
  box.className = "res-disk-tools";
  const search = Object.assign(document.createElement("input"), {
    type: "search",
    placeholder: "Filter by name or folder…",
    spellcheck: false,
    value: diskScan.query,
  });
  search.className = "res-disk-search";
  search.oninput = () => {
    diskScan.query = search.value;
    resDiskPaintList(res);
  };
  const picks = document.createElement("div");
  picks.className = "res-picks";
  box.append(search, picks);
  res.dPicks = picks;
  return box;
}

function resDiskPaintPicks(res) {
  const picks = res.dPicks;
  if (!picks) return;
  picks.replaceChildren();
  for (const q of spaceQuickPicks(diskScan.scan.spots, diskScan.picked)) {
    const b = resButton("", () => resDiskPick(res, spaceToggle(diskScan.picked, q.ids)), `res-pick${q.on ? " on" : ""}`);
    b.title = `${q.hint}. ${q.on ? "Click to untick them." : "Click to tick them."}`;
    b.innerHTML = `${q.on ? "✓ " : ""}${escapeHtml(q.label)} <span>${escapeHtml(q.amount)}</span>`;
    picks.appendChild(b);
  }
  if (diskScan.picked.size) picks.appendChild(resButton("Clear", () => resDiskPick(res, new Set()), "res-pick clear"));
}

/// The pick changed: everything that reads it repaints, the filter stays.
function resDiskPick(res, next) {
  diskScan.picked = next;
  resDiskPaintPicked(res);
}

function resDiskPaintPicked(res) {
  if (!res.dHero) return paintResDisk(res);
  const m = spaceModel(diskScan.scan.spots, diskScan.picked);
  const hero = resDiskHeroEl(res, m);
  res.dHero.replaceWith(hero);
  res.dHero = hero;
  resDiskPaintPicks(res);
  resDiskPaintList(res);
  resDiskPaintFoot(res, m);
}

function resDiskPaintList(res) {
  const list = res.dList;
  if (!list) return;
  const top = res.body.scrollTop;
  const v = spaceView(diskScan.scan.spots, diskScan.picked, { query: diskScan.query });
  list.replaceChildren();
  if (v.empty) list.appendChild(resNote(v.empty));
  const order = v.sections.flatMap((s) => s.ids);
  for (const sec of v.sections) list.appendChild(resSectionEl(res, sec, order));
  if (v.hidden && !v.empty) list.appendChild(resNote(`${v.hidden} more hidden by the filter.`));
  res.body.scrollTop = top;
}

function resDiskPaintFoot(res, m) {
  const { foot } = res;
  foot.replaceChildren(resAutomateButton(), resButton("Close", () => resClose(res)));
  const free = resButton(m.count ? `Free ${m.amount}` : "Free", () => busyButton(free, () => resFreeDisk()), "primary");
  free.disabled = !m.count || !!diskScan.free;
  foot.appendChild(free);
}

/// Freeing on a schedule: the keeper that does it, or the preset that makes one.
function resAutomateButton() {
  const k = (state.keeperViews || []).find((v) => v.keeper && v.keeper.mayClean);
  if (k) {
    // Named as the schedule it is, not the keeper's name: "Release disk
    // space" alone reads as the Free button.
    const b = resIconButton(svgIcon("clock", 13), `On a schedule: ${k.keeper.name}`, () => {
      if (resOpen) resClose(resOpen);
      openKeeperTab(k.keeper.id);
    }, "res-foot-left");
    b.title = `Opens the ${k.keeper.name} keeper, which frees disk space on its schedule. To free now, tick places and press Free.`;
    return b;
  }
  const b = resButton("Free this every week…", () => {
    if (!(state.keeperSettings && state.keeperSettings.enabled)) {
      flashToast("Turn keepers on first: the Release disk space keeper then does this on a schedule.");
      return openSettings("keepers.enabled");
    }
    if (resOpen) resClose(resOpen);
    newKeeperFromTemplate("disk");
  }, "res-foot-left");
  b.title = "A keeper that frees unused worktrees, stale build output and Docker leftovers on a schedule";
  return b;
}

function paintResDisk(res) {
  const { body, foot } = res;
  if (res.tab !== "disk") return;
  const top = body.scrollTop;
  res.dHero = res.dPicks = res.dList = null;
  body.replaceChildren();
  foot.replaceChildren();
  if (diskScan.free) {
    body.appendChild(resFreeProgressEl());
    const stop = resIconButton(svgIcon("square", 12), diskScan.free.stopping ? "Stopping…" : "Stop after this one", () => {
      diskScan.free.stopping = true;
      resDiskRepaint();
    });
    stop.disabled = diskScan.free.stopping;
    foot.append(
      resIconButton(svgIcon("clock", 13), "Run in background", () => resFreeBackground(), "res-foot-left"),
      stop,
      resButton("Close", () => resClose(res)),
    );
    body.scrollTop = top;
    return;
  }
  if (diskScan.scanning) {
    body.appendChild(resScanProgressEl());
    foot.append(
      resIconButton(svgIcon("clock", 13), "Run in background", () => resScanBackground(), "res-foot-left"),
      diskScan.paused
        ? resIconButton("▶", "Resume", () => resScanControl("resume"), "primary")
        : resIconButton(svgIcon("pause", 13), "Pause", () => resScanControl("pause")),
      resIconButton(svgIcon("square", 12), "Stop", () => resScanControl("stop")),
      resButton("Close", () => resClose(res)),
    );
    return;
  }
  foot.appendChild(resButton("Close", () => resClose(res)));
  if (diskScan.error) {
    const noWorkspace = diskScan.error.startsWith("no-workspace:");
    body.appendChild(resNote(noWorkspace ? diskScan.error.replace(/^no-workspace:\s*/, "") : `Could not measure: ${diskScan.error}`));
    foot.prepend(noWorkspace
      ? resButton("Choose the workspace folder…", () => resPickWorkspace(), "primary")
      : resButton("Try again", () => resScanDisk(), "primary"));
    return;
  }
  if (!diskScan.scan) {
    if (diskScan.stopped) {
      body.appendChild(resNote("The scan was stopped before it finished, so there is nothing to list yet."));
      foot.prepend(resButton("Measure again", () => resScanDisk(), "primary"));
    }
    return;
  }
  const m = spaceModel(diskScan.scan.spots, diskScan.picked);
  res.dHero = resDiskHeroEl(res, m);
  body.appendChild(res.dHero);
  if (diskScan.stopped) body.appendChild(resNote(`The last scan was stopped: this list is the one measured ${agoWords(diskScan.finished)}.`));
  const tips = spaceInsights(diskScan.scan.spots);
  if (tips.length) {
    const ul = document.createElement("ul");
    ul.className = "res-insights";
    for (const t of tips) ul.appendChild(Object.assign(document.createElement("li"), { textContent: t }));
    body.appendChild(ul);
  }
  body.appendChild(resDiskToolsEl(res));
  res.dList = document.createElement("div");
  body.appendChild(res.dList);
  resDiskPaintPicks(res);
  resDiskPaintList(res);
  resDiskPaintFoot(res, m);
  body.scrollTop = top;
}

/// One section: a tick box for all of its tickable rows, then the rows,
/// each with its share of the biggest spot and when it was last used. A
/// shift-click ticks or unticks every row between it and the last one ticked.
function resSectionEl(res, sec, order) {
  const box = document.createElement("div");
  box.className = `res-section k-${sec.kind}`;
  const head = document.createElement("label");
  head.className = "res-section-head";
  const all = document.createElement("input");
  all.type = "checkbox";
  all.checked = sec.pick === "all";
  all.indeterminate = sec.pick === "some";
  all.disabled = !sec.ids.length;
  all.title = sec.pick === "all" ? "Untick every row of this section" : "Tick every row of this section that can be freed";
  all.onchange = () => resDiskPick(res, spaceToggle(diskScan.picked, sec.ids));
  const title = document.createElement("span");
  title.className = "res-section-title";
  title.innerHTML =
    `<i class="k-${sec.kind}"></i><b>${escapeHtml(sec.title)}</b><span class="res-num">${escapeHtml(sec.total)}</span>` +
    `<span class="res-dim">${escapeHtml(sec.hint)}</span>`;
  head.append(all, title);
  const list = document.createElement("div");
  list.className = "dialog-list check-list res-list";
  for (const it of sec.items) {
    const row = document.createElement("label");
    row.className = `dialog-list-row${it.removable ? "" : " disabled"}${it.checked ? " picked" : ""}`;
    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.checked = it.checked;
    cb.disabled = !it.removable;
    cb.onclick = (e) => {
      const next = e.shiftKey && diskScan.anchor
        ? spaceRange(diskScan.picked, order, diskScan.anchor, it.id, cb.checked)
        : spaceToggle(diskScan.picked, [it.id]);
      diskScan.anchor = it.id;
      resDiskPick(res, next);
    };
    const text = document.createElement("div");
    text.className = "dialog-list-text";
    text.innerHTML =
      `<div class="dialog-list-label">${escapeHtml(it.label)}${it.stale ? ` <span class="res-stale" title="Nothing wrote here for a month">stale</span>` : ""}</div>` +
      `<div class="dialog-list-detail">${escapeHtml([it.reason, it.age].filter(Boolean).join(" · "))}</div>`;
    const size = document.createElement("span");
    size.className = "res-num res-bar";
    size.style.setProperty("--share", `${it.share}%`);
    size.textContent = it.size;
    row.append(cb, text, size);
    list.appendChild(row);
  }
  box.append(head, list);
  return box;
}

async function resFreeDisk() {
  if (diskScan.free) return resDiskRepaint();
  const ids = [...diskScan.picked];
  const spots = diskScan.scan.spots.filter((s) => ids.includes(s.id));
  if (!spots.length) return;
  const m = spaceModel(spots, new Set(ids));
  const names = spots.slice(0, 8).map((s) => s.label).join(", ") + (spots.length > 8 ? `, and ${spots.length - 8} more` : "");
  if (!(await uiConfirm(`Free ${m.amount}? This deletes ${names}. Build output and caches come back when next needed; a removed worktree does not.`, "Free"))) return;
  const job = freeJob(spots);
  diskScan.free = job;
  diskScan.freeClock = setInterval(resDiskRepaint, 1000);
  resDiskChanged();
  const wt = { removed: [], kept: [], failed: [] };
  const out = { freed: [], failed: [] };
  const merge = (into, from) => Object.keys(into).forEach((k) => into[k].push(...(from[k] || [])));
  // Worktrees go in one call (each call re-lists every worktree of the
  // workspace); everything else one place at a time, so its row can say so.
  const trees = job.items.filter((i) => spaceSplit([i.id]).worktrees.length);
  const batches = [...(trees.length ? [trees] : []), ...job.items.filter((i) => !trees.includes(i)).map((i) => [i])];
  for (const batch of batches) {
    if (job.stopping) break;
    for (const i of batch) i.state = "running";
    resDiskRepaint();
    const { worktrees, spots: rest } = spaceSplit(batch.map((i) => i.id));
    try {
      const w = worktrees.length ? await invoke("worktree_cleanup_run", { root: null, paths: worktrees }) : null;
      const o = rest.length ? await invoke("disk_space_run", { root: null, ids: rest }) : null;
      if (w) merge(wt, w);
      if (o) merge(out, o);
      for (const i of batch) freeSettle(i, w, o);
    } catch (e) {
      for (const i of batch) Object.assign(i, { state: "failed", note: `${e}` });
      out.failed.push(...rest.map((id) => [id, `${e}`]));
      wt.failed.push(...worktrees.map((p) => [p, `${e}`]));
    }
    resDiskRepaint();
  }
  clearInterval(diskScan.freeClock);
  diskScan.freeClock = null;
  diskScan.free = null;
  const report = spaceReport(wt, out, diskScan.scan.spots);
  const skipped = job.items.filter((i) => i.state === "waiting").length;
  flashToast(skipped ? `${report.toast} · stopped, ${skipped} left as they were` : report.toast);
  if (report.failures) uiAlert(report.failures);
  diskScan.picked.clear();
  resScanDisk();
}

function resFreeBackground() {
  if (resOpen) resClose(resOpen);
  flashToast("Freeing goes on in the background — the spinning “free” badge on the topbar shows it; click it to come back.");
}

/// The workspace folder, asked once and saved, as "Clean up worktrees…" does.
async function resPickWorkspace() {
  const dir = await pickDirectory(state.settings.defaultCwd || state.homeDir || "", "Choose the folder that holds your repositories");
  if (!dir) return;
  try {
    const saved = await invoke("set_workflow_workspace", { dir });
    const el = document.getElementById("set-wf-workspace");
    if (el) el.value = saved;
  } catch (e) {
    return uiAlert(`Workspace: ${e}`);
  }
  resScanDisk();
}
