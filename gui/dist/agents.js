// The agent CLIs clash runs, as the backend describes them
// (`application::harness::Descriptor`; on the desktop also how each stands
// here: installed, its binary, its setting keys). One registry for both
// pages, so no other script lists the agents: the desktop fills it from
// `get_agent_settings`, the phone from every `/api/state`. A new harness
// needs nothing here (docs/harnesses.md). Tested in gui/tests/agents.test.js.
(function () {
  let list = [];

  const str = (v, max) => (typeof v === "string" ? v.slice(0, max) : "");

  /// One entry as this page may use it. The phone takes the list from any
  /// paired machine's answer, so it is read as untrusted input.
  function cleanAgent(a) {
    if (!a || typeof a.id !== "string" || !/^[a-z0-9-]{1,32}$/.test(a.id)) return null;
    const out = { ...a, label: str(a.label, 40) || a.id, short: str(a.short, 6), title: str(a.title, 80) };
    for (const k of ["fullName", "mark", "hue", "newline", "bin", "enable"]) out[k] = str(a[k], k === "bin" || k === "enable" ? 400 : 40);
    out.mark = out.mark.slice(0, 2);
    out.newline = out.newline.slice(0, 4);
    const modes = Array.isArray(a.startModes) ? a.startModes.slice(0, 12) : [];
    out.startModes = modes.map((m) => ({ name: str(m && m.name, 40), label: str(m && m.label, 40), detail: str(m && m.detail, 120) })).filter((m) => m.name && m.label);
    return out;
  }

  /// Replace the registry. A missing or empty list keeps the last one: a
  /// failed fetch must not make every agent unknown.
  function setAgents(next) {
    const clean = Array.isArray(next) ? next.map(cleanAgent).filter(Boolean) : [];
    if (clean.length) list = clean;
    return list;
  }

  /// Every agent, in clash's order.
  const agentList = () => list;
  const agentInfo = (id) => list.find((a) => a.id === id) || null;
  /// The agent clash falls back to: what an empty or unknown id means.
  const baseAgent = () => (list.find((a) => a.base) || list[0] || { id: "" }).id;
  /// `id`'s entry, the base agent's for an empty or unknown one.
  const agentOf = (id) => agentInfo(id) || agentInfo(baseAgent());

  function agentLabel(id) {
    const a = agentOf(id);
    return a ? a.label : id || "";
  }

  /// A row's badge: short tag, name and tooltip.
  function agentBadge(id) {
    const a = agentOf(id);
    return a ? { short: a.short, name: a.label, title: a.title } : { short: "", name: id || "", title: "" };
  }

  /// A row names its agent unless it is the base one.
  const showsAgent = (id) => !!id && id !== baseAgent();

  /// Whether `id` can be started here. Availability that never arrived counts
  /// as installed rather than greying out a working agent.
  function agentInstalled(id) {
    const a = agentInfo(id);
    return !a || a.installed !== false;
  }

  /// The modes a new session of `id` can start in, its own default first;
  /// empty when its command line sets none.
  function agentStartModes(id) {
    const a = agentOf(id);
    const modes = (a && a.startModes) || [];
    return modes.length ? [{ name: "", label: "Default", detail: "The mode its own settings say" }, ...modes] : [];
  }

  /// What Shift+Enter writes in its terminal: a line break, not a send.
  function agentNewline(id) {
    const a = agentOf(id);
    return a && a.newline ? a.newline : "\x1b\r";
  }

  /// Whether clash can follow its steps from a transcript file.
  function agentKeepsTranscript(id) {
    const a = agentOf(id);
    return !a || a.keepsTranscript !== false;
  }

  /// How `id` keeps a team member to its tool lists.
  function agentToolsNote(id) {
    const a = agentOf(id);
    const label = agentLabel(id);
    const e = (a && a.enforces) || {};
    if (e.tools && e.disallowed) return `${label} enforces both lists.`;
    if (e.tools) return `${label} enforces Tools; Never these tools is asked of the member in its brief.`;
    if (e.disallowed) return `${label} enforces Never these tools; Tools is asked of the member in its brief.`;
    return `${label} cannot enforce either list: the member is asked to keep to them in its brief.`;
  }

  /// Why the agent `a` (an entry) cannot be picked, or "" when it can.
  function agentNotFound(a) {
    if (!a || a.installed !== false) return "";
    return `${a.bin || a.id} not found — set the ${a.label} binary in Settings › ${a.label}`;
  }

  /// Why `id` cannot be picked, or "" when it can.
  const agentMissing = (id) => agentNotFound(agentInfo(id));

  /// `[{ value, label }]` for an agent picker, `extra` first.
  const agentChoices = (extra = []) => [...extra, ...list.map((a) => ({ value: a.id, label: a.label }))];

  /// The agent a setting key belongs to (its binary or a model), or "".
  function agentOfKey(key) {
    if (!key) return "";
    const a = list.find((x) => [x.binKey, x.leadKey, x.subagentKey].includes(key));
    return a ? a.id : "";
  }

  const api = {
    setAgents,
    agentList,
    agentInfo,
    baseAgent,
    agentLabel,
    agentBadge,
    showsAgent,
    agentInstalled,
    agentStartModes,
    agentNewline,
    agentKeepsTranscript,
    agentToolsNote,
    agentNotFound,
    agentMissing,
    agentChoices,
    agentOfKey,
  };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
