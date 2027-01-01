// ── Session faces ───────────────────────────────────────────────
// A session tab has two faces over one session: its terminal, or its
// conversation (turns and a composer). The terminal stays attached under the
// conversation, so switching loses nothing. docs/gui.md → *Terminal or conversation*.
let sessionFaces = normalizeFaces(null);

/// Show `sid` as `face` ("term" | "conv"), opening its tab if it has none. A
/// sleeping session opens as a placeholder, so reading it does not wake it.
async function setSessionFace(sid, face) {
  sessionFaces = withFace(sessionFaces, sid, face);
  saveWorkspaces();
  if (!state.open.has(sid)) {
    const s = state.sessions.find((x) => x.id === sid);
    await openSession(sid, undefined, { defer: face === "conv" && !!s && !s.is_running });
    if (state.open.has(sid)) assignToFocusedPane(sid);
    return;
  }
  applySessionFace(sid);
  assignToFocusedPane(sid);
}

/// Make an open session tab match its face: mount the conversation over the
/// terminal, or take it away and hand the terminal its size and focus back.
function applySessionFace(sid) {
  const entry = state.open.get(sid);
  if (!entry || !entry.term || isShellTerm(sid)) return;
  const conv = faceOf(sessionFaces, sid) === "conv";
  entry.el.classList.toggle("face-conv", conv);
  if (conv && !entry.conv) {
    const el = keeperEl("div", "conv-face conv-host");
    // A file dropped on the composer must not also be typed into the terminal.
    for (const ev of ["dragover", "drop"]) el.addEventListener(ev, (e) => e.stopPropagation());
    entry.el.appendChild(el);
    const ctl = sessionConversation(el, sid, entry.name, () => setSessionFace(sid, "term"));
    entry.conv = { el, ctl };
  } else if (!conv && entry.conv) {
    entry.conv.ctl.stop();
    entry.conv.el.remove();
    entry.conv = null;
    entry.fitAddon.fit();
  }
  syncFaceButton(sid, entry, conv);
  if (detailsShown() && state.detailsFor === sid) paintFaceSwitch(sid);
  renderTabs();
}

/// The terminal's switch to the conversation, at its top right like the
/// conversation's own Terminal button. Not on a shell or a wild process.
function syncFaceButton(sid, entry, conv) {
  const s = state.sessions.find((x) => x.id === sid);
  const wanted = !conv && !isShellTerm(sid) && !(s && s.source === "Wild");
  if (!wanted) {
    if (entry.faceBtn) entry.faceBtn.remove();
    entry.faceBtn = null;
    return;
  }
  if (entry.faceBtn) return;
  const face = FACES.find((f) => f.id === "conv");
  const b = keeperEl("button", "act-btn small conv-open term-face-btn");
  b.type = "button";
  b.innerHTML = svgIcon(face.icon, 12);
  b.appendChild(keeperEl("span", "", face.label));
  b.title = "Show this session as its conversation";
  // A click must not take the terminal's focus or reach the agent as a mouse event.
  b.onmousedown = (e) => {
    e.preventDefault();
    e.stopPropagation();
  };
  b.onclick = (e) => {
    e.stopPropagation();
    setSessionFace(sid, "conv");
  };
  entry.el.appendChild(b);
  entry.faceBtn = b;
}

/// The Inspector's Terminal | Conversation switch for an agent session.
function paintFaceSwitch(sid) {
  const box = $("d-face");
  if (!box) return;
  const other = otherFace(state.sessions.find((x) => x.id === sid));
  box.classList.toggle("hidden", !other);
  if (!other) return;
  const face = faceOf(sessionFaces, sid);
  const seg = keeperEl("div", "keeper-seg");
  for (const f of FACES) {
    const b = keeperEl("button", "keeper-seg-btn" + (f.id === face ? " on" : ""));
    b.type = "button";
    b.innerHTML = svgIcon(f.icon, 12);
    b.appendChild(keeperEl("span", "", f.label));
    b.title = f.title;
    b.setAttribute("role", "radio");
    b.setAttribute("aria-checked", String(f.id === face));
    b.onclick = () => setSessionFace(sid, f.id);
    seg.appendChild(b);
  }
  box.replaceChildren(keeperEl("span", "ins-face-label", "Show as"), seg);
}

/// The face `s` is not showing, or null where a session has a terminal only
/// (a wild process, a shell).
function otherFace(s) {
  if (!s || s.source === "Wild" || isShellTerm(s.id)) return null;
  return FACES.find((f) => f.id !== faceOf(sessionFaces, s.id));
}

/// The "show as the other face" entry of a session's menus.
function faceMenuItems(s) {
  const other = otherFace(s);
  if (!other) return [];
  return [{ label: `Show as ${other.label.toLowerCase()}`, icon: other.icon, action: () => setSessionFace(s.id, other.id) }];
}

// ── View tabs (conversation / subagents / diff in the main area) ──

/// Open (or focus) a non-terminal content tab. `build(el)` fills it.
function openViewTab(key, name, build) {
  // A view tab owned elsewhere (moved there, or following its session) opens
  // there, like a session; a new one belongs to the workspace it opened in.
  const owner = tabWorkspace(key);
  if (owner >= 0 && owner !== state.activeWs) switchWorkspace(owner);
  if (owner === -1) claimSession(key);
  if (state.open.has(key)) {
    // Rebuild content so reopening shows fresh data
    const entry = state.open.get(key);
    entry.el.innerHTML = "";
    assignToFocusedPane(key);
    build(entry.el);
    return;
  }
  const el = document.createElement("div");
  el.className = "view-wrap";
  state.open.set(key, { kind: "view", el, name });
  assignToFocusedPane(key);
  build(el);
}

// ── Conversation view ───────────────────────────────────────────
// A session's conversation (its tab's other face) and its subagents (⛭). The
// view itself is gui/dist/conv-view.js, shared with the phone page; this is
// the desktop's wiring of it. Behaviour: docs/gui.md → *Conversation and subagents*.

/// A session's conversation, with its composer, mounted in `el`: the
/// conversation face of its tab. `toTerminal` switches the tab back.
function sessionConversation(el, sid, name, toTerminal) {
  const find = () => (state.sessions || []).find((x) => x.id === sid) || null;
  const s = find();
  return mountConversation(el, {
    tabKey: sid,
    project: s ? s.project : "",
    sessionId: sid,
    agentId: null,
    // Read on every tick: a rename shows without reopening the tab.
    title: () => (find() ? displayName(find()) : name),
    kind: "Conversation",
    live: () => !!find() && !!find().is_running,
    session: find,
    cwd: () => sessionDir(find() || s),
    shell: isShellTerm(sid),
    composer: true,
    openLabel: "Terminal",
    openTitle: "Show this session's terminal instead",
    openSession: toTerminal,
    openSubagent: (id) => find() && openSubagentsTab(find(), id),
  });
}
function openSubagentsTab(s, pick = null) {
  const key = `view:subs:${s.id}`;
  openViewTab(key, `⛭ ${displayName(s)}`, (el) => buildSubagentsView(el, s, key, pick));
}

/// The picture viewer (gui/dist/image-viewer.js), made on its first opening.
let pictureViewer = null;
function showPictures(pictures, at) {
  if (!pictureViewer) {
    pictureViewer = ImageViewer.create({
      svgIcon,
      // Native browser webviews paint over the DOM; fitAll() brings them back.
      overlay: (open) => (open ? hideBrowserWebviews() : fitAll()),
      openApp: openPictureInApp,
    });
  }
  pictureViewer.show(pictures, at);
}

/// Hand a picture (a data or blob URL) to the system's own image app.
async function openPictureInApp(url) {
  try {
    const blob = await (await fetch(url)).blob();
    await invoke("open_picture", { mime: blob.type, data: await fileToBase64(blob) });
  } catch (e) {
    uiAlert(`Could not open the picture: ${e}`);
  }
}

/// A conversation picture's right-click menu (`pictureMenu` of the view's host).
function pictureMenu(ev, pic) {
  showContextMenu(ev.clientX, ev.clientY, [
    { label: "Open in viewer", icon: "eye", action: pic.view },
    { label: "Open in the default app", icon: "external-link", action: async () => openPictureInApp(await pic.load()) },
    ...(pic.enlarge ? [null, { label: pic.large ? "Show smaller" : "Show larger", icon: pic.large ? "collapse" : "expand", action: pic.enlarge }] : []),
  ]);
}

/// The shared view (gui/dist/conv-view.js), given this app as its host.
let convView = null;
function conversationView() {
  if (!convView) {
    convView = ConvView.create({
      invoke,
      keeperEl,
      svgIcon,
      renderMarkdown: (el, md) => renderMarkdown(el, md, { agent: true }),
      busyButton,
      flashToast,
      uiAlert,
      dlog,
      dragHasFiles,
      droppedPaths,
      imageUrl: fileImageUrl,
      showPictures,
      pictureMenu,
      refreshQueuedPrompts,
      refreshSessions,
      tabOpen: (key) => state.open.has(key),
      tabActive: (key) => state.activeTab === key,
      queuedFor: (sid) => (state.queued && state.queued[sid]) || [],
      memory: () => state.convMem || (state.convMem = new Map()),
    });
  }
  return convView;
}
function mountConversation(box, src) {
  return conversationView().mountConversation(box, src);
}

/// The question cards shown away from a conversation, by `<page>:<session>`,
/// kept across repaints so an answer being typed survives them.
const questionCards = new Map();

/// The question card of session `sid` on `page` (`inbox`, `keeper`), or null
/// while the session holds no question for you.
function questionCardFor(sid, page) {
  const s = state.sessions.find((x) => x.id === sid);
  if (!s || !s.is_running || s.status !== "Prompting") return null;
  const key = `${page}:${sid}`;
  let card = questionCards.get(key);
  if (!card) {
    card = conversationView().mountQuestion({ sessionId: sid, openSession: () => openSession(sid, displayName(s)), openLabel: "Open session" });
    questionCards.set(key, card);
  }
  return card.el;
}

/// Stop the cards of sessions that no longer wait on you.
function pruneQuestionCards() {
  for (const [key, card] of questionCards) {
    const sid = key.slice(key.indexOf(":") + 1);
    const s = state.sessions.find((x) => x.id === sid);
    if (s && s.is_running && s.status === "Prompting") continue;
    card.stop();
    questionCards.delete(key);
  }
}
function buildSubagentsView(el, s, key, pick) {
  return conversationView().buildSubagentsView(el, s, key, pick);
}
