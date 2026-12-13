// ── Teams ─────────────────────────────────────────────────────────────
// clash teams (docs/teams.md): the presets and their editor, the start
// dialog, a running team's tab and Inspector card, and the question before an
// action ends a lead's teammates. The model is teams.js.

const TEAM_POLL_MS = 2000;
/// A lead nobody is looking at is read this often, for the inbox.
const TEAM_BACKGROUND_MS = 15000;
/// A template tile's icon (svgIcon names): glyphs render at a font's whim.
const TEAM_ICONS = { "feature-crew": "users", "debug-squad": "search", "review-panel": "eye" };
/// Messages a team tab shows before "Show earlier".
const TEAM_TIMELINE_TAIL = 60;

let teamsLoading = null;
let teamTimer = null;
/// Live views by lead session id: `{ live, at, tried, error }`; `live` is
/// null while the lead leads no team.
const teamLive = new Map();

function teamsOn() {
  return !!(state.teamsSettings && state.teamsSettings.enabled);
}

function teamPresetList() {
  return (state.teamPresets || []).map(teamPresetRow);
}

/// Settings, presets and (once) the templates. One load at a time.
function loadTeams() {
  if (teamsLoading) return teamsLoading;
  teamsLoading = (async () => {
    try {
      const [settings, presets] = await Promise.all([invoke("teams_settings"), invoke("team_presets")]);
      state.teamsSettings = settings;
      state.teamPresets = presets;
      state.teamsError = "";
      if (!state.teamTemplates) state.teamTemplates = await invoke("team_templates");
    } catch (e) {
      state.teamsError = `${e}`;
    }
  })().finally(() => {
    teamsLoading = null;
  });
  return teamsLoading;
}

async function syncTeams() {
  await loadTeams();
  paintTeams();
}

/// Repaint what shows the presets and the switch.
function paintTeams() {
  syncTeamsSettingsUi();
  syncTeamsSidebar();
  const entry = state.open.get("view:teams");
  if (entry) renderTeamsPage(entry.el);
  syncTeamPolling();
}

async function setTeamsEnabled(on) {
  try {
    await invoke("set_teams_enabled", { enabled: on });
  } catch (e) {
    uiAlert(`Teams: ${e}`);
  }
  await syncTeams();
}

// Settings › Teams.
function syncTeamsSettingsUi() {
  const cfg = state.teamsSettings;
  if (!cfg) return;
  const on = !!cfg.enabled;
  $("set-teams-enabled").checked = on;
  const box = $("set-teams-presets");
  box.replaceChildren();
  const rows = teamPresetList();
  const add = (label, hint, button, run) => {
    const row = keeperEl("div", "setting-row inline");
    const act = keeperEl("span", "setting-actions");
    const b = keeperEl("button", "act-btn small", button);
    b.type = "button";
    b.disabled = !on;
    b.onclick = () => {
      closeSettings();
      run();
    };
    act.appendChild(b);
    row.append(keeperEl("span", "setting-label", label), keeperEl("span", "setting-hint", hint), act);
    row.classList.toggle("setting-inactive", !on);
    box.appendChild(row);
  };
  if (!rows.length) add("No presets yet", "Start from a template, or adopt the role files a project already has.", "New team…", newTeamFlow);
  for (const r of rows) add(r.preset.name || r.preset.id, [teamPresetSummary(r.preset), r.label].filter(Boolean).join(" · "), "Edit…", () => editTeamFlow(r.preset));
  if (settingsOpen()) syncSettingsNavState();
}
$("set-teams-enabled").addEventListener("change", () => setTeamsEnabled($("set-teams-enabled").checked));
$("set-teams-open").onclick = () => {
  closeSettings();
  openTeamsTab();
};

// ── The TEAMS sidebar section ──
// A sidebar view like KEEPERS (layout.js), on screen only while teams
// are on: the running teams with their teammates, then the presets.

/// The sidebar views turned off now (layout.js `hidden`).
function sidebarHidden() {
  return teamsOn() ? [] : ["teams"];
}

async function toggleTeams() {
  state.teamsOpen = !state.teamsOpen;
  saveWorkspaces();
  $("teams-caret").textContent = state.teamsOpen ? "▾" : "▸";
  $("teams-list").classList.toggle("hidden", !state.teamsOpen);
  applySectionHeight("teams-section", "teams-resizer", state.teamsOpen && teamsOn(), "teamsHeight");
  if (state.teamsOpen) {
    if (!state.teamPresets) await loadTeams();
    renderTeamsSidebar();
  }
}

function teamsSidebarNow() {
  const leads = teamLeads().map((s) => ({ id: s.id, name: displayName(s), teammates: s.teammates }));
  const live = {};
  for (const [sid, got] of teamLive) if (got.live) live[sid] = got.live;
  return teamSidebarModel(leads, live, state.teamPresets || []);
}

function teamPresetMenu(ev, id) {
  ev.preventDefault();
  const entry = (state.teamPresets || []).find((p) => p.id === id);
  if (!entry) return;
  const r = teamPresetRow(entry);
  showContextMenu(ev.clientX, ev.clientY, [
    { label: "Start team…", icon: "users", action: () => startTeamFlow(id) },
    { label: "Edit…", icon: "pencil", action: () => editTeamFlow(entry) },
    ...(r.action ? [{ label: r.action, icon: "download", action: () => installTeam(entry) }] : []),
    null,
    { label: "Delete preset…", icon: "x", danger: true, action: () => deleteTeam(entry) },
  ]);
}

function teamLeadMenu(ev, s) {
  ev.preventDefault();
  showContextMenu(ev.clientX, ev.clientY, [
    { label: "Open team", icon: "users", action: () => openTeamTab(s) },
    { label: "Open the lead's terminal", icon: "terminal", action: () => openSession(s.id) },
  ]);
}

/// The section: its badge always (it shows on the folded header), its rows
/// while expanded — repainted only when what they show changed.
let teamsRailNeeds = 0;
function renderTeamsSidebar() {
  const m = teamsSidebarNow();
  // The rail's badge is what waits on you; rebuild the rail only when it moves.
  if (m.needs !== teamsRailNeeds) {
    teamsRailNeeds = m.needs;
    syncSidebarRail();
  }
  const badge = $("teams-badge");
  badge.textContent = m.badge ? String(m.badge) : "";
  badge.classList.toggle("hidden", !m.badge);
  badge.classList.toggle("hot", m.hot);
  badge.title = m.title;
  if (!state.teamsOpen || !teamsOn()) return;
  const out = $("teams-list");
  const rings = m.running.map((r) => statusClass(state.sessions.find((s) => s.id === r.id) || {}));
  const asked = [...proposalsOf("team"), ...proposalsOf("start")];
  const sig = JSON.stringify([m, rings, state.activeTab, !!state.teamPresets, asked]);
  if (out._sig === sig) return;
  out._sig = sig;
  out.replaceChildren();
  appendProposalRows(out, "team");
  appendProposalRows(out, "start");
  if (!state.teamPresets) {
    out.appendChild(keeperEl("p", "teams-side-empty", "Loading presets…"));
    return;
  }
  if (m.empty && !asked.length) {
    const empty = keeperEl("div", "teams-side-empty");
    empty.appendChild(
      keeperEl("p", "", "A team is one lead session that starts teammates and hands them tasks. Start from a template — every part of it can be changed.")
    );
    const b = keeperEl("button", "primary", "＋ New team…");
    b.type = "button";
    b.onclick = () => newTeamFlow();
    empty.appendChild(b);
    out.appendChild(empty);
    return;
  }
  const both = m.running.length && m.presets.length;
  if (both) out.appendChild(keeperEl("div", "team-side-head", "Running"));
  for (const r of m.running) {
    const s = state.sessions.find((x) => x.id === r.id);
    const row = keeperEl("div", "keeper-side-row team-side-row" + (state.activeTab === `view:team:${r.id}` ? " active" : ""));
    row.title = `${r.name} — ${r.line}. Click for its teammates, tasks and messages`;
    row.appendChild(keeperEl("span", `status-ring ${statusClass(s || {})}`));
    const text = keeperEl("span", "keeper-side-text");
    text.append(keeperEl("span", "keeper-side-name", r.name), keeperEl("span", "keeper-side-sub", r.line));
    row.appendChild(text);
    if (r.needs) {
      const n = keeperEl("span", "wf-badge hot", String(r.needs));
      n.title = "Waits on you — open the team to answer";
      row.appendChild(n);
    }
    row.onclick = () => openTeamTab(s);
    row.oncontextmenu = (e) => teamLeadMenu(e, s);
    out.appendChild(row);
    for (const mate of r.mates.slice(0, 6)) {
      const child = keeperEl("div", "keeper-side-child team-side-mate");
      child.title = `${mate.name} — ${mate.state.label}`;
      child.append(
        keeperEl("i", `team-dot ${teamColorClass(mate.color)}`),
        keeperEl("span", "keeper-side-sub", mate.name),
        keeperEl("span", `team-side-state ${mate.state.id}`, mate.state.label)
      );
      child.onclick = () => openTeamTab(s);
      out.appendChild(child);
    }
    if (r.mates.length > 6) {
      const more = keeperEl("div", "keeper-side-child team-side-more", `+${r.mates.length - 6} more`);
      more.onclick = () => openTeamTab(s);
      out.appendChild(more);
    }
  }
  if (both) out.appendChild(keeperEl("div", "team-side-head", "Presets"));
  for (const p of m.presets) {
    const row = keeperEl("div", "keeper-side-row team-side-row preset");
    row.title = `${p.name} — ${p.sub}. Click to start the team; right-click for more`;
    const dots = keeperEl("span", "team-side-dots");
    for (const c of p.colors.slice(0, 4)) dots.appendChild(keeperEl("i", `team-dot ${teamColorClass(c)}`));
    if (!p.colors.length) dots.innerHTML = svgIcon("users", 12);
    row.appendChild(dots);
    const text = keeperEl("span", "keeper-side-text");
    text.append(keeperEl("span", "keeper-side-name", p.name), keeperEl("span", "keeper-side-sub", p.sub));
    row.appendChild(text);
    if (p.tone === "warn") {
      const chip = keeperEl("span", "team-state warn", "Update");
      chip.title = p.label;
      row.appendChild(chip);
    }
    row.onclick = () => startTeamFlow(p.id);
    row.oncontextmenu = (e) => teamPresetMenu(e, p.id);
    out.appendChild(row);
  }
}

/// Teams turned on or off: the section comes and goes in every layout.
let teamsShown = false;
function syncTeamsSidebar() {
  if (teamsOn() !== teamsShown) {
    teamsShown = teamsOn();
    applySidebarLayout();
    reapplySectionHeights();
  }
  renderTeamsSidebar();
}

// ── The Teams page ──

function openTeamsTab() {
  openViewTab("view:teams", "⚇ Teams", (el) => {
    el.classList.add("teams-view");
    el._teams = null;
    el._teamsSig = null;
    renderTeamsPage(el);
    syncTeams();
  });
}

function teamButton(label, cls, title, run) {
  const b = keeperEl("button", `act-btn${cls ? ` ${cls}` : ""}`, label);
  b.type = "button";
  if (title) b.title = title;
  b.onclick = (ev) => {
    ev.stopPropagation();
    run(b, ev);
  };
  return b;
}

/// The header, built once and kept on the element; the body it repaints.
function buildTeamsShell(el) {
  el.innerHTML = "";
  const head = keeperEl("div", "ins-head");
  const top = keeperEl("div", "ins-head-top");
  const pill = keeperEl("span", "keeper-pill hidden");
  const settings = teamButton("Settings…", "", "Teams and their presets", () => openSettings("teams"));
  const add = teamButton("＋ New team…", "primary", "Start from a template, from a project's own role files, or from nothing", () => newTeamFlow());
  top.append(keeperEl("h2", "", "Teams"), pill, keeperEl("span", "spacer"), settings, add);
  const intro = keeperEl(
    "p",
    "ins-intro",
    "A team is a lead session and one session per role, each on the agent CLI its role names. clash keeps the task list and the messages, and delivers each to its member's prompt."
  );
  head.append(top, intro);
  const body = keeperEl("div", "teams-body");
  el.append(head, body);
  return { pill, add, intro, body };
}

/// Running sessions that lead a team, or were started as one's lead.
function teamLeads() {
  return state.sessions.filter((s) => s.is_running && ((Number(s.teammates) || 0) > 0 || s.team));
}

function renderTeamsPage(el) {
  if (!el._teams) el._teams = buildTeamsShell(el);
  const sh = el._teams;
  const cfg = state.teamsSettings;
  const on = teamsOn();
  sh.pill.textContent = on ? "On" : "Off";
  sh.pill.className = `keeper-pill ${on ? "on" : "off"}${cfg ? "" : " hidden"}`;
  // Off, the state card's "Turn them on" is the page's one action.
  sh.add.classList.toggle("hidden", !!cfg && !on);
  // What a team is, until there is one to look at.
  sh.intro.classList.toggle("hidden", !!cfg && (!on || teamPresetList().length > 0));
  const leads = teamLeads().map((s) => [s.id, displayName(s), s.teammates, s.status, (teamLive.get(s.id) || {}).live]);
  const sig = JSON.stringify([cfg, state.teamPresets, state.teamTemplates, state.teamsError, leads]);
  if (sig === el._teamsSig) return;
  el._teamsSig = sig;
  const body = sh.body;
  body.replaceChildren();
  if (!cfg) {
    if (state.teamsError) {
      body.appendChild(
        teamsStateCard("alert", "Teams could not be loaded", state.teamsError, teamButton("Retry", "", "", (b) => busyButton(b, syncTeams)))
      );
    } else body.appendChild(keeperEl("p", "teams-loading", "Loading presets…"));
    return;
  }
  if (!on) {
    const card = teamsStateCard(
      "users",
      "Teams are off",
      "Every member of a team is a full session, so a team costs several times one session — keep teams small and give each member its own files.",
      teamButton("Turn them on", "primary", "Settings › Teams", () => openSettings("teams.enabled"))
    );
    const where = teamButton("Settings › Teams", "", "Open the teams switch", () => openSettings("teams.enabled"));
    where.className = "teams-state-where";
    card.appendChild(where);
    body.appendChild(card);
    return;
  }
  const running = teamLeads();
  if (running.length) {
    const sec = teamsSection(body, "Running", `${running.length} lead${running.length === 1 ? "" : "s"}`);
    for (const s of running) sec.appendChild(teamRunRow(s));
  }
  const rows = teamPresetList();
  if (rows.length) {
    const sec = teamsSection(body, "Presets", `${rows.length}`);
    const grid = keeperEl("div", "teams-grid");
    for (const r of rows) grid.appendChild(teamPresetCard(r));
    sec.appendChild(grid);
  }
  // With presets, templates are one click away under New team….
  if (rows.length) return;
  const tpl = teamsSection(body, "No team presets yet", "");
  tpl.appendChild(keeperEl("p", "teams-section-hint", "Pick a template to start from. Every part of it can be changed before it is saved."));
  tpl.appendChild(teamTemplateGrid((pick) => startTeamDraft(pick)));
}

function teamsStateCard(icon, title, text, button) {
  const card = keeperEl("div", "teams-state");
  const glyph = keeperEl("div", "teams-state-glyph");
  glyph.innerHTML = svgIcon(icon, 22);
  card.append(glyph, keeperEl("h3", "", title), keeperEl("p", "", text), button);
  return card;
}

function teamsSection(parent, title, count) {
  const sec = keeperEl("section", "teams-section");
  const head = keeperEl("div", "teams-section-head");
  head.appendChild(keeperEl("h3", "", title));
  if (count) head.appendChild(keeperEl("span", "teams-section-count", count));
  sec.appendChild(head);
  parent.appendChild(sec);
  return sec;
}

function teamRunRow(s) {
  const row = keeperEl("div", "teams-run");
  row.appendChild(keeperEl("span", `status-ring ${statusClass(s)}`));
  const text = keeperEl("div", "teams-run-text");
  const got = teamLive.get(s.id);
  const n = Number(s.teammates) || 0;
  const line = got && got.live ? teamSummary(got.live).line : n ? `${n} teammate${n === 1 ? "" : "s"}` : "No teammates yet";
  text.append(keeperEl("span", "teams-run-name", displayName(s)), keeperEl("span", "teams-run-line", line));
  // What it waits on you for, said on the row with the way to answer.
  const needs = ((got && got.live && got.live.needsYou) || []).filter((x) => x.kind !== "idle");
  if (needs.length) text.appendChild(keeperEl("span", "teams-run-needs", needs.map((x) => x.text).join(" · ")));
  const asks = needs.find((x) => x.kind === "question");
  row.append(
    text,
    asks
      ? teamButton("Answer…", "small primary", `Write back to ${asks.from}`, () => teamSendFlow(s.id, asks.from))
      : needs.length
        ? teamButton("Answer in the terminal", "small primary", "The lead's terminal, where the question waits", () => openSession(s.id))
        : teamButton("Open session", "small", "The lead's terminal", () => openSession(s.id)),
    teamButton("Open team", "small", "Its teammates, tasks and messages", () => openTeamTab(s)),
    teamButton("Stop…", "small", "Stash the lead: its teammates stop with it, and the lead stays resumable", (b) => busyButton(b, () => stopTeam(s.id)))
  );
  return row;
}

function teamColorClass(color) {
  return TEAM_COLORS.includes(color) ? `team-c-${color}` : "team-c-none";
}

/// `preset`: what names the agent a role inherits.
function teamRoleChips(roles, preset = {}) {
  const box = keeperEl("div", "team-roles");
  for (const role of roles || []) {
    const c = keeperEl("span", `team-role-chip ${teamColorClass(role.color)}`);
    c.append(keeperEl("i", "team-dot"), document.createTextNode(role.name));
    c.title = [teamAgentLabel(teamRoleAgent(preset, role)), role.description].filter(Boolean).join(" — ");
    box.appendChild(c);
  }
  return box;
}

const TEAM_INSTALL_TITLES = {
  outdated: "The preset changed since its roles were exported",
  edited: "An exported role file was edited outside clash: you choose what to keep",
};

function teamPresetCard(r) {
  const p = r.preset;
  const card = keeperEl("article", "team-preset");
  const head = keeperEl("div", "team-preset-head");
  head.appendChild(keeperEl("h4", "", p.name || p.id));
  if (r.label) head.appendChild(keeperEl("span", `team-state ${r.tone}`, r.label));
  card.appendChild(head);
  card.appendChild(keeperEl("p", `team-preset-about${p.about ? "" : " empty"}`, p.about || "No description yet — Edit… to say what it is for."));
  card.appendChild(teamRoleChips(p.roles, p));
  const facts = [teamPresetSummary(p)];
  const prompts = (p.prompts || []).length;
  if (prompts) facts.push(`${prompts} prompt${prompts === 1 ? "" : "s"}`);
  if (Object.keys(p.gate || {}).length) facts.push("checks finished tasks");
  if (p.localOnly) facts.push("kept out of commits");
  card.appendChild(keeperEl("p", "team-preset-facts", facts.join(" · ")));
  const acts = keeperEl("div", "team-preset-actions");
  acts.appendChild(teamButton("Start team…", "primary small", "Choose the prompt and the folder, then start the lead", () => startTeamFlow(p.id)));
  if (r.action) acts.appendChild(teamButton(r.action, "small", TEAM_INSTALL_TITLES[r.state], (b) => busyButton(b, () => installTeam(p))));
  acts.appendChild(teamButton("Edit…", "small", "The lead, the roles and the prompts", () => editTeamFlow(p)));
  acts.appendChild(keeperEl("span", "spacer"));
  const more = teamButton("", "small icon-only", "More", (b) => {
    const at = b.getBoundingClientRect();
    showContextMenu(at.left, at.bottom + 4, [
      { label: "Duplicate…", icon: "copy", action: () => editTeamFlow({ ...p, id: "", name: `${p.name || p.id} copy` }, { isNew: true }) },
      r.state === "not-installed"
        ? { label: "Export roles to Claude Code", icon: "download", action: () => installTeam(p) }
        : { label: "Remove the export…", icon: "minus", action: () => uninstallTeam(p) },
      null,
      { label: "Delete preset…", icon: "x", danger: true, action: () => deleteTeam(p) },
    ]);
  });
  more.innerHTML = svgIcon("kebab", 14);
  more.setAttribute("aria-label", "More");
  acts.appendChild(more);
  card.appendChild(acts);
  return card;
}

/// The template tiles, a blank team and Adopt; `pick` gets the template,
/// `"blank"` or `"adopt"`.
function teamTemplateGrid(pick) {
  const grid = keeperEl("div", "keeper-tpl-grid teams-tpl-grid");
  const tile = (icon, name, detail, value) => {
    const b = keeperEl("button", "keeper-tpl");
    b.type = "button";
    const glyph = keeperEl("span", "keeper-tpl-glyph");
    glyph.innerHTML = svgIcon(icon, 15);
    b.appendChild(glyph);
    const text = keeperEl("span", "keeper-tpl-text");
    text.append(keeperEl("span", "keeper-tpl-name", name), keeperEl("span", "keeper-tpl-detail", detail));
    b.appendChild(text);
    b.onclick = () => pick(value);
    grid.appendChild(b);
  };
  for (const t of state.teamTemplates || []) {
    const n = (t.roles || []).length;
    tile(TEAM_ICONS[t.id] || "users", t.name, `${t.about} ${n} role${n === 1 ? "" : "s"}: ${(t.roles || []).map((x) => x.name).join(", ")}.`, t);
  }
  tile("plus", "Blank team", "One role to start from; add the others yourself.", "blank");
  tile("download", "Adopt from a project", "Turn the agent files a project already has in .claude/agents/ into a preset.", "adopt");
  return grid;
}

function startTeamDraft(pick) {
  if (!pick) return;
  if (pick === "adopt") return adoptTeamFlow();
  editTeamFlow(pick === "blank" ? { name: "", roles: [] } : pick, { isNew: true });
}

function newTeamFlow() {
  if (!teamsOn()) return openSettings("teams.enabled");
  const d = keeperDialog("New team", false);
  d.box.classList.add("keeper-picker");
  d.save.remove();
  d.body.appendChild(keeperEl("p", "keeper-picker-intro", "Start from a template — every part of it can be changed in the next step."));
  const grid = teamTemplateGrid((pick) => {
    d.close();
    startTeamDraft(pick);
  });
  d.body.appendChild(grid);
  setTimeout(() => grid.firstChild && grid.firstChild.focus(), 0);
}

async function adoptTeamFlow() {
  const project = await uiPathPrompt(
    "Adopt the role files of which project? clash reads its .claude/agents/ folder and makes a preset you can edit before saving.",
    state.settings.defaultCwd || ""
  );
  if (!project || !project.trim()) return;
  let got;
  try {
    got = await invoke("team_adopt", { project: project.trim() });
  } catch (e) {
    return uiAlert(`Adopt: ${e}`);
  }
  if (!(got.preset.roles || []).length) return uiAlert(`There are no agent files in ${project.trim()}/.claude/agents/ to adopt.`);
  editTeamFlow(got.preset, { isNew: true, notes: got.notes });
}

/// Install or update a preset's role files; an edited file asks first.
async function installTeam(p) {
  try {
    let rep = await invoke("team_install", { id: p.id, overwriteEdited: null });
    if (rep.needsDecision) {
      const names = rep.edited.map((f) => f.split("/").pop());
      const pick = await uiChoice({
        message: `${names.length === 1 ? "A role file was" : `${names.length} role files were`} edited outside clash`,
        detail: `${names.join(", ")}. Keep your edits and update the other files, or overwrite them with ${p.name || p.id}'s roles?`,
        choices: [
          { label: "Keep my edits", value: "keep", primary: true },
          { label: "Overwrite", value: "overwrite", danger: true },
        ],
      });
      if (!pick) return;
      rep = await invoke("team_install", { id: p.id, overwriteEdited: pick === "overwrite" });
    }
    const kept = rep.kept.length ? `, ${rep.kept.length} kept as you edited ${rep.kept.length === 1 ? "it" : "them"}` : "";
    flashToast(`${p.name || p.id}: ${rep.written.length} role file${rep.written.length === 1 ? "" : "s"} written${kept}`);
  } catch (e) {
    uiAlert(`Export ${p.name || p.id}: ${e}`);
  }
  await syncTeams();
}

async function uninstallTeam(p) {
  if (!(await uiConfirm(`Remove the role files exported from ${p.name || p.id}? Files edited since clash wrote them are kept; the preset stays.`, "Remove"))) return;
  try {
    const rep = await invoke("team_uninstall", { id: p.id });
    flashToast(`${p.name || p.id}: ${rep.removed.length} removed${rep.kept.length ? `, ${rep.kept.length} edited file${rep.kept.length === 1 ? "" : "s"} kept` : ""}`);
  } catch (e) {
    uiAlert(`Remove the export of ${p.name || p.id}: ${e}`);
  }
  await syncTeams();
}

async function deleteTeam(p) {
  if (!(await uiConfirm(`Delete the ${p.name || p.id} preset? Role files exported from it go too, except those edited since clash wrote them.`, "Delete"))) return;
  try {
    await invoke("team_preset_delete", { id: p.id });
    flashToast(`${p.name || p.id} deleted`);
  } catch (e) {
    uiAlert(`Delete ${p.name || p.id}: ${e}`);
  }
  await syncTeams();
}

// ── The editor ──

function teamInput(value, placeholder, opts = {}) {
  const i = document.createElement(opts.multiline ? "textarea" : "input");
  if (!opts.multiline) i.type = "text";
  else i.rows = opts.rows || 3;
  i.value = value || "";
  i.placeholder = placeholder || "";
  i.spellcheck = !!opts.spell;
  return i;
}

function teamSelect(options, value) {
  const sel = document.createElement("select");
  for (const o of options) sel.appendChild(new Option(o.label, o.value, false, o.value === value));
  sel.value = value || "";
  return sel;
}

/// The preset editor: who the team is, its lead, where it is used, its roles
/// and the prompts a start offers. Saves through `team_preset_save`.
async function editTeamFlow(source, opts = {}) {
  const isNew = !!opts.isNew;
  // The agents and their models; without them the pickers offer the basics.
  const harness = await keeperHarnessOptions().catch(() => []);
  const taken = teamPresetList()
    .map((r) => r.preset.id)
    .filter((id) => isNew || id !== source.id);
  const draft = teamPresetDraft(source, { project: state.settings.defaultCwd || "", taken });
  let idTouched = !isNew;
  const proposal = opts.proposal || null;
  const d = keeperDialog(proposal ? `Review ${draft.name || draft.id}` : isNew ? "New team" : `Edit ${draft.name || draft.id}`);
  d.box.classList.add("team-editor");
  d.save.textContent = isNew ? "Create" : "Save";
  if (proposal)
    d.body.appendChild(
      proposalBanner(proposal, async () => {
        d.close();
        await declineProposal(proposal);
      })
    );
  // Field problems by key (teamDraftProblems); repainted lists re-mark theirs.
  let problems = {};
  const marks = new Map();
  const mark = (key, control, parent) => {
    const err = keeperEl("span", "team-field-error hidden");
    parent.appendChild(err);
    marks.set(key, { control, err });
    paintMark(key);
  };
  const paintMark = (key) => {
    const m = marks.get(key);
    if (!m || !m.control.isConnected) return;
    const msg = problems[key] || "";
    m.control.classList.toggle("invalid", !!msg);
    m.err.textContent = msg;
    m.err.classList.toggle("hidden", !msg);
  };

  if (opts.notes && opts.notes.length) {
    const note = keeperEl("div", "setting-callout warn team-adopt-notes");
    note.appendChild(keeperEl("b", "", "Not carried over"));
    const ul = keeperEl("ul");
    for (const n of opts.notes) ul.appendChild(keeperEl("li", "", n));
    note.appendChild(ul);
    d.body.appendChild(note);
  }

  const who = keeperSection(d.body, "The team", "the name the lead and the Teams page show");
  const name = keeperField(who, "Name", teamInput(draft.name, "Feature crew", { spell: true }));
  mark("name", name, name.parentNode);
  const id = keeperField(who, "ID", teamInput(draft.id, "feature-crew"), "Fixed once saved. Exported role files are named after it (<id>-<role>.md).");
  id.disabled = !isNew;
  mark("id", id, id.parentNode);
  name.oninput = () => {
    draft.name = name.value;
    if (!idTouched) {
      const base = teamSlug(name.value) || "team";
      let next = base;
      for (let i = 2; taken.includes(next); i++) next = `${base}-${i}`.slice(0, 40);
      id.value = draft.id = next;
    }
  };
  id.oninput = () => {
    idTouched = true;
    draft.id = id.value.trim();
  };
  const about = keeperField(who, "What it is for", teamInput(draft.about, "one line, e.g. “Implementers split by area, and a reviewer”", { spell: true }));
  about.oninput = () => (draft.about = about.value);

  const leadSec = keeperSection(d.body, "The lead", "the session you talk to: it plans, hands out tasks and checks the work");
  const leadRow = keeperEl("div", "team-two");
  leadSec.appendChild(leadRow);
  const paintLead = () => {
    leadRow.replaceChildren();
    const agent = keeperField(leadRow, "Agent", teamSelect(teamAgentChoices(harness), teamLeadAgent(draft)));
    agent.onchange = () => {
      draft.agent = agent.value;
      draft.model = "";
      paintLead();
      paintRoles();
    };
    const model = keeperField(leadRow, "Model", teamSelect(teamModelChoices(harness, teamLeadAgent(draft), draft.model), draft.model));
    model.onchange = () => {
      draft.model = model.value;
      paintRoles();
    };
  };

  const where = keeperSection(d.body, "Where it is used", "a project's team is offered there and starts in it; exported roles go to its .claude/agents/");
  const scopeSlot = keeperEl("div");
  const projectSlot = keeperEl("div", "team-project");
  where.append(scopeSlot, projectSlot);
  const paintWhere = () => {
    scopeSlot.replaceChildren();
    keeperField(
      scopeSlot,
      "Scope",
      keeperSegmented(
        [
          { id: "project", label: "One project", title: "Offered in that repository, where a start runs by default" },
          { id: "user", label: "Every project", title: "Offered everywhere; a start asks for the folder" },
        ],
        draft.scope,
        (v) => {
          draft.scope = v;
          paintWhere();
        }
      )
    );
    projectSlot.replaceChildren();
    if (draft.scope === "user") {
      projectSlot.appendChild(keeperEl("p", "hint", "A start asks for the folder the lead works in."));
      return;
    }
    const rowEl = keeperEl("div", "input-with-btn");
    const project = teamInput(draft.project, "/path/to/the/repository");
    project.oninput = () => (draft.project = project.value);
    const browse = keeperEl("button", "icon-btn");
    browse.type = "button";
    browse.title = "Choose a folder";
    browse.innerHTML = svgIcon("folder", 14);
    browse.onclick = async () => {
      const picked = await pickDirectory(project.value, "The project the team belongs to");
      if (picked) project.value = draft.project = picked;
    };
    rowEl.append(project, browse);
    keeperField(projectSlot, "Project", rowEl, "Also where a start runs the lead, unless you choose another folder.");
    mark("project", project, rowEl.parentNode);
    const local = keeperEl("label", "team-check");
    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.checked = draft.localOnly;
    cb.onchange = () => (draft.localOnly = cb.checked);
    local.append(cb, document.createTextNode(" Keep exported role files out of commits (listed in .git/info/exclude)"));
    projectSlot.appendChild(local);
  };
  paintWhere();

  const rolesSec = keeperSection(d.body, "Roles", "");
  const rolesHint = rolesSec.querySelector(".keeper-form-head");
  const rolesCount = keeperEl("span", "hint");
  rolesHint.appendChild(rolesCount);
  const rolesList = keeperEl("div", "team-role-list");
  const rolesErr = keeperEl("span", "team-field-error hidden");
  const addRole = teamButton("＋ Add role", "small", "", () => {
    draft.roles.push(teamEmptyRole(draft.roles.length + 1));
    open.add(draft.roles.length - 1);
    paintRoles();
    const last = rolesList.lastChild && rolesList.lastChild.querySelector("input");
    if (last) last.focus();
  });
  rolesSec.append(rolesList, rolesErr, addRole);
  marks.set("roles", { control: rolesList, err: rolesErr });
  // Which role cards are expanded: a new team's first, else none.
  const open = new Set(isNew ? [0] : []);
  const paintRoles = () => {
    rolesList.replaceChildren();
    draft.roles.forEach((role, i) => rolesList.appendChild(teamRoleEditor(role, i)));
    const n = draft.roles.length;
    rolesCount.textContent = `${n} of 10 · teams of 3–5 work best; each member is a full session`;
    addRole.disabled = n >= 10;
    for (const key of marks.keys()) paintMark(key);
  };
  const teamRoleEditor = (role, i) => {
    const card = keeperEl("div", `team-role-edit ${teamColorClass(role.color)}${open.has(i) ? " open" : ""}`);
    const head = keeperEl("button", "team-role-head");
    head.type = "button";
    head.setAttribute("aria-expanded", String(open.has(i)));
    const label = keeperEl("span", "team-role-label");
    const preview = () => {
      label.replaceChildren(
        keeperEl("i", "team-dot"),
        keeperEl("b", "", role.name || `role ${i + 1}`),
        keeperEl("span", "team-role-desc", role.description || "no description yet")
      );
      const agent = teamRoleAgent(draft, role);
      const model = teamModelChoices(harness, agent, role.model, { role: true }).find((m) => m.value === role.model);
      const tag = [role.agent ? teamAgentLabel(agent) : "", role.model ? (model ? model.label : role.model) : ""].filter(Boolean).join(" · ");
      if (tag) label.appendChild(keeperEl("span", "team-role-model", tag));
    };
    preview();
    const chev = keeperEl("span", "team-role-chev");
    chev.innerHTML = svgIcon("chevron", 12);
    head.append(label, chev);
    head.onclick = () => {
      if (open.has(i)) open.delete(i);
      else open.add(i);
      paintRoles();
    };
    const remove = teamButton("", "small icon-only danger", "Remove this role", () => {
      draft.roles.splice(i, 1);
      delete draft.gate[role.name];
      const next = new Set([...open].filter((x) => x !== i).map((x) => (x > i ? x - 1 : x)));
      open.clear();
      next.forEach((x) => open.add(x));
      paintRoles();
    });
    remove.innerHTML = svgIcon("x", 12);
    remove.disabled = draft.roles.length <= 1;
    const bar = keeperEl("div", "team-role-bar");
    bar.append(head, remove);
    card.appendChild(bar);
    if (!open.has(i)) return card;

    const body = keeperEl("div", "team-role-body");
    const two = keeperEl("div", "team-two");
    const nameIn = keeperField(two, "Name", teamInput(role.name, "backend"), "Lowercase letters, digits and dashes.");
    mark(`roles.${i}.name`, nameIn, nameIn.parentNode);
    nameIn.oninput = () => {
      const was = role.name;
      role.name = nameIn.value.trim();
      if (draft.gate[was] !== undefined) {
        draft.gate[role.name] = draft.gate[was];
        delete draft.gate[was];
      }
      preview();
    };
    const swatches = keeperEl("div", "team-swatches");
    for (const c of TEAM_COLORS) {
      const s = keeperEl("button", `team-swatch ${teamColorClass(c)}${role.color === c ? " on" : ""}`);
      s.type = "button";
      s.title = c;
      s.setAttribute("aria-label", c);
      s.onclick = () => {
        role.color = c;
        for (const x of swatches.children) x.classList.toggle("on", x === s);
        card.className = `team-role-edit ${teamColorClass(c)} open`;
      };
      swatches.appendChild(s);
    }
    keeperField(two, "Colour", swatches, "Its colour on the team's page.");
    body.appendChild(two);
    const desc = keeperField(body, "What it does", teamInput(role.description, "Implements the server and core side of a change.", { spell: true }), "One line. The lead reads it to decide what to hand this member.");
    mark(`roles.${i}.description`, desc, desc.parentNode);
    desc.oninput = () => {
      role.description = desc.value;
      preview();
    };
    const agentOf = () => teamRoleAgent(draft, role);
    const three = keeperEl("div", "team-two");
    const agent = keeperField(three, "Agent", teamSelect(teamAgentChoices(harness, { role: true, lead: teamLeadAgent(draft) }), role.agent || ""));
    agent.onchange = () => {
      role.agent = agent.value;
      if (role.model !== "inherit") role.model = "";
      paintRoles();
    };
    const model = keeperField(three, "Model", teamSelect(teamModelChoices(harness, agentOf(), role.model, { role: true }), role.model));
    model.onchange = () => {
      role.model = model.value;
      preview();
    };
    body.appendChild(three);
    const effortRow = keeperEl("div", "team-two");
    const effort = keeperField(effortRow, "Effort", teamSelect(TEAM_EFFORTS.map((e) => ({ value: e, label: e ? e[0].toUpperCase() + e.slice(1) : "Default" })), role.effort));
    effort.onchange = () => (role.effort = effort.value);
    body.appendChild(effortRow);
    const owns = keeperField(body, "Files it owns", teamInput(teamListText(role.owns, { lines: true }), "src/server/**\nmigrations/", { multiline: true, rows: 3 }), "One per line — paths, globs or a sentence. Members share a checkout, so give each its own files.");
    owns.oninput = () => (role.owns = teamList(owns.value, { lines: true }));
    const instr = keeperField(body, "Instructions", teamInput(role.instructions, "You are **backend**, an implementer on this team. …", { multiline: true, rows: 5, spell: true }), "What the member is told when it starts, in markdown.");
    instr.oninput = () => (role.instructions = instr.value);
    const four = keeperEl("div", "team-two");
    const tools = keeperField(four, "Tools", teamInput(teamListText(role.tools), "every tool"), `Comma-separated; empty allows every tool. ${teamToolsNote(agentOf())}`);
    tools.oninput = () => (role.tools = teamList(tools.value));
    const denied = keeperField(four, "Never these tools", teamInput(teamListText(role.disallowedTools), "e.g. WebFetch"), "Comma-separated.");
    denied.oninput = () => (role.disallowedTools = teamList(denied.value));
    body.appendChild(four);
    const gate = keeperField(body, "Check before a task counts as done", teamInput(draft.gate[role.name] || "", "e.g. cargo test"), "Optional. Runs when this member marks a task done; a failing command keeps the task open and tells it why.");
    gate.oninput = () => (draft.gate[role.name] = gate.value);
    card.appendChild(body);
    return card;
  };
  paintLead();
  paintRoles();

  const promptsSec = keeperSection(d.body, "Prompts", "what the lead is asked at a start; clash adds the brief naming each member");
  const promptList = keeperEl("div", "team-prompt-list");
  const addPrompt = teamButton("＋ Add prompt", "small", "", () => {
    draft.prompts.push({ id: "", label: "", text: "" });
    paintPrompts();
    const last = promptList.lastChild && promptList.lastChild.querySelector("input");
    if (last) last.focus();
  });
  promptsSec.append(promptList, addPrompt);
  const paintPrompts = () => {
    promptList.replaceChildren();
    if (!draft.prompts.length) promptList.appendChild(keeperEl("p", "hint", "None: write the task in the start dialog."));
    draft.prompts.forEach((pr, i) => {
      const card = keeperEl("div", "team-prompt-edit");
      const bar = keeperEl("div", "team-prompt-bar");
      const label = teamInput(pr.label, `Prompt ${i + 1}, e.g. “Build a feature”`, { spell: true });
      label.oninput = () => (pr.label = label.value);
      const remove = teamButton("", "small icon-only danger", "Remove this prompt", () => {
        draft.prompts.splice(i, 1);
        paintPrompts();
      });
      remove.innerHTML = svgIcon("x", 12);
      bar.append(label, remove);
      const text = teamInput(pr.text, "Build <the feature>. Split the work by area and have the reviewer check each part.", { multiline: true, rows: 3, spell: true });
      text.oninput = () => (pr.text = text.value);
      card.append(bar, text);
      mark(`prompts.${i}.text`, text, card);
      promptList.appendChild(card);
    });
  };
  paintPrompts();

  d.save.onclick = () =>
    busyButton(d.save, async () => {
      problems = teamDraftProblems(draft);
      const keys = Object.keys(problems);
      if (keys.length) {
        // A problem inside a folded role opens it.
        for (const k of keys) {
          const m = /^roles\.(\d+)\./.exec(k);
          if (m) open.add(Number(m[1]));
        }
        paintRoles();
        paintPrompts();
        for (const key of marks.keys()) paintMark(key);
        const first = d.body.querySelector(".invalid");
        if (first && first.focus) first.focus();
        return d.fail(keys.length === 1 ? problems[keys[0]] : `${keys.length} fields need your attention — they are marked.`);
      }
      try {
        const saved = await invoke("team_preset_save", { preset: teamDraftPreset(draft) });
        d.close();
        if (proposal) await proposalCreated(proposal, saved, "");
        flashActionToast(`${saved.name || saved.id} ${isNew ? "created" : "saved"}`, [{ label: "Start team…", run: () => startTeamFlow(saved.id) }]);
        await syncTeams();
      } catch (e) {
        d.fail(`${e}`);
      }
    });
  setTimeout(() => name.focus(), 0);
}

// ── Starting a team ──

/// The start dialog: which preset, what the lead is asked, where it works.
/// `cwd`/`text` seed the dialog (the new-session dialog, a session's
/// request); `proposal` is the request it answers, removed once started.
async function startTeamFlow(presetId, { cwd: seedCwd = "", text: seedText = "", proposal = null } = {}) {
  if (!teamsOn()) return openSettings("teams.enabled");
  if (!state.teamPresets) await loadTeams();
  const rows = teamPresetList();
  if (!rows.length) {
    flashActionToast("No team presets yet", [{ label: "New team…", run: newTeamFlow }]);
    return;
  }
  // The workspace the click came from owns the lead, wherever you are when it lands.
  const home = ws();
  let pick = rows.find((r) => r.preset.id === presetId) || rows[0];
  let promptId = "";
  let edited = !!seedText;
  const d = keeperDialog("Start team", false);
  d.box.classList.add("team-start");
  d.save.textContent = "Start team";
  if (proposal)
    d.body.appendChild(
      proposalBanner(proposal, async () => {
        if (await declineProposal(proposal)) d.close();
      })
    );
  const what = keeperSection(d.body, "The team", "");
  const sel = keeperField(what, "Preset", teamSelect(rows.map((r) => ({ value: r.preset.id, label: r.preset.name || r.preset.id })), pick.preset.id));
  const roster = keeperEl("div", "team-start-roster");
  what.appendChild(roster);
  const ask = keeperSection(d.body, "What the lead is asked", "edit it freely; clash adds the brief naming each member");
  const promptSlot = keeperEl("div");
  const text = teamInput(seedText, "", { multiline: true, rows: 6, spell: true });
  text.oninput = () => (edited = true);
  ask.append(promptSlot, text);
  const where = keeperSection(d.body, "Where the lead works", "");
  const cwdRow = keeperEl("div", "input-with-btn");
  const cwd = teamInput(seedCwd, "/path/to/the/repository");
  const browse = keeperEl("button", "icon-btn");
  browse.type = "button";
  browse.title = "Choose a folder";
  browse.innerHTML = svgIcon("folder", 14);
  browse.onclick = async () => {
    const picked = await pickDirectory(cwd.value, "Where the lead works");
    if (!picked) return;
    cwd.value = picked;
    cwd.dataset.auto = ""; // a folder you chose survives a change of preset
  };
  cwdRow.append(cwd, browse);
  keeperField(where, "Folder", cwdRow, "Every member works there too.");
  const cost = keeperEl("p", "team-start-cost");
  d.body.appendChild(cost);
  const paint = () => {
    const p = pick.preset;
    roster.replaceChildren(teamRoleChips(p.roles, p));
    const prompts = p.prompts || [];
    if (!prompts.some((x) => x.id === promptId)) promptId = prompts.length ? prompts[0].id : "";
    promptSlot.replaceChildren();
    if (prompts.length > 1) {
      promptSlot.appendChild(
        keeperSegmented(
          prompts.map((x) => ({ id: x.id, label: x.label || x.id, title: x.text })),
          promptId,
          (v) => {
            promptId = v;
            edited = false;
            text.value = (prompts.find((x) => x.id === v) || {}).text || "";
          }
        )
      );
    }
    if (!edited) {
      const pr = prompts.find((x) => x.id === promptId);
      text.value = pr ? pr.text : "";
      text.placeholder = pr ? "" : `What the ${p.name || p.id} team should do — the lead plans it, splits it and hands it out.`;
    }
    if (!cwd.value || cwd.dataset.auto === "1") {
      cwd.value = p.project || state.settings.defaultCwd || "";
      cwd.dataset.auto = "1";
    }
    const n = (p.roles || []).length;
    cost.textContent = `${n} member${n === 1 ? "" : "s"} and the lead: each is a full session of its agent, so this costs up to ${n + 1}× one session. A member starts when it gets its first message.`;
  };
  cwd.oninput = () => (cwd.dataset.auto = "");
  sel.onchange = () => {
    pick = rows.find((r) => r.preset.id === sel.value) || pick;
    edited = false;
    paint();
  };
  paint();
  d.save.onclick = () =>
    busyButton(d.save, async () => {
      const dir = cwd.value.trim();
      if (!dir) return d.fail("Choose the folder the lead works in.");
      const args = { id: pick.preset.id, promptId: promptId || null, cwd: dir, cols: 120, rows: 40 };
      if (edited && text.value.trim()) args.text = text.value;
      try {
        const { sessionId } = await invoke("team_start", args);
        d.close();
        if (proposal) await proposalCreated(proposal, {}, "");
        await refreshSessions();
        openSession(sessionId, undefined, { home });
      } catch (e) {
        d.fail(`${e}`);
      }
    });
  setTimeout(() => text.focus(), 0);
}

// ── A running team ──

/// Leads whose team is on screen: a team tab, or the Inspector's card.
function teamWatched() {
  const ids = new Set();
  if (document.hidden) return ids;
  for (const [key, e] of state.open) if (key.startsWith("view:team:") && e.el.isConnected) ids.add(key.slice("view:team:".length));
  if (detailsShown() && state.detailsFor) {
    const s = state.sessions.find((x) => x.id === state.detailsFor);
    if (s && (s.team || Number(s.teammates) > 0)) ids.add(s.id);
  }
  return ids;
}

async function fetchTeamLive(sid) {
  const prev = teamLive.get(sid);
  try {
    teamLive.set(sid, { live: await invoke("team_live", { sessionId: sid }), at: Date.now(), tried: Date.now(), error: "" });
  } catch (e) {
    teamLive.set(sid, { live: prev ? prev.live : null, at: prev ? prev.at : 0, tried: Date.now(), error: `${e}` });
  }
}

/// Polls every 2 s while a team is on screen, every 15 s for the other
/// running leads (the inbox's "waits on you"); stops when there is neither.
function syncTeamPolling() {
  if (teamTimer) return;
  if (!teamWatched().size && !teamLeads().length) return;
  teamTimer = setTimeout(teamTick, TEAM_POLL_MS);
}

async function teamTick() {
  const now = Date.now();
  const due = teamWatched();
  for (const s of teamLeads()) if (now - ((teamLive.get(s.id) || {}).tried || 0) >= TEAM_BACKGROUND_MS) due.add(s.id);
  for (const sid of [...teamLive.keys()]) if (!state.sessions.some((s) => s.id === sid)) teamLive.delete(sid);
  await Promise.all([...due].map(fetchTeamLive));
  teamTimer = null;
  paintTeamViews();
  syncTeamPolling();
}

/// A clash team's run moved on (a delivery, a member started or stopped):
/// read every team on screen or running again now, not at the next poll.
async function teamsChanged() {
  const due = teamWatched();
  for (const s of teamLeads()) due.add(s.id);
  await Promise.all([...due].map(fetchTeamLive));
  paintTeamViews();
}

function paintTeamViews() {
  for (const [key, e] of state.open) if (key.startsWith("view:team:")) renderTeamTab(e.el, key.slice("view:team:".length));
  if (detailsShown() && state.detailsFor) {
    const s = state.sessions.find((x) => x.id === state.detailsFor);
    if (s) paintDetailsTeam(s);
  }
  const page = state.open.get("view:teams");
  if (page) renderTeamsPage(page.el);
  renderTeamsSidebar();
  syncInbox();
}

/// What each running lead's team waits on you for, by session id — the
/// inbox's `teams`.
function teamNeeds() {
  const out = {};
  for (const [sid, got] of teamLive) if (got.live && (got.live.needsYou || []).length) out[sid] = got.live.needsYou;
  return out;
}

function openTeamTab(s) {
  if (!s) return;
  openViewTab(`view:team:${s.id}`, `⚇ ${displayName(s)}`, (el) => {
    el.classList.add("team-view");
    el._team = null;
    el._teamSig = null;
    renderTeamTab(el, s.id);
    fetchTeamLive(s.id).then(paintTeamViews);
    syncTeamPolling();
  });
}

function teamPresetName(id) {
  const r = teamPresetList().find((x) => x.preset.id === id);
  return r ? r.preset.name || id : id;
}

function buildTeamTabShell(el, sid) {
  el.innerHTML = "";
  const head = keeperEl("div", "ins-head team-head");
  const top = keeperEl("div", "ins-head-top");
  const ring = keeperEl("span", "status-ring");
  const title = keeperEl("h2", "", "Team");
  const preset = keeperEl("span", "ins-chip hidden");
  const live = keeperEl("span", "team-live");
  const open = teamButton("Open session", "", "The lead's terminal", () => openSession(sid));
  const message = teamButton("Message…", "hidden", "Write to a member, or to all of them", () => teamSendFlow(sid));
  const stop = teamButton("Stop team…", "hidden", "Stash the lead: its members stop with it, and the lead stays resumable", (b) => busyButton(b, () => stopTeam(sid)));
  top.append(ring, title, preset, live, keeperEl("span", "spacer"), stop, message, open);
  head.appendChild(top);
  const now = keeperEl("div", "team-now hidden");
  head.appendChild(now);
  const body = keeperEl("div", "team-body");
  el.append(head, body);
  return { ring, title, preset, live, open, message, stop, now, body, showAll: false, openMates: new Set(), openAsked: new Set() };
}

function renderTeamTab(el, sid) {
  if (!el._team) el._team = buildTeamTabShell(el, sid);
  const sh = el._team;
  const s = state.sessions.find((x) => x.id === sid);
  const got = teamLive.get(sid);
  sh.title.textContent = s ? displayName(s) : "Team";
  sh.ring.className = `status-ring ${s ? statusClass(s) : ""}`;
  const presetId = (got && got.live && got.live.team.preset) || (s && s.team) || "";
  sh.preset.textContent = presetId ? teamPresetName(presetId) : "";
  sh.preset.classList.toggle("hidden", !presetId);
  const fresh = got && got.at && Date.now() - got.at < 3 * TEAM_POLL_MS;
  sh.live.className = `team-live${fresh && s && s.is_running ? " on" : ""}`;
  sh.live.textContent = !got ? "" : fresh && s && s.is_running ? "Live" : got.at ? `Read ${teamAgo(got.at)}` : "";
  sh.stop.classList.toggle("hidden", !(s && s.is_running));
  sh.message.classList.toggle("hidden", !(s && s.is_running && teamIsClash(got && got.live)));
  const headline = teamHeadline(got && got.live, s);
  sh.now.textContent = headline.text;
  sh.now.className = `team-now ${headline.tone}${headline.text ? "" : " hidden"}`;
  const sig = JSON.stringify([got && got.live, got && got.error, s && [s.is_running, s.team, s.teammates], sh.showAll, teamAgo((got && got.live && got.live.team.createdAt) || 0)]);
  if (sig === el._teamSig) return;
  el._teamSig = sig;
  const body = sh.body;
  body.replaceChildren();
  sh.open.classList.remove("hidden");
  if (!got) {
    body.appendChild(keeperEl("p", "teams-loading", "Reading the team…"));
    return;
  }
  const live = got.live;
  const empty = !live || !(live.members || []).length;
  // With no team the state card says why; only what the lead waits on stays.
  for (const n of teamCardNotes(live, s)) if (!empty || n.tone !== "dim") body.appendChild(teamNote(n, sid));
  if (got.error && !live) {
    body.appendChild(teamsStateCard("alert", "The team could not be read", got.error, teamButton("Retry", "", "", (b) => busyButton(b, () => fetchTeamLive(sid).then(paintTeamViews)))));
    return;
  }
  if (empty) {
    // The card's button is the page's one action, so the header's goes.
    sh.open.classList.add("hidden");
    const running = s && s.is_running;
    body.appendChild(
      teamsStateCard(
        "users",
        running ? "No team yet" : "The team stopped with its lead",
        running
          ? "This session is in no team. A team starts from a preset: Start team… on the Teams page."
          : "This session is in no team any more. Start the preset again from the Teams page.",
        teamButton(running ? "Open session" : "Resume the lead", "primary", "", () => openSession(sid))
      )
    );
    return;
  }
  const sum = teamSummary(live);
  const stats = keeperEl("div", "team-stats");
  const stat = (n, label, tone) => {
    const t = keeperEl("div", `team-stat${tone ? ` ${tone}` : ""}`);
    t.append(keeperEl("b", "", String(n)), keeperEl("span", "", label));
    stats.appendChild(t);
  };
  stat(sum.teammates, sum.teammates === 1 ? "teammate" : "teammates");
  stat(sum.working, "working", sum.working ? "working" : "");
  // An in-process team keeps no task list: its messages are the measure.
  const listed = (live.tasks || []).length > 0;
  if (listed) stat(`${sum.done}/${sum.tasks}`, "tasks done", sum.done === sum.tasks ? "done" : "");
  else stat((live.messages || []).length, "messages");
  const steps = live.members.reduce((n, m) => n + (m.steps || 0), 0);
  if (steps) stat(steps, "steps");
  const started = teamAgo(live.team.createdAt);
  stat(started || "—", "started");
  body.appendChild(stats);

  const assigned = live.members.some((m) => m.task || m.run);
  const cols = keeperEl("div", `team-cols${!listed && assigned ? " solo" : ""}`);
  const mates = teamsSection(cols, "Teammates", "");
  const grid = keeperEl("div", "team-mates");
  for (const m of live.members) grid.appendChild(teamMateBlock(m, live, sh));
  mates.appendChild(grid);
  if (listed || !assigned) {
    const tasks = teamsSection(cols, "Tasks", listed ? `${live.tasks.length}` : "");
    const groups = teamTaskGroups(live.tasks);
    if (!groups.length) tasks.appendChild(keeperEl("p", "hint", "No tasks yet — the lead writes them to the shared list as it splits the work."));
    for (const g of groups) {
      tasks.appendChild(keeperEl("div", "team-task-group", `${g.label} · ${g.tasks.length}`));
      for (const t of g.tasks) tasks.appendChild(teamTaskRow(t));
    }
  }
  body.appendChild(cols);

  const all = teamTimeline(live.messages);
  const msgs = teamsSection(body, "Messages", all.length ? `${all.length}` : "");
  if (!all.length) msgs.appendChild(keeperEl("p", "hint", "No messages yet. Teammates write to each other and to the lead as they work."));
  const shown = sh.showAll ? all : all.slice(-TEAM_TIMELINE_TAIL);
  if (shown.length < all.length) {
    msgs.appendChild(
      teamButton(`Show ${all.length - shown.length} earlier`, "small team-earlier", "", () => {
        sh.showAll = true;
        renderTeamTab(el, sid);
      })
    );
  }
  const list = keeperEl("div", "team-timeline");
  for (const e of shown) list.appendChild(teamTimelineRow(e));
  msgs.appendChild(list);
}

function teamNote(n, sid) {
  const box = keeperEl("div", `team-note ${n.tone}`);
  box.appendChild(keeperEl("span", "", n.text));
  if (n.kind === "question") box.appendChild(teamButton("Answer…", "small", `Write back to ${n.from}`, () => teamSendFlow(sid, n.from)));
  else if (n.tone === "warn") box.appendChild(teamButton("Answer in the terminal", "small", "The lead's terminal, where the question waits", () => openSession(sid)));
  return box;
}

/// **Message…**: write to one member of `sid`'s clash team, or to all of
/// them; clash delivers it at the member's prompt (`team_send`).
async function teamSendFlow(sid, to = "all") {
  const live = (teamLive.get(sid) || {}).live;
  const d = keeperDialog("Message the team");
  d.save.textContent = "Send";
  const sec = keeperSection(d.body, "The message", "delivered at each member's prompt, after what it is doing now");
  const who = keeperField(sec, "To", teamSelect(teamSendChoices(live), to));
  const text = keeperField(sec, "Message", teamInput("", "", { multiline: true, rows: 6, spell: true }));
  d.save.onclick = () =>
    busyButton(d.save, async () => {
      if (!text.value.trim()) return d.fail("Write the message.");
      try {
        await invoke("team_send", { sessionId: sid, to: who.value, text: text.value });
        d.close();
        flashToast(who.value === "all" ? "Sent to every member" : `Sent to ${who.value}`);
        await fetchTeamLive(sid);
        paintTeamViews();
      } catch (e) {
        d.fail(`${e}`);
      }
    });
  setTimeout(() => text.focus(), 0);
}

/// `meta`: a line beside its badge (the team tab's steps and time).
function teamMemberRow(m, live, meta = "") {
  const st = teammateState(m);
  const row = keeperEl("div", `team-member ${teamColorClass(m.color)}`);
  const who = keeperEl("div", "team-member-who");
  const now = teammateNow(m, live);
  const type = [m.agentType, m.model].filter(Boolean).join(" · ");
  who.appendChild(keeperEl("span", "team-member-name", m.name));
  if (m.task) who.appendChild(keeperEl("span", "team-member-task", m.task));
  // What it is on; its agent type moves to the tooltip.
  const line = keeperEl("span", now.text ? `team-member-now ${now.tone}` : "team-member-type", now.text || type);
  line.title = now.text || type;
  who.appendChild(line);
  row.append(keeperEl("i", "team-dot"), who);
  if (meta) row.appendChild(keeperEl("span", "team-member-meta", meta));
  row.append(keeperEl("span", `team-badge ${now.tone === "warn" ? "needs" : st.id}`, now.tone === "warn" ? "Needs you" : st.label));
  // A clash team's member is a session of its own.
  if (m.backendType === "clash" && m.sessionId && !m.lead) {
    const go = teamButton("", "small icon-only", `Open ${m.name}'s session`, () => openSession(m.sessionId));
    go.innerHTML = svgIcon("terminal", 12);
    go.setAttribute("aria-label", `Open ${m.name}'s session`);
    row.appendChild(go);
  }
  const joined = teamAgo(m.joinedAt);
  const active = m.activeAt ? teamAgo(m.activeAt) : "";
  row.title = [type, joined ? `joined ${joined}` : "", active ? `last active ${active}` : ""].filter(Boolean).join(" · ");
  return row;
}

const TEAM_STEP_MARKS = { current: "", failed: "✗", done: "✓" };

/// A teammate on the team tab: its row, and under it — a click away — what
/// it was asked, its latest steps and its answer (teams.js teammateCard).
/// `sh.openMates` keeps which are open across repaints.
function teamMateBlock(m, live, sh) {
  const card = teammateCard(m);
  if (!card) {
    const plain = keeperEl("div", `team-mate ${teamColorClass(m.color)}${m.lead ? " lead" : ""}`);
    plain.appendChild(teamMemberRow(m, live));
    return plain;
  }
  const meta = [card.tools ? `${card.tools} step${card.tools === 1 ? "" : "s"}` : "", card.when].filter(Boolean).join(" · ");
  const row = teamMemberRow(m, live, meta);
  const box = keeperEl("div", `team-mate ${teamColorClass(m.color)} ${card.status}${sh.openMates.has(m.name) ? " open" : ""}`);
  row.appendChild(keeperEl("span", "team-mate-chev", "›"));
  row.tabIndex = 0;
  row.setAttribute("role", "button");
  const toggle = () => {
    const open = box.classList.toggle("open");
    if (open) sh.openMates.add(m.name);
    else sh.openMates.delete(m.name);
    row.setAttribute("aria-expanded", String(open));
  };
  row.setAttribute("aria-expanded", String(sh.openMates.has(m.name)));
  row.onclick = toggle;
  row.onkeydown = (e) => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      toggle();
    }
  };
  const more = keeperEl("div", "team-mate-more");
  const runs = (text) => {
    const p = keeperEl("p", "team-mate-text");
    for (const r of teamTextRuns(text)) p.appendChild(r.code ? keeperEl("code", "", r.text) : document.createTextNode(r.text));
    return p;
  };
  if (card.asked) {
    const asked = runs(card.asked);
    asked.classList.add("asked");
    asked.classList.toggle("open", sh.openAsked.has(m.name));
    asked.title = "Click to show all of it";
    asked.onclick = () => {
      if (asked.classList.toggle("open")) sh.openAsked.add(m.name);
      else sh.openAsked.delete(m.name);
    };
    more.append(keeperEl("div", "team-mate-k", "Asked"), asked);
  }
  if (card.steps.length) {
    more.appendChild(keeperEl("div", "team-mate-k", card.earlier ? `Latest steps · ${card.earlier} earlier` : "Steps"));
    const list = keeperEl("ol", "team-mate-steps");
    for (const st of card.steps) {
      const li = keeperEl("li", st.current ? "current" : st.failed ? "failed" : "");
      const mark = keeperEl("span", "team-step-mark", st.current ? TEAM_STEP_MARKS.current : st.failed ? TEAM_STEP_MARKS.failed : TEAM_STEP_MARKS.done);
      const text = keeperEl("span", "team-step-text", st.text);
      text.title = [st.text, st.aside].filter(Boolean).join("\n");
      li.append(mark, text, keeperEl("span", "team-step-at", st.offset));
      if (st.aside) li.appendChild(keeperEl("code", "team-step-aside", st.aside.replace(/^`|`$/g, "")));
      list.appendChild(li);
    }
    more.appendChild(list);
  }
  if (card.answer) {
    const ans = keeperEl("div", `team-mate-answer wf-md${sh.openAsked.has(`${m.name}:answer`) ? " open" : ""}`);
    renderMarkdown(ans, card.answer, { agent: true });
    const all = keeperEl("button", "act-btn small team-mate-all", sh.openAsked.has(`${m.name}:answer`) ? "Show less" : "Show all");
    all.onclick = () => {
      const open = ans.classList.toggle("open");
      if (open) sh.openAsked.add(`${m.name}:answer`);
      else sh.openAsked.delete(`${m.name}:answer`);
      all.textContent = open ? "Show less" : "Show all";
    };
    more.append(keeperEl("div", "team-mate-k", "Answer"), ans, all);
  }
  if (card.error) more.append(keeperEl("div", "team-mate-k", "Stopped by"), runs(card.error));
  box.append(row, more);
  return box;
}

/// **Stop team…**: stash the lead after the guard's question; its
/// teammates stop with it.
async function stopTeam(sid) {
  const s = state.sessions.find((x) => x.id === sid);
  if (!s || !s.is_running) return;
  const ok = await teamGuard(s, "stash");
  if (ok === false) return;
  if (ok === null && !(await uiConfirm(`Stop “${displayName(s)}”? The lead is stashed and stays resumable.`, "Stop"))) return;
  try {
    await invoke("stash_session", { sessionId: sid });
    flashToast(`${displayName(s)} stopped — Resume the lead to start the team again`);
  } catch (e) {
    // The lead still runs: its tab stays.
    uiAlert(`Could not stop the team: ${e}`);
    return;
  }
  dropTerminal(sid);
  await refreshSessions();
}

const TEAM_TASK_MARKS = { working: "◐", pending: "○", done: "✓" };

function teamTaskRow(t) {
  const row = keeperEl("div", `team-task ${t.state.id}`);
  const text = keeperEl("div", "team-task-text");
  text.appendChild(keeperEl("span", "team-task-subject", t.subject || `Task ${t.id}`));
  const meta = [];
  if (t.state.id === "working" && t.activeForm) meta.push(t.activeForm);
  if (t.owner) meta.push(t.owner);
  if (t.blockedBy.length) meta.push(`waits on #${t.blockedBy.join(", #")}`);
  if (meta.length) text.appendChild(keeperEl("span", "team-task-meta", meta.join(" · ")));
  row.append(keeperEl("span", "team-task-mark", TEAM_TASK_MARKS[t.state.id] || "○"), text, keeperEl("span", "team-task-id", `#${t.id}`));
  if (t.description) row.title = t.description;
  return row;
}

function teamTimelineRow(e) {
  const row = keeperEl("div", `team-msg ${e.kind}`);
  const head = keeperEl("div", "team-msg-head");
  head.appendChild(keeperEl("span", `team-msg-from ${teamColorClass(e.color)}`, e.from));
  if (e.to) head.appendChild(keeperEl("span", "team-msg-to", `→ ${e.to}`));
  if (e.kind === "event") head.appendChild(keeperEl("span", `team-event ${e.tone}`, e.label));
  const at = keeperEl("time", "team-msg-at", teamAgo(e.at));
  at.title = e.at;
  head.append(keeperEl("span", "spacer"), at);
  row.appendChild(head);
  const text = e.kind === "event" ? e.summary || e.text : e.text || e.summary;
  if (e.kind === "message" && e.summary && e.text) row.appendChild(keeperEl("div", "team-msg-summary", e.summary));
  if (text) {
    const p = keeperEl("p", "team-msg-text");
    for (const r of teamTextRuns(text)) p.appendChild(r.code ? keeperEl("code", "", r.text) : document.createTextNode(r.text));
    p.title = "Click to show all of it";
    p.onclick = () => p.classList.toggle("open");
    row.appendChild(p);
  }
  return row;
}

/// The Inspector's Team card for a lead: its line, what it waits on you
/// for, its teammates, and a way to the team tab.
function paintDetailsTeam(s) {
  const box = $("d-team");
  if (!box) return;
  const got = teamLive.get(s.id);
  const live = got && got.live;
  const show = !!(s.team || Number(s.teammates) > 0 || (live && (live.members || []).length));
  box.classList.toggle("hidden", !show);
  if (!show) return;
  const sig = JSON.stringify([live, s.is_running, s.team, s.teammates, got && got.error]);
  if (box._sig === sig) return;
  box._sig = sig;
  box.replaceChildren();
  const head = keeperEl("div", "team-card-head");
  head.appendChild(keeperEl("h4", "", "Team"));
  const presetId = (live && live.team.preset) || s.team;
  if (presetId) head.appendChild(keeperEl("span", "ins-chip", teamPresetName(presetId)));
  box.appendChild(head);
  const n = Number(s.teammates) || 0;
  const line = live && (live.members || []).length ? teamSummary(live).line : n ? `${n} teammate${n === 1 ? "" : "s"}` : s.is_running ? "No teammates yet" : "Stopped";
  box.appendChild(keeperEl("p", "team-card-line", line));
  for (const note of teamCardNotes(live, s)) box.appendChild(teamNote(note, s.id));
  if (live) {
    const mates = (live.members || []).filter((m) => !m.lead);
    const list = keeperEl("div", "team-card-members");
    for (const m of mates.slice(0, 6)) list.appendChild(teamMemberRow(m));
    if (mates.length > 6) list.appendChild(keeperEl("p", "hint", `and ${mates.length - 6} more`));
    box.appendChild(list);
  }
  box.appendChild(teamButton("Open team", "small", "Its teammates, tasks and messages, live", () => openTeamTab(s)));
}

/// A lead's teammate count, on its session row.
function teamCountChip(s, n) {
  const chip = keeperEl("span", "team-chip");
  chip.innerHTML = `${svgIcon("users", 10)}${n}`;
  chip.title = `Leads a team of ${n} teammate${n === 1 ? "" : "s"} — click to open the team`;
  chip.onclick = (ev) => {
    ev.stopPropagation();
    openTeamTab(s);
  };
  return chip;
}

/// Before `action` ends a lead's teammates: ask, naming how many. Null when
/// it leads none (nothing was asked), else whether to go ahead. The count is
/// `team_guard`'s, or the row's own when that fails.
async function teamGuard(s, action) {
  if (!s || !(s.team || Number(s.teammates) > 0)) return null;
  let n = Number(s.teammates) || 0;
  let resumes = !!s.team_resumes;
  try {
    ({ activeTeammates: n, resumes } = await invoke("team_guard", { sessionId: s.id }));
  } catch (e) {
    console.error("team_guard failed:", e);
  }
  const q = teamGuardQuestion(action, displayName(s), n, resumes);
  if (!q) return null;
  return (await uiChoice({ message: q.message, detail: q.detail, choices: [{ label: q.ok, value: true, danger: true }] })) === true;
}

/// Opening a stopped lead resumes it without its teammates: say so.
function noteTeamResume(s) {
  const text = teamResumeNotice(s);
  if (text) flashToast(`${displayName(s)}: ${text}`);
}
