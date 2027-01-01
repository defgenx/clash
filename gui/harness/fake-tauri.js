// A fake Tauri backend for rendering gui/dist without clash: `window.__TAURI__`
// answered from fixtures.js. Must load before every app script (gui-shot.mjs
// injects both files into index.html). docs/gui-harness.md.
//
// Query parameters pick the look: `theme` (a THEMES id) and `layout` (a SidebarLayout id).
(function (root) {
  const F = root.HarnessFixtures;
  const params = new URLSearchParams((root.location && root.location.search) || "");
  const theme = params.get("theme") || "clash-dark";
  const layout = params.get("layout") || "classic";
  const ids = F.sessions.map((s) => s.id);

  const guiState = {
    workspaces: [{ name: "main", panes: [null], focused: 0, sessions: ids }],
    active: 0,
    // Seen, so neither the tour nor the setup checklist covers the window.
    tour: { seen: true, itemSeen: true },
    setup: { seen: true },
    sidebar: { open: { wf: true, keepers: true } },
  };

  /// Every command the harness answers. The boot path's are pinned by
  /// gui/tests/harness_fake.test.js; anything else answers `null` and is logged.
  const commands = {
    load_gui_state: () => JSON.stringify(guiState),
    save_gui_state: () => null,
    config_get: () => ({
      settings: { layout },
      guiLocal: { theme },
      warnings: [],
      issues: [],
    }),
    config_migrate_gui_blob: () => commands.config_get(),
    gui_log: ({ msg }) => {
      log.push(msg);
      return null;
    },
    get_home_dir: () => "/Users/dev",
    get_version: () => "0.0.0-harness",
    keeper_harness_options: () => F.harness,
    agent_models: ({ agent }) => F.harness.find((x) => x.agent === agent).models,
    conversation_models: ({ sessionId }) => {
      const s = F.sessions.find((x) => x.id === sessionId);
      const h = F.harness.find((x) => x.agent === ((s && s.agent) || "claude"));
      return h.models.filter((m) => m.value);
    },
    conversation_screen: ({ sessionId }) => ({ prompt: F.screens[sessionId] || null, mode: "auto mode", lines: [], panel: (F.panels || {})[sessionId] || [] }),
    get_session_turns: ({ sessionId }) => {
      const turns = F.conversations[sessionId];
      if (turns) return { stamp: "harness", turns, total: turns.length, plan: F.plans[sessionId] || [], caps: F.caps, model: "claude-opus-5-6", modelName: "Opus 5.6", effort: "high" };
      const answer = F.answers[sessionId];
      return answer ? { stamp: "harness", turns: [{ prompt: "", answer, steps: [] }] } : null;
    },
    conversation_commands: () => [...F.savedPrompts.map((p) => ({ name: p.name, description: p.text.split("\n")[0], source: "saved", text: p.text })), { name: "compact", description: "Summarize the conversation so far", source: "builtin" }, { name: "review", description: "Review a pull request", source: "command" }],
    edit_saved_prompt: () => null,
    search_conversations: ({ query }) => ({ found: F.found, searched: 1362, total: 1362, query }),
    get_subagent_cards: ({ sessionId }) => F.subagentCards[sessionId] || [],
    // A made-up screenshot, drawn here so the harness ships no image.
    get_session_image: ({ image }) => {
      const c = document.createElement("canvas");
      [c.width, c.height] = [640, 400];
      const g = c.getContext("2d");
      g.fillStyle = "#1d2027";
      g.fillRect(0, 0, 640, 400);
      g.fillStyle = "#2a2e37";
      g.fillRect(0, 0, 170, 400);
      g.fillStyle = image === "u-1:0" ? "#e5534b" : "#57ab5a";
      g.fillRect(image === "u-1:0" ? 160 : 170, 0, 6, 400);
      g.fillStyle = "#adbac7";
      for (let y = 40; y < 380; y += 26) g.fillRect(200, y, 160 + ((y * 7) % 220), 9);
      return { mime: "image/png", data: c.toDataURL("image/png").split(",")[1] };
    },
    get_scratch_dir: () => "/Users/dev/.clash/scratch",
    get_workflows_dir: () => "/Users/dev/.clash/workflows",
    get_workflow_pr_skill: () => "none",
    get_workflow_workspace: () => "/Users/dev/code",
    get_workflow_forge: () => "auto",
    get_workflow_pr_stacking: () => false,
    get_update_check: () => false,
    get_skills_update_mode: () => "ask",
    get_skills_plan: () => ({ needsDecision: false, version: "0.0.0", locallyEdited: [], retiredEdited: [] }),
    list_skills: () => F.skills,
    get_skill: ({ name, agent }) => {
      const s = F.skills.find((x) => x.key === name) || F.skills[0];
      const text = F.skillText[name] || `---\nname: ${s.name}\ndescription: "${s.description}"\n---\n\n# ${s.name}\n\n${s.description}\n\n## When it applies\n\nWhen the user asks for it, or a kickoff prompt names it.\n\n## Steps\n\n1. Read what the task needs.\n2. Do it, and say what changed.\n`;
      const edited = s.copies.find((c) => c.agent === agent && c.state === "edited");
      return {
        text,
        path: (s.copies.find((c) => c.agent === agent) || s.copies[0]).path,
        passages: [],
        tokens: [],
        changes: edited ? `--- clash's version\n+++ this copy\n@@ -8,3 +8,4 @@\n ## Steps\n \n 1. Read what the task needs.\n+0. Always check the CHANGELOG first.\n` : "",
      };
    },
    get_agent_settings: () => ({
      agents: F.agents,
      defaultAgent: "claude",
      workflowAgent: "claude",
      delegation: "subagents",
      assist: "suggest",
      explainDetail: "critical",
      reviewSizing: "auto",
      smallReviewModel: "",
      largeReviewSubagentModel: "",
    }),
    get_remote_info: () => ({ enabled: false, actions: false, control: false, helper: false, helperSupported: true, devices: [], blocked: [], bind: "", publicUrl: "" }),
    set_remote_appearance: () => null,
    list_remote_peers: () => [],
    set_remote_insights: () => null,
    set_notifications_enabled: () => null,
    tui_running: () => false,
    list_terminals: () => [],
    list_shells: () => [],
    list_sessions: () => F.sessions,
    resolve_session_ids: ({ ids: asked }) => asked,
    list_workflow_items: () => F.workflows,
    get_workflow_doc: ({ project, slug, doc }) => (F.docs[`${project}/${slug}`] || {})[doc] || "",
    list_workflow_plan_versions: () => [],
    refresh_workflow_pr: () => null,
    list_keepers: () => F.keepers,
    list_scratch_notes: () => [],
    get_keeper_settings: () => ({ enabled: true }),
    list_proposals: () => [],
    insights_status: () => ({ running: null }),
    insights_list: () => null,
    insights_usage: () => F.usage,
    insights_usage_live: () => F.usageLive,
    get_insights_settings: () => ({ enabled: true, days: 14, everyDays: 7, dailyAlert: 50, exclude: "", agent: "claude", model: "" }),
    teams_settings: () => ({ enabled: false }),
    team_presets: () => [],
    list_presets: () => [],
    team_templates: () => [],
    connections_status: () => ({ rows: [] }),
    list_queued_prompts: () => ({}),
    get_workflow_share_settings: () => ({}),
    // No own server set up.
    ssh_tunnel_info: () => null,
    get_jev_settings: () => ({ enabled: false, provider: "openrouter", threshold: 0.9 }),
    browser_signins_info: () => ({ supported: true, browser: "Chrome", lastImport: 0 }),
    browser_agent_settings: () => null,
    browser_chrome_setup: () => "Google Chrome",
    agent_browser_list: () => [
      { agent: "claude", choice: "claude-in-chrome", clash: { state: "missing" }, claudeInChrome: { state: "builtin" } },
      { agent: "omp", choice: "clash", clash: { state: "added" }, claudeInChrome: { state: "missing" } },
      { agent: "hermes", choice: "off", clash: { state: "missing" }, claudeInChrome: { state: "missing" } },
    ],
    agent_browser_set: () => null,
    resources_snapshot: () => ({
      totalBytes: 17179869184,
      clashBytes: 268435456,
      clashCpu: 3.5,
      agentsBytes: 1610612736,
      terminalsBytes: 134217728,
      groups: [],
      machineCpu: 22,
      cpus: 10,
    }),
    connections_install_hooks: () => ({ rows: [] }),
    connection_test: () => ({ view: { rows: [] }, result: { ok: true, message: "harness" } }),
    apply_skills_decision: () => ({ updated: [], locallyEdited: [], kept: [], removed: [] }),
    // The Files panel: one small checkout (fixtures `files`); any other
    // folder is empty and not a git repo.
    explorer_list: ({ root, dirs }) =>
      Object.fromEntries(dirs.map((d) => [d, root === F.files.root ? F.files.tree[d] || [] : []])),
    explorer_git_status: ({ root }) => (root === F.files.root ? F.files.status : null),
    explorer_find: () => ({ matches: [], capped: false }),
    explorer_search: ({ definition }) => {
      const hits = F.files.search.hits.filter((h) => !definition || h.definition);
      return { ...F.files.search, hits };
    },
    explorer_read: ({ root, rel }) => {
      const path = `${root}/${rel}`;
      const text = F.files.text[path.slice(F.files.root.length + 1)] ?? `// ${rel}\n`;
      return { kind: "text", path, size: text.length, text, base64: null, mime: null, stamp: `${text.length}-harness`, lossy: false };
    },
    explorer_write: ({ text }) => ({ stamp: `${text.length}-harness`, size: text.length }),
    explorer_reveal: () => null,
    browser_set_visible: () => null,
    // A long poll with nothing to say, ever: there are no terminals.
    pty_drain: () => new Promise(() => {}),
  };

  const log = [];
  const unknown = new Set();
  async function invoke(cmd, args = {}) {
    const answer = commands[cmd];
    if (!answer) {
      if (!unknown.has(cmd)) {
        unknown.add(cmd);
        console.warn(`[harness] unknown command: ${cmd}`);
      }
      return null;
    }
    return answer(args);
  }

  root.__TAURI__ = {
    core: { invoke },
    event: { listen: async () => () => {} },
  };
  root.__HARNESS__ = { commands: Object.keys(commands), log, unknown };
})(typeof window !== "undefined" ? window : globalThis);
