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
    { agent: "claude", label: "Claude Code", installed: true, defaultModel: "", defaultAutonomy: "auto", autonomy, models: [model("", "Default"), model("claude-opus-5-6", "Opus 5.6", "", "For complex work and everyday tasks"), model("claude-fable-5-2", "Fable 5.2", "", "For your toughest challenges"), model("claude-sonnet-5-6", "Sonnet 5.6", "", "Most efficient for simpler tasks"), model("claude-haiku-5-5", "Haiku 5.5", "", "Fastest for quick answers"), model("claude-opus-5-5", "Opus 5.5", "older", "For complex work and everyday tasks"), model("claude-sonnet-5-5", "Sonnet 5.5", "older", "Most efficient for simpler tasks"), model("claude-opus-5", "Opus 5", "older", "For complex work and everyday tasks")] },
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

  // The plan a session keeps (`Transcript.plan`).
  const plans = {
    "11111111-aaaa-4000-8000-000000000001": [
      { text: "Move the resizer beside the terminal", state: "done" },
      { text: "Check the light theme", state: "in-progress" },
      { text: "Check the phone page at 320px", state: "pending" },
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
      "startModes": [
        {
          "name": "manual mode",
          "label": "Manual",
          "detail": "Asks before it edits or runs a command"
        },
        {
          "name": "accept edits",
          "label": "Accept edits",
          "detail": "Edits files without asking"
        },
        {
          "name": "plan mode",
          "label": "Plan",
          "detail": "Plans before it changes anything"
        },
        {
          "name": "auto mode",
          "label": "Auto",
          "detail": "Acts alone; risky actions are checked first"
        }
      ],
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
      "startModes": [],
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
      "startModes": [
        {
          "name": "YOLO",
          "label": "YOLO",
          "detail": "Every command approved without asking"
        }
      ],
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

  // Insights › Usage: a `UsageReport` (application::usage) over two weeks.
  const usage = (() => {
    const row = (key, label, sessions, requests, tokens, cost, activeMs, share) => ({ key, label, sessions, requests, tokens, cost, activeMs, share });
    const H = 3600000;
    const days = Array.from({ length: 15 }, (_, i) => {
      const d = new Date(NOW - (14 - i) * 86400000);
      const weekend = d.getDay() === 0 || d.getDay() === 6;
      const cost = weekend ? 0 : 6 + ((i * 37) % 23);
      const local = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
      return { date: local, sessions: weekend ? 0 : 3 + (i % 5), requests: cost * 34, tokens: cost * 2400000, cost, activeMs: weekend ? 0 : (2 + (i % 4)) * H };
    });
    // Each working day's cost spread over its hours, 09:00 to 18:00, heaviest mid-morning and mid-afternoon.
    const SHAPE = [0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 6, 8, 2, 1, 5, 7, 6, 3, 1, 0, 0, 0, 0, 0];
    const shapeSum = SHAPE.reduce((a, b) => a + b, 0);
    const hourly = days.flatMap((d) => {
      if (!d.sessions) return [];
      const midnight = new Date(`${d.date}T00:00:00`).getTime();
      return SHAPE.flatMap((w, h) => {
        if (!w) return [];
        const cost = Math.round((d.cost * w * 100) / shapeSum) / 100;
        const at = midnight + h * H;
        return [{ at, time: `${d.date} ${String(h).padStart(2, "0")}:00`, sessions: Math.min(d.sessions, 1 + (w % 3)), requests: Math.round(d.requests * w / shapeSum), tokens: cost * 2400000, cost, activeMs: Math.round((w / shapeSum) * d.activeMs) }];
      });
    });
    const facet = (key, label, tokens, cost) => ({ key, label, tokens, cost });
    const session = (id, name, project, kind, model, cost, tokens, activeMs, prompts) => ({
      id, agent: "claude", name, project, kind, model, prompts, requests: prompts * 14, tokens, cost, activeMs, first: NOW - 5 * 86400000, last: NOW - 4 * 86400000,
    });
    return {
      window: { from: days[0].date, to: days[14].date, days: 14 },
      totals: { sessions: 64, prompts: 412, requests: 5830, activeDays: 10, activeMs: 31 * H, tokens: { input: 2100000, output: 3900000, cacheRead: 398000000, cacheWrite: 21000000 }, cost: 171.4, subagentCost: 38.2, cacheHit: 0.94 },
      perSession: {
        cost: { min: 0.02, median: 0.81, avg: 2.68, p90: 6.4, max: 41.3 },
        tokens: { min: 9000, median: 2400000, avg: 6600000, p90: 17000000, max: 96000000 },
        activeMs: { min: 20000, median: 11 * 60000, avg: 29 * 60000, p90: 74 * 60000, max: 5.2 * H },
        prompts: { min: 1, median: 4, avg: 6.4, p90: 15, max: 58 },
      },
      byAgent: [row("claude", "Claude Code", 51, 5100, 398000000, 152.6, 27 * H, 0.89), row("omp", "OMP", 9, 610, 22000000, 15.1, 4 * H, 0.09), row("hermes", "Hermes", 4, 120, 5000000, 3.7, 0, 0.02)],
      byProvider: [row("anthropic", "anthropic", 55, 5220, 403000000, 156.3, 27 * H, 0.91), row("openrouter", "openrouter", 9, 610, 22000000, 15.1, 4 * H, 0.09)],
      byBilling: [row("subscription", "Subscription", 55, 5220, 403000000, 156.3, 27 * H, 0.91), row("api", "API", 9, 610, 22000000, 15.1, 4 * H, 0.09)],
      byModel: [
        row("claude-opus-5-5", "claude-opus-5-5", 38, 3900, 310000000, 118.2, 0, 0.69),
        row("claude-haiku-5-5", "claude-haiku-5-5", 44, 1320, 93000000, 38.1, 0, 0.22),
        row("z-ai/glm-5", "z-ai/glm-5", 9, 610, 22000000, 15.1, 0, 0.09),
      ],
      byProject: [row("~/code/app", "~/code/app", 31, 3300, 240000000, 96.4, 17 * H, 0.56), row("~/code/api", "~/code/api", 22, 1900, 150000000, 61.2, 11 * H, 0.36), row("~/notes", "~/notes", 11, 630, 35000000, 13.8, 3 * H, 0.08)],
      byKind: [
        row("you", "Sessions you started", 33, 2600, 180000000, 74.9, 16 * H, 0.44),
        row("workflow", "Workflow rounds", 24, 2700, 210000000, 82.3, 13 * H, 0.48),
        row("keeper", "Keepers", 5, 400, 30000000, 11.6, 2 * H, 0.07),
        row("outside", "Outside clash", 2, 130, 5000000, 2.6, 0, 0.01),
      ],
      byItem: [row("Auth refactor", "Auth refactor", 11, 1400, 110000000, 41.9, 6 * H, 0.24), row("Retry dropped tunnels", "Retry dropped tunnels", 9, 900, 70000000, 27.3, 5 * H, 0.16), row("Theme picker", "Theme picker", 4, 400, 30000000, 13.1, 2 * H, 0.08)],
      byWorkspace: [row("main", "main", 38, 3600, 260000000, 104.6, 19 * H, 0.61), row("infra", "infra", 14, 1500, 120000000, 44.2, 8 * H, 0.26), row("", "No workspace", 12, 730, 45000000, 22.6, 4 * H, 0.13)],
      byJob: [row("implement", "implement", 9, 1500, 120000000, 46.8, 7 * H, 0.27), row("code review", "code review", 8, 700, 52000000, 20.4, 3 * H, 0.12), row("plan", "plan", 7, 500, 38000000, 15.1, 3 * H, 0.09)],
      tools: [{ name: "Bash", count: 2140 }, { name: "Read", count: 1630 }, { name: "Edit", count: 870 }, { name: "Grep", count: 410 }, { name: "MCP · github", count: 96 }],
      days,
      hours: Array.from({ length: 24 }, (_, h) => ({ cost: h > 8 && h < 19 ? 8 + ((h * 7) % 11) : 0, activeMs: h > 8 && h < 19 ? (1 + ((h * 5) % 4)) * H : 0 })),
      weekdays: [9, 7, 8, 5, 2, 0, 0].map((n) => ({ cost: n * 5.5, activeMs: n * H })),
      costliest: [
        session("u1", "Auth refactor · implement", "~/code/app", "Workflow rounds", "claude-opus-5-5", 41.3, 96000000, 5.2 * H, 58),
        session("u2", "Billing export", "~/code/api", "Sessions you started", "claude-opus-5-5", 18.7, 44000000, 2.1 * H, 23),
        session("u3", "Auth refactor · code review r2", "~/code/app", "Workflow rounds", "claude-opus-5-5", 9.9, 21000000, 48 * 60000, 3),
      ],
      cheapest: [session("u4", "Rename a flag", "~/code/api", "Sessions you started", "claude-haiku-5-5", 0.02, 9000, 20000, 1)],
      longest: [session("u1", "Auth refactor · implement", "~/code/app", "Workflow rounds", "claude-opus-5-5", 41.3, 96000000, 5.2 * H, 58)],
      unpriced: [{ model: "local/qwen", tokens: 1200000 }],
      hourly,
      filter: { agent: [], billing: [], provider: [], model: [], project: [], kind: [], workspace: [] },
      facets: {
        agent: [facet("claude", "Claude Code", 398000000, 152.6), facet("omp", "OMP", 22000000, 15.1), facet("hermes", "Hermes", 5000000, 3.7)],
        billing: [facet("subscription", "Subscription", 403000000, 156.3), facet("api", "API", 22000000, 15.1)],
        provider: [facet("anthropic", "anthropic", 403000000, 156.3), facet("openrouter", "openrouter", 22000000, 15.1)],
        model: [facet("claude-opus-5-5", "claude-opus-5-5", 310000000, 118.2), facet("claude-haiku-5-5", "claude-haiku-5-5", 93000000, 38.1), facet("z-ai/glm-5", "z-ai/glm-5", 22000000, 15.1)],
        project: [facet("~/code/app", "~/code/app", 240000000, 96.4), facet("~/code/api", "~/code/api", 150000000, 61.2), facet("~/notes", "~/notes", 35000000, 13.8)],
        kind: [facet("you", "Sessions you started", 180000000, 74.9), facet("workflow", "Workflow rounds", 210000000, 82.3), facet("keeper", "Keepers", 30000000, 11.6), facet("outside", "Outside clash", 5000000, 2.6)],
        workspace: [facet("main", "main", 260000000, 104.6), facet("infra", "infra", 120000000, 44.2), facet("", "No workspace", 45000000, 22.6)],
      },
    };
  })();

  // Insights › Usage › Live: a `LiveUsage` (application::usage) over the last hour.
  const usageLive = (() => {
    const M = 60000;
    const facet = (key, label, tokens, cost) => ({ key, label, tokens, cost });
    const start = Math.floor(NOW / M) * M - 59 * M;
    const minutes = Array.from({ length: 60 }, (_, i) => {
      const busy = i > 20 && i % 7 !== 3;
      const cost = busy ? Math.round((0.05 + ((i * 13) % 17) / 40) * 100) / 100 : 0;
      return { at: start + i * M, requests: busy ? 1 + (i % 4) : 0, tokens: cost * 2400000, cost };
    });
    const sum = (list, k) => list.reduce((a, m) => a + m[k], 0);
    const recent = minutes.slice(-5);
    const live = (id, agent, name, project, kind, model, billing, cost, recentCost, ago) => ({
      id, agent, name, project, kind, model, billing, requests: Math.round(cost * 30), tokens: cost * 2400000, cost, recentTokens: recentCost * 2400000, recentCost, lastAt: NOW - ago,
    });
    return {
      at: NOW,
      minutes,
      lastHour: { sessions: 3, requests: sum(minutes, "requests"), tokens: sum(minutes, "tokens"), cost: sum(minutes, "cost") },
      recent: { sessions: 2, requests: sum(recent, "requests"), tokens: sum(recent, "tokens"), cost: sum(recent, "cost") },
      sessions: [
        live("u1", "claude", "Auth refactor · implement", "~/code/app", "Workflow rounds", "claude-opus-5-5", "Subscription", 6.1, 1.2, 8000),
        live("u2", "claude", "Billing export", "~/code/api", "Sessions you started", "claude-opus-5-5", "Subscription", 2.4, 0.4, 40000),
        live("u5", "omp", "Glm migration notes", "~/notes", "Sessions you started", "z-ai/glm-5", "API", 0.7, 0, 22 * M),
      ],
      facets: {
        agent: [facet("claude", "Claude Code", 20400000, 8.5), facet("omp", "OMP", 1700000, 0.7)],
        billing: [facet("subscription", "Subscription", 20400000, 8.5), facet("api", "API", 1700000, 0.7)],
        provider: [],
        model: [facet("claude-opus-5-5", "claude-opus-5-5", 20400000, 8.5), facet("z-ai/glm-5", "z-ai/glm-5", 1700000, 0.7)],
        project: [facet("~/code/app", "~/code/app", 14600000, 6.1), facet("~/code/api", "~/code/api", 5800000, 2.4), facet("~/notes", "~/notes", 1700000, 0.7)],
        kind: [facet("workflow", "Workflow rounds", 14600000, 6.1), facet("you", "Sessions you started", 7500000, 3.1)],
        workspace: [],
      },
    };
  })();

  // The Files panel and the editor: one small checkout, and what a search
  // of it answers (`SearchOutcome`, application::explorer).
  const files = (() => {
    const root = "/Users/dev/code/clash";
    const node = (rel, isDir = false, size = 0) => ({ name: rel.split("/").pop(), rel, isDir, isSymlink: false, ignored: false, size });
    const server = [
      "use std::net::SocketAddr;",
      "",
      "use crate::config::Config;",
      "use crate::router::Router;",
      "",
      "/// Accepts connections and hands each request to the router.",
      "pub struct Server {",
      "    addr: SocketAddr,",
      "    router: Router,",
      "}",
      "",
      "impl Server {",
      "    pub fn new(config: &Config) -> Self {",
      "        Self {",
      "            addr: config.listen_addr(),",
      "            router: Router::default(),",
      "        }",
      "    }",
      "",
      "    /// Serve until the listener closes.",
      "    pub async fn listen(&self) -> std::io::Result<()> {",
      "        let listener = tokio::net::TcpListener::bind(self.addr).await?;",
      "        loop {",
      "            let (stream, peer) = listener.accept().await?;",
      "            self.router.handle(stream, peer);",
      "        }",
      "    }",
      "}",
      "",
    ].join("\n");
    // `indent` is what the excerpt dropped from the file's line.
    const hit = (rel, line, indent, text, word, definition = false) => {
      const start = text.indexOf(word);
      return { rel, line, col: indent + start, len: word.length, text, start, end: start + word.length, definition };
    };
    return {
      root,
      tree: {
        "": [node("src", true), node("Cargo.toml", false, 412), node("README.md", false, 2048)],
        src: [node("src/config.rs", false, 1820), node("src/main.rs", false, 640), node("src/router.rs", false, 3110), node("src/server.rs", false, server.length)],
      },
      status: { branch: "main", ahead: 0, behind: 0, entries: [{ rel: "src/server.rs", mark: "modified", staged: false }] },
      text: { "src/server.rs": server },
      search: {
        hits: [
          hit("src/config.rs", 31, 4, "pub fn listen_addr(&self) -> SocketAddr {", "listen"),
          hit("src/main.rs", 14, 4, "server.listen().await?;", "listen"),
          hit("src/server.rs", 15, 12, "addr: config.listen_addr(),", "listen"),
          hit("src/server.rs", 21, 4, "pub async fn listen(&self) -> std::io::Result<()> {", "listen", true),
          hit("src/server.rs", 22, 8, "let listener = tokio::net::TcpListener::bind(self.addr).await?;", "listen"),
          hit("src/server.rs", 24, 12, "let (stream, peer) = listener.accept().await?;", "listen"),
        ],
        files: 3,
        capped: false,
        stopped: false,
        partial: false,
      },
    };
  })();


  // The Skills page: clash's own (one hand-edited), yours (one turned off) and two plugins'.
  const skillCopy = (agent, state, name) => ({ agent, state, path: state === "missing" ? "" : `/Users/dev/.${agent === "claude" ? "claude" : "omp"}/skills/${name}/SKILL.md` });
  const clashSkill = (name, description, omp = "current") => ({
    key: name, name, description, source: "clash", plugin: "", managed: true,
    copies: [skillCopy("claude", "current", name), skillCopy("omp", omp, name)],
  });
  const yourSkill = (name, description, copies) => ({ key: name, name, description, source: "yours", plugin: "", managed: false, copies });
  const pluginSkill = (plugin, name, description) => ({ key: `${plugin}:${name}`, name, description, source: "plugin", plugin, managed: false, copies: [skillCopy("claude", "plugin", name)] });
  const skills = [
    clashSkill("clash-workflow", "Execute one phase of a clash Workflow item (plan | revise | implement | pr)."),
    clashSkill("clash-plan-review", "Review a plan against the real codebase before it is implemented.", "edited"),
    clashSkill("clash-pr-review", "clash's code reviewer — reviews a change the way a careful colleague does."),
    clashSkill("clash-explain", "Explain a clash Workflow item in depth, as a tree you can zoom into."),
    clashSkill("clash-keepers", "Hand a standing job to one of clash's keepers."),
    yourSkill("deploy-check", "Checks a deploy before it goes out. Use when the user asks to deploy or release.", [skillCopy("claude", "present", "deploy-check"), skillCopy("omp", "present", "deploy-check")]),
    yourSkill("release-notes", "Write the release notes from the merged PRs since the last tag.", [skillCopy("claude", "present", "release-notes")]),
    yourSkill("db-console", "Open a read-only database console on staging and answer questions from it.", [skillCopy("claude", "off", "db-console")]),
    pluginSkill("playground", "playground", "Build an interactive one-page playground for a concept."),
    pluginSkill("dataviz", "dataviz", "Make charts that read as one system, light and dark."),
    pluginSkill("dataviz", "palette-check", "Check a chart palette for contrast and colour blindness."),
  ];
  const skillText = {
    "deploy-check": "---\nname: deploy-check\ndescription: \"Checks a deploy before it goes out. Use when the user asks to deploy or release.\"\n---\n\n# deploy-check\n\n1. Read the release notes and the migrations it carries.\n2. Check that CI is green on the commit being deployed (`gh run list`).\n3. Say what could break, and what to watch once it is out.\n",
  };
  // What Claude Code's console can do (`AgentConsole`, serialized), as a turns read reports it.
  const caps = {
    label: "Claude Code", interject: true, interjectVia: "enter", stopKey: "esc", stopGuardMs: 0, blocked: null,
    mode: {
      key: "shift-tab", label: "⇧⇥ Mode", chord: "shift+Tab", title: "Claude Code's mode (Shift+Tab cycles it)",
      modes: [
        { name: "manual mode", label: "Manual", detail: "Asks before it edits or runs a command" },
        { name: "accept edits", label: "Accept edits", detail: "Edits files without asking" },
        { name: "plan mode", label: "Plan", detail: "Plans before it changes anything" },
        { name: "auto mode", label: "Auto", detail: "Acts alone; risky actions are checked first" },
      ],
    },
    modelSwitch: { command: "model" },
    effortSwitch: { command: "effort", levels: ["low", "medium", "high", "xhigh", "max", "auto"] },
  };
  // A model that takes fewer levels than the console lists.
  harness[0].models[1].efforts = ["low", "medium", "high", "max"];

  const savedPrompts = [
    { name: "ship-it", text: "Run the tests and the linter, fix what fails, then commit and push." },
    { name: "why-red", text: "The build is red. Read the failing job's log and tell me the cause before changing anything." },
  ];
  // What `search_conversations` answers: two listed sessions, one long gone.
  const found = [
    { id: sessions[0].id, agent: "claude", project: sessions[0].project, cwd: sessions[0].cwd, title: sessions[0].name, at: NOW - 4 * MIN, you: true, snippet: "…the tunnel drops when the laptop sleeps. Retry it with a growing pause, and give up after ten minutes…", hits: 6 },
    { id: sessions[1].id, agent: "omp", project: sessions[1].project, cwd: "/Users/dev/code/api", title: sessions[1].name, at: NOW - 26 * 60 * MIN, you: false, snippet: "I added a retry to the tunnel start: three attempts, 2 s apart. The second one connects in my runs.", hits: 2 },
    { id: "gone-1", agent: "claude", project: "-Users-dev-notes", cwd: "/Users/dev/notes", title: "Compare tunnel providers", at: NOW - 40 * 24 * 60 * MIN, you: false, snippet: "Cloudflare reconnects by itself; with the others you retry the tunnel from the outside.", hits: 1 },
  ];

  root.HarnessFixtures = { savedPrompts, found, caps, NOW, sessions, workflows, keepers, docs, harness, screens, answers, conversations, plans, subagentCards, agents, usage, usageLive, files, skills, skillText };
})(typeof window !== "undefined" ? window : globalThis);
