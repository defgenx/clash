// Pure agent-choice model for workflow launches — whether a start asks at all
// (the `ask` setting), which agent CLIs it may run on, which are greyed out
// because their binary does not resolve, and which one is pre-selected. No
// DOM here: app.js renders it (the launch picker and the composers' agent
// row), gui/tests/wf_agent.test.js exercises it.
//
// The backend stays the authority: `launch_agent` refuses an unavailable
// binary, so a stale "available" here costs an error, never a broken spawn.
(function () {
  const reg = () => (typeof module !== "undefined" && module.exports ? require("./agents.js") : window);

  /// The agents `get_agent_settings` sent, else the registry's.
  function agentsOf(settings) {
    return Array.isArray(settings.agents) && settings.agents.length ? settings.agents : reg().agentList();
  }

  /// Every agent a session can run on — workflow or plain — each with
  /// whether it can be picked right now. Availability that never arrived
  /// (the command failed) counts as available rather than greying out a
  /// working agent.
  function wfAgentChoices(settings = {}) {
    return agentsOf(settings).map((a) => {
      const reason = reg().agentNotFound(a);
      return { value: a.id, label: a.label, detail: a.fullName || a.label, available: !reason, reason };
    });
  }

  /// The pre-selected agent: the item's own (the last one it was started on),
  /// else the global workflow agent, else the base one — unless that one is
  /// unavailable, in which case the first agent that is. With nothing
  /// available the preference stands, so the backend's refusal names the
  /// binary that is missing.
  function wfAgentDefault(itemAgent, settings = {}) {
    const agents = agentsOf(settings);
    const choices = wfAgentChoices(settings);
    const global = settings.workflowAgent === "ask" ? "" : settings.workflowAgent;
    const base = (agents.find((a) => a.base) || agents[0] || {}).id || "";
    const want = itemAgent || global || base;
    const hit = choices.find((c) => c.value === want && c.available);
    if (hit) return hit.value;
    const any = choices.find((c) => c.available);
    return any ? any.value : want;
  }

  /// Mirror of `workflow::agent_asks`: a start asks which agent to run on
  /// when the item's setting, else the global one, is `ask`. A global setting
  /// that never arrived counts as `ask`, the shipped default.
  function wfAgentAsks(itemSetting, settings = {}) {
    return (itemSetting || settings.workflowAgent || "ask") === "ask";
  }

  /// The agent a start runs on without asking — the item's fixed setting,
  /// else the global one. Only meaningful when `wfAgentAsks` is false.
  function wfFixedAgent(itemSetting, settings = {}) {
    return itemSetting && itemSetting !== "ask" ? itemSetting : settings.workflowAgent;
  }

  const api = { wfAgentChoices, wfAgentDefault, wfAgentAsks, wfFixedAgent };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
