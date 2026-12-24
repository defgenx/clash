// ── New session modal ───────────────────────────────────────────

let nsPresets = [];

/// `opts.firstMessage`: what the new session is told once it is ready (the
/// stream's talk box). A click handler passes an event, which carries none.
function showNewSessionModal(opts) {
  $("ns-error").classList.add("hidden");
  $("ns-first").value = opts && typeof opts.firstMessage === "string" ? opts.firstMessage : "";
  // Native browser webviews paint over all DOM regardless of z-index — every
  // dialog must drop them or it opens invisibly behind one. fitAll() restores.
  hideBrowserWebviews();
  $("modal-backdrop").classList.remove("hidden");
  // Prefill cwd fresh on every open — a stale value from a previous open
  // is never kept. The configured default directory (settings) wins, then
  // the focused session's project, then home. Never leaves the field empty.
  const cur = state.sessions.find((x) => x.id === state.activeTab);
  $("ns-cwd").value =
    state.settings.defaultCwd ||
    (cur && (cur.cwd || cur.project_path)) ||
    state.homeDir ||
    "";
  if ($("ns-cwd").value) loadPresetsForCwd();
  syncAgentPicker();
  document.querySelector(`input[name="ns-face"][value="${sessionFaces.fresh}"]`).checked = true;
  setTimeout(() => $("ns-cwd").focus(), 0);
}

/// Pre-select the configured default agent on every open — the choice is
/// made per session, so a previous pick is not carried over — and grey out
/// an agent whose binary does not resolve, instead of letting the spawn fail.
async function syncAgentPicker() {
  const cfg = await wfAgentSettings();
  for (const c of wfAgentChoices(cfg)) {
    const input = document.querySelector(`input[name="ns-agent"][value="${c.value}"]`);
    const wrap = $(`ns-agent-${c.value}-wrap`);
    if (!input || !wrap) continue;
    input.disabled = !c.available;
    wrap.classList.toggle("unavailable", !c.available);
    wrap.title = c.available ? agentLabel(c.value) : c.reason;
  }
  const want = wfAgentDefault("", { ...cfg, workflowAgent: cfg.defaultAgent });
  const pick = document.querySelector(`input[name="ns-agent"][value="${want}"]`);
  if (pick) pick.checked = true;
  syncModelPicker();
}

/// The model the new session starts on, "" = the agent's own default; picked
/// again on every open and for every agent.
let nsModel = "";
let nsModelPick = null;
let nsModelsSeq = 0;

/// Offer the modes the picked agent can start in, *Default* chosen; the row
/// is away for an agent that has none.
function syncModePicker() {
  const modes = agentStartModes(selectedAgent());
  $("ns-mode-row").classList.toggle("hidden", !modes.length);
  $("ns-mode").replaceChildren(
    ...modes.map((m) => {
      const opt = keeperEl("label", "ns-agent-opt");
      opt.title = m.detail;
      const input = Object.assign(document.createElement("input"), { type: "radio", name: "ns-mode", value: m.name, checked: !m.name });
      opt.append(input, ` ${m.label}`);
      return opt;
    })
  );
}

function selectedStartMode() {
  const el = document.querySelector('input[name="ns-mode"]:checked');
  return el ? el.value : "";
}

/// Offer the picked agent's own models (`agent_models`), *Default* chosen.
async function syncModelPicker() {
  if (!nsModelPick) {
    nsModelPick = modelPickerEl({ title: "The model this session starts on", onPick: (v) => (nsModel = v) });
    $("ns-model-row").appendChild(nsModelPick);
    document.querySelector("#new-session-modal .ns-agent:not(.ns-face)").addEventListener("change", syncModelPicker);
  }
  syncModePicker();
  const seq = ++nsModelsSeq;
  nsModel = "";
  nsModelPick.setValue("");
  nsModelPick.setModels([{ value: "", label: "Default", detail: "the agent's own default model", group: "" }]);
  try {
    const models = await invoke("agent_models", { agent: selectedAgent() });
    if (seq === nsModelsSeq && models) nsModelPick.setModels(models);
  } catch (e) {
    dlog(`agent models failed: ${e}`);
  }
}

function selectedAgent() {
  const el = document.querySelector('input[name="ns-agent"]:checked');
  return el ? el.value : baseAgent();
}

function hideNewSessionModal() {
  $("modal-backdrop").classList.add("hidden");
  fitAll(); // bring the browser webviews hidden by showNewSessionModal() back
}

/// Native folder picker (tauri-plugin-dialog) seeded from a starting path.
/// Returns the chosen absolute directory, or null when cancelled/unavailable.
async function pickDirectory(defaultPath, title = "Choose a working directory") {
  try {
    const picked = await invoke("plugin:dialog|open", {
      options: {
        directory: true,
        multiple: false,
        defaultPath: (defaultPath || "").trim() || state.homeDir || undefined,
        title,
      },
    });
    return typeof picked === "string" ? picked : null;
  } catch (e) {
    console.error("folder picker failed:", e);
    return null;
  }
}

/// Native file picker — the sibling of [`pickDirectory`] for the path fields
/// that name a *file* (a plan's markdown, the `claude` binary). `filters` is
/// tauri-plugin-dialog's shape: `[{ name, extensions }]`; omit it to accept
/// anything, which is what an executable with no extension needs.
///
/// The seed is a directory, so a field already holding a file path is trimmed
/// back to its parent — handing a file to `defaultPath` opens the wrong place
/// (or nothing) depending on the platform dialog.
async function pickFile(defaultPath, title = "Choose a file", filters = null) {
  const seed = (defaultPath || "").trim();
  const dir = seed.includes("/") ? seed.slice(0, seed.lastIndexOf("/")) : "";
  try {
    const picked = await invoke("plugin:dialog|open", {
      options: {
        directory: false,
        multiple: false,
        defaultPath: dir || state.homeDir || undefined,
        title,
        ...(filters ? { filters } : {}),
      },
    });
    return typeof picked === "string" ? picked : null;
  } catch (e) {
    console.error("file picker failed:", e);
    return null;
  }
}

/// Native save dialog. `defaultPath` is a full path the backend named;
/// returns the chosen path or null when cancelled.
async function pickSavePath(defaultPath, title, filters = null) {
  try {
    const picked = await invoke("plugin:dialog|save", {
      options: { defaultPath: defaultPath || undefined, title, ...(filters ? { filters } : {}) },
    });
    return typeof picked === "string" ? picked : null;
  } catch (e) {
    console.error("save dialog failed:", e);
    return null;
  }
}

async function loadPresetsForCwd() {
  const cwd = $("ns-cwd").value.trim();
  const wrap = $("ns-preset-wrap");
  const select = $("ns-preset");
  select.innerHTML = `<option value="">— none —</option>`;
  nsPresets = [];
  if (!cwd) {
    wrap.classList.add("hidden");
    return;
  }
  try {
    nsPresets = await invoke("list_presets", { projectDir: cwd });
  } catch (e) {
    console.error("list_presets failed:", e);
  }
  if (nsPresets.length === 0) {
    wrap.classList.add("hidden");
    return;
  }
  nsPresets.forEach((p, i) => {
    const opt = document.createElement("option");
    opt.value = String(i);
    opt.textContent = p.description ? `${p.name} — ${p.description}` : p.name;
    select.appendChild(opt);
  });
  wrap.classList.remove("hidden");
}

function selectedPreset() {
  const v = $("ns-preset").value;
  return v === "" ? null : nsPresets[Number(v)];
}

async function createSession() {
  const name = $("ns-name").value;
  let cwd = $("ns-cwd").value.trim();
  const preset = selectedPreset();
  let worktree = $("ns-worktree").checked;

  if (preset) {
    if (preset.directory && preset.directory !== ".") {
      cwd = `${cwd.replace(/\/$/, "")}/${preset.directory.replace(/^\.\//, "")}`;
    }
    if (preset.worktree === true) worktree = true;
  }

  // A worktree session runs the same checkout a workflow launch does, so it
  // reports itself the same way — under its own key, the session name.
  const wtKey = worktree ? (name || (preset ? preset.name : "")).trim() : null;
  try {
    let sid;
    if (worktree) {
      wfLaunching.add(wtKey);
      showProgress(`Setting up the worktree session “${wtKey}”…`);
      sid = await invoke("create_worktree_session", {
        name: wtKey,
        projectPath: cwd,
        cols: 120,
        rows: 40,
        agent: selectedAgent(),
        model: nsModel,
        mode: selectedStartMode(),
      });
    } else {
      sid = await invoke("create_new_session", {
        name: name || (preset ? preset.name : ""),
        cwd,
        cols: 120,
        rows: 40,
        agent: selectedAgent(),
        model: nsModel,
        mode: selectedStartMode(),
      });
    }
    const first = $("ns-first").value.trim();
    hideNewSessionModal();
    $("ns-name").value = "";
    $("ns-worktree").checked = false;
    $("ns-first").value = "";
    await refreshSessions();
    // Queued behind the session's start, the preset's prompt first: the prompt
    // queue delivers each once the agent is ready, never into a dialog.
    (async () => {
      for (const text of [preset && preset.prompt, first].filter(Boolean)) {
        await invoke("conversation_send", { sessionId: sid, text, when: "auto" });
      }
    })().catch((e) => flashToast(`The first message was not sent: ${e}`));
    // The pick is kept for the next new session, and is this one's face.
    const face = document.querySelector('input[name="ns-face"]:checked').value;
    sessionFaces = withFace(withFreshFace(sessionFaces, face), sid, face);
    await openSession(sid);
  } catch (e) {
    const err = $("ns-error");
    err.textContent = String(e);
    err.classList.remove("hidden");
  } finally {
    if (wtKey !== null) {
      wfLaunching.delete(wtKey);
      if (!wfLaunching.size) hideProgress();
    }
  }
}

// ── PTY event stream ────────────────────────────────────────────

function base64ToBytes(b64) {
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  return bytes;
}

// PR sniffing: the newest GitHub PR URL seen in each session's output
// (sidebar chip + tab context menu). A rolling tail buffers
// URLs split across output chunks.
const PR_RE = /https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/pull\/\d+/g;
const prTails = new Map(); // session id -> recent output text
state.prUrls = new Map(); // session id -> last PR url

function sniffPrUrl(sid, bytes) {
  let text;
  try {
    text = new TextDecoder().decode(bytes);
  } catch {
    return;
  }
  const tail = ((prTails.get(sid) || "") + text).slice(-4096);
  prTails.set(sid, tail);
  PR_RE.lastIndex = 0;
  let m;
  let last = null;
  while ((m = PR_RE.exec(tail))) last = m[0];
  if (last && state.prUrls.get(sid) !== last) {
    state.prUrls.set(sid, last);
    renderSidebar();
  }
}

function onPtyOutput(session_id, data) {
  const bytes = base64ToBytes(data);
  const entry = state.open.get(session_id);
  if (entry && entry.term) entry.term.write(bytes);
  sniffPrUrl(session_id, bytes);
}

/// Terminal output is pulled, never pushed as an event: tauri delivers an
/// event by evaluating a script that embeds its payload, and WebKit kept every
/// one alive — the web view grew by all the terminal output it ever received.
/// `pty_drain` long-polls (returns at once when output is queued, else after
/// 20s) and its reply evaluates nothing. Full rationale: docs/gui.md →
/// *Terminal output*.
async function pumpPtyOutput() {
  for (;;) {
    let items;
    try {
      items = await invoke("pty_drain");
    } catch (e) {
      dlog(`pty_drain failed: ${e} — retrying`);
      await new Promise((r) => setTimeout(r, 500));
      continue;
    }
    for (const it of items) {
      try {
        if (it.kind === "output") onPtyOutput(it.session_id, it.data);
        else if (it.kind === "exited") onPtyExited(it.session_id, it.exit_code);
      } catch (e) {
        console.error(e);
      }
    }
  }
}
pumpPtyOutput();

listen("statuses-changed", refreshSessionsLive);
listen("session-attention", (event) => {
  const { session_id } = event.payload;
  // Badge unless the session is in a visible pane of the active workspace
  // and the window is focused.
  const visible = ws().panes.includes(session_id) && document.hasFocus();
  if (!visible) {
    state.unread.add(session_id);
    renderSidebar();
  }
});

// A queued follow-up just went to a session's PTY (or failed to). The toast is
// the whole feedback loop for a delivery that happens while you are looking at
// something else — the badge dropping on its own is not an answer to "did it
// send?".
listen("remote-session-started", (event) => {
  const { id, workspace } = event.payload || {};
  claimStartedElsewhere(id, workspace);
});
listen("keepers-changed", () => syncKeepersView());
listen("clash-notice", (event) => flashToast(event.payload));
listen("teams-changed", () => teamsChanged());
listen("insights-changed", () => syncInsights(true));
listen("prompt-delivered", (event) => {
  const { name, remaining, error } = event.payload;
  if (error) flashToast(`Follow-up to ${name} failed: ${error}`);
  else
    flashToast(
      `Follow-up delivered to ${name}${remaining ? ` (${remaining} still queued)` : ""}`
    );
  refreshQueuedPrompts();
});

function onPtyExited(session_id, exit_code) {
  if (isShellTerm(session_id)) {
    // `exit` in a shell terminal closes its tab, like a real terminal.
    dropTerminal(session_id);
    return;
  }
  const entry = state.open.get(session_id);
  if (entry) {
    entry.term.writeln(
      `\r\n\x1b[33m── session exited (${exit_code ?? "?"}) ──\x1b[0m`
    );
  }
  refreshSessions();
}
