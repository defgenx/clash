// ── Connections ─────────────────────────────────────────────────────
// Settings › Connections: every outside tool, its state, its check and its
// settings. The model is connections.js; the rows and their states are the
// backend's (`connections_status`). Design: docs/gui.md → Connections.

/// The last list (`{ rows, mcp, mcpChecked }`): the page's, and every hint's
/// elsewhere (keeper editor, share dialog, item settings).
let connView = null;
/// Trackers, chat and notify settings; secrets only as `*Set` flags.
let connShare = null;
const connTesting = new Set();
/// The last check of each connection this window ran, shown under its row.
const connLast = {};
/// Repaints whatever shows connections besides the page (the checklist).
let connOnChange = null;

function connRow(id) {
  return connView ? connView.rows.find((r) => r.id === id) : null;
}

async function refreshConnections() {
  try {
    connView = await invoke("connections_status");
  } catch (_) {}
  renderConnections();
  return connView;
}
let connRefreshTimer = null;
/// Coalesce the refreshes a burst of setting changes asks for.
function scheduleConnRefresh() {
  clearTimeout(connRefreshTimer);
  connRefreshTimer = setTimeout(refreshConnections, 150);
}

/// A two-or-more-way choice as one row of buttons: the shape of every `via`
/// control and of the server's auto/manual choice.
function paintSeg(seg, options, value, onPick) {
  seg.replaceChildren();
  for (const o of options) {
    const b = keeperEl("button", "seg-btn" + (o.value === value ? " on" : ""), o.label);
    b.type = "button";
    b.setAttribute("role", "radio");
    b.setAttribute("aria-checked", o.value === value ? "true" : "false");
    b.title = o.hint || "";
    b.onclick = () => {
      if (o.value !== value) onPick(o.value);
    };
    seg.appendChild(b);
  }
}

/// Once: each section's line, and the Advanced fold of every connection.
function initConnections() {
  const page = document.querySelector('#settings-pane .settings-tab[data-tab="connections"]');
  if (!page || page.dataset.built) return;
  page.dataset.built = "1";
  for (const set of page.querySelectorAll(".conn-set")) {
    const g = CONN_GROUPS.find((x) => x.id === set.dataset.connGroup);
    set.querySelector(".conn-about").textContent = g ? g.about : "";
  }
  for (const adv of page.querySelectorAll(".conn-advanced")) {
    const t = keeperEl("button", "conn-adv-toggle");
    t.type = "button";
    t.innerHTML = `${svgIcon("chevron", 11)}<span>Advanced</span>`;
    t.setAttribute("aria-expanded", "false");
    t.onclick = () => t.setAttribute("aria-expanded", adv.classList.toggle("open") ? "true" : "false");
    adv.before(t);
  }
}

/// Rows about an agent (`row.agent`) have no card in the page: each gets
/// one here, in row order, ahead of its group's own cards.
function ensureAgentCards(page, rows) {
  for (const row of rows || []) {
    if (!row.agent || page.querySelector(`.conn[data-conn="${CSS.escape(row.id)}"]`)) continue;
    const set = page.querySelector(`.conn-set[data-conn-group="${CSS.escape(row.group)}"]`);
    if (!set) continue;
    const card = keeperEl("div", "settings-card conn");
    card.dataset.conn = row.id;
    card.dataset.agent = row.agent;
    const body = keeperEl("div", "conn-body setting-sub");
    body.appendChild(keeperEl("div", "conn-guide"));
    card.append(keeperEl("div", "conn-head"), body);
    set.insertBefore(card, set.querySelector(".conn:not([data-agent])"));
  }
}

function renderConnections() {
  if (connOnChange) connOnChange();
  const page = document.querySelector('#settings-pane .settings-tab[data-tab="connections"]');
  if (!page || !connView) return;
  initConnections();
  const head = connHeadline(connView.rows);
  $("conn-headline").textContent = head.text;
  $("conn-headline").classList.toggle("bad", head.failing > 0);
  ensureAgentCards(page, connView.rows);
  for (const el of page.querySelectorAll(".conn")) {
    const row = connRow(el.dataset.conn);
    el.classList.toggle("hidden", !row);
    if (!row) continue;
    if (!el.dataset.seen) {
      el.dataset.seen = "1";
      if (connOpenByDefault(row)) el.classList.add("open");
    }
    paintConnHead(el, row);
    paintConnGuide(el, row);
  }
  const chips = $("conn-mcp");
  chips.replaceChildren();
  for (const c of mcpChips(connView.mcp, connView.mcpChecked)) {
    const chip = keeperEl("span", `conn-chip ${c.cls}`, c.name);
    if (c.label) chip.appendChild(keeperEl("small", "", c.label));
    chips.appendChild(chip);
  }
}

/// A sentence from a row, with each `command` in it a click from the
/// clipboard.
function connText(tag, cls, text) {
  const el = keeperEl(tag, cls);
  for (const part of guideParts(text)) {
    if (!part.code) {
      el.appendChild(document.createTextNode(part.text));
      continue;
    }
    const code = keeperEl("button", "conn-cmd", part.text);
    code.type = "button";
    code.title = "Copy";
    code.onclick = () => copyText(part.text, "the command");
    el.appendChild(code);
  }
  return el;
}

function paintConnHead(el, row) {
  const testing = connTesting.has(row.id);
  const pill = testing ? { label: "Testing…", cls: "busy" } : connPill(row.state);
  const title = keeperEl("button", "conn-title");
  title.type = "button";
  title.setAttribute("aria-expanded", el.classList.contains("open") ? "true" : "false");
  title.innerHTML = svgIcon("chevron", 12);
  title.append(keeperEl("span", "conn-name", row.name), keeperEl("span", `conn-pill ${pill.cls}`, pill.label));
  if (row.via) title.appendChild(keeperEl("span", "conn-via-tag", viaLabel(row.via)));
  title.onclick = () => title.setAttribute("aria-expanded", el.classList.toggle("open") ? "true" : "false");
  const actions = keeperEl("span", "conn-actions");
  for (const a of connActions(row)) {
    const b = keeperEl("button", "act-btn" + (a.primary ? " primary" : ""), a.label);
    b.type = "button";
    b.disabled = testing;
    b.onclick = () => busyButton(b, () => runConnAction(row, a));
    actions.appendChild(b);
  }
  const lines = [connText("p", "conn-summary", row.summary)];
  if (row.fix) lines.push(connText("p", "conn-fix", row.fix));
  // The row's own sentence is usually the check's answer already.
  const last = connLast[row.id];
  if (last && !testing && last.message !== row.summary) lines.push(connText("p", `conn-result ${last.ok ? "ok" : "bad"}`, `${last.ok ? "✓" : "✕"} Last test: ${last.message}`));
  el.querySelector(".conn-head").replaceChildren(title, actions, ...lines);
}

/// The setup steps of a row that is not working yet. A command is a click
/// away from the clipboard.
function paintConnGuide(el, row) {
  const box = el.querySelector(".conn-guide");
  const steps = connGuide(row);
  box.classList.toggle("hidden", !steps.length);
  box.replaceChildren();
  if (!steps.length) return;
  box.appendChild(keeperEl("div", "conn-guide-title", row.state === "failing" ? "To fix it" : "To set it up"));
  const ol = document.createElement("ol");
  for (const step of steps) ol.appendChild(connText("li", "", step));
  box.appendChild(ol);
}

async function runConnAction(row, action) {
  if (action.id === "open") return openSettings(action.target);
  if (action.id === "goto") return openConnection(action.target);
  if (action.id === "install") {
    try {
      connView = await invoke("connections_install_hooks");
      flashToast("Status hooks written");
    } catch (e) {
      uiAlert(`Install failed: ${e}`);
    }
    return renderConnections();
  }
  const send = action.id === "send";
  if (send && !(await uiDialog({ message: sendConfirm(row), okLabel: "Post the message" }))) return;
  await testConnection(row.id, send);
}

/// Run one connection's check and show its answer on the row. Nothing is
/// posted unless `send`.
async function testConnection(id, send = false) {
  if (id === "ssh") return sshCheck();
  connTesting.add(id);
  renderConnections();
  try {
    const out = await invoke("connection_test", { id, send });
    connView = out.view;
    if (out.result) connLast[id] = out.result;
  } catch (e) {
    connLast[id] = { ok: false, message: String(e) };
  } finally {
    connTesting.delete(id);
    renderConnections();
  }
}

/// Every check that posts nothing, Claude Code's servers first: the agent
/// routes read that answer.
$("conn-test-all").onclick = () =>
  busyButton($("conn-test-all"), async () => {
    const rows = (connView ? connView.rows : []).filter((r) => r.testable && r.state !== "off");
    const ids = [...rows.filter((r) => r.id === "mcp"), ...rows.filter((r) => r.id !== "mcp")].map((r) => r.id);
    for (const id of ids) await testConnection(id);
  });
$("conn-checklist").onclick = () => openSetupChecklist();
$("setup-checklist-btn").onclick = () => {
  closeSettings();
  openSetupChecklist();
};

/// The line under an item setting that overrides a global one: the default
/// and where it is set, a mark when the item departs from it, and one click
/// back. `value` reads the row's control.
function wfOverrideNote(row, { value, fallback, from, open, reset }) {
  const el = keeperEl("div", "wf-override");
  const paint = () => {
    const o = itemOverride({ value: value(), fallback, from });
    row.classList.toggle("overridden", o.overridden);
    const where = keeperEl("button", "act-btn", `${from}…`);
    where.type = "button";
    where.title = `Open the default in Settings › ${from}`;
    where.onclick = () => openSettings(open);
    el.replaceChildren(keeperEl("span", "", o.note));
    if (o.overridden) {
      const back = keeperEl("button", "act-btn", "Use the default");
      back.type = "button";
      back.onclick = reset;
      el.append(keeperEl("span", "wf-override-badge", o.badge), back);
    }
    el.appendChild(where);
  };
  paint();
  return { el, paint };
}

/// Open Settings on one connection, unfolded.
function openConnection(id) {
  openSettings("connections");
  const page = document.querySelector('#settings-pane .settings-tab[data-tab="connections"]');
  if (page && connView) ensureAgentCards(page, connView.rows);
  const el = document.querySelector(`#settings-pane .conn[data-conn="${id}"]`);
  if (!el) return;
  el.classList.add("open");
  setTimeout(() => {
    renderConnections();
    el.scrollIntoView({ block: "center" });
    el.classList.remove("setting-flash");
    void el.offsetWidth;
    el.classList.add("setting-flash");
    el.addEventListener("animationend", () => el.classList.remove("setting-flash"), { once: true });
  }, 0);
}

/// "What this needs" elsewhere: one line per connection with its state and
/// a way to its entry. Null when nothing is needed. Settings sits under
/// dialogs, so the dialog holding the hints (`backdrop`) steps aside while
/// Settings is open and is repainted on the way back.
function connHintsEl(ids, { backdrop, repaint }) {
  const hints = ids.map((id) => connHint(connView ? connView.rows : [], id)).filter(Boolean);
  if (!hints.length) return null;
  const box = keeperEl("div", "conn-hints");
  box.appendChild(keeperEl("div", "conn-hints-title", "Connections this needs"));
  for (const h of hints) {
    const line = keeperEl("div", "conn-hint");
    line.append(keeperEl("span", `conn-pill ${h.cls}`, h.label), keeperEl("b", "", h.name), connText("span", "conn-hint-text", h.fix && h.state !== "working" ? `${h.text} ${h.fix}` : h.text));
    const open = keeperEl("button", "act-btn", h.state === "off" ? "Set up…" : h.state === "failing" ? "Fix…" : "Open");
    open.type = "button";
    open.title = `Open ${h.name} in Settings › Connections`;
    open.onclick = () => {
      backdrop.classList.add("hidden");
      settingsParked = { backdrop, repaint };
      openConnection(h.id);
    };
    line.appendChild(open);
    box.appendChild(line);
  }
  return box;
}

// Trackers, chat and the decision announcements: one patch command, each
// field its own key.
const SHARE_FIELDS = [
  ["set-wf-jira-url", "jiraSite"],
  ["set-trk-jira-prefixes", "jiraPrefixes"],
  ["set-wf-jira-skill", "jiraSkill"],
  ["set-wf-jira-email", "jiraEmail"],
  ["set-trk-linear-workspace", "linearWorkspace"],
  ["set-trk-linear-prefixes", "linearPrefixes"],
  ["set-trk-linear-skill", "linearSkill"],
  ["set-slack-skill", "slackSkill"],
  ["set-discord-skill", "discordSkill"],
  ["set-trk-primary", "primaryTracker"],
  ["set-wf-notify-webhook", "notifyWebhook"],
];
/// Write-only fields: the backend says whether one is stored, never what.
const SHARE_SECRETS = [
  ["set-wf-jira-token", "jiraApiToken", "jiraTokenSet", "API token"],
  ["set-trk-linear-key", "linearApiKey", "linearKeySet", "lin_api_…"],
  ["set-slack-webhook", "slackWebhook", "slackWebhookSet", "https://hooks.slack.com/services/…"],
  ["set-discord-webhook", "discordWebhook", "discordWebhookSet", "https://discord.com/api/webhooks/…"],
];
const SHARE_DEFAULTS = { notifyWebhook: "off", primaryTracker: "jira" };

function syncShareSettingsUi(s) {
  connShare = s;
  for (const [id, key] of SHARE_FIELDS) if (document.activeElement !== $(id)) $(id).value = s[key] || SHARE_DEFAULTS[key] || "";
  for (const [id, , flag, empty] of SHARE_SECRETS) {
    $(id).value = "";
    $(id).placeholder = s[flag] ? "•••••• (stored)" : empty;
  }
  for (const seg of document.querySelectorAll("#settings-pane .conn-via")) {
    const tool = seg.dataset.viaFor;
    const via = s[`${tool}Via`] === "clash" ? "clash" : "agent";
    paintSeg(seg, VIA, via, (v) => setShare({ [`${tool}Via`]: v }));
    seg.closest(".setting-row").querySelector(".conn-via-hint").textContent = VIA.find((v) => v.value === via).hint;
  }
  // Only the fields of the chosen way show: the other way's are not in play.
  for (const row of document.querySelectorAll("#settings-pane [data-via]")) {
    const [tool, via] = row.dataset.via.split(":");
    row.classList.toggle("via-off", (s[`${tool}Via`] === "clash" ? "clash" : "agent") !== via);
  }
}
async function setShare(patch) {
  try {
    syncShareSettingsUi(await invoke("set_workflow_share_settings", { change: patch }));
  } catch (e) {
    uiAlert(`${e}`);
    invoke("get_workflow_share_settings").then(syncShareSettingsUi, () => {});
  }
  // A check answered for the old settings.
  for (const id of ["jira", "linear", "slack", "discord"]) delete connLast[id];
  refreshConnections();
}
for (const [id, key] of [...SHARE_FIELDS, ...SHARE_SECRETS]) $(id).addEventListener("change", () => setShare({ [key]: $(id).value }));

// ── Your own server (remote.tunnel = ssh) ───────────────────────────

const SSH_SETUP = [
  { value: "auto", label: "Set it up for me", hint: "Linux servers only. After “Check now”, clash writes a script for your server's distribution, shows it to you, then runs it in a terminal: Caddy in Docker, in ~/clash-tunnel, on ports 80 and 443 or free ones beside them. It asks before installing Docker or opening the firewall." },
  { value: "manual", label: "I'll set it up myself", hint: "clash runs nothing on the server: copy the files and commands below." },
];
let sshView = null;
let sshTick = null;
let sshCheckedAt = 0;
let sshAskedNeed = false;
let sshAsking = false;

function renderSsh(view) {
  if (!view) return;
  sshView = view;
  const put = (id, v) => {
    if (document.activeElement !== $(id)) $(id).value = v ?? "";
  };
  put("set-ssh-host", view.host);
  put("set-ssh-domain", view.domain);
  put("set-ssh-email", view.email);
  put("set-ssh-port", view.remotePort);
  put("set-ssh-path", view.pathSetting);
  $("set-ssh-path").placeholder = view.found && !view.pathSetting ? view.found : "found on PATH";
  $("ssh-found").textContent = view.found ? `Empty: the first ssh on PATH (${view.found}).` : "No ssh was found: name its binary.";
  $("ssh-password-state").textContent = view.passwordHeld
    ? "Held in memory until clash quits."
    : view.host
      ? "None: clash logs in with your ssh keys, and asks when the server wants a password."
      : "None.";
  $("set-ssh-password-forget").hidden = !view.passwordHeld;
  $("set-ssh-password").disabled = !view.host;
  $("ssh-distros").textContent = `Linux servers only: ${view.distros}.`;
  // The server wants a password: ask once per need, so a Cancel stays one.
  if (!view.passwordNeeded) sshAskedNeed = false;
  else if (!sshAskedNeed) {
    sshAskedNeed = true;
    sshAskPassword().then((given) => given && sshCheck());
  }
  $("set-ssh-on").checked = !!view.on;
  $("ssh-on-hint").textContent = view.on ? sshHeadline(view) : "clash keeps an ssh tunnel to it while the remote page is on, and reconnects when it drops.";
  const setup = view.setup === "manual" ? "manual" : "auto";
  paintSeg($("set-ssh-setup"), SSH_SETUP, setup, (v) => setSsh({ setup: v }));
  $("ssh-setup-hint").textContent = SSH_SETUP.find((o) => o.value === setup).hint;

  const steps = $("ssh-steps");
  steps.replaceChildren();
  for (const s of sshSteps(view)) {
    const line = keeperEl("div", `ssh-step ${s.cls}`);
    line.append(keeperEl("span", "ssh-step-mark", s.mark), keeperEl("b", "", s.label), keeperEl("span", "ssh-step-detail", s.detail));
    if (s.button) {
      const b = keeperEl("button", "act-btn", s.button.label);
      b.type = "button";
      b.onclick = () => busyButton(b, () => sshStepAction(s.button.id));
      line.appendChild(b);
    }
    steps.appendChild(line);
  }
  const foot = keeperEl("div", "ssh-actions");
  const check = keeperEl("button", "act-btn", "Check now");
  check.type = "button";
  check.disabled = !view.host;
  check.onclick = () => busyButton(check, sshCheck);
  foot.appendChild(check);
  // Running it again is safe, so it stays offered once the step is done.
  if (setup === "auto" && !sshSteps(view).some((s) => s.button && s.button.id === "setup")) {
    const run = keeperEl("button", "act-btn", "Set up my server again…");
    run.type = "button";
    run.disabled = !view.host || !(view.server && view.server.script);
    run.title = view.serverError || (view.server && view.server.scriptError) || "Shows the script first, then runs it on your server in a terminal tab";
    run.onclick = () => sshSetupDialog();
    foot.appendChild(run);
  }
  steps.appendChild(foot);

  const manual = $("ssh-manual");
  manual.hidden = setup !== "manual";
  manual.replaceChildren();
  if (setup === "manual") {
    const blocks = sshManualBlocks(view);
    if (!blocks.length) manual.appendChild(keeperEl("p", "settings-note", view.serverError || "Name your domain to see the steps."));
    const codeBlock = (title, text, plain) => {
      const b = keeperEl("div", "ssh-block");
      const head = keeperEl("div", "ssh-block-head");
      head.appendChild(keeperEl("span", "", title));
      if (!plain) {
        const copy = keeperEl("button", "act-btn", "Copy");
        copy.type = "button";
        copy.onclick = () => copyText(text, "it");
        head.appendChild(copy);
      }
      b.append(head, keeperEl(plain ? "p" : "pre", plain ? "ssh-block-text" : "ssh-block-code", text));
      return b;
    };
    for (const blk of blocks) {
      manual.appendChild(codeBlock(blk.title, blk.text, blk.plain));
      if (blk.alt) manual.appendChild(codeBlock(blk.alt.title, blk.alt.text, false));
    }
    if (blocks.length) {
      const all = keeperEl("button", "act-btn", "Copy all as a shell script");
      all.type = "button";
      all.title = "Steps 1 to 4 as one script to paste on the server";
      all.onclick = () => copyText(sshManualScript(view), "the script");
      const foot2 = keeperEl("div", "ssh-actions");
      foot2.appendChild(all);
      manual.appendChild(foot2);
    }
  }
  // "Reconnecting in N s" counts down while the page shows it.
  clearTimeout(sshTick);
  if (settingsOpen() && (view.steps || []).some((s) => s.id === "tunnel" && /^Reconnecting in/.test(s.detail))) sshTick = setTimeout(refreshSsh, 1000);
}

function refreshSsh() {
  return invoke("ssh_tunnel_info").then(renderSsh, () => {});
}
/// Ask for the server's password and hand it to the backend, which holds it
/// in memory only. True once one was given.
async function sshAskPassword() {
  if (sshAsking || !sshView || !sshView.host) return false;
  sshAsking = true;
  try {
    const password = await uiDialog({
      message: `Password for ${sshView.host}`,
      detail:
        "Your own server wants a password for the remote page's tunnel. clash keeps it in memory until it quits, to reconnect when the link drops. It is never written to disk.",
      input: "",
      secret: true,
      okLabel: "Connect",
    });
    if (!password) return false;
    // A wrong one makes the server ask again, so the next need is asked too.
    sshAskedNeed = false;
    await setSsh({ password });
    return true;
  } finally {
    sshAsking = false;
  }
}
async function setSsh(patch) {
  try {
    renderSsh(await invoke("set_ssh_tunnel", { change: patch }));
  } catch (e) {
    uiAlert(`Your own server: ${e}`);
    await refreshSsh();
  }
  invoke("get_remote_info").then(renderRemoteInfo, () => {});
}
/// Run the checklist's checks: ssh to the server (never a prompt), its
/// proxy, the domain's DNS and the public address.
async function sshCheck() {
  sshCheckedAt = Date.now();
  try {
    renderSsh(await invoke("check_ssh_tunnel"));
  } catch (e) {
    uiAlert(`Check failed: ${e}`);
  }
  scheduleConnRefresh();
}
async function sshStepAction(id) {
  if (id === "check") return sshCheck();
  if (id === "password") return (await sshAskPassword()) && sshCheck();
  if (id === "retry") {
    await invoke("retry_remote_tunnel").catch((e) => uiAlert(`Remote: ${e}`));
    return refreshSsh();
  }
  if (id === "setup") {
    if (sshView.setup === "manual") return $("ssh-manual").scrollIntoView({ block: "nearest" });
    return sshSetupDialog();
  }
  // turn-on: the switch below, or the remote page it waits for.
  if (sshView.on) return openSettings("remote.enabled");
  $("set-ssh-on").checked = true;
  $("set-ssh-on").dispatchEvent(new Event("change"));
}

/// "Set up my server": the script in full, then a terminal tab that runs it
/// over ssh (a tty, so sudo can ask). Nothing runs before the click.
function sshSetupDialog() {
  const view = sshView;
  if (!view || !view.server) return uiAlert(view && view.serverError ? view.serverError : "Name your server and your domain first.");
  if (!view.server.script) return uiAlert(view.server.scriptError || "Press “Check now” first.");
  const backdrop = document.createElement("div");
  backdrop.className = "dialog-backdrop";
  const box = keeperEl("div", "dialog-box ssh-setup-box");
  box.appendChild(keeperEl("p", "", `This is what will run on ${view.host}`));
  box.appendChild(keeperEl("p", "ssh-block-text", sshSetupWords(view)));
  box.appendChild(keeperEl("pre", "ssh-block-code", view.server.script));
  const actions = keeperEl("div", "modal-actions");
  const cancel = keeperEl("button", "", "Cancel");
  const copy = keeperEl("button", "", "Copy the script");
  const run = keeperEl("button", "primary", "Run it in a terminal");
  actions.append(cancel, copy, run);
  box.appendChild(actions);
  backdrop.appendChild(box);
  hideBrowserWebviews();
  document.body.appendChild(backdrop);
  const done = () => {
    backdrop.remove();
    fitAll();
  };
  cancel.onclick = done;
  copy.onclick = () => copyText(view.server.script, "the script");
  run.onclick = () =>
    busyButton(run, async () => {
      const home = ws();
      try {
        const sid = await invoke("ssh_tunnel_setup", { cols: 120, rows: 40 });
        done();
        closeSettings();
        await openSession(sid, "server setup", { home });
        sshWatchSetup();
      } catch (e) {
        uiAlert(`Could not start the setup: ${e}`);
      }
    });
  wireBackdropDismiss(backdrop, done);
  backdrop.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") done();
  });
  setTimeout(() => run.focus(), 0);
}
/// After a setup was started: check the server until its proxy is there
/// (five minutes at most), so the checklist ticks without a click.
function sshWatchSetup() {
  let left = 30;
  const again = async () => {
    try {
      renderSsh(await invoke("check_ssh_tunnel"));
    } catch (_) {}
    const proxy = ((sshView && sshView.steps) || []).find((s) => s.id === "proxy");
    if (proxy && proxy.state === "done") {
      scheduleConnRefresh();
      return flashToast("Your server is set up");
    }
    if (--left > 0) setTimeout(again, 10000);
  };
  setTimeout(again, 10000);
}

$("set-ssh-host").addEventListener("change", async () => {
  await setSsh({ host: $("set-ssh-host").value });
  if (sshView && sshView.host) sshCheck();
});
$("set-ssh-domain").addEventListener("change", async () => {
  await setSsh({ domain: $("set-ssh-domain").value });
  if (sshView && sshView.host && sshView.domain) sshCheck();
});
// The backend says whether one is held, never what it is.
$("set-ssh-password").onclick = async () => {
  if (await sshAskPassword()) sshCheck();
};
$("set-ssh-password-forget").onclick = async () => {
  if (!(await uiConfirm("Forget the server's password? clash then logs in with your ssh keys, and asks again when the server wants one.", "Forget it"))) return;
  await setSsh({ password: "" });
};
$("set-ssh-email").addEventListener("change", () => setSsh({ email: $("set-ssh-email").value }));
$("set-ssh-path").addEventListener("change", () => setSsh({ path: $("set-ssh-path").value }));
$("set-ssh-port").addEventListener("change", () => {
  const n = Math.round(Number($("set-ssh-port").value));
  if (Number.isFinite(n)) setSsh({ remotePort: n });
  else renderSsh(sshView);
});
$("set-ssh-on").addEventListener("change", async () => {
  const on = $("set-ssh-on").checked;
  if (
    on &&
    !(await uiConfirm(
      "Reach this clash from anywhere through your server? The page goes on the public internet at your domain: whoever finds it can try a pairing code while you show one here, and a paired device's token works from anywhere — unlink a device as soon as you lose it. Keep “Let paired devices type into sessions” off over a public address.",
      "Use my server"
    ))
  ) {
    $("set-ssh-on").checked = false;
    return;
  }
  await setSsh({ on });
  scheduleConnRefresh();
});

// ── First-launch checklist ──────────────────────────────────────────

/// What clash needs to work, each line with its state and one way to fix
/// it. Skippable; reopened from Settings › General and › Connections.
function openSetupChecklist() {
  setupSeen = true;
  saveWorkspaces();
  return new Promise((resolve) => {
    const backdrop = document.createElement("div");
    backdrop.className = "dialog-backdrop";
    const box = keeperEl("div", "dialog-box setup-box");
    backdrop.appendChild(box);
    const done = () => {
      connOnChange = null;
      backdrop.remove();
      fitAll();
      resolve();
    };
    const lineEl = (l) => {
      const line = keeperEl("div", "setup-line");
      const testing = connTesting.has(l.id);
      line.append(keeperEl("span", `conn-pill ${testing ? "busy" : l.pill.cls}`, testing ? "Testing…" : l.pill.label));
      const text = keeperEl("div", "setup-line-text");
      text.append(keeperEl("b", "", l.name), connText("span", "", l.summary));
      if (l.fix && l.state !== "working") text.appendChild(connText("span", "setup-line-fix", l.fix));
      line.appendChild(text);
      if (l.action) {
        const b = keeperEl("button", "act-btn", l.action.label);
        b.type = "button";
        b.onclick = () =>
          busyButton(b, async () => {
            if (l.action.id === "open" || l.action.id === "goto") done();
            await runConnAction(connRow(l.id), l.action);
          });
        line.appendChild(b);
      }
      return line;
    };
    const paint = () => {
      const m = setupChecklist(connView ? connView.rows : []);
      box.replaceChildren();
      box.appendChild(keeperEl("h3", "setup-title", "Set up clash"));
      box.appendChild(keeperEl("p", `setup-headline ${m.ready ? "ok" : "bad"}`, connView ? m.headline : "Looking at what is installed…"));
      box.appendChild(keeperEl("div", "setup-group", "Needed"));
      for (const l of m.essentials) box.appendChild(lineEl(l));
      if (m.optional.length) {
        box.appendChild(keeperEl("div", "setup-group", "Optional: set up when you need them"));
        for (const l of m.optional) box.appendChild(lineEl(l));
      }
      const actions = keeperEl("div", "modal-actions");
      const all = keeperEl("button", "", "All connections…");
      all.onclick = () => {
        done();
        openSettings("connections");
      };
      const ok = keeperEl("button", "primary", m.ready ? "Done" : "Skip for now");
      ok.onclick = done;
      actions.append(all, ok);
      box.appendChild(actions);
    };
    connOnChange = paint;
    hideBrowserWebviews();
    document.body.appendChild(backdrop);
    paint();
    wireBackdropDismiss(backdrop, done);
    backdrop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") done();
    });
    // gh's check is read-only and quick: run it without being asked.
    refreshConnections().then(() => {
      const gh = connRow("github");
      if (gh && gh.state === "ready") testConnection("github");
    });
  });
}

/// Startup policy for changed skills: ask (popup) or one of the silent modes.
$("set-skills-update").addEventListener("change", async () => {
  const el = $("set-skills-update");
  try {
    el.value = await invoke("set_skills_update_mode", { mode: el.value });
  } catch (e) {
    uiAlert(`Skill updates: ${e}`);
    try {
      el.value = await invoke("get_skills_update_mode");
    } catch (_) {}
  }
});

/// Native pickers for every path setting — a folder picker for the directory
/// rows, a file picker for the ones naming an executable. Each fills the field
/// and then fires the same `change` handler typing would, so config-backed rows
/// still persist and validate exactly as before.
const PATH_SETTINGS = [
  { id: "default-cwd", kind: "dir", title: "Choose the default working directory" },
  { id: "set-scratch-dir", kind: "dir", title: "Choose the scratch directory" },
  { id: "set-workflows-dir", kind: "dir", title: "Choose the workflows directory" },
  { id: "set-wf-workspace", kind: "dir", title: "Choose your workspace folder" },
  // A binary has no extension to filter on, so this is an unfiltered file pick.
  // Each agent's binary row is found on its settings page.
  ...[...document.querySelectorAll("#settings-pane section[data-agent] .input-with-btn > input[id]")].map((f) => ({
    id: f.id,
    kind: "file",
    title: ($(`${f.id}-browse`) || {}).title || "Choose the program",
  })),
  { id: "set-remote-ngrok-path", kind: "file", title: "Choose the ngrok executable" },
  { id: "set-remote-tailscale-path", kind: "file", title: "Choose the tailscale executable" },
  { id: "set-remote-cloudflare-path", kind: "file", title: "Choose the cloudflared executable" },
];
for (const { id, kind, title } of PATH_SETTINGS) {
  const btn = $(`${id}-browse`);
  if (!btn) continue;
  btn.innerHTML = svgIcon(kind === "file" ? "file" : "folder", 14);
  btn.onclick = async (e) => {
    e.preventDefault(); // inside the row's <label> — don't re-trigger the input
    e.stopPropagation();
    const picked =
      kind === "file"
        ? await pickFile($(id).value, title)
        : await pickDirectory($(id).value, title);
    if (!picked) return;
    $(id).value = picked;
    $(id).dispatchEvent(new Event("change"));
  };
}

$("tour-guide-btn").onclick = () => startGuiTour();
// The item tour walks a tab that is open: the focused one, else any.
$("tour-item-btn").onclick = () => {
  const focused = state.activeTab && state.activeTab.startsWith("view:workflow:") ? state.open.get(state.activeTab) : null;
  const entry = focused || [...state.open].find(([k]) => k.startsWith("view:workflow:"))?.[1];
  if (!entry) {
    flashToast("Open a workflow item first — the tour walks through its tab");
    return;
  }
  closeSettings();
  setTimeout(() => startItemTour(entry.el), 0);
};
