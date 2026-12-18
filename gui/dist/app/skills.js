// ── Skills ──────────────────────────────────────────────────────────────
// A page over the workspace, like Insights: every skill of every agent CLI
// — clash's, yours, your plugins' and those turned off — to read, edit,
// copy to another agent CLI, turn off and on, restore, or make anew. The
// model is skills-view.js, the disk infrastructure::skill_admin
// (docs/gui.md → Skills).

let skillsPage = null;
/// Kept while the page is put away: the search, the filter, the skill shown
/// and which agent CLI's copy of it.
const skillsUi = { query: "", filter: "all", key: "", agent: "", compare: false };
let skillsList = [];

/// Put every page over the workspace away (Inbox, Insights, Machines,
/// Skills) but `keep`.
function closePages(keep = "") {
  if (keep !== "inbox") closeInbox();
  if (keep !== "insights") closeInsights();
  if (keep !== "machines") closeMachines();
  if (keep !== "skills") closeSkills();
}

/// Open the Skills page, on `key` when given.
function openSkills(key = "") {
  closePages("skills");
  if (key) skillsUi.key = key;
  if (!skillsPage) {
    skillsPage = $("skills-page-body");
    $("skills-page").classList.remove("hidden");
    $("skills-btn").classList.add("open");
  }
  return loadSkills();
}

function closeSkills() {
  if (!skillsPage) return;
  skillsPage = null;
  $("skills-page").classList.add("hidden");
  $("skills-btn").classList.remove("open");
  $("skills-page-body").innerHTML = "";
}

function toggleSkills() {
  if (skillsPage) closeSkills();
  else openSkills();
}

/// Read the list again and repaint, keeping the skill shown.
async function loadSkills() {
  const el = skillsPage;
  if (!el) return;
  if (!el.querySelector(".skills-list")) el.innerHTML = loaderMarkup("Reading the skills…", { rows: 4 });
  try {
    skillsList = await invoke("list_skills");
  } catch (e) {
    el.innerHTML = `<p class='hint'>Could not read the skills: ${escapeHtml(e)}</p>`;
    return;
  }
  if (skillsPage === el) paintSkills(el);
}

/// The agent CLIs with a skills folder, from the copies listed.
const skillsInstalled = () => [...new Set(skillsList.flatMap((s) => (s.copies || []).map((c) => c.agent)))];

/// The header (title, search, filters, New skill) and the two columns.
function paintSkills(el) {
  let shell = el._skills;
  if (!shell) {
    el.innerHTML = "";
    el.classList.add("skills-page");
    const head = document.createElement("div");
    head.className = "skills-page-head";
    const title = document.createElement("div");
    title.className = "skills-page-title";
    title.innerHTML =
      "<h2>Skills</h2><p class='hint'>What your agent CLIs can run: clash's own, yours and your plugins'. Turning one off sets it aside where no agent reads it; turning it on puts it back.</p>";
    const add = document.createElement("button");
    add.className = "act-btn primary";
    add.innerHTML = `${svgIcon("plus", 12)}<span>New skill…</span>`;
    add.onclick = () => newSkillFlow();
    const refresh = document.createElement("button");
    refresh.className = "icon-btn";
    refresh.title = "Read the skills folders again";
    refresh.innerHTML = svgIcon("reload", 13);
    refresh.onclick = () => busyButton(refresh, loadSkills);
    const acts = document.createElement("div");
    acts.className = "skills-page-acts";
    acts.append(refresh, add);
    head.append(title, acts);
    const bar = document.createElement("div");
    bar.className = "skills-bar";
    const search = document.createElement("input");
    search.type = "search";
    search.className = "skills-search";
    search.placeholder = "Search the skills";
    search.spellcheck = false;
    search.value = skillsUi.query;
    search.oninput = () => {
      skillsUi.query = search.value;
      paintSkills(el);
    };
    const seg = document.createElement("div");
    seg.className = "wf-seg skills-filters";
    bar.append(search, seg);
    const wrap = document.createElement("div");
    wrap.className = "skills-wrap";
    const list = document.createElement("div");
    list.className = "skills-list";
    const content = document.createElement("div");
    content.className = "skills-content";
    wrap.append(list, content);
    el.append(head, bar, wrap);
    shell = el._skills = { seg, list, content, shown: "" };
  }
  shell.seg.replaceChildren(
    ...skillFilterCounts(skillsList).map((f) => {
      const b = document.createElement("button");
      b.type = "button";
      b.classList.toggle("on", f.id === skillsUi.filter);
      b.innerHTML = `${escapeHtml(f.label)} <span class="skills-count">${f.count}</span>`;
      b.onclick = () => {
        skillsUi.filter = f.id;
        paintSkills(el);
      };
      return b;
    })
  );
  const groups = visibleSkillGroups(skillsList, skillsUi.filter, skillsUi.query);
  const rows = [];
  let selected = null;
  for (const g of groups) {
    const gh = document.createElement("div");
    gh.className = "skills-group";
    gh.textContent = g.title;
    rows.push(gh);
    for (const skill of g.skills) {
      const row = document.createElement("div");
      row.className = `skills-row${skillNeedsAttention(skill) ? " attention" : ""}${skill.key === skillsUi.key ? " active" : ""}`;
      row.innerHTML =
        `<div class="skills-row-name">${escapeHtml(skill.name)}</div>` +
        `<div class="skills-chips">${skillChipsHtml(skill)}</div>` +
        `<div class="skills-row-desc">${escapeHtml((skill.description || "").slice(0, 140))}</div>`;
      row.onclick = () => {
        skillsUi.key = skill.key;
        skillsUi.compare = false;
        paintSkills(el);
      };
      rows.push(row);
      if (skill.key === skillsUi.key) selected = skill;
    }
  }
  if (!rows.length) {
    const p = document.createElement("p");
    p.className = "hint skills-none";
    p.textContent = skillsList.length ? "No skill matches." : "No skills yet — clash installs its own at startup.";
    rows.push(p);
  }
  shell.list.replaceChildren(...rows);
  if (!selected) {
    selected = groups[0] && groups[0].skills[0];
    if (selected) {
      skillsUi.key = selected.key;
      shell.list.querySelector(".skills-row")?.classList.add("active");
    }
  }
  const { pick } = selected ? skillViewerChoice(selected, skillsUi.agent) : { pick: "" };
  const sig = selected ? JSON.stringify([selected, pick, skillsUi.compare]) : "";
  if (sig === shell.shown) return;
  shell.shown = sig;
  if (!selected) shell.content.replaceChildren();
  else showSkill(shell.content, selected);
}

function skillChipsHtml(skill) {
  return skillChips(skill)
    .map((c) => `<span class="skills-chip st-${c.state}" title="${escapeHtml(c.title)}">${c.short}${c.glyph ? ` ${c.glyph}` : ""}</span>`)
    .join("");
}

/// What the page says about the copy shown, by its state.
function skillCopyNote(skill, copy, version) {
  const v = version ? ` (v${version})` : "";
  if (skill.managed) {
    if (copy.state === "current") return `clash's own${v} — written for this agent CLI and kept up to date at every start.`;
    if (copy.state === "outdated") return `clash's own${v} — an older version, refreshed at the next start.`;
    return `clash's own${v} — edited by hand. Settings › Skills you edited says what an upgrade does to it.`;
  }
  if (copy.state === "plugin") return `From the ${skill.plugin} plugin: it comes and goes with the plugin (Claude Code's /plugin).`;
  if (copy.state === "off") return "Turned off: set aside in clash's data folder, where no agent reads it.";
  return "Yours: in this agent CLI's skills folder.";
}

/// The viewer: name and chips, the copy switch, what can be done, then the text.
async function showSkill(content, skill) {
  const { agents, pick } = skillViewerChoice(skill, skillsUi.agent);
  if (!pick) {
    content.innerHTML = "<p class='hint'>Not installed for any agent CLI yet — clash installs it at the next start.</p>";
    return;
  }
  content.innerHTML = loaderMarkup("Reading the skill…");
  let doc;
  try {
    doc = await invoke("get_skill", { name: skill.key, agent: pick });
  } catch (e) {
    content.innerHTML = `<p class='hint'>Could not read it: ${escapeHtml(e)}</p>`;
    return;
  }
  if (skillsUi.key !== skill.key) return;
  const copy = (skill.copies || []).find((c) => c.agent === pick) || {};
  const { name: fmName, description: fmDesc, body } = skillFrontmatter(doc.text);
  const head = document.createElement("div");
  head.className = "skills-head";
  const h = document.createElement("h2");
  h.textContent = fmName || skill.name;
  h.insertAdjacentHTML("beforeend", skillChipsHtml(skill));
  head.appendChild(h);
  if (fmDesc || skill.description) {
    const d = document.createElement("p");
    d.className = "skills-head-desc";
    d.textContent = fmDesc || skill.description;
    head.appendChild(d);
  }
  const tools = document.createElement("div");
  tools.className = "skills-tools";
  if (agents.length > 1) {
    const sw = document.createElement("div");
    sw.className = "wf-seg skills-switch";
    for (const a of agentList().filter((x) => agents.includes(x.id))) {
      const b = document.createElement("button");
      b.type = "button";
      b.classList.toggle("on", a.id === pick);
      b.textContent = a.label;
      b.title = `Show the ${a.label} copy`;
      b.onclick = () => {
        skillsUi.agent = a.id;
        skillsUi.compare = false;
        paintSkills(skillsPage);
      };
      sw.appendChild(b);
    }
    tools.appendChild(sw);
  }
  for (const act of skillActions(skill, pick, skillsInstalled())) tools.appendChild(skillActionButton(skill, pick, doc, act));
  head.appendChild(tools);
  const note = document.createElement("p");
  note.className = `skills-note st-${copy.state}`;
  const plan = skill.managed ? await invoke("get_skills_plan").catch(() => null) : null;
  note.textContent = skillCopyNote(skill, copy, plan && plan.version);
  head.appendChild(note);
  const parts = [head];
  if (skillsUi.compare && doc.changes) {
    const diff = document.createElement("div");
    diff.className = "skills-diff";
    renderUnifiedDiff(diff, doc.changes);
    parts.push(diff);
  }
  if (doc.passages?.length) {
    const det = document.createElement("details");
    det.className = "skills-varies";
    det.innerHTML = `<summary>Written for ${escapeHtml(agentLabel(pick))} only (${doc.passages.length})</summary>`;
    for (const passage of doc.passages) {
      const md = document.createElement("div");
      md.className = "wf-md skills-varies-passage";
      renderMarkdown(md, passage);
      det.appendChild(md);
    }
    parts.push(det);
  }
  const md = document.createElement("div");
  md.className = "wf-md";
  renderMarkdown(md, body);
  const tokens = new Set(doc.tokens || []);
  if (tokens.size) for (const code of md.querySelectorAll("code")) if (tokens.has(code.textContent.trim())) code.classList.add("skills-token");
  parts.push(md);
  content.replaceChildren(...parts);
}

/// One of skillActions' buttons, each running its command and repainting.
function skillActionButton(skill, agent, doc, act) {
  const b = document.createElement("button");
  b.type = "button";
  b.className = "act-btn small";
  const label = (icon, text) => (b.innerHTML = `${svgIcon(icon, 12)}<span>${escapeHtml(text)}</span>`);
  const run = (fn) => (b.onclick = (ev) => busyButton(b, () => fn(ev).catch((e) => uiAlert(`${e}`))));
  switch (act.id) {
    case "edit":
      label("pencil", "Edit");
      b.title = doc.path;
      b.onclick = (ev) => openScratchInEditor({ path: doc.path, title: skill.name }, ev.clientX, ev.clientY);
      break;
    case "reveal":
      label("folder", "Show in folder");
      run(() => invoke("explorer_reveal", { path: doc.path }));
      break;
    case "compare":
      label("diff", skillsUi.compare ? "Hide changes" : "Compare with clash's");
      b.classList.toggle("on", skillsUi.compare);
      b.onclick = () => {
        skillsUi.compare = !skillsUi.compare;
        skillsPage._skills.shown = "";
        paintSkills(skillsPage);
      };
      break;
    case "restore":
      label("history", "Restore clash's version");
      run(async () => {
        const ok = await uiDialog({
          message: `Write clash's ${skill.name} over this ${agentLabel(agent)} copy?`,
          detail: "Your edits to it are lost: Compare with clash's shows them first.",
          okLabel: "Restore",
          danger: true,
        });
        if (!ok) return;
        await invoke("skill_restore", { agent, name: skill.name });
        flashToast(`${skill.name} is clash's again for ${agentLabel(agent)}`);
        skillsUi.compare = false;
        await loadSkills();
      });
      break;
    case "copy":
      label("copy", `Copy to ${agentLabel(act.to)}`);
      b.title = `Copy this skill's folder into ${agentLabel(act.to)}'s skills — its tool names may differ there`;
      run(async () => {
        const path = await invoke("skill_copy", { name: skill.key, from: agent, to: act.to });
        flashToast(`Copied to ${agentLabel(act.to)} — ${path}`);
        await loadSkills();
      });
      break;
    case "off":
      label("pause", "Turn off");
      b.title = "Set it aside in clash's data folder: no agent reads it until you turn it on";
      run(async () => {
        await invoke("skill_set_on", { agent, name: skill.key, on: false });
        flashToast(`${skill.name} is off for ${agentLabel(agent)}`);
        await loadSkills();
      });
      break;
    case "on":
      label("zap", "Turn on");
      b.classList.add("primary");
      run(async () => {
        await invoke("skill_set_on", { agent, name: skill.key, on: true });
        flashToast(`${skill.name} is on for ${agentLabel(agent)}`);
        await loadSkills();
      });
      break;
  }
  return b;
}

/// Make a skill: name, when to use it, what to do, for which agent CLI.
/// Written, then opened in the editor and on the page.
function newSkillFlow() {
  const installed = agentList().filter((a) => skillsInstalled().includes(a.id));
  if (!installed.length) return uiAlert("No agent CLI is installed: a skill goes in one's skills folder.");
  const d = keeperDialog("New skill", false);
  d.box.classList.add("skills-new");
  d.save.textContent = "Create";
  let agent = installed.some((a) => a.id === skillsUi.agent) ? skillsUi.agent : installed[0].id;
  const name = keeperEl("input");
  name.type = "text";
  name.placeholder = "deploy-check";
  name.spellcheck = false;
  keeperField(d.body, "Name", name, "Its folder name: lowercase letters, digits and dashes.");
  const desc = keeperEl("textarea");
  desc.rows = 2;
  desc.placeholder = "Checks a deploy before it goes out. Use when the user asks to deploy or release.";
  keeperField(d.body, "When to use it", desc, "The description an agent reads to decide when the skill applies.");
  const steps = keeperEl("textarea", "skills-new-steps");
  steps.rows = 7;
  steps.placeholder = "1. Read the release notes…\n2. …";
  keeperField(d.body, "What to do", steps, "Markdown. Optional: you can write it in the editor next.");
  if (installed.length > 1) keeperField(d.body, "For", keeperSegmented(installed.map((a) => ({ id: a.id, label: a.label })), agent, (id) => (agent = id)));
  setTimeout(() => name.focus(), 0);
  d.save.onclick = () =>
    busyButton(d.save, async () => {
      const taken = skillsList.filter((s) => (s.copies || []).some((c) => c.agent === agent)).map((s) => s.key);
      const problem = newSkillProblem(name.value, desc.value, taken);
      if (problem) return d.fail(problem);
      try {
        const path = await invoke("skill_create", { agent, name: name.value.trim(), description: desc.value, instructions: steps.value });
        d.close();
        flashToast(`Created ${name.value.trim()} — ${path}`);
        skillsUi.agent = agent;
        await openSkills(name.value.trim());
        openScratchInEditor({ path, title: name.value.trim() });
      } catch (e) {
        d.fail(`${e}`);
      }
    });
}

/// Split a SKILL.md into its frontmatter's `name` / `description` and the
/// markdown body. A file without frontmatter is all body.
function skillFrontmatter(text) {
  const m = /^---\r?\n([\s\S]*?)\r?\n---\r?\n?/.exec(text || "");
  if (!m) return { name: "", description: "", body: text || "" };
  const field = (k) => {
    const f = new RegExp(`^${k}:\\s*(.*)$`, "m").exec(m[1]);
    return f ? f[1].trim().replace(/^["']|["']$/g, "") : "";
  };
  return { name: field("name"), description: field("description"), body: text.slice(m[0].length) };
}

$("skills-btn").innerHTML = svgIcon("book", 13);
$("skills-btn").onclick = (e) => {
  e.stopPropagation();
  toggleSkills();
};
$("skills-close").onclick = () => closeSkills();
