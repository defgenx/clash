// The made-up world the GUI harness shows: sessions in every status, a
// workflow item, a keeper. Shapes follow the serde output of the Rust types
// (`Session`, `WorkflowItem`, `KeeperView`); docs/gui-harness.md.
(function (root) {
  const NOW = Date.now();
  const MIN = 60000;
  const stamp = (ago) => {
    const d = new Date(NOW - ago);
    const p = (n) => String(n).padStart(2, "0");
    return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
  };
  const session = (id, name, status, running, ago, extra = {}) => ({
    id,
    agent: "claude",
    project: "-Users-dev-code-clash",
    project_path: "/Users/dev/code/clash",
    last_modified: stamp(ago),
    summary: `${name} — fixture session`,
    first_prompt: `Work on ${name.toLowerCase()}`,
    has_subagents: false,
    subagent_count: 0,
    git_branch: "main",
    is_running: running,
    status,
    worktree: null,
    name,
    cwd: "/Users/dev/code/clash",
    source_branch: null,
    preset_name: null,
    teammates: 0,
    ...extra,
  });

  const sessions = [
    session("11111111-aaaa-4000-8000-000000000001", "Fix the sidebar resize", "Running", true, 1 * MIN),
    session("22222222-bbbb-4000-8000-000000000002", "Approve the migration", "Prompting", true, 2 * MIN),
    session("33333333-cccc-4000-8000-000000000003", "Release notes", "Waiting", true, 5 * MIN),
    session("44444444-dddd-4000-8000-000000000004", "Explore the tunnel code", "Thinking", true, 1 * MIN, {
      has_subagents: true,
      subagent_count: 2,
    }),
    session("55555555-eeee-4000-8000-000000000005", "Retry dropped tunnels · implement", "Running", true, 3 * MIN, {
      workflow_item: "clash/tunnel-retry",
      git_branch: "feat/tunnel-retry",
    }),
    session("66666666-ffff-4000-8000-000000000006", "CI watcher", "Waiting", true, 20 * MIN, { keeper: "ci" }),
    session("77777777-aaaa-4000-8000-000000000007", "Old spike", "idle", false, 3 * 24 * 60 * MIN),
    session("88888888-bbbb-4000-8000-000000000008", "Crashed resume", "Errored", false, 40 * MIN),
    session("99999999-cccc-4000-8000-000000000009", "PR reviewer", "Prompting", true, 6 * MIN, { keeper: "rev" }),
    session("aaaaaaaa-dddd-4000-8000-00000000000a", "Dependency bumps", "Running", true, 1 * MIN, { keeper: "deps" }),
  ];

  const forms = () => ({ md: false, html: false });
  const item = (slug, title, status, extra = {}, meta = {}) => ({
    project: "clash",
    slug,
    path: `/Users/dev/.clash/workflows/clash/${slug}`,
    meta: {
      title,
      status,
      repoPath: "/Users/dev/code/clash",
      branch: `feat/${slug}`,
      iteration: 1,
      createdAt: NOW - 2 * 24 * 60 * MIN,
      updatedAt: NOW - 30 * MIN,
      ...meta,
    },
    hasPlan: true,
    hasReview: false,
    hasAgentReview: false,
    diffExplain: forms(),
    planExplain: forms(),
    driftReport: forms(),
    openAnnotations: 0,
    historyIterations: [],
    agentAlive: false,
    agentResumable: false,
    autopilotSteps: 0,
    prStacking: false,
    teamMissing: false,
    ...extra,
  });

  const workflows = [
    item(
      "auth-refactor",
      "Auth refactor",
      "diff-review",
      // What Jev answered for it (its strip under the next-step card).
      { openAnnotations: 2, historyIterations: [1], hasReview: true, jev: { threshold: 0.9, risk: 1.6, deep: true, askedAt: NOW - 2 * 60 * MIN } },
      {
        iteration: 2,
        pr: { url: "https://github.com/acme/clash/pull/12", number: 12, draft: true, state: "OPEN" },
      }
    ),
    item(
      "tunnel-retry",
      "Retry dropped tunnels",
      "implementing",
      { agentAlive: true },
      { sessionId: "55555555-eeee-4000-8000-000000000005", phase: "implement" }
    ),
    item("theme-picker", "Theme picker", "plan-review", {
      decisions: [
        {
          id: "D1",
          status: "open",
          text: "Should the picker preview a theme on hover, or only on click?",
          recommended: "a",
          options: [
            { key: "a", text: "On hover, restored when the pointer leaves" },
            { key: "b", text: "Only on click" },
          ],
        },
      ],
    }),
    item("old-cleanup", "Old cleanup", "done"),
  ];

  // A run `ago` minutes old whose steps are `[doing, done, what]`.
  const run = (callId, ago, end, steps) => ({
    callId,
    startedAt: NOW - ago * MIN,
    endedAt: NOW - 30000,
    prompt: "",
    steps: steps.map(([doing, done, what], i) => ({ at: NOW - (ago * MIN * (steps.length - i)) / (steps.length + 1), kind: "tool", doing, done, what, detail: "", failed: false })),
    skipped: 0,
    end,
    error: "",
    answer: "",
    todos: [],
    files: [],
    started: [],
    tools: steps.length,
  });
  const other = (id, name, about, sessionId, extra) => ({
    keeper: { id, name, agent: "claude", cwd: "/Users/dev/code/clash", model: "", autonomy: "auto", sessionId, paused: false, dailyCalls: 20, wakes: [], report: "", skill: "", propose: false, about, accepts: [], tell: "", mayStart: false },
    about,
    home: `/Users/dev/.clash/keepers/${id}`,
    callsTotal: 1,
    callsWaiting: 0,
    callsSkipped: 0,
    callsToday: 1,
    next: {},
    nextAt: {},
    lastFired: {},
    wakes: [],
    started: [],
    startsRunning: 0,
    startsWaiting: 0,
    tellsToday: 0,
    outcomes: [],
    ...extra,
  });
  const keepers = [
    {
      keeper: {
        id: "ci",
        name: "CI watcher",
        agent: "claude",
        cwd: "/Users/dev/code/clash",
        model: "",
        autonomy: "auto",
        sessionId: "66666666-ffff-4000-8000-000000000006",
        paused: false,
        dailyCalls: 20,
        wakes: [
          { id: "w1", on: { kind: "daily", at: "09:00", days: ["mon", "tue", "wed", "thu", "fri"] }, prompt: "Morning CI report", skill: "", enabled: true },
          { id: "w2", on: { kind: "signal", signal: "ci-failing", project: "" }, prompt: "", skill: "", enabled: true },
          { id: "w3", on: { kind: "every", minutes: 60 }, prompt: "Look at open PRs", skill: "", enabled: false },
        ],
        report: "",
        skill: "",
        propose: false,
        about: "Watches CI on the open PRs and says why a job failed.",
        accepts: [],
        tell: "",
        mayStart: false,
      },
      about: "Watches CI on the open PRs and says why a job failed.",
      home: "/Users/dev/Library/Application Support/clash/keepers/ci",
      calls: [
        { id: "c2", at: NOW - 15 * MIN, wake: "w2", source: "signal", from: "", text: "PR #12: checks failing", state: "sent", sentAt: NOW - 14 * MIN },
        { id: "c1", at: NOW - 3 * 60 * MIN, wake: "w1", source: "schedule", from: "", text: "Morning CI report", state: "sent", sentAt: NOW - 3 * 60 * MIN },
      ],
      callsTotal: 2,
      callsWaiting: 0,
      callsSkipped: 0,
      callsToday: 2,
      next: { w1: "tomorrow 09:00" },
      nextAt: { w1: NOW + 12 * 60 * MIN },
      lastFired: { w1: NOW - 3 * 60 * MIN, w2: NOW - 15 * MIN },
      wakes: ["weekdays at 09:00", "when a PR's checks fail", "every hour"],
      started: [],
      startsRunning: 0,
      startsWaiting: 0,
      tellsToday: 0,
      runs: [],
      outcomes: [],
    },
    // One waiting on your answer, one at work: the overview's three moves.
    other("rev", "PR reviewer", "Reviews the PRs you are asked to review and drafts the comments.", "99999999-cccc-4000-8000-000000000009", {
      calls: [{ id: "r1", at: NOW - 8 * MIN, wake: "", source: "you", from: "", text: "Review clash#41", state: "sent", sentAt: NOW - 7 * MIN }],
      runs: [run("r1", 7, "working", [["Reading", "Read", "src/infrastructure/ssh_tunnel.rs"], ["Asking", "Asked", "post 3 comments on clash#41?"]])],
    }),
    other("deps", "Dependency bumps", "Bumps outdated crates, runs the tests and opens a PR.", "aaaaaaaa-dddd-4000-8000-00000000000a", {
      calls: [{ id: "d1", at: NOW - 3 * MIN, wake: "", source: "schedule", from: "", text: "Weekly bump", state: "sent", sentAt: NOW - 3 * MIN }],
      runs: [run("d1", 3, "working", [["Editing", "Edited", "Cargo.toml"], ["Running", "Ran", "cargo test --workspace"]])],
    }),
  ];

  /// Workflow item files by `<project>/<slug>`, then file name; a missing one reads empty.
  const docs = {
    "clash/auth-refactor": {
      "plan.md": [
        "# Auth refactor",
        "",
        "## Goal",
        "Move token refresh out of the request path so a slow identity provider never stalls a page.",
        "",
        "## Steps",
        "1. Add a `TokenCache` with a background refresher.",
        "2. Route `fetch_user` through it; keep the old path behind a flag.",
        "3. Cover expiry, refresh failure and concurrent callers with tests.",
        "",
        "```rust",
        "pub struct TokenCache { token: RwLock<Option<Token>> }",
        "```",
      ].join("\n"),
      "review.md": "## Iteration 1\n\nKeep the old path behind a flag until the next release.\n",
    },
  };

  // What each agent CLI offers (`keeper_harness_options`): the model pickers'
  // lists, OMP's and Hermes's by provider.
  const model = (value, label, group = "", detail = "") => ({ value, label, group, detail });
  const autonomy = [{ level: "auto", label: "Auto", detail: "", native: "auto", exact: true }];
  const harness = [
    { agent: "claude", label: "Claude Code", installed: true, defaultModel: "", defaultAutonomy: "auto", autonomy, models: [model("", "Default"), model("claude-opus-5-5", "Opus 5.5"), model("claude-sonnet-5-5", "Sonnet 5.5"), model("claude-haiku-5-5", "Haiku 5.5")] },
    {
      agent: "omp",
      label: "OMP",
      installed: true,
      defaultModel: "",
      defaultAutonomy: "ask",
      autonomy,
      models: [
        model("", "Default"),
        model("opus", "opus"),
        model("sonnet", "sonnet"),
        ...["anthropic/claude-opus-5.5", "anthropic/claude-sonnet-5.5", "openai/gpt-5.2", "google/gemini-3-pro", "meta/llama-4-maverick", "z-ai/glm-5.3-flash", "qwen/qwen3-coder"].map((id) => model(`openrouter/${id}`, id, "openrouter")),
        ...["anthropic.claude-opus-5-5", "anthropic.claude-haiku-5-5", "amazon.nova-pro"].map((id) => model(`amazon-bedrock/${id}`, id, "amazon-bedrock")),
      ],
    },
    { agent: "hermes", label: "Hermes", installed: true, defaultModel: "", defaultAutonomy: "ask", autonomy, models: [model("", "Default"), ...["anthropic/claude-opus-5.5", "openai/gpt-5.2", "nous/hermes-5-405b"].map((id) => model(`openrouter:${id}`, id, "openrouter", `--provider openrouter --model ${id}`))] },
  ];

  // What a session's screen asks (`conversation_screen`) and its last answer
  // (`get_session_turns`), for the stream's cards.
  const screens = {
    "22222222-bbbb-4000-8000-000000000002": {
      question: "Do you want to run this command?",
      about: "psql -d app -f migrations/0042_add_index.sql",
      choices: [
        { key: "1", label: "Yes" },
        { key: "2", label: "Yes, and don't ask again for psql" },
        { key: "3", label: "No, tell Claude what to do differently" },
      ],
    },
  };
  // The subagents those calls started (`get_subagent_cards`); the third has no card yet.
  const subagentCards = {
    "11111111-aaaa-4000-8000-000000000001": [
      { id: "agent-h1", agentType: "general-purpose", description: "Compare every theme's sidebar", toolUseId: "toolu_h1", model: "sonnet", startedAt: NOW - 50 * 1000, endedAt: NOW - 2000, state: "working", task: "", line: "Reading gui/dist/app/terminals.js", tools: 7, files: 0, turns: 1 },
      { id: "agent-h2", agentType: "Explore", description: "Find where the resizer is drawn", toolUseId: "toolu_h2", model: "haiku", startedAt: NOW - 45 * 1000, endedAt: NOW - 20 * 1000, state: "finished", task: "", line: "It is .panel-resizer in style.css.", tools: 4, files: 0, turns: 1 },
    ],
  };
  const answers = {
    "33333333-cccc-4000-8000-000000000003": "The release notes for 1.274 are in CHANGELOG.md: the stream on the desktop, ~/.clash, and three fixes. Want me to open the PR?",
  };

  // A conversation with pictures: one sent with the prompt, one a tool read.
  const step = (at, o) => ({ at: NOW - at, kind: "tool", doing: "", done: "", what: "", detail: "", failed: false, ...o });
  const working = (at, prompt, steps) => ({ startedAt: NOW - at, endedAt: NOW - at, prompt, end: "working", tools: steps.length, files: [], todos: [], started: [], answer: "", steps });
  const conversations = {
    "11111111-aaaa-4000-8000-000000000001": [
      {
        startedAt: NOW - 9 * MIN,
        endedAt: NOW - 7 * MIN,
        prompt: "[Image #1] The sidebar's resizer overlaps the terminal here — can you fix it?",
        images: [{ id: "u-1:0", mime: "image/png" }],
        end: "finished",
        tools: 2,
        files: ["gui/dist/style.css"],
        todos: [],
        started: [],
        answer: "The resizer now sits beside the terminal, not over it.",
        steps: [
          step(8.5 * MIN, { doing: "Reading", done: "Read", what: "after.png", images: [{ id: "u-2:0", mime: "image/png" }] }),
          step(8 * MIN, { doing: "Editing", done: "Edited", what: "gui/dist/style.css" }),
          step(7 * MIN, { kind: "say", doing: "Writing", done: "Said", what: "The resizer now sits beside the terminal, not over it.", detail: "The resizer now sits beside the terminal, not over it." }),
        ],
      },
      // Subagents at work: one still on it, one done, one just asked for.
      working(1 * MIN, "Now check the light theme too", [
        step(50 * 1000, { doing: "Asking a subagent to", done: "Asked a subagent to", what: "Compare every theme's sidebar", id: "toolu_h1" }),
        step(45 * 1000, { doing: "Asking a subagent to", done: "Asked a subagent to", what: "Find where the resizer is drawn", id: "toolu_h2" }),
        step(5 * 1000, { doing: "Asking a subagent to", done: "Asked a subagent to", what: "Check the light theme's contrast", id: "toolu_h3" }),
      ]),
    ],
    // Working turns, so "their move" has a live step to show.
    "44444444-dddd-4000-8000-000000000004": [
      working(1 * MIN, "Where does a dropped tunnel get retried?", [
        step(40 * 1000, { doing: "Searching", done: "Searched", what: "reconnect in src/infrastructure" }),
      ]),
    ],
    "55555555-eeee-4000-8000-000000000005": [
      working(3 * MIN, "Implement wave 1", [
        step(2 * MIN, { doing: "Editing", done: "Edited", what: "src/infrastructure/ssh_tunnel.rs" }),
        step(30 * 1000, { doing: "Running", done: "Ran", what: "cargo test ssh_tunnel" }),
      ]),
    ],
  };

  // The agent CLIs as `get_agent_settings` lists them (`AgentInfo`); the
  // descriptor half is pinned to gui/tests/fixtures/agents.json by a test.
  const agents = [
    {
      "id": "claude",
      "label": "Claude Code",
      "short": "CC",
      "fullName": "Claude Code",
      "mark": "✻",
      "hue": "accent",
      "title": "Runs on Claude Code",
      "base": true,
      "newline": "\u001b\r",
      "enforces": {
        "tools": true,
        "disallowed": true
      },
      "keepsTranscript": true,
      "enable": null,
      "installed": true,
      "bin": "claude",
      "binKey": "general.claude_bin",
      "lead": "",
      "leadKey": "workflows.lead_model",
      "subagent": "",
      "subagentKey": "workflows.subagent_model",
      "plugin": null
    },
    {
      "id": "omp",
      "label": "OMP",
      "short": "OMP",
      "fullName": "OMP (oh-my-pi)",
      "mark": "Ω",
      "hue": "blue",
      "title": "Runs on OMP (oh-my-pi)",
      "base": false,
      "newline": "\n",
      "enforces": {
        "tools": true,
        "disallowed": false
      },
      "keepsTranscript": true,
      "enable": null,
      "installed": true,
      "bin": "omp",
      "binKey": "general.omp_bin",
      "lead": "",
      "leadKey": "workflows.omp_model",
      "subagent": "",
      "subagentKey": "workflows.omp_subagent_model",
      "plugin": null
    },
    {
      "id": "hermes",
      "label": "Hermes",
      "short": "HM",
      "fullName": "Hermes Agent",
      "mark": "☿",
      "hue": "green",
      "title": "Runs on Hermes Agent",
      "base": false,
      "newline": "\u001b\r",
      "enforces": {
        "tools": false,
        "disallowed": false
      },
      "keepsTranscript": false,
      "enable": "hermes plugins enable clash-status",
      "installed": true,
      "bin": "hermes",
      "binKey": "general.hermes_bin",
      "lead": "",
      "leadKey": "workflows.hermes_model",
      "subagent": "",
      "subagentKey": "",
      "plugin": "on"
    }
  ];

  root.HarnessFixtures = { NOW, sessions, workflows, keepers, docs, harness, screens, answers, conversations, subagentCards, agents };
})(typeof window !== "undefined" ? window : globalThis);
