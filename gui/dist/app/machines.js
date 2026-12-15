// ── Machines ──────────────────────────────────────────────────────────
//
// The clash instances this GUI can see (docs/remote.md): this one first, read
// from its own backend, then every paired instance, polled by the backend with
// the token it keeps (the webview never holds one). What is said about each
// comes from remote-model.js — the same model as the phone page.

const machinesPolls = new Map(); // instanceKey → poll record
const machinesStates = new Map(); // peer url → { state, error }: its session and item lists
let machinesPeers = []; // [{ name, url }] — no tokens
let machinesTimer = null;
let machinesPage = null;

/// Open the Machines page: a page over the workspace, like the Inbox
/// (docs/gui.md → Machines).
function openMachines() {
  closeInbox();
  closeInsights();
  if (machinesPage) return;
  machinesPage = $("machines-page-body");
  $("machines-page").classList.remove("hidden");
  $("machines-btn").classList.add("open");
  buildMachinesView(machinesPage);
  pollMachines();
}

/// Put the Machines page away; what it led to is underneath.
function closeMachines() {
  if (!machinesPage) return;
  machinesPage = null;
  clearInterval(machinesTimer);
  machinesTimer = null;
  $("machines-page").classList.add("hidden");
  $("machines-btn").classList.remove("open");
  $("machines-page-body").innerHTML = "";
}

function toggleMachines() {
  if (machinesPage) closeMachines();
  else openMachines();
}

/// The header (with the pairing field) is built once and the list repainted,
/// so a poll never steals the field's focus.
function buildMachinesView(el) {
  el.innerHTML = "";
  const head = document.createElement("div");
  head.className = "mx-head";
  head.innerHTML =
    "<h2>Machines</h2>" +
    "<p class='hint'>This clash and the clash instances paired with it — whether each one is running, its sessions and what waits on you there. Open a paired clash's session to answer it, or its item to answer a decision (that clash must allow actions: Settings › Remote access).</p>";
  // Pairing like a TV: the other clash shows a code (its Settings › Remote access →
  // Pair a new device); type its address and that code here.
  const form = document.createElement("form");
  form.className = "mx-pair";
  const input = document.createElement("input");
  input.type = "text";
  input.placeholder = "Address of the other clash (100.64.1.2:7878)";
  input.autocomplete = "off";
  input.spellcheck = false;
  const code = document.createElement("input");
  code.type = "text";
  code.inputMode = "numeric";
  code.placeholder = "Code";
  code.autocomplete = "one-time-code";
  code.className = "mx-pair-code";
  const add = document.createElement("button");
  add.type = "submit";
  add.textContent = "Pair";
  form.append(input, code, add);
  form.onsubmit = async (e) => {
    e.preventDefault();
    if (!parseOrigin(input.value)) {
      flashToast("Type the other clash's address, as its Settings › Remote access shows it");
      return;
    }
    if (pairCode(code.value).length !== 6) {
      flashToast("Type the 6-digit code the other clash shows");
      return;
    }
    await busyButton(add, async () => {
      try {
        machinesPeers = await invoke("pair_remote_peer", { address: input.value.trim(), code: code.value });
        input.value = "";
        code.value = "";
        pollMachines();
      } catch (err) {
        uiAlert(`Pairing failed: ${err}`);
      }
    });
  };
  head.appendChild(form);
  const list = document.createElement("div");
  list.className = "mx-list";
  el.append(head, list);
  renderMachines(el);
}

/// One poll of every instance, then a repaint, while the page is open.
async function pollMachines() {
  if (!machinesPage) return;
  if (!machinesTimer) machinesTimer = setInterval(pollMachines, REMOTE_POLL_MS);
  try {
    machinesPeers = await invoke("list_remote_peers");
  } catch (_) {}
  const local = await invoke("local_instance_status").then(
    (status) => ({ ok: true, status }),
    (e) => ({ error: String(e) })
  );
  machinesPolls.set("local", recordPoll(machinesPolls.get("local"), local, Date.now()));
  await Promise.all(
    machinesPeers.map(async (p) => {
      const r = await invoke("poll_remote_peer", { url: p.url }).catch((e) => ({ error: String(e) }));
      machinesPolls.set(p.url, recordPoll(machinesPolls.get(p.url), r, Date.now()));
      // What waits there, for the card's rows — only from a clash that answers.
      if (r.ok) {
        const st = await invoke("peer_call", { url: p.url, call: { call: "state" } }).then(
          (state) => ({ state }),
          (e) => ({ error: String(e) })
        );
        machinesStates.set(p.url, st);
      } else {
        machinesStates.delete(p.url);
      }
    })
  );
  if (machinesPage) renderMachines(machinesPage);
}

function renderMachines(el) {
  const list = el.querySelector(".mx-list");
  if (!list) return;
  const now = Date.now();
  const instances = orderInstances([
    localInstance(),
    ...machinesPeers.map((p) => ({ kind: "remote", name: p.name, url: p.url, token: "" })),
  ]);
  list.replaceChildren();
  for (const inst of instances) {
    const v = instanceView(inst, machinesPolls.get(instanceKey(inst)), now);
    const card = document.createElement("div");
    card.className = `mx-card mx-${v.state}`;
    const chip = { connected: "wf-done", reconnecting: "wf-active", checking: "wf-active", closed: "" }[v.state] ?? "mx-lost";
    card.innerHTML =
      `<div class="mx-top"><span class="mx-name">${escapeHtml(v.name)}</span>` +
      `<span class="wf-chip ${chip}">${escapeHtml(v.kind === "local" ? "this clash" : v.state)}</span>` +
      (v.needsYou != null
        ? `<span class="mx-needs${v.needsYou ? " hot" : ""}">${Number(v.needsYou) || 0} need you</span>`
        : "") +
      `</div><div class="mx-detail">${escapeHtml(v.detail)}</div>` +
      (v.facts.length ? `<div class="mx-facts">${escapeHtml(v.facts.join(" · "))}</div>` : "") +
      (v.kind === "remote" ? `<div class="mx-url">${escapeHtml(v.url)}</div>` : "");
    if (v.kind === "local") {
      card.title = "Open the inbox";
      card.onclick = () => openInbox();
    } else {
      const forget = document.createElement("button");
      forget.className = "mx-forget";
      forget.textContent = "Forget";
      forget.onclick = async () => {
        try {
          machinesPeers = await invoke("remove_remote_peer", { url: v.url });
          machinesPolls.delete(v.url);
          machinesStates.delete(v.url);
          renderMachines(el);
        } catch (err) {
          uiAlert(`Could not forget ${v.name}: ${err}`);
        }
      };
      card.querySelector(".mx-top").appendChild(forget);
      if (v.state === "connected") card.appendChild(peerRowsEl({ name: v.name, url: v.url }));
    }
    list.appendChild(card);
  }
}

/// What waits on you on a paired clash, as the inbox's own rows; a session
/// opens in a tab to answer, a workflow item opens its decisions.
function peerRowsEl(peer) {
  const box = document.createElement("div");
  box.className = "mx-rows";
  const got = machinesStates.get(peer.url);
  if (!got) return box;
  if (got.error) {
    box.innerHTML = `<p class="hint">${escapeHtml(got.error)}</p>`;
    return box;
  }
  const st = got.state || {};
  const list = (v) => (Array.isArray(v) ? v : []);
  const rows = attentionRows({ sessions: list(st.sessions), workflows: list(st.workflows) });
  if (!rows.length) {
    box.innerHTML = '<p class="hint">Nothing waits on you there.</p>';
    return box;
  }
  for (const row of rows.slice(0, 8)) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "mx-row";
    b.innerHTML =
      `<span class="mx-row-title">${escapeHtml(row.title)}</span>` +
      `<span class="mx-row-why">${escapeHtml(row.reasons.join(" · "))}</span>`;
    b.onclick = (ev) => {
      ev.stopPropagation();
      if (row.kind === "session") openPeerSession(peer, row.sessionId, row.title);
      else {
        const item = list(st.workflows).find((i) => i.project === row.project && i.slug === row.slug);
        if (item) openPeerDecisions(peer, item);
      }
    };
    box.appendChild(b);
  }
  if (rows.length > 8) box.insertAdjacentHTML("beforeend", `<p class="hint">and ${rows.length - 8} more</p>`);
  return box;
}

/// A paired clash's session in a tab: its screen (re-read every 1.5s, drawn
/// by xterm like the phone's), the prompt's options, the phone's key bar
/// with its second-click rule, a queued follow-up and stash. Every call goes
/// through `peer_call`, so the token never reaches the webview.
function openPeerSession(peer, sessionId, title) {
  const key = `view:peer:${peer.url}#${sessionId}`;
  openViewTab(key, `⌬ ${title} · ${peer.name}`, (el) => {
    el.classList.add("mx-session");
    el.innerHTML = "";
    const call = (c) => invoke("peer_call", { url: peer.url, call: { ...c, session: sessionId } });
    // That clash lets devices type into sessions: the terminal is a keyboard.
    const typing = () => {
      const st = machinesStates.get(peer.url);
      return !!(st && st.state && st.state.allow && st.state.allow.control);
    };
    const head = document.createElement("div");
    head.className = "mx-session-head";
    head.innerHTML = `<h2>${escapeHtml(title)}</h2><span class="dim">${escapeHtml(peer.name)} · ${escapeHtml(peer.url)}</span>`;
    const err = document.createElement("p");
    err.className = "mx-error";
    err.hidden = true;
    const prompt = document.createElement("div");
    prompt.className = "mx-prompt";
    const screenBox = document.createElement("div");
    screenBox.className = "mx-screen";
    const keys = document.createElement("div");
    keys.className = "mx-keys";
    const follow = document.createElement("div");
    follow.className = "mx-follow";
    const ta = document.createElement("textarea");
    ta.placeholder = "Queue a follow-up — sent when the session is next idle at its prompt";
    const send = document.createElement("button");
    send.textContent = "Queue follow-up";
    const stash = document.createElement("button");
    stash.className = "mx-stash";
    follow.append(ta, send, stash);
    const note = document.createElement("p");
    note.className = "hint";
    el.append(head, err, prompt, screenBox, keys, follow, note);

    let screen = null;
    let armed = null;
    let term = null;
    const fail = (e) => {
      err.textContent = String(e);
      err.hidden = false;
    };
    const paint = (v) => {
      if (!v || !v.ansi || typeof Terminal === "undefined") return;
      const { cols, rows } = termSize(v);
      if (!term) {
        const t = new Terminal({
          cols,
          rows,
          disableStdin: !typing(),
          cursorBlink: false,
          scrollback: 0,
          fontFamily: state.settings.fontFamily,
          fontSize: state.settings.fontSize,
          lineHeight: state.settings.lineHeight,
          theme: TERM_THEME,
        });
        screenBox.replaceChildren();
        t.open(screenBox);
        // Keys typed into the terminal go to that clash's session, batched.
        t.onData((d) => typeIn(d));
        term = { t, cols, rows, ansi: "" };
      }
      if (term.cols !== cols || term.rows !== rows) {
        term.t.resize(cols, rows);
        Object.assign(term, { cols, rows, ansi: "" });
      }
      if (term.ansi === v.ansi) return;
      const frame = screenFrame(v);
      if (!frame) return;
      term.ansi = v.ansi;
      term.t.write("\x1b[0m\x1b[H\x1b[2J");
      term.t.write(frame.bytes);
      term.t.write(`\x1b[${frame.row + 1};${frame.col + 1}H\x1b[?25${frame.hidden ? "l" : "h"}`);
    };
    const live = (id) => armed && armed.id === id && Date.now() - armed.at < ARM_MS;
    const press = async (b, id) => {
      const step = tapButton(b, armed, id, Date.now());
      armed = step.armed;
      if (step.do === "arm") {
        render();
        setTimeout(render, ARM_MS + 50);
        return;
      }
      try {
        await call({ call: "keys", key: b.key });
        err.hidden = true;
      } catch (e) {
        fail(e);
      }
    };
    const render = () => {
      const choices = choiceButtons(screen && screen.prompt);
      prompt.replaceChildren();
      prompt.hidden = !choices.length;
      if (choices.length) {
        const q = document.createElement("div");
        q.className = "mx-question";
        q.textContent = (screen.prompt && screen.prompt.question) || "Choose an option";
        prompt.appendChild(q);
        for (const c of choices) {
          const id = `choice-${c.key}`;
          const b = document.createElement("button");
          b.className = "mx-choice" + (live(id) ? " armed" : "");
          b.textContent = live(id) ? `Click again: ${c.label}` : c.label;
          b.onclick = () => press(c, id);
          prompt.appendChild(b);
        }
      }
      keys.replaceChildren(
        ...keyBar(typing()).map((k) => {
          const id = `key-${k.key}`;
          const b = document.createElement("button");
          b.className = live(id) ? "armed" : "";
          b.textContent = live(id) ? `Click again: ${k.label}` : k.label;
          b.onclick = () => press(k, id);
          return b;
        })
      );
      stash.textContent = live("stash") ? "Click again to stash" : "Stash session";
      stash.classList.toggle("armed", !!live("stash"));
      if (screen && screen.view && screen.view.ansi) paint(screen.view);
      else if (!term)
        screenBox.textContent = screen ? screenTail(screen.lines).join("\n") || "Empty screen." : "Loading…";
    };
    let typed = [];
    let typedTimer = null;
    let sending = Promise.resolve();
    const typeIn = (text) => {
      if (!text || !typing()) return;
      typed.push(text);
      if (typedTimer) return;
      typedTimer = setTimeout(() => {
        typedTimer = null;
        const batches = typedBatches(typed);
        typed = [];
        sending = sending.then(async () => {
          for (const t of batches) {
            try {
              await call({ call: "input", text: t });
            } catch (e) {
              fail(e);
              return;
            }
          }
        });
      }, 40);
    };
    // The screen, live: each call names the screen already shown and that
    // clash answers once it changes (or after a few seconds). Reopening the
    // tab rebuilds it, so the previous build's loop is ended first.
    if (el._mxStop) el._mxStop();
    let watching = true;
    const dispose = () => {
      if (term) term.t.dispose();
      term = null;
    };
    el._mxStop = () => {
      watching = false;
      dispose();
    };
    const nap = (ms) => new Promise((r) => setTimeout(r, ms));
    const watch = async () => {
      while (watching && state.open.has(key)) {
        if (!el.isConnected || document.hidden) {
          await nap(800);
          continue;
        }
        try {
          screen = await call(
            screen && screen.hash ? { call: "watch", after: screen.hash, wait: 3 } : { call: "screen" }
          );
          err.hidden = true;
        } catch (e) {
          fail(e);
          await nap(1500);
        }
        // What that clash answered is untrusted: a bad answer is an error
        // shown, never the end of this loop.
        try {
          render();
        } catch (e) {
          fail(e);
        }
        // A clash too old to watch answers at once: pace it like before.
        if (!(screen && screen.hash)) await nap(1500);
      }
      // The tab closed: its terminal goes with it.
      if (watching) dispose();
    };
    send.onclick = () =>
      busyButton(send, async () => {
        const text = ta.value.trim();
        if (!text) return;
        try {
          const r = await call({ call: "followup", text });
          ta.value = "";
          note.textContent = `Queued (${r && r.queued} waiting): sent when the session is next idle at its prompt.`;
        } catch (e) {
          fail(e);
        }
      });
    stash.onclick = async () => {
      const step = tapButton({ confirm: true }, armed, "stash", Date.now());
      armed = step.armed;
      if (step.do === "arm") {
        render();
        setTimeout(render, ARM_MS + 50);
        return;
      }
      try {
        await call({ call: "stash" });
        note.textContent = "Stashed on that clash — it stays resumable there.";
      } catch (e) {
        fail(e);
      }
    };
    render();
    watch();
  });
}

/// A paired clash's workflow item: its open decisions, answered there the
/// way its own Decisions tab would (an option, your words, or the agent's
/// call). The answers reach that item's next round on that clash.
function openPeerDecisions(peer, item) {
  const m = decisionsModel(item);
  const backdrop = document.createElement("div");
  backdrop.className = "dialog-backdrop";
  const box = document.createElement("div");
  box.className = "dialog-box mx-decisions";
  const close = () => {
    backdrop.remove();
    fitAll();
  };
  const head = document.createElement("p");
  head.innerHTML = `<strong>${escapeHtml(item.meta.title || item.slug)}</strong> <span class="dim">· ${escapeHtml(peer.name)}</span>`;
  box.appendChild(head);
  const err = document.createElement("p");
  err.className = "mx-error";
  err.hidden = true;
  box.appendChild(err);
  // `c` is the decision's card, removed once that clash recorded the answer.
  const answer = async (d, text, b, c) => {
    if (b.dataset.busy) return;
    try {
      await busyButton(b, () =>
        invoke("peer_call", {
          url: peer.url,
          call: { call: "decision", project: item.project, slug: item.slug, id: d.id, answer: text },
        })
      );
      c.remove();
      flashToast(`${d.id} answered on ${peer.name}`);
    } catch (e) {
      err.textContent = String(e);
      err.hidden = false;
    }
  };
  if (!m.open.length) {
    box.insertAdjacentHTML("beforeend", '<p class="hint">No open decisions on this item.</p>');
  }
  for (const d of m.open) {
    const c = document.createElement("div");
    c.className = "mx-decision";
    const q = document.createElement("div");
    q.className = "mx-question";
    q.textContent = `${d.id} · ${d.text}`;
    c.appendChild(q);
    for (const o of d.options) {
      const b = document.createElement("button");
      b.className = "mx-choice" + (o.recommended ? " primary" : "");
      b.textContent = `${o.key}) ${o.text}${o.recommended ? " — recommended" : ""}`;
      b.onclick = () => answer(d, o.label, b, c);
      c.appendChild(b);
    }
    const own = document.createElement("textarea");
    own.placeholder = "Or your own answer";
    const ownBtn = document.createElement("button");
    ownBtn.textContent = "Answer";
    ownBtn.onclick = () => {
      if (own.value.trim()) answer(d, own.value.trim(), ownBtn, c);
    };
    const agent = document.createElement("button");
    agent.textContent = "🤖 Let the agent decide";
    agent.onclick = () => answer(d, AGENT_DECIDES, agent, c);
    const row = document.createElement("div");
    row.className = "mx-decision-own";
    row.append(own, ownBtn, agent);
    c.appendChild(row);
    box.appendChild(c);
  }
  const actions = document.createElement("div");
  actions.className = "modal-actions";
  const done = document.createElement("button");
  done.textContent = "Close";
  done.onclick = close;
  actions.appendChild(done);
  box.appendChild(actions);
  backdrop.appendChild(box);
  hideBrowserWebviews();
  document.body.appendChild(backdrop);
  wireBackdropDismiss(backdrop, close);
}
