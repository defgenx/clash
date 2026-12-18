// Pure model of the Skills page (app/skills.js): one row per skill, one
// chip per agent CLI, the groups, filters and search, and what a copy
// offers. No DOM. The backend (`list_skills`, infrastructure::skill_admin)
// groups the copies; docs/gui.md → *Skills*.
(function () {
  const reg = () => (typeof module !== "undefined" && module.exports ? require("./agents.js") : window);

  const STATES = {
    current: { glyph: "✓", title: "current — what clash ships" },
    edited: { glyph: "✎", title: "hand-edited since clash wrote it" },
    outdated: { glyph: "⚠", title: "outdated — refreshed at the next start" },
    missing: { glyph: "—", title: "not installed" },
    present: { glyph: "", title: "installed" },
    off: { glyph: "⏸", title: "turned off — no agent reads it" },
    plugin: { glyph: "", title: "from a plugin" },
  };

  /// The chips of one row, in harness order. A harness whose skills folder
  /// does not exist sends no copy and gets no chip; a skill not clash's gets
  /// a chip only where it is installed.
  function skillChips(skill) {
    const copies = new Map((skill.copies || []).map((c) => [c.agent, c]));
    const out = [];
    for (const h of reg().agentList()) {
      const c = copies.get(h.id);
      if (!c) continue;
      const s = STATES[c.state] || STATES.present;
      out.push({ agent: h.id, short: h.short, state: c.state, glyph: s.glyph, title: `${h.label}: ${s.title}` });
    }
    return out;
  }

  /// Something about this skill wants attention: a copy of clash's that is
  /// not what clash ships.
  function skillNeedsAttention(skill) {
    return !!skill.managed && (skill.copies || []).some((c) => c.state === "edited" || c.state === "outdated");
  }

  /// Turned off for every agent CLI that has it.
  const skillOff = (skill) => (skill.copies || []).length > 0 && skill.copies.every((c) => c.state === "off");

  /// The harnesses the viewer's switch offers (those with a copy on disk),
  /// and which one opens: the remembered pick when it has a copy, else the
  /// first copy that needs attention, else the first copy.
  function skillViewerChoice(skill, remembered) {
    const onDisk = skillChips(skill).filter((c) => c.state !== "missing");
    const agents = onDisk.map((c) => c.agent);
    let pick = agents.includes(remembered) ? remembered : "";
    if (!pick) pick = (onDisk.find((c) => c.state === "edited" || c.state === "outdated") || onDisk[0] || {}).agent || "";
    return { agents, pick };
  }

  /// Rows under their headings: clash's, yours, those turned off, then one
  /// group per plugin.
  function skillGroups(skills) {
    const groups = [
      { id: "clash", title: "clash's own", skills: skills.filter((s) => s.managed) },
      { id: "yours", title: "Yours", skills: skills.filter((s) => s.source === "yours" && !skillOff(s)) },
      { id: "off", title: "Turned off", skills: skills.filter((s) => s.source === "yours" && skillOff(s)) },
    ];
    const plugins = new Map();
    for (const s of skills.filter((x) => x.source === "plugin")) {
      if (!plugins.has(s.plugin)) plugins.set(s.plugin, []);
      plugins.get(s.plugin).push(s);
    }
    for (const [name, list] of plugins) groups.push({ id: `plugin:${name}`, title: `Plugin · ${name}`, skills: list });
    return groups.filter((g) => g.skills.length);
  }

  /// The filter segments, with how many skills each holds.
  const SKILL_FILTERS = [
    { id: "all", label: "All" },
    { id: "clash", label: "clash's" },
    { id: "yours", label: "Yours" },
    { id: "plugin", label: "Plugins" },
    { id: "off", label: "Off" },
    { id: "attention", label: "Edited" },
  ];

  function skillInFilter(skill, filter) {
    switch (filter) {
      case "clash":
        return !!skill.managed;
      case "yours":
        return skill.source === "yours" && !skillOff(skill);
      case "plugin":
        return skill.source === "plugin";
      case "off":
        return (skill.copies || []).some((c) => c.state === "off");
      case "attention":
        return skillNeedsAttention(skill);
      default:
        return true;
    }
  }

  /// The segments to show (empty ones but All left out), with counts.
  function skillFilterCounts(skills) {
    return SKILL_FILTERS.map((f) => ({ ...f, count: skills.filter((s) => skillInFilter(s, f.id)).length })).filter(
      (f) => f.id === "all" || f.count > 0
    );
  }

  /// Whether a skill matches the search: every word in its name, plugin or
  /// description.
  function skillMatches(skill, query) {
    const hay = `${skill.name} ${skill.plugin || ""} ${skill.description || ""}`.toLowerCase();
    return String(query || "")
      .toLowerCase()
      .split(/\s+/)
      .filter(Boolean)
      .every((w) => hay.includes(w));
  }

  /// The skills a filter and a search keep, in their groups.
  const visibleSkillGroups = (skills, filter, query) =>
    skillGroups(skills.filter((s) => skillInFilter(s, filter) && skillMatches(s, query)));

  /// What the viewer offers for `agent`'s copy of `skill`, given the agent
  /// CLIs installed. The same table as application::skill_admin::allowed:
  /// clash's skills are only restored, a plugin's only copied.
  function skillActions(skill, agent, installed) {
    const copy = (skill.copies || []).find((c) => c.agent === agent);
    if (!copy) return [];
    const others = (installed || []).filter((a) => a !== agent && !(skill.copies || []).some((c) => c.agent === a && c.state !== "missing"));
    const out = [];
    if (copy.state !== "missing" && copy.state !== "plugin") out.push({ id: "edit" });
    if (copy.state !== "missing") out.push({ id: "reveal" });
    if (skill.managed) {
      if (copy.state === "edited" || copy.state === "outdated") out.push({ id: "compare" }, { id: "restore" });
      return out;
    }
    if (copy.state !== "off") for (const to of others) out.push({ id: "copy", to });
    if (skill.source === "yours") out.push({ id: copy.state === "off" ? "on" : "off" });
    return out;
  }

  /// The new-skill dialog's checks, before the backend's own: a folder name
  /// and a description.
  function newSkillProblem(name, description, existing) {
    const n = String(name || "").trim();
    if (!n) return "Give the skill a name.";
    if (!/^[a-z0-9][a-z0-9-]{0,63}$/.test(n)) return "A name is lowercase letters, digits and dashes, like deploy-check.";
    if (n.startsWith("clash-")) return "Names starting with clash- are clash's own.";
    if ((existing || []).includes(n)) return `A skill named ${n} already exists.`;
    if (!String(description || "").trim()) return "Say when an agent should use it: that is how it picks the skill.";
    return "";
  }

  const api = {
    skillChips,
    skillNeedsAttention,
    skillOff,
    skillViewerChoice,
    skillGroups,
    SKILL_FILTERS,
    skillInFilter,
    skillFilterCounts,
    skillMatches,
    visibleSkillGroups,
    skillActions,
    newSkillProblem,
  };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
