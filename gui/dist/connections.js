// Pure model of Settings → Connections, the first-launch checklist and the
// "what this needs" hints in the keeper editor, the share dialog and an
// item's settings. No DOM and no IO: app.js renders it (the *Connections*
// section), gui/tests/connections.test.js exercises it. The rows and their
// states are the backend's (`application::connections`); nothing here
// decides whether a connection works. Design: docs/gui.md → Connections.
(function () {
  /// The page's sections, in order.
  const CONN_GROUPS = [
    { id: "agents", title: "Agents", about: "The agent programs clash starts sessions with." },
    { id: "code", title: "Code hosting", about: "Pull requests, checks and review threads, through the gh command." },
    { id: "tickets", title: "Tickets", about: "Agents link every ticket key they write, and ↗ Share and keepers can post to a ticket." },
    { id: "chat", title: "Chat", about: "Where ↗ Share, keepers and decision announcements send messages." },
    { id: "models", title: "Models", about: "Model endpoints clash calls itself." },
    { id: "reach", title: "Reach this clash", about: "Your phone or another clash following this one, from your network or from anywhere." },
    { id: "hooks", title: "Agent hooks & tools", about: "What clash installs into the agents, and the tools they bring." },
  ];

  /// How a tool is reached: the one vocabulary for every `via` setting.
  const VIA = [
    { value: "agent", label: "Through the agent", hint: "A session posts, with its own tools (an MCP server) or a skill you name. Nothing to store in clash." },
    { value: "clash", label: "By clash itself", hint: "clash posts over HTTPS, with the key or webhook below. Works with nobody watching." },
  ];
  function viaLabel(via) {
    return (VIA.find((v) => v.value === via) || VIA[0]).label;
  }

  const PILLS = {
    off: { label: "Not set up", cls: "off" },
    ready: { label: "Set up", cls: "ready" },
    working: { label: "Working", cls: "ok" },
    failing: { label: "Needs attention", cls: "bad" },
  };
  function connPill(state) {
    return PILLS[state] || PILLS.off;
  }

  function plural(n, word) {
    return `${n} ${word}${n === 1 ? "" : "s"}`;
  }

  /// The page's one-line summary: what needs you first.
  function connHeadline(rows) {
    const n = (s) => (rows || []).filter((r) => r.state === s).length;
    const bits = [];
    if (n("failing")) bits.push(`${n("failing")} need${n("failing") === 1 ? "s" : ""} attention`);
    if (n("working")) bits.push(`${n("working")} working`);
    if (n("ready")) bits.push(`${n("ready")} set up, not checked`);
    if (n("off")) bits.push(`${n("off")} not set up`);
    return { text: bits.join(" · "), failing: n("failing") };
  }

  /// The buttons a row offers, most useful first. `send` posts for real, so
  /// it is never the primary.
  function connActions(row) {
    const out = [];
    const on = row.state !== "off";
    if (row.id === "claude-hooks" || row.id === "omp-hooks") {
      if (row.state === "failing") out.push({ id: "install", label: "Install", primary: true });
      else out.push({ id: "install", label: "Install again" });
      return out;
    }
    if (row.id === "remote") return [{ id: "open", target: "remote", label: "Remote access…" }];
    if (row.id === "keeper-webhooks") return row.state === "failing" ? [{ id: "open", target: "remote.enabled", label: "Remote access…" }] : [];
    if (row.id === "mcp") return [{ id: "test", label: "Check", primary: row.state !== "working" }];
    if (row.group === "agents") return row.state === "off" ? [{ id: "open", target: row.id, label: "Name its binary…" }] : [];
    if (row.testable && on) out.push({ id: "test", label: "Test", primary: row.state !== "working" });
    if ((row.id === "slack" || row.id === "discord") && row.via === "clash" && on) out.push({ id: "send", label: "Send a test message…" });
    return out;
  }

  /// What the confirmation says before a test that posts.
  function sendConfirm(row) {
    return `Post “clash connection test: this webhook works.” to your ${row.name} channel? Everyone in it will see the message.`;
  }

  const GUIDES = {
    claude: [
      "Install Claude Code: `npm install -g @anthropic-ai/claude-code`",
      "Run `claude` once in a terminal and sign in.",
      "Installed somewhere unusual? Name its binary in Settings › Claude Code.",
    ],
    omp: ["Optional. Install OMP, or name its binary in Settings › OMP, to start sessions with it."],
    hermes: ["Optional. Install Hermes, or name its binary in Settings › Hermes, to start sessions with it."],
    github: ["Install the GitHub CLI: `brew install gh`", "Sign in: `gh auth login`", "Press Test: it runs `gh auth status`."],
    jira: [
      "Type your site below (yourorg.atlassian.net): ticket keys become links at once.",
      "To post to tickets through the agent, add Atlassian's MCP server to Claude Code: `claude mcp add --transport sse atlassian https://mcp.atlassian.com/v1/sse` — then type `/mcp` in a session and sign in.",
      "Or choose “By clash itself” and paste an API token from id.atlassian.com → Security → API tokens.",
    ],
    linear: [
      "Type your workspace below (its slug, or any linear.app link): ticket keys become links at once.",
      "To post to tickets through the agent, add Linear's MCP server to Claude Code: `claude mcp add --transport http linear https://mcp.linear.app/mcp` — then type `/mcp` in a session and sign in.",
      "Or choose “By clash itself” and paste a personal API key from Linear → Settings → Security & access.",
    ],
    slack: [
      "Through the agent: connect Slack in Claude Code (a Slack MCP server or connector), then type `/mcp` in a session and sign in. Or name a skill that posts.",
      "By clash itself: at api.slack.com/apps open your app → Incoming Webhooks → Add New Webhook to Workspace, and paste the URL below.",
      "Decision announcements always use the webhook: nobody is watching when they fire.",
    ],
    discord: [
      "Through the agent: connect a Discord MCP server in Claude Code, or name a skill that posts.",
      "By clash itself: in Discord open the channel's settings → Integrations → Webhooks → New Webhook → Copy Webhook URL, and paste it below.",
    ],
    jev: [
      "Turn it on in Settings › Decisions.",
      "Create a key at openrouter.ai/keys and paste it below, or export `OPENROUTER_API_KEY` in your shell.",
      "A key Hermes or OMP already holds is found and used without being copied.",
    ],
    remote: ["Turn on “Serve the remote page” in Remote access, pick an address, then pair your phone with the 6-digit code."],
    tailscale: [
      "Install Tailscale from tailscale.com/download and sign in, on this computer and on your phone, with the same account.",
      "In the admin console (login.tailscale.com → DNS), turn on MagicDNS and HTTPS certificates.",
      "Switch it on below: Tailscale serves the page at this computer's tailnet address, for your devices only. Funnel makes it public, if your tailnet's policy allows it.",
    ],
    cloudflare: [
      "Install cloudflared: `brew install cloudflared`",
      "Switch it on below for a quick tunnel: no account, a new trycloudflare.com address at every start.",
      "To keep one address: create a tunnel in Cloudflare's dashboard (Zero Trust → Networks → Tunnels), give it a public hostname pointing at http://127.0.0.1:7878, and paste its token and hostname below.",
    ],
    ngrok: [
      "Install ngrok: `brew install ngrok`",
      "Sign up at ngrok.com, then run once: `ngrok config add-authtoken <your token>`",
      "Switch it on below: clash starts ngrok with the remote page and puts its address in the pairing QR code.",
    ],
    "claude-hooks": [
      "clash hands its hooks to every Claude Code session it starts (`claude --settings`): nothing goes into your own settings.json.",
      "Press Install to write them again, then start a session: this line turns to Working when it reports.",
    ],
    "omp-hooks": ["clash loads its extension into every OMP session it starts. Press Install to write it again."],
    "hermes-plugin": ["Hermes loads plugins itself. To turn clash's on: `hermes plugins enable clash-status`"],
    "keeper-webhooks": [
      "In a keeper's editor, add the wake “On a webhook” and save: its page then shows the address and the secret.",
      "The sender signs each request with that secret. The remote page must be on, and reachable from the sender (a public tunnel or your own server).",
    ],
    mcp: [
      "Add a server in a terminal: `claude mcp add <name> <command or URL>`",
      "Sign in from a session: type `/mcp`",
      "clash only reads the servers' names and whether they connect, never their commands or tokens.",
    ],
  };

  /// Setup steps for a row that is not working yet; none once it works.
  function connGuide(row) {
    if (!row || row.state === "working") return [];
    return GUIDES[row.id] || [];
  }

  /// A guide step as runs of text and commands (`code` between backticks).
  function guideParts(step) {
    return String(step)
      .split("`")
      .map((text, i) => ({ text, code: i % 2 === 1 }))
      .filter((p) => p.text);
  }

  /// A row opens by itself when it needs the user.
  function connOpenByDefault(row) {
    return row.state === "failing";
  }

  /// The MCP servers as chips: name, state word and class.
  function mcpChips(servers, checked) {
    return (servers || []).map((s) => ({
      name: s.name,
      cls: s.state === "connected" ? "ok" : s.state ? "bad" : "ready",
      label: s.state === "connected" ? "connected" : s.state === "needs-auth" ? "sign in" : s.state === "failed" ? "not connecting" : checked ? "" : "not checked",
    }));
  }

  /// The first-launch checklist: essentials first, then what is optional.
  /// `ready` is "nothing essential needs you".
  function setupChecklist(rows) {
    const by = Object.fromEntries((rows || []).map((r) => [r.id, r]));
    const line = (id) => {
      const r = by[id];
      if (!r) return null;
      // A line that works asks for nothing.
      const action = r.state === "working" ? null : connActions(r)[0] || null;
      return { id, name: r.name, state: r.state, pill: connPill(r.state), summary: r.summary, fix: r.fix || "", action };
    };
    const essentials = ["claude", "github", "claude-hooks"].map((id) => line(id)).filter(Boolean);
    const agents = ["omp", "hermes"].map((id) => line(id)).filter((l) => l && l.state !== "off");
    const optional = [...agents, ...["jira", "linear", "slack", "discord", "remote"].map((id) => line(id)).filter(Boolean)];
    for (const l of optional) if (l.state === "off") l.action = { id: "goto", target: l.id, label: "Set up…" };
    const done = essentials.filter((l) => l.state === "working").length;
    const blocked = essentials.filter((l) => l.state === "off" || l.state === "failing");
    return {
      essentials,
      optional,
      done,
      ready: blocked.length === 0,
      headline: blocked.length
        ? `${plural(blocked.length, "thing")} to fix before clash can do its job`
        : done === essentials.length
          ? "Everything essential works"
          : "Almost there: press Test to check what is set up",
    };
  }

  /// One connection as a short hint elsewhere (keeper editor, share dialog):
  /// what it is, whether it works, and the words for the link.
  function connHint(rows, id) {
    const r = (rows || []).find((x) => x.id === id);
    if (!r) return null;
    const pill = connPill(r.state);
    return { id, name: r.name, state: r.state, cls: pill.cls, label: pill.label, text: r.summary, fix: r.fix || "", via: r.via || null };
  }

  /// The connections a keeper needs, from its wakes and where it reports.
  /// `wakes`: `[{ kind, tracker }]`; `report`: the keeper's `report` value.
  function keeperConnNeeds(wakes, report) {
    const ids = [];
    const add = (id) => {
      if (id && !ids.includes(id)) ids.push(id);
    };
    for (const w of wakes || []) {
      if (w.kind === "github" || w.kind === "github-notifications") add("github");
      else if (w.kind === "tracker") add(w.tracker === "jira" ? "jira" : "linear");
      else if (w.kind === "slack") add("slack");
      else if (w.kind === "webhook") {
        add("remote");
        add("keeper-webhooks");
      }
    }
    const r = String(report || "");
    if (r.startsWith("slack:") || r === "chat") add("slack");
    return ids;
  }

  /// The tracker a ticket key belongs to: the one listing its prefix, else
  /// the primary. Mirrors `application::trackers::TrackerSet`.
  function ticketTracker(key, s) {
    const m = /^([A-Za-z][A-Za-z0-9]*)-\d+$/.exec(String(key || "").trim());
    if (!m) return null;
    const prefix = m[1].toUpperCase();
    const lists = (v) =>
      String(v || "")
        .split(/[,\s]+/)
        .map((p) => p.trim().toUpperCase())
        .filter(Boolean)
        .includes(prefix);
    const jira = !!(s && s.jiraSite);
    const linear = !!(s && s.linearWorkspace);
    const primary = (s && s.primaryTracker) || "jira";
    if (primary === "none") return null;
    if (jira && lists(s.jiraPrefixes)) return "jira";
    if (linear && lists(s.linearPrefixes)) return "linear";
    if (primary === "linear" && linear) return "linear";
    return jira ? "jira" : linear ? "linear" : null;
  }

  /// An item setting that overrides a global one: what the row says.
  /// `value` empty = the item follows the default.
  function itemOverride({ value, fallback, from }) {
    const overridden = !!String(value || "").trim();
    return {
      overridden,
      effective: overridden ? String(value).trim() : fallback || "",
      note: `Default (from ${from}): ${fallback || "none"}`,
      badge: overridden ? "Overridden for this item" : "",
    };
  }

  /// The ticket row of an item's settings: which tracker the key goes to.
  function ticketRouteNote(key, detected, settings) {
    const k = String(key || "").trim() || String(detected || "").trim();
    if (!k) return "No ticket: sharing asks for a key each time.";
    const t = ticketTracker(k, settings);
    const how = String(key || "").trim() ? "" : " (found in the title or branch)";
    if (!t) return `${k}${how}: no tracker is set up for this key.`;
    return `${k}${how} belongs to ${t === "jira" ? "Jira" : "Linear"}, by its prefix or the primary tracker.`;
  }

  // ── Your own server (ssh tunnel) ───────────────────────────────────

  const STEP_MARK = { done: "✓", todo: "○", failing: "✕" };
  /// The checklist's rows: mark, class and the one button a step offers.
  function sshSteps(view) {
    const fixes = {
      check: "Check again",
      setup: view.setup === "manual" ? "Show the steps" : "Set up my server…",
      retry: "Retry",
      "turn-on": "Turn it on",
      password: "Enter password…",
    };
    return (view.steps || []).map((s) => ({
      ...s,
      mark: STEP_MARK[s.state] || "○",
      cls: s.state === "done" ? "ok" : s.state === "failing" ? "bad" : "todo",
      button: s.fix ? { id: s.fix, label: fixes[s.fix] || "Check again" } : null,
    }));
  }

  /// What the manual path shows: each file and command, in order, with the
  /// values filled in. Empty until the domain is named.
  function sshManualBlocks(view) {
    const f = view.server;
    if (!f) return [];
    const port = view.remotePort;
    return [
      { id: "dir", title: "1. On your server, make the folder", text: `mkdir -p ${f.dir}/data ${f.dir}/config && cd ${f.dir}` },
      { id: "compose", title: `2. ${f.dir}/docker-compose.yml`, text: f.compose },
      { id: "caddyfile", title: `3. ${f.dir}/Caddyfile`, text: f.caddyfile },
      { id: "up", title: "4. Start it", text: "docker compose up -d", alt: { title: "or, without compose", text: f.dockerRun } },
      { id: "dns", title: "5. At your DNS provider", text: `A record: ${view.domain} → your server's public address`, plain: true },
      {
        id: "any",
        title: "Any other reverse proxy works",
        text: `It only has to serve https://${view.domain} and forward it to 127.0.0.1:${port} on the server.`,
        plain: true,
      },
    ];
  }

  /// The manual steps as one script to paste on the server.
  function sshManualScript(view) {
    const f = view.server;
    if (!f) return "";
    const here = (path, body) => `cat > ${path} <<'CLASH_EOF'\n${body.replace(/\n$/, "")}\nCLASH_EOF`;
    return [
      "#!/bin/sh",
      "set -e",
      `mkdir -p ${f.dir}/data ${f.dir}/config`,
      `cd ${f.dir}`,
      here("docker-compose.yml", f.compose),
      here("Caddyfile", f.caddyfile),
      "docker compose up -d",
      "",
    ].join("\n");
  }

  /// The entry's one-line state, from its steps.
  function sshHeadline(view) {
    const steps = view.steps || [];
    if (!view.host || !view.domain) return "Two fields: your server and your domain.";
    const failing = steps.find((s) => s.state === "failing");
    if (failing) return failing.detail || failing.label;
    const todo = steps.find((s) => s.state !== "done");
    if (todo) return `Next: ${todo.label.charAt(0).toLowerCase()}${todo.label.slice(1)}.`;
    return `Connected: ${view.site || `https://${view.domain}`}`;
  }

  /// What "Set up my server" will do, said before it runs: the system the
  /// script is written for, the ports, and what it asks first.
  function sshSetupWords(view) {
    const f = view.server || {};
    const site = view.site || `https://${view.domain}`;
    const https = f.httpsPort || 443;
    const http = f.httpPort || 80;
    const ports =
      https !== 443
        ? ` Port 443 is taken on the server, so Caddy serves the page on ${https} — the address becomes ${site}.`
        : http !== 80
          ? ` Port 80 is taken on the server, so Caddy uses ${http} for HTTP and gets its certificate over 443.`
          : "";
    return (
      `Written for ${f.madeFor || "your server"}: clash sets up Linux servers only. ` +
      `It writes to ${f.dir} and runs Caddy in Docker, serving ${site} to the tunnel.${ports} ` +
      `It asks before installing Docker (only if it is missing) and before opening ports ${http} and ${https} in ufw or firewalld (only if one is on). ` +
      "It runs in a terminal tab, where sudo can ask for your password. Running it again is safe."
    );
  }

  const api = {
    CONN_GROUPS,
    VIA,
    viaLabel,
    connPill,
    connHeadline,
    connActions,
    sendConfirm,
    connGuide,
    guideParts,
    connOpenByDefault,
    mcpChips,
    setupChecklist,
    connHint,
    keeperConnNeeds,
    ticketTracker,
    itemOverride,
    ticketRouteNote,
    sshSteps,
    sshManualBlocks,
    sshManualScript,
    sshHeadline,
    sshSetupWords,
  };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
