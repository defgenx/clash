// The Conversation view: a session's turns, its question card and its
// composer, shared by the desktop (app.js) and the phone page (remote.js).
// Everything a frontend supplies comes through the host passed to
// `ConvView.create`; the pure half is conversation.js and composer.js, loaded
// first. Behaviour: docs/gui.md → *Conversation and subagents*.
(function (root) {
  "use strict";

  /// What a frontend hands over, by name:
  ///   invoke(cmd, args)        the backend: the desktop's commands, by name
  ///   keeperEl, svgIcon, renderMarkdown, busyButton
  ///                            the frontend's element, icon, markdown and
  ///                            busy-button helpers
  ///   flashToast, uiAlert, dlog   say something, refuse something, log
  ///   dragHasFiles, droppedPaths  a file drag, and the paths it carries
  ///   imageUrl(path)           an image file's picture as a URL ("" when not)
  ///   showPictures(list, at)   the picture viewer on `list` ([{ alt, load }])
  ///   pictureMenu(ev, pic)     a picture's right-click: `pic` is { load, view,
  ///                            enlarge, large }
  ///   refreshQueuedPrompts, refreshSessions
  ///                            read the follow-up queue / the sessions again
  ///   tabOpen(key), tabActive(key)  is the view's tab still open / in front
  ///   queuedFor(sid)           the follow-ups waiting for a session
  ///   memory()                 a Map kept for the page's life: drafts, history
  const HOST = ["invoke", "keeperEl", "svgIcon", "renderMarkdown", "busyButton", "flashToast", "uiAlert", "dlog", "dragHasFiles", "droppedPaths", "imageUrl", "showPictures", "pictureMenu", "refreshQueuedPrompts", "refreshSessions", "tabOpen", "tabActive", "queuedFor", "memory"];

  function create(host) {
    for (const k of HOST) if (typeof host[k] !== "function") throw new Error(`ConvView host: ${k} is missing`);
    const { invoke, keeperEl, svgIcon, renderMarkdown, busyButton, flashToast, uiAlert, dlog, dragHasFiles, droppedPaths, imageUrl, showPictures, pictureMenu, refreshQueuedPrompts, refreshSessions, tabOpen, tabActive, queuedFor, memory } = host;
    /// Older turns are read once the reader is this close to the first one shown.
    const EARLIER_NEAR_PX = 600;
    /// Past this many turns the rail's segments touch, so they all fit its height.
    const RAIL_DENSE = 60;
    // The head's bar shown or folded, as last chosen on this page (null: the view's default).
    let toolsPref = null;

    /// One conversation in `box`: a header (figures, search, steps, follow), an
    /// outline of its turns, the turns and, for a session (`src.composer`), the
    /// composer docked under them. While its tab is open and on screen it holds
    /// a read the backend answers when the transcript changes (`convHold`), and
    /// repaints only the turns that changed.
    function mountConversation(box, src) {
      const ctl = {
        // `src.tools`: "shown" (the default) or "hidden" until the rail's 🔍,
        // or "always" for a view with no rail.
        toolsShown: src.tools === "always" || (toolsPref === null ? src.tools !== "hidden" : toolsPref),
        src,
        count: CONV_PAGE,
        data: null,
        rawCards: null,
        query: "",
        openAll: false,
        toggled: new Map(),
        waiters: [],
        unfolded: new Set(),
        follow: true,
        cardEls: new Map(),
        panelEls: new Map(),
        loading: false,
        stopped: false,
        timer: null,
        lastRead: 0,
        box,
        held: false,
        reads: 0,
        painted: 0,
        seen: null,
        tailSeen: new Set(),
        tone: "",
        mem: src.composer ? convMemory(src.sessionId) : null,
      };
      box.replaceChildren();
      const root = keeperEl("div", "conv");
      const head = keeperEl("div", "conv-head");
      ctl.head = head;
      const top = keeperEl("div", "conv-head-top");
      top.appendChild(keeperEl("span", "conv-kind", src.kind));
      ctl.titleEl = keeperEl("h2", "conv-title");
      convTitleSync(ctl);
      top.appendChild(ctl.titleEl);
      ctl.badge = keeperEl("span", "conv-live hidden", "◐ Working");
      top.appendChild(ctl.badge);
      top.appendChild(keeperEl("span", "spacer"));
      if (src.openSession) {
        const open = keeperEl("button", "act-btn small conv-open");
        open.innerHTML = svgIcon("terminal", 12);
        open.appendChild(keeperEl("span", "", src.openLabel || "Open session"));
        open.type = "button";
        open.title = src.openTitle || "Attach to its terminal (resumes it if it sleeps)";
        open.onclick = src.openSession;
        top.appendChild(open);
      }
      head.appendChild(top);
      // One row under the title: the facts on the left, the reading tools on the right.
      const bar = keeperEl("div", "conv-bar");
      ctl.bar = bar;
      ctl.stats = keeperEl("div", "conv-stats");
      bar.appendChild(ctl.stats);
      bar.appendChild(keeperEl("span", "spacer"));
      const search = Object.assign(document.createElement("input"), { type: "search", placeholder: "Search this conversation…", spellcheck: false });
      search.className = "conv-search";
      ctl.searchEl = search;
      search.oninput = () => {
        ctl.query = search.value;
        convApplySearch(ctl);
        if (ctl.query.trim()) convWiden(ctl, CONV_ALL);
      };
      search.onkeydown = (e) => {
        if (e.key === "Enter") convNextMatch(ctl, e.shiftKey ? -1 : 1);
        // Esc empties the search, then folds the bar away.
        else if (e.key === "Escape" && !search.value) convShowTools(ctl, false);
      };
      bar.appendChild(search);
      ctl.hits = keeperEl("span", "conv-hits");
      bar.appendChild(ctl.hits);
      ctl.allBtn = keeperEl("button", "act-btn small", "Expand all steps");
      ctl.allBtn.type = "button";
      ctl.allBtn.onclick = () => {
        ctl.openAll = !ctl.openAll;
        ctl.toggled.clear();
        convPaint(ctl);
      };
      bar.appendChild(ctl.allBtn);
      ctl.followBtn = keeperEl("button", "act-btn small conv-follow", "Follow");
      ctl.followBtn.type = "button";
      ctl.followBtn.title = "Keep the newest turn in view as it grows";
      ctl.followBtn.onclick = () => {
        ctl.follow = !ctl.follow;
        convSyncFollow(ctl);
        if (ctl.follow) ctl.main.scrollTop = ctl.main.scrollHeight;
      };
      bar.appendChild(ctl.followBtn);
      head.appendChild(bar);
      root.appendChild(head);

      // The turns as a rail along the thread's right edge, out of the head,
      // with the search (which shows the head's bar) and a way back to the end.
      ctl.outline = keeperEl("nav", "conv-outline");
      ctl.findBtn = keeperEl("button", "conv-outline-pin conv-find");
      ctl.findBtn.type = "button";
      ctl.findBtn.innerHTML = svgIcon("search", 12);
      ctl.findBtn.title = "Search this conversation";
      ctl.findBtn.setAttribute("aria-label", "Search");
      ctl.findBtn.onclick = () => convShowTools(ctl, !ctl.toolsShown, true);
      ctl.endBtn = keeperEl("button", "conv-outline-pin conv-end hidden", "⤓");
      ctl.endBtn.type = "button";
      ctl.endBtn.title = "Go to the newest turn and follow it";
      ctl.endBtn.setAttribute("aria-label", "Newest turn");
      ctl.endBtn.onclick = () => {
        ctl.follow = true;
        convSyncFollow(ctl);
        ctl.main.scrollTop = ctl.main.scrollHeight;
      };
      const body = keeperEl("div", "conv-body");
      ctl.col = keeperEl("div", "conv-col");
      ctl.main = keeperEl("div", "conv-main");
      ctl.earlier = keeperEl("div", "conv-earlier");
      ctl.turns = keeperEl("div", "conv-turns");
      ctl.tail = keeperEl("div", "conv-tail");
      ctl.tailPending = keeperEl("div", "conv-tail-group");
      ctl.liveEl = keeperEl("div", "conv-live-line hidden");
      ctl.tailQueued = keeperEl("div", "conv-tail-group");
      ctl.planEl = keeperEl("div", "conv-plan hidden");
      ctl.tail.append(ctl.tailPending, ctl.liveEl, ctl.planEl, ctl.tailQueued);
      ctl.main.append(ctl.earlier, ctl.turns, ctl.tail);
      ctl.col.appendChild(ctl.main);
      body.append(ctl.col, ctl.outline);
      root.appendChild(body);
      box.appendChild(root);
      if (src.composer) mountComposer(ctl, root);
      ctl.main.addEventListener("scroll", () => {
        if (!ctl.main.clientHeight || ctl.away) return;
        ctl.top = ctl.main.scrollTop;
        const near = ctl.main.scrollHeight - ctl.main.scrollTop - ctl.main.clientHeight < 80;
        if (ctl.follow !== near && !ctl.programmatic) {
          ctl.follow = near;
          convSyncFollow(ctl);
        }
        convMarkActive(ctl);
        if (!ctl.follow && !ctl.programmatic && ctl.top < EARLIER_NEAR_PX) convWiden(ctl, ctl.count + CONV_PAGE);
      });
      // The thread's box changes under the reader: the dock grows (a question,
      // a longer draft), or the tab leaves the page and comes back scrolled to
      // the top. Following stays at the end; a reader goes back to their place.
      if (typeof ResizeObserver === "function") {
        ctl.sizes = new ResizeObserver(() => {
          if (!ctl.main.clientHeight) {
            ctl.away = true;
            return;
          }
          const back = ctl.away;
          ctl.away = false;
          if (!ctl.follow && !back) return;
          convKeepPlace(ctl);
        });
        ctl.sizes.observe(ctl.main);
      }
      ctl.turns.innerHTML = loaderMarkup(src.agentId ? "Opening the subagent…" : "Opening the conversation…");
      convHeadSync(ctl);
      convSyncFollow(ctl);

      ctl.stop = () => {
        ctl.stopped = true;
        clearInterval(ctl.timer);
        if (ctl.sizes) ctl.sizes.disconnect();
      };
      ctl.reload = (fresh) => convLoad(ctl, fresh);
      ctl.find = (query) => convFind(ctl, query);
      ctl.timer = setInterval(() => {
        if (src.tabKey && !tabOpen(src.tabKey)) return ctl.stop();
        if (!box.isConnected || document.hidden) return;
        convTick(ctl);
      }, CONV_TICK_MS);
      convLoad(ctl, true);
      if (ctl.ta) {
        // The tab was opened to talk: give the composer the keyboard, unless this
        // is a restore and another tab is the one on screen.
        requestAnimationFrame(() => {
          if (!ctl.stopped && tabActive(src.tabKey)) ctl.ta.focus();
        });
      }
      return ctl;
    }

    /// The head's title: `src.title` as given, or what it answers now (a
    /// session's name changes under an open view).
    function convTitleSync(ctl) {
      const t = String((typeof ctl.src.title === "function" ? ctl.src.title() : ctl.src.title) || "");
      if (t === ctl.titleText) return;
      ctl.titleText = t;
      ctl.titleEl.textContent = t;
      ctl.titleEl.title = t;
    }

    /// One second of the tab's clock: read the transcript when it is due, and
    /// keep the title, the composer, the strip, the live line and the question
    /// in step.
    function convTick(ctl) {
      const now = Date.now();
      convTitleSync(ctl);
      const sess = ctl.src.session ? ctl.src.session() : null;
      if (!ctl.held && pollDue(ctl.lastRead, now, convBusy(ctl, sess))) {
        if (ctl.data) convHold(ctl);
        else convLoad(ctl, false);
      }
      // A session that stopped mid-turn writes nothing: its last card must
      // stop saying "Working" all the same.
      if (ctl.data && ctl.views && convLive(ctl) !== ctl.paintedLive) convPaint(ctl);
      else if (ctl.views && now - (ctl.whenAt || 0) >= WHEN_TICK_MS) {
        ctl.whenAt = now;
        ctl.views.forEach((v, i) => {
          const had = ctl.cardEls.get(v.key);
          if (!had || !had.el._when) return;
          const t = turnView(v.run, v.number, { live: ctl.paintedLive && i === ctl.views.length - 1, now });
          had.el._when.textContent = [t.clock, t.when].filter(Boolean).join(" · ");
        });
      }
      if (!ctl.dock) return;
      convSettlePending(ctl, now);
      convComposerSync(ctl);
      convTailPaint(ctl);
      convCrewPaint(ctl);
      convLiveTick(ctl, now);
      // "Answer sent…" lasts as long as the answer may still be on its way.
      if (ctl.answered && now - ctl.answered.at >= ANSWER_SETTLE_MS) {
        ctl.answered = null;
        ctl.questionKey = "";
      }
      // A dialog is up when the status says so (a permission request), or
      // when the turn stands on a question the agent asked: no hook reports
      // that one, so the screen is asked. While a card shows, it keeps asking.
      const turns = ctl.data ? ctl.data.turns : [];
      const asks = !!sess && sess.is_running && !convCaps(ctl).blocked && (sess.status === "Prompting" || !!ctl.question || awaitsAnswer(turns[turns.length - 1]));
      // A panel is nobody's to report either: the screen is looked at for one
      // now and then, and followed while one shows.
      const reads = !!sess && sess.is_running && !convCaps(ctl).blocked && !!convCaps(ctl).screenPanels;
      if (!reads) convDraftSync(ctl, null);
      if (reads && convPanelDue(ctl)) convPanelFollow(ctl);
      if (asks || (reads && !ctl.following && now - (ctl.screenAt || 0) >= PANEL_POLL_MS)) convPollScreen(ctl, asks);
      if (!asks && (ctl.question || ctl.questionKey)) {
        ctl.question = null;
        ctl.questionKey = "";
        convQuestionPaint(ctl);
      }
    }

    /// Whether the transcript should be read at the fast pace.
    function convBusy(ctl, sess) {
      if (ctl.src.composer) {
        const turns = ctl.data ? ctl.data.turns : [];
        return isWorkingStatus(sess) || ctl.mem.pending.length > 0 || midTurn(turns[turns.length - 1], Date.now()) || convCrewWorking(ctl) > 0;
      }
      return (!!ctl.data && convLive(ctl) && convStats(ctl.data, true).working) || convCrewWorking(ctl) > 0;
    }

    /// Whether the newest turn may still be at work (`turnLive`): a session's
    /// view asks its row, a subagent's or a keeper's has only `live`.
    function convLive(ctl) {
      if (!ctl.src.live()) return false;
      const sess = !ctl.src.agentId && ctl.src.session ? ctl.src.session() : null;
      if (!sess) return true;
      const turns = ctl.data ? ctl.data.turns : [];
      return turnLive(sess, turns[turns.length - 1], Date.now());
    }

    /// The session's subagents at work, from their last read cards.
    function convCrew(ctl) {
      return crewView(ctl.src.live() ? subagentList(ctl.rawCards || []) : []);
    }
    function convCrewWorking(ctl) {
      return convCrew(ctl).rows.length;
    }

    /// Show the turns holding every word of `query`, on the newest one: the
    /// whole conversation is read, not its last page.
    async function convFind(ctl, query) {
      ctl.query = ctl.searchEl.value = query;
      convShowTools(ctl, true);
      ctl.follow = false;
      ctl.count = CONV_ALL;
      await convLoad(ctl, true);
      if (ctl.stopped || ctl.query !== query) return;
      const hits = [...ctl.cardEls.values()].filter((c) => !c.el.classList.contains("hidden"));
      if (hits.length) convJump(ctl, hits[hits.length - 1].view.key);
    }

    /// The first turn on screen, and where it stands.
    function convReading(ctl) {
      const edge = ctl.main.getBoundingClientRect().top;
      for (const [key, { el }] of ctl.cardEls) {
        const box = el.getBoundingClientRect();
        if (box.bottom > edge) return { key, top: box.top };
      }
      return null;
    }

    /// Show the newest `count` turns, when that brings older ones in; the
    /// reader stays where they are.
    async function convWiden(ctl, count) {
      if (ctl.widening || !ctl.data || count <= ctl.count || !convStats(ctl.data, false).earlier) return;
      ctl.widening = true;
      ctl.count = count;
      ctl.seen = null;
      try {
        await convLoad(ctl, true);
      } finally {
        ctl.widening = false;
      }
      // A search typed while a page was on its way still wants every turn.
      if (ctl.query.trim()) convWiden(ctl, CONV_ALL);
    }

    /// Read the turns again; `fresh` asks even when nothing changed.
    async function convLoad(ctl, fresh) {
      if (ctl.stopped) return;
      if (ctl.loading) {
        // A full read asked for during another (Show earlier) is owed: the
        // file's stamp does not move with the count, so no later poll makes it.
        if (!fresh) return;
        ctl.owed = true;
        return new Promise((done) => ctl.waiters.push(done));
      }
      ctl.loading = true;
      try {
        await convRead(ctl, fresh);
        while (ctl.owed && !ctl.stopped) {
          ctl.owed = false;
          await convRead(ctl, true);
        }
      } finally {
        ctl.loading = false;
        for (const done of ctl.waiters.splice(0)) done();
      }
    }

    /// Read the session's subagent cards; true when they changed. `throttle`
    /// spaces the reads while the transcript itself stands still.
    async function convReadCards(ctl, throttle) {
      const now = Date.now();
      if (throttle && now - (ctl.cardsAt || 0) < CARDS_EVERY_MS) return false;
      ctl.cardsAt = now;
      const raw = await invoke("get_subagent_cards", { project: ctl.src.project, sessionId: ctl.src.sessionId }).catch(() => null);
      if (!Array.isArray(raw)) return false;
      const sig = JSON.stringify(raw);
      if (sig === ctl.cardsSig) return false;
      ctl.cardsSig = sig;
      ctl.rawCards = raw;
      return true;
    }

    /// A subagent works while its parent's transcript stands still: read its
    /// card again when one is due, true when that changed what the thread shows.
    async function convCardsMoved(ctl) {
      if (ctl.src.agentId || !ctl.data) return false;
      if (!cardsDue(ctl.data.turns, subagentList(ctl.rawCards || []), convLive(ctl))) return false;
      return convReadCards(ctl, true);
    }

    /// Whether the view is open and on screen.
    function convShown(ctl) {
      return !ctl.stopped && ctl.box.isConnected && !document.hidden && (!ctl.src.tabKey || tabOpen(ctl.src.tabKey));
    }

    /// One read the backend holds until the transcript changes, TURNS_HOLD_MS
    /// at most, so a line shows as soon as the agent writes it. Made again at
    /// once while the view shows (`holdAgain`), else at the tick's pace. It
    /// takes no turn in `convLoad`: a wider or a fresh read never waits for it.
    async function convHold(ctl) {
      if (ctl.held || !ctl.data || !convShown(ctl)) return;
      ctl.held = true;
      const sent = ctl.data.stamp;
      // A working subagent writes elsewhere: its card is due every CARDS_EVERY_MS.
      const hold = convCrewWorking(ctl) > 0 ? Math.min(TURNS_HOLD_MS, CARDS_EVERY_MS / 2) : TURNS_HOLD_MS;
      const at = Date.now();
      let reply = null;
      try {
        reply = await convRead(ctl, false, hold);
      } finally {
        ctl.held = false;
        ctl.lastRead = Date.now();
      }
      if (convShown(ctl) && holdAgain(sent, reply, Date.now() - at, hold)) convHold(ctl);
    }

    /// One read of the turns, painted; `hold` asks the backend to wait that
    /// long for a change. Answers the reply (null when it failed).
    async function convRead(ctl, fresh, hold = 0) {
      const seq = ++ctl.reads;
      const count = ctl.count;
      if (!hold) ctl.lastRead = Date.now();
      try {
        const t = await invoke("get_session_turns", {
          project: ctl.src.project,
          sessionId: ctl.src.sessionId,
          agentId: ctl.src.agentId,
          count,
          stamp: fresh || !ctl.data ? null : ctl.data.stamp,
          waitMs: hold || null,
        });
        if (ctl.stopped) return t;
        // A held read can come back after a newer or a wider one was painted.
        if (t && Array.isArray(t.turns) && (seq < ctl.painted || count !== ctl.count)) return t;
        if (t && Array.isArray(t.turns)) ctl.painted = seq;
        if (t) {
          // The caps ride every reply, a current stamp's too (without `turns`):
          // `blocked` is session state that moves with no transcript write.
          const reported = t.caps && typeof t.caps === "object" ? t.caps : null;
          const capsChanged = !!reported && JSON.stringify(reported) !== JSON.stringify(ctl.reportedCaps || null);
          if (reported) ctl.reportedCaps = reported;
          if (Array.isArray(t.turns)) {
            const had = ctl.data ? ctl.data.turns : null;
            // A model or effort switch from its chip is no message of yours.
            ctl.data = ctl.mem && ctl.mem.silent ? { ...t, turns: withoutSilent(t.turns, ctl.mem.silent) } : t;
            // The composer's state is the session's: ask for it now, not at the next refresh.
            if (ctl.src.composer && had && turnMoved(had, ctl.data.turns)) refreshSessions();
            // Once whatever the turns say: one started before them may still work.
            if (!ctl.src.agentId && (!ctl.cardsAt || t.turns.some((r) => (r.steps || []).some(isAgentStep)))) await convReadCards(ctl, false);
            else await convCardsMoved(ctl);
            convPaint(ctl);
          } else if (ctl.data) {
            if (capsChanged || (await convCardsMoved(ctl))) convPaint(ctl);
            else convPaintStats(ctl);
          }
          if (ctl.dock) {
            convCrewPaint(ctl);
            convComposerSync(ctl);
            convLiveTick(ctl, Date.now());
          }
        } else if (ctl.data) {
          if (await convCardsMoved(ctl)) convPaint(ctl);
          else convPaintStats(ctl);
        }
        return t;
      } catch (e) {
        if (!ctl.data) {
          ctl.turns.replaceChildren(keeperEl("p", "hint conv-empty", `Could not read it: ${e}`));
        }
        return null;
      }
    }

    /// Follow the end, or stay with the reader. At the end the newest turns are
    /// enough, so an update stays small; away from it every turn shown is kept.
    function convSyncFollow(ctl) {
      if (!ctl.query.trim() && !ctl.widening) ctl.count = ctl.follow || !ctl.data ? CONV_PAGE : Math.max(CONV_PAGE, ctl.data.turns.length);
      ctl.followBtn.classList.toggle("on", ctl.follow);
      ctl.followBtn.textContent = ctl.follow ? "● Following" : "Follow";
      ctl.endBtn.classList.toggle("hidden", ctl.follow);
    }

    /// Show or fold the head's bar (figures, search, steps, follow); the
    /// choice holds for the views opened after it. Folded, nothing stays
    /// filtered by a search no longer on screen.
    function convShowTools(ctl, shown, focus = false) {
      ctl.toolsShown = shown;
      toolsPref = shown;
      if (!shown && ctl.query) {
        ctl.query = "";
        ctl.searchEl.value = "";
        convApplySearch(ctl);
      }
      convHeadSync(ctl);
      if (shown && focus) ctl.searchEl.focus();
    }

    /// With no turn and nothing on its way the outline, the search and the
    /// follow controls have nothing to show (`headView`): only the welcome stays.
    /// Until the first read it stands as for a conversation that has turns, so
    /// nothing comes or goes when they show.
    function convHeadSync(ctl) {
      const turns = ctl.data ? ctl.data.total || ctl.data.turns.length : 1;
      const v = headView({ turns, pending: ctl.mem ? ctl.mem.pending.length + convWaiting(ctl).length : 0 });
      ctl.outline.classList.toggle("hidden", !v.outline);
      const tools = v.tools && ctl.toolsShown;
      ctl.bar.classList.toggle("hidden", !tools);
      ctl.stats.classList.toggle("hidden", !tools);
      ctl.head.classList.toggle("bare", !tools);
      ctl.findBtn.classList.toggle("on", tools);
    }

    function convPaintStats(ctl) {
      convHeadSync(ctl);
      const live = convLive(ctl);
      const st = convStats(ctl.data, live);
      // Its subagents work on after its own turn ends: the badge says so.
      const crew = st.working ? 0 : convCrewWorking(ctl);
      ctl.badge.textContent = st.working ? "◐ Working" : `◐ ${crew === 1 ? "A subagent is" : `${crew} subagents are`} working`;
      ctl.badge.classList.toggle("hidden", !st.working && !crew);
      const chip = (text, cls = "") => keeperEl("span", `conv-stat ${cls}`.trim(), text);
      const chips = [chip(`${st.total} turn${st.total === 1 ? "" : "s"}`)];
      if (st.tools) chips.push(chip(`${st.tools} tool call${st.tools === 1 ? "" : "s"}`));
      if (st.files) chips.push(chip(`${st.files} file${st.files === 1 ? "" : "s"} changed`));
      if (st.failed) chips.push(chip(`${st.failed} failed step${st.failed === 1 ? "" : "s"}`, "bad"));
      if (st.span) chips.push(chip(`over ${st.span}`));
      if (st.earlier) chips.push(chip(`showing the last ${st.shown}`, "dim"));
      ctl.stats.replaceChildren(...chips);
      return st;
    }

    /// Paint every turn, reusing a card whose turn did not change, and keep the
    /// reader where they were — at the bottom when following.
    function convPaint(ctl) {
      const data = ctl.data;
      const live = convLive(ctl);
      ctl.paintedLive = live;
      ctl.whenAt = Date.now();
      const st = convPaintStats(ctl);
      ctl.allBtn.textContent = ctl.openAll ? "Collapse all steps" : "Expand all steps";
      const first = st.total - st.shown + 1;
      const now = Date.now();
      const cards = subagentList(ctl.rawCards || [], now);
      const views = data.turns.map((run, i) => {
        const v = turnView(run, first + i, { live: live && i === data.turns.length - 1, now });
        for (const b of v.blocks) if (b.kind === "agents") b.crew = agentRows(b, cards, v.status);
        v.run = run;
        return v;
      });
      // The plan shows at the thread's end: not again under the last turn.
      if (convPlanPaint(ctl) && views.length) views[views.length - 1].todos = [];

      // Older turns go in above the reader: the turn they read keeps its place.
      const held = ctl.widening ? convReading(ctl) : null;
      ctl.earlier.replaceChildren();
      if (st.earlier) {
        const more = keeperEl("button", "act-btn small", `Show ${Math.min(CONV_PAGE, st.earlier)} earlier turn${Math.min(CONV_PAGE, st.earlier) === 1 ? "" : "s"}`);
        more.type = "button";
        more.onclick = () => {
          ctl.follow = false;
          convSyncFollow(ctl);
          convWiden(ctl, ctl.count + CONV_PAGE);
        };
        ctl.earlier.appendChild(more);
        ctl.earlier.appendChild(keeperEl("span", "hint", `${st.earlier} before these`));
      }

      const was = ctl.main.scrollTop;
      const keys = new Set();
      const fresh = new Set(newKeys(ctl.seen, views.map((v) => v.key)));
      ctl.seen = new Set(views.map((v) => v.key));
      for (const v of views) {
        keys.add(v.key);
        const sig = JSON.stringify([v.blocks, v.status, v.prompt, v.images, v.todos, v.files, v.error, v.took, v.clock, ctl.openAll, [...ctl.toggled].filter(([k]) => k.startsWith(`${v.key}#`)), ctl.unfolded.has(v.key)]);
        const had = ctl.cardEls.get(v.key);
        // Put back last: the map keeps the thread's order when older turns come in.
        ctl.cardEls.delete(v.key);
        if (had && had.sig === sig) {
          had.view = v;
          ctl.cardEls.set(v.key, had);
          continue;
        }
        const el = convTurnEl(ctl, v);
        if (fresh.has(v.key)) convEnter(el);
        ctl.cardEls.set(v.key, { sig, el, view: v });
      }
      for (const k of [...ctl.cardEls.keys()]) if (!keys.has(k)) ctl.cardEls.delete(k);
      // Command panels sit in the thread where they were asked for.
      const panels = ctl.mem ? (ctl.mem.panels = panelsSettle(ctl.mem.panels, data.turns)) : [];
      const thread = weavePanels(views.map((v) => v.key), panels).map((e) => {
        if (e.key) return ctl.cardEls.get(e.key).el;
        const sig = JSON.stringify(e.panel);
        const had = ctl.panelEls.get(e.panel.id);
        if (had && had.sig === sig) return had.el;
        const el = convPanelEl(ctl, e.panel);
        ctl.panelEls.set(e.panel.id, { sig, el });
        return el;
      });
      for (const k of [...ctl.panelEls.keys()]) if (!panels.some((p) => p.id === k)) ctl.panelEls.delete(k);
      if (!thread.length) {
        const welcome = ctl.mem && showWelcome({ turns: 0, pending: ctl.mem.pending.length + convWaiting(ctl).length, mode: ctl.mode });
        ctl.turns.replaceChildren(welcome ? convHero(ctl) : keeperEl("p", "hint conv-empty", ctl.src.agentId ? "This subagent has no turn yet." : "No conversation yet: it appears once the session gets its first message."));
      } else {
        ctl.turns.replaceChildren(...thread);
      }
      ctl.views = views;
      if (ctl.mem) {
        convSettlePending(ctl, Date.now());
        convTailPaint(ctl);
        convLiveTick(ctl, Date.now());
      }
      convPaintOutline(ctl);
      convApplySearch(ctl);
      ctl.programmatic = true;
      ctl.main.scrollTop = ctl.follow ? ctl.main.scrollHeight : was;
      if (held && !ctl.follow) {
        const now = ctl.cardEls.get(held.key);
        if (now) ctl.main.scrollTop += now.el.getBoundingClientRect().top - held.top;
      }
      requestAnimationFrame(() => {
        ctl.programmatic = false;
        convMarkActive(ctl);
      });
    }

    /// One turn's card: its prompt, then what the agent wrote and did, then its
    /// plan, its files and how it ended.
    function convTurnEl(ctl, v) {
      const card = keeperEl("article", `conv-turn ${v.status}`);
      card.dataset.key = v.key;
      const head = keeperEl("header", "conv-turn-head");
      head.appendChild(keeperEl("span", "conv-turn-n", `#${v.number}`));
      head.appendChild(keeperEl("span", `keeper-run-badge ${v.status}`, `${v.glyph} ${v.label}`));
      const when = keeperEl("span", "conv-turn-when", [v.clock, v.when].filter(Boolean).join(" · "));
      if (v.run.startedAt) when.title = new Date(v.run.startedAt).toLocaleString();
      head.appendChild(when);
      card._when = when;
      if (v.took) head.appendChild(keeperEl("span", "conv-turn-when", `took ${v.took}`));
      head.appendChild(keeperEl("span", "spacer"));
      if (v.tools) head.appendChild(keeperEl("span", "conv-turn-when", `${v.tools} tool call${v.tools === 1 ? "" : "s"}`));
      card.appendChild(head);

      const prompt = keeperEl("div", `conv-prompt${v.earlier ? " earlier" : ""}${v.command ? " command" : ""}`);
      prompt.appendChild(keeperEl("span", "conv-who", v.earlier ? "" : ctl.src.agentId ? "Its task" : ""));
      if (!v.pictureOnly) prompt.appendChild(keeperEl("div", "conv-prompt-text", v.earlier ? "This turn began before this transcript." : v.prompt));
      if (v.images.length) prompt.appendChild(convPicturesEl(ctl, v.images, "A picture sent with the prompt"));
      if (v.foldPrompt && !ctl.unfolded.has(v.key)) {
        prompt.classList.add("folded");
        const more = keeperEl("button", "conv-unfold", "Show all");
        more.type = "button";
        more.onclick = () => {
          ctl.unfolded.add(v.key);
          convPaint(ctl);
        };
        prompt.appendChild(more);
      }
      card.appendChild(prompt);

      if (v.skipped) card.appendChild(keeperEl("p", "hint conv-skipped", `${v.skipped} earlier step${v.skipped === 1 ? "" : "s"} of this turn are not kept.`));
      // The agent's mark sits beside the first thing it wrote or did.
      let lead = true;
      v.blocks.forEach((b, bi) => {
        let block;
        if (b.kind === "say") {
          block = keeperEl("div", `conv-say wf-md${b.final ? " final" : ""}`);
          renderMarkdown(block, b.text);
        } else if (b.kind === "you") {
          // Your own words, sent into the turn: a bubble on your side.
          block = keeperEl("div", "conv-prompt mid");
          if (b.text) block.appendChild(keeperEl("div", "conv-prompt-text", b.text));
          if (b.images.length) block.appendChild(convPicturesEl(ctl, b.images, "A picture sent with the message"));
          return card.appendChild(block);
        } else if (b.kind === "ask") {
          block = keeperEl("div", `conv-ask${b.current ? " current" : ""}`);
          block.appendChild(keeperEl("span", "conv-ask-k", b.current ? "Asking you" : "Asked you"));
          block.appendChild(keeperEl("span", "", b.text));
        } else if (b.kind === "agents") {
          block = convAgentsEl(ctl, b);
        } else {
          block = convToolsEl(ctl, v, b, bi);
          if (b.images.length) {
            const group = keeperEl("div", "conv-tools-wrap");
            group.append(block, convPicturesEl(ctl, b.images, "A picture a tool answered with"));
            block = group;
          }
        }
        if (lead) {
          lead = false;
          const wrap = keeperEl("div", "conv-lead");
          wrap.append(convGlyphEl(agentGlyph(convCaps(ctl))), block);
          block = wrap;
        }
        card.appendChild(block);
      });
      if (v.status === "working" && !v.blocks.length) card.appendChild(keeperEl("p", "hint conv-skipped", "Reading the prompt…"));

      if (v.todos.length || v.files.length || v.started.length) {
        const foot = keeperEl("div", "conv-turn-foot");
        if (v.todos.length) {
          const plan = keeperEl("div", "conv-fact");
          plan.appendChild(keeperEl("span", "conv-fact-k", "Plan"));
          plan.appendChild(convTasksEl(v.todos));
          foot.appendChild(plan);
        }
        if (v.files.length) {
          const files = keeperEl("div", "conv-fact");
          files.appendChild(keeperEl("span", "conv-fact-k", `Files changed · ${v.files.length}`));
          const chips = keeperEl("div", "conv-chips");
          for (const f of v.files) chips.appendChild(keeperEl("span", "keeper-run-chip file", f));
          files.appendChild(chips);
          foot.appendChild(files);
        }
        if (v.started.length) {
          const started = keeperEl("div", "conv-fact");
          started.appendChild(keeperEl("span", "conv-fact-k", "Sessions it asked for"));
          const chips = keeperEl("div", "conv-chips");
          for (const n of v.started) chips.appendChild(keeperEl("span", "keeper-run-chip", n));
          started.appendChild(chips);
          foot.appendChild(started);
        }
        card.appendChild(foot);
      }
      if (v.error) card.appendChild(keeperEl("div", "keeper-run-error", v.error));
      else if (v.status === "stopped") card.appendChild(keeperEl("div", "keeper-run-error stopped", "Stopped before it finished — the session ended or was interrupted."));
      return card;
    }

    /// Back to the end when following, else to where the reader was.
    function convKeepPlace(ctl) {
      ctl.programmatic = true;
      ctl.main.scrollTop = ctl.follow ? ctl.main.scrollHeight : ctl.top || 0;
      requestAnimationFrame(() => {
        ctl.programmatic = false;
      });
    }

    function convTasksEl(todos) {
      const ul = keeperEl("ul", "keeper-plan");
      for (const t of todos) ul.appendChild(keeperEl("li", `keeper-todo ${t.state}`, t.text));
      return ul;
    }

    // Pictures read once per page and kept, the newest PICTURES_KEPT of them.
    const pictures = new Map();
    const PICTURES_KEPT = 60;

    /// A picture's data URL, read by its reference (`images[].id`).
    function convPicture(ctl, id) {
      const key = `${ctl.src.sessionId}|${ctl.src.agentId || ""}|${id}`;
      if (!pictures.has(key)) {
        if (pictures.size >= PICTURES_KEPT) pictures.delete(pictures.keys().next().value);
        const read = invoke("get_session_image", { project: ctl.src.project, sessionId: ctl.src.sessionId, agentId: ctl.src.agentId, image: id }).then((p) => `data:${p.mime};base64,${p.data}`);
        read.catch(() => pictures.delete(key));
        pictures.set(key, read);
      }
      return pictures.get(key);
    }

    /// A turn's pictures as thumbnails, each read once it scrolls into view;
    /// a click shows it at full width, another puts it back, and its corner
    /// button or a right-click opens the viewer on the row.
    function convPicturesEl(ctl, list, alt) {
      const row = keeperEl("div", "conv-pictures");
      const shown = list.map((pic) => ({ alt, load: () => convPicture(ctl, pic.id) }));
      list.forEach((pic, at) => {
        const box = keeperEl("div", "conv-picture-box");
        const b = keeperEl("button", "conv-picture");
        b.type = "button";
        b.title = "Show larger";
        const img = document.createElement("img");
        img.alt = alt;
        // Loaded after the paint, it pushes the thread's end down.
        img.onload = () => ctl.follow && convKeepPlace(ctl);
        b.appendChild(img);
        const enlarge = () => {
          const big = b.classList.toggle("zoomed");
          box.classList.toggle("large", big);
          b.title = big ? "Show smaller" : "Show larger";
        };
        b.onclick = enlarge;
        const view = () => showPictures(shown, at);
        const open = keeperEl("button", "conv-pic-open");
        open.type = "button";
        open.title = "Open in viewer";
        open.setAttribute("aria-label", "Open in viewer");
        open.innerHTML = svgIcon("expand", 14);
        open.onclick = view;
        box.oncontextmenu = (ev) => {
          ev.preventDefault();
          ev.stopPropagation();
          if (!b.disabled) pictureMenu(ev, { load: shown[at].load, view, enlarge, large: b.classList.contains("zoomed") });
        };
        const load = () =>
          shown[at].load().then(
            (url) => (img.src = url),
            () => {
              b.classList.add("gone");
              b.disabled = true;
              open.remove();
              b.title = "This picture is no longer in the transcript";
            },
          );
        if (typeof IntersectionObserver === "function") {
          const seen = new IntersectionObserver((entries) => {
            if (!entries.some((e) => e.isIntersecting)) return;
            seen.disconnect();
            load();
          });
          seen.observe(b);
        } else load();
        box.append(b, open);
        row.appendChild(box);
      });
      return row;
    }

    /// The mark standing for an agent in the thread, the toolbar and the welcome.
    function convGlyphEl(glyph, size = "") {
      const el = keeperEl("span", `conv-glyph${size ? ` ${size}` : ""}`);
      el.setAttribute("aria-hidden", "true");
      convGlyphSet(el, glyph);
      return el;
    }

    /// Put `glyph` in its circle, its ink in the middle: the mark is a
    /// character, moved by what `inkShift` measures for it (in em, so one
    /// measure serves every size).
    function convGlyphSet(el, glyph) {
      el.dataset.hue = glyph.hue;
      if (el.dataset.mark === glyph.mark) return;
      el.dataset.mark = glyph.mark;
      const mark = keeperEl("span", "conv-glyph-mark", glyph.mark);
      el.textContent = "";
      el.appendChild(mark);
      const shift = convInkShift(glyph.mark);
      if (shift) mark.style.transform = `translate(${shift.dx.toFixed(3)}em, ${shift.dy.toFixed(3)}em)`;
    }

    const convInk = new Map();
    function convInkShift(mark) {
      if (!mark) return null;
      if (convInk.has(mark)) return convInk.get(mark);
      let shift = null;
      try {
        const ctx = document.createElement("canvas").getContext("2d");
        ctx.font = `100px ${getComputedStyle(document.body).fontFamily}`;
        const s = inkShift(ctx.measureText(mark));
        shift = { dx: s.dx / 100, dy: s.dy / 100 };
      } catch (_) {
        // No canvas: the mark stays where the font puts it.
      }
      convInk.set(mark, shift);
      return shift;
    }

    /// Fade a node in once. The class comes off when the animation ends: a
    /// repaint that moves the node must not play it again.
    function convEnter(el) {
      el.classList.add("enter");
      el.addEventListener("animationend", (e) => {
        if (e.target === el) el.classList.remove("enter");
      });
    }

    /// The welcome of a session with no turn: its mark, a question and openings
    /// that fill the field. Kept between paints, rebuilt when its words change.
    function convHero(ctl) {
      const view = welcomeView({ caps: convCaps(ctl), cwd: ctl.src.cwd ? ctl.src.cwd() : "" });
      const sig = JSON.stringify(view);
      if (ctl.hero && ctl.heroSig === sig) return ctl.hero;
      const hero = keeperEl("div", "conv-hero");
      const picks = keeperEl("div", "conv-picks");
      for (const s of view.suggestions) {
        const b = keeperEl("button", "conv-pick", s.label);
        b.type = "button";
        b.title = s.text;
        b.onclick = () => convSetText(ctl, s.text);
        picks.appendChild(b);
      }
      hero.append(convGlyphEl(view.glyph, "large"), keeperEl("h3", "conv-hero-title", view.title), keeperEl("p", "conv-hero-hint", view.hint), picks);
      ctl.hero = hero;
      ctl.heroSig = sig;
      return hero;
    }

    /// A group of tool calls, folded to its summary line unless it is the one
    /// under way, or the reader opened it.
    function convToolsEl(ctl, v, b, bi) {
      const key = `${v.key}#${bi}`;
      const det = document.createElement("details");
      det.className = `conv-tools${b.failed ? " has-failed" : ""}${b.current ? " current" : ""}`;
      det.open = ctl.toggled.has(key) ? ctl.toggled.get(key) : ctl.openAll || b.current;
      const sum = document.createElement("summary");
      sum.appendChild(keeperEl("span", "conv-tools-line", b.summary || `${b.steps.length} step${b.steps.length === 1 ? "" : "s"}`));
      if (b.failed) sum.appendChild(keeperEl("span", "conv-tools-bad", `${b.failed} failed`));
      if (b.current) sum.appendChild(keeperEl("span", "keeper-run-spin"));
      det.appendChild(sum);
      // The reader's own click, never `toggle`: setting `open` in code fires
      // that too, and a group opened because it was under way would stay open.
      sum.addEventListener("click", () => ctl.toggled.set(key, !det.open));
      const list = keeperEl("ol", "keeper-steps conv-steps");
      for (const s of b.steps) {
        const li = keeperEl("li", `keeper-step tool${s.current ? " current" : ""}${s.failed ? " failed" : ""}`);
        li.appendChild(keeperEl("span", "keeper-step-dot"));
        const body = keeperEl("span", "conv-step-body");
        body.appendChild(keeperEl("span", "conv-step-text", s.text));
        if (s.aside) body.appendChild(keeperEl("code", "conv-step-aside", s.aside));
        li.appendChild(body);
        li.appendChild(keeperEl("span", "keeper-step-at", s.offset));
        list.appendChild(li);
      }
      det.appendChild(list);
      return det;
    }

    /// The subagents a turn started, never folded: each with how it stands,
    /// what it is doing and, where the frontend can, a click that reads it.
    function convAgentsEl(ctl, b) {
      const crew = b.crew;
      const box = keeperEl("div", `conv-agents${crew.working ? " working" : ""}`);
      const head = keeperEl("div", "conv-agents-head");
      head.appendChild(keeperEl("span", "conv-agents-line", crew.line));
      if (crew.working) head.appendChild(keeperEl("span", "keeper-run-spin"));
      box.appendChild(head);
      for (const r of crew.rows) box.appendChild(convAgentRow(ctl, r));
      return box;
    }

    /// One subagent as a row, which opens it once it has a card.
    function convAgentRow(ctl, r) {
      const opens = !!(r.sub && ctl.src.openSubagent);
      const row = keeperEl(opens ? "button" : "div", `conv-agent ${r.state}`);
      if (opens) {
        row.type = "button";
        row.title = "Read this subagent";
        row.onclick = () => ctl.src.openSubagent(r.sub, r);
      }
      row.appendChild(keeperEl("span", "conv-agent-dot"));
      const body = keeperEl("span", "conv-agent-body");
      const top = keeperEl("span", "conv-agent-top");
      top.appendChild(keeperEl("span", "conv-agent-title", r.title));
      if (r.kind) top.appendChild(keeperEl("span", "conv-agent-kind", r.kind));
      body.appendChild(top);
      row._line = keeperEl("span", "conv-agent-line", r.line);
      body.appendChild(row._line);
      row.appendChild(body);
      row._facts = keeperEl("span", "conv-agent-facts", r.facts);
      row.appendChild(row._facts);
      return row;
    }

    /// The subagents at work, over the field wherever the thread is scrolled:
    /// a line that folds, and a row each. A row is updated in place, so it
    /// never leaves from under a tap.
    function convCrewPaint(ctl) {
      const crew = convCrew(ctl);
      ctl.crewEl.classList.toggle("hidden", !crew.rows.length);
      ctl.crewEl.classList.toggle("shut", !!ctl.mem.crewShut);
      ctl.crewHead.setAttribute("aria-expanded", String(!ctl.mem.crewShut));
      ctl.crewLine.textContent = crew.line;
      const ids = crew.rows.map((r) => r.sub).join(" ");
      if (ids !== ctl.crewIds) {
        ctl.crewIds = ids;
        ctl.crewList.replaceChildren(...crew.rows.map((r) => convAgentRow(ctl, r)));
        return;
      }
      crew.rows.forEach((r, i) => {
        const row = ctl.crewList.children[i];
        row._line.textContent = r.line;
        row._facts.textContent = r.facts;
      });
    }

    /// The outline is a strip across the top of the thread: one segment per
    /// turn, as wide as the work it took, filled up to the turn on screen.
    /// A segment shows its turn in a card beside it and jumps to it; ≡ lists
    /// them all.
    function convPaintOutline(ctl) {
      const rows = convOutline(ctl.views || []);
      const pin = keeperEl("button", "conv-outline-pin", "≡");
      pin.type = "button";
      pin.title = "List the turns";
      pin.setAttribute("aria-label", "Turns");
      pin.onclick = () => convOutlinePin(ctl, !ctl.outlinePinned);
      const strip = keeperEl("div", `conv-strip${rows.length > RAIL_DENSE ? " dense" : ""}`);
      const card = keeperEl("div", "conv-strip-card");
      const panel = keeperEl("div", "conv-outline-panel");
      panel.appendChild(keeperEl("div", "conv-outline-head", `TURNS · ${(ctl.data && ctl.data.total) || 0}`));
      const show = (r, seg) => {
        card.replaceChildren(keeperEl("span", "conv-outline-n", `#${r.number}`), keeperEl("span", "conv-strip-card-label", r.label), keeperEl("span", "conv-strip-card-meta", [r.clock, r.work].filter(Boolean).join(" · ")));
        card.setAttribute("style", `--at:${r.at};--y:${seg.offsetTop || 0}px`);
        card.classList.add("show");
      };
      const hide = () => card.classList.remove("show");
      strip.addEventListener("mouseleave", hide);
      ctl.outlineEls = rows.map((r) => {
        const seg = keeperEl("button", `conv-seg ${r.status}`);
        seg.type = "button";
        seg.style.flexGrow = `${r.weight}`;
        seg.setAttribute("aria-label", `Turn ${r.number}: ${r.label}`);
        seg.addEventListener("mouseenter", () => show(r, seg));
        seg.addEventListener("focus", () => show(r, seg));
        seg.addEventListener("blur", hide);
        seg.onclick = () => convJump(ctl, r.key);
        strip.appendChild(seg);
        const row = keeperEl("button", `conv-outline-row ${r.status}`);
        row.type = "button";
        row.dataset.key = r.key;
        row.title = r.label;
        row.appendChild(keeperEl("span", "conv-outline-n", `${r.number}`));
        row.appendChild(keeperEl("span", "conv-outline-label", r.label));
        row.appendChild(keeperEl("span", "conv-outline-at", r.clock || ""));
        row.appendChild(keeperEl("span", "conv-outline-glyph", r.glyph));
        row.onclick = () => {
          convJump(ctl, r.key);
          convOutlinePin(ctl, false);
        };
        panel.appendChild(row);
        return { key: r.key, seg, row };
      });
      const track = keeperEl("div", "conv-strip-track");
      track.append(strip, card);
      ctl.outline.replaceChildren(ctl.findBtn, pin, track, ctl.endBtn, panel);
      convOutlinePin(ctl, !!ctl.outlinePinned);
    }

    function convOutlinePin(ctl, pinned) {
      ctl.outlinePinned = pinned;
      ctl.outline.classList.toggle("open", pinned);
    }

    function convJump(ctl, key) {
      const hit = ctl.cardEls.get(key);
      if (!hit) return;
      ctl.follow = false;
      convSyncFollow(ctl);
      ctl.main.scrollTop = hit.el.offsetTop - ctl.main.offsetTop - 8;
    }

    /// Light the outline's segment and row of the first turn in view (the
    /// last one once the thread is scrolled to its end, which a short last
    /// turn never reaches the top of), and fill the strip up to it.
    function convMarkActive(ctl) {
      const m = ctl.main;
      const top = m.scrollTop + 12;
      const atEnd = m.scrollHeight - m.scrollTop - m.clientHeight < 4;
      let active = null;
      for (const { el, view } of ctl.cardEls.values()) {
        if (el.classList.contains("hidden")) continue;
        if (atEnd) {
          if (!active || el.offsetTop >= active.el.offsetTop) active = { el, view };
        } else if (el.offsetTop - m.offsetTop + el.offsetHeight > top) {
          if (!active || el.offsetTop < active.el.offsetTop) active = { el, view };
        }
      }
      let past = !!active;
      for (const o of ctl.outlineEls || []) {
        const on = !!active && o.key === active.view.key;
        if (on) past = false;
        o.row.classList.toggle("active", on);
        o.seg.classList.toggle("active", on);
        o.seg.classList.toggle("past", past);
      }
    }

    /// Hide the turns that do not hold every word searched for.
    function convApplySearch(ctl) {
      const q = ctl.query.trim();
      let shown = 0;
      for (const { el, view } of ctl.cardEls.values()) {
        const hit = turnMatches(view.run, q);
        el.classList.toggle("hidden", !hit);
        if (hit) shown++;
      }
      for (const o of ctl.outlineEls || []) {
        const hit = ctl.cardEls.get(o.key);
        const out = !!hit && hit.el.classList.contains("hidden");
        o.row.classList.toggle("hidden", out);
        o.seg.classList.toggle("off", out);
      }
      ctl.hits.textContent = q ? `${shown} of ${ctl.cardEls.size} turn${ctl.cardEls.size === 1 ? "" : "s"}` : "";
    }

    /// Enter in the search: the next matching turn (Shift: the previous one).
    function convNextMatch(ctl, dir) {
      const hits = [...ctl.cardEls.values()].filter((c) => !c.el.classList.contains("hidden"));
      if (!hits.length) return;
      const top = ctl.main.scrollTop + ctl.main.offsetTop + 9;
      const order = dir > 0 ? hits : hits.slice().reverse();
      const next = order.find((c) => (dir > 0 ? c.el.offsetTop > top : c.el.offsetTop < top - 10)) || order[0];
      convJump(ctl, next.view.key);
    }

    // ── The composer ────────────────────────────────────────────────
    // Talking to a session from its Conversation tab. The decisions (what Enter
    // does, the send mode, the palette's ranking, the pending bubbles, the
    // question card) are the pure gui/dist/composer.js; this wires them to the
    // DOM and to `conversation_send` / `_screen` / `_key` / `_commands`.

    /// What the composer keeps for a session across a rebuilt or closed tab: the
    /// draft and its attached files, the prompts sent (↑/↓) and the ones
    /// awaiting the transcript.
    function convMemory(sid) {
      const all = memory();
      if (!all.has(sid)) all.set(sid, { draft: "", attachments: [], history: { items: [], index: -1, stash: "" }, pending: [], panels: [] });
      return all.get(sid);
    }

    /// The dock under the thread: the question card, and the card holding the
    /// field with its toolbar (who it talks to, its mode, how it stands, the one
    /// round button). Built once per tab; a repaint of the thread never touches
    /// it, so focus and draft stay.
    function mountComposer(ctl, root) {
      const dock = keeperEl("div", "conv-dock");
      const inner = keeperEl("div", "conv-dock-in");
      ctl.dock = dock;
      ctl.mode = sendMode({ session: ctl.src.session(), shell: ctl.src.shell, caps: convCaps(ctl) });
      ctl.questionEl = keeperEl("div", "conv-question hidden");
      ctl.questionEl.tabIndex = -1;
      ctl.panelBar = keeperEl("div", "conv-panel-bar hidden");
      ctl.panelBar.dataset.panel = "";
      ctl.crewEl = keeperEl("div", "conv-crew hidden");
      ctl.crewHead = keeperEl("button", "conv-crew-head");
      ctl.crewHead.type = "button";
      ctl.crewHead.title = "Show or fold the subagents at work";
      ctl.crewHead.onclick = () => {
        ctl.mem.crewShut = !ctl.mem.crewShut;
        convCrewPaint(ctl);
      };
      ctl.crewLine = keeperEl("span", "conv-crew-line");
      const crewCaret = keeperEl("span", "conv-crew-caret");
      crewCaret.innerHTML = svgIcon("chevron", 12);
      ctl.crewHead.append(keeperEl("span", "keeper-run-spin"), ctl.crewLine, crewCaret);
      ctl.crewList = keeperEl("div", "conv-crew-list");
      ctl.crewEl.append(ctl.crewHead, ctl.crewList);
      ctl.draftBar = keeperEl("div", "conv-panel-bar conv-draft hidden");
      ctl.draft = { read: "", shown: "" };
      inner.append(ctl.questionEl, ctl.panelBar, ctl.crewEl, ctl.draftBar);

      const box = keeperEl("div", "conv-compose");
      ctl.compose = box;
      ctl.noteEl = keeperEl("div", "conv-compose-note hidden");
      ctl.palette = keeperEl("div", "conv-palette hidden");
      ctl.palette.setAttribute("role", "listbox");
      ctl.attachEl = keeperEl("div", "conv-attach hidden");
      const ta = document.createElement("textarea");
      ta.className = "conv-input";
      ta.rows = 1;
      ta.spellcheck = false;
      ta.placeholder = "Message the session…";
      // ⌘V's handler hands this field the clipboard's files or image as paths.
      ta.dataset.pasteFiles = "1";
      ta.value = ctl.mem.draft;
      ctl.ta = ta;

      const bar = keeperEl("div", "conv-toolbar");
      const els = {
        agent: keeperEl("span", "conv-chip agent hidden"),
        agentMark: convGlyphEl({ mark: "", hue: "accent" }, "small"),
        agentName: keeperEl("span", "conv-chip-name"),
        model: keeperEl("button", "conv-chip model hidden"),
        modelName: keeperEl("span", "conv-chip-label"),
        effort: keeperEl("button", "conv-chip effort hidden"),
        effortName: keeperEl("span", "conv-chip-label"),
        mode: keeperEl("button", "conv-chip conv-mode hidden"),
        modeName: keeperEl("span", "conv-chip-label", "Mode"),
        // A narrow composer folds model and effort into this menu (CSS).
        more: keeperEl("button", "conv-chip conv-more hidden"),
        dot: keeperEl("span", "conv-dot"),
        text: keeperEl("span", "conv-state-text"),
        queued: keeperEl("span", "conv-chip queued hidden"),
      };
      els.agent.append(els.agentMark, els.agentName);
      els.model.type = "button";
      const caret = keeperEl("span", "conv-chip-caret");
      caret.innerHTML = svgIcon("chevron", 10);
      els.model.append(els.modelName, caret);
      // Keep the field's focus, so the menu's keys stay the palette's.
      els.model.onmousedown = (e) => e.preventDefault();
      els.model.onclick = () => convModelClick(ctl);
      els.effort.type = "button";
      const effortCaret = keeperEl("span", "conv-chip-caret");
      effortCaret.innerHTML = svgIcon("chevron", 10);
      els.effort.append(els.effortName, effortCaret);
      els.effort.onmousedown = (e) => e.preventDefault();
      els.effort.onclick = () => convEffortClick(ctl);
      els.mode.type = "button";
      const modeCaret = keeperEl("span", "conv-chip-caret");
      modeCaret.innerHTML = svgIcon("chevron", 10);
      els.mode.append(els.modeName, modeCaret);
      els.mode.onmousedown = (e) => e.preventDefault();
      els.mode.onclick = () => convModeClick(ctl);
      els.more.type = "button";
      els.more.innerHTML = svgIcon("kebab", 16);
      els.more.onmousedown = (e) => e.preventDefault();
      els.more.onclick = () => convMoreClick(ctl);
      ctl.stripEls = els;
      // Files or photos to attach, as a drop or a paste would.
      ctl.attachBtn = keeperEl("button", "conv-attach-btn");
      ctl.attachBtn.type = "button";
      ctl.attachBtn.innerHTML = svgIcon("paperclip", 15);
      ctl.attachBtn.setAttribute("aria-label", "Attach files");
      ctl.attachBtn.title = "Attach files or images";
      const picker = document.createElement("input");
      picker.type = "file";
      picker.multiple = true;
      picker.hidden = true;
      picker.onchange = () => {
        const files = [...(picker.files || [])];
        picker.value = "";
        if (files.length) convAttachFiles(ctl, { getData: () => "", files });
      };
      ctl.attachBtn.onclick = () => picker.click();
      ctl.stopBtn = keeperEl("button", "conv-stop hidden");
      ctl.stopBtn.type = "button";
      ctl.stopBtn.innerHTML = svgIcon("square", 12);
      ctl.stopBtn.setAttribute("aria-label", "Stop");
      ctl.stopBtn.onclick = () => convStopClick(ctl, ctl.stopBtn);
      ctl.altBtn = keeperEl("button", "conv-alt hidden", "Interject now");
      ctl.altBtn.type = "button";
      ctl.altBtn.onclick = () => convSendClick(ctl, true);
      ctl.sendBtn = keeperEl("button", "conv-send");
      ctl.sendBtn.type = "button";
      ctl.sendBtn.onclick = () => convPrimaryClick(ctl);
      // Stop waits until the pointer has left the button a send was clicked on.
      ctl.sendBtn.addEventListener("mouseenter", () => {
        ctl.hoverSend = true;
      });
      ctl.sendBtn.addEventListener("mouseleave", () => {
        ctl.hoverSend = false;
        convComposerSync(ctl);
      });
      bar.append(ctl.attachBtn, picker, els.agent, els.model, els.effort, els.mode, els.more, keeperEl("span", "spacer"), els.dot, els.text, els.queued, ctl.stopBtn, ctl.altBtn, ctl.sendBtn);
      box.append(ctl.noteEl, ctl.palette, ctl.attachEl, ta, bar);
      convAttachPaint(ctl);
      inner.appendChild(box);
      ctl.keysEl = keeperEl("div", "conv-keys");
      inner.appendChild(ctl.keysEl);
      dock.appendChild(inner);
      ctl.col.appendChild(dock);

      ta.addEventListener("input", () => {
        ctl.mem.draft = ta.value;
        // Typing over a recalled prompt makes it the draft again.
        if (!ctl.recalling) ctl.mem.history = { ...ctl.mem.history, index: -1, stash: "" };
        convGrow(ctl);
        convComposerSync(ctl);
        convPaletteRefresh(ctl);
      });
      ta.addEventListener("keydown", (e) => {
        // ⌫ in an empty field takes the last attached file off, as it would a character.
        // Not on a held key: erasing a draft must not go on to the files.
        if (e.key === "Backspace" && !ta.value && ctl.mem.attachments.length) {
          e.preventDefault();
          return e.repeat ? undefined : convDetach(ctl, ctl.mem.attachments.length - 1);
        }
        convComposerKey(ctl, e);
      });
      ta.addEventListener("keyup", (e) => {
        if (["ArrowLeft", "ArrowRight", "Home", "End"].includes(e.key)) convPaletteRefresh(ctl);
      });
      ta.addEventListener("click", () => convPaletteRefresh(ctl));
      // The model menu's filter is part of the menu: moving there keeps it open.
      ta.addEventListener("blur", (e) => {
        if (!e.relatedTarget || !ctl.palette.contains(e.relatedTarget)) convPaletteSet(ctl, null);
      });
      ta.addEventListener("paste", (e) => {
        const files = e.clipboardData && e.clipboardData.files;
        if (!files || !files.length) return;
        e.preventDefault();
        convAttachFiles(ctl, { getData: () => "", files });
      });
      ta.addEventListener("clash-paste-files", (e) => convAttach(ctl, e.detail || [], []));

      root.addEventListener("dragover", (e) => {
        if (!dragHasFiles(e) || !ctl.mode.canType) return;
        e.preventDefault();
        e.dataTransfer.dropEffect = "copy";
        dock.classList.add("dropping");
      });
      root.addEventListener("dragleave", (e) => {
        if (!e.relatedTarget || !root.contains(e.relatedTarget)) dock.classList.remove("dropping");
      });
      root.addEventListener("drop", (e) => {
        if (!dragHasFiles(e)) return;
        e.preventDefault();
        e.stopPropagation();
        dock.classList.remove("dropping");
        if (ctl.mode.canType) convAttachFiles(ctl, e.dataTransfer);
      });
      // A digit answers the question on screen only while no text field holds the
      // keyboard (the composer's too: a digit typed there is part of a message).
      // Nothing moves the focus for it; the card's hint says how to get there.
      root.addEventListener("keydown", (e) => {
        if (e.metaKey || e.ctrlKey || e.altKey || e.repeat || !ctl.question) return;
        const k = questionKey(keyDigit(e) || e.key, ctl.question, { inField: convIsField(e.target) });
        if (!k) return;
        e.preventDefault();
        convAnswer(ctl, k);
      });
      // With the keyboard nowhere (a click on the thread), the key reaches only
      // the document: the card's hint promises the digit there too.
      const loose = (e) => {
        if (ctl.stopped) return document.removeEventListener("keydown", loose);
        const at = document.activeElement;
        if ((at && at !== document.body) || !root.isConnected || !tabActive(ctl.src.tabKey)) return;
        if (e.metaKey || e.ctrlKey || e.altKey || e.repeat || !ctl.question) return;
        const k = questionKey(keyDigit(e) || e.key, ctl.question, { inField: false });
        if (!k) return;
        e.preventDefault();
        convAnswer(ctl, k);
      };
      if (typeof document.addEventListener === "function") document.addEventListener("keydown", loose);
      root.addEventListener("focusin", (e) => convFieldFocus(ctl, convIsField(e.target)));
      root.addEventListener("focusout", (e) => convFieldFocus(ctl, convIsField(e.relatedTarget)));

      convGrow(ctl);
      convComposerSync(ctl);
      convQuestionPaint(ctl);
      convTailPaint(ctl);
      convLiveTick(ctl, Date.now());
    }

    /// Whether a node is a text field (a digit typed there is text).
    function convIsField(node) {
      return !!node && (node.tagName === "INPUT" || node.tagName === "TEXTAREA");
    }

    /// The keyboard moved into or out of a text field: the card's hint follows,
    /// in place (a rebuild would swallow a click on a choice mid-press).
    function convFieldFocus(ctl, inField) {
      ctl.inField = inField;
      if (ctl.question && ctl.questionHintEl) ctl.questionHintEl.textContent = questionHint(ctl.question, { inField });
    }

    /// The field grows with its text; its own max-height stops it.
    function convGrow(ctl) {
      ctl.ta.style.height = "auto";
      ctl.ta.style.height = `${ctl.ta.scrollHeight}px`;
    }

    /// Set the field's text and caret, as typing would.
    function convSetText(ctl, text, caret) {
      ctl.ta.value = text;
      const at = caret == null ? text.length : caret;
      ctl.ta.setSelectionRange(at, at);
      ctl.mem.draft = text;
      convGrow(ctl);
      convComposerSync(ctl);
      ctl.ta.focus();
    }

    /// Bring the composer's controls in line with the session: the send mode,
    /// the round button (send or stop), the alternate button, the note above the
    /// field.
    function convComposerSync(ctl) {
      // Another view of this session sent the draft this field still shows.
      if ((ctl.mem.sends || 0) !== (ctl.seenSends || 0)) {
        ctl.seenSends = ctl.mem.sends;
        if (!ctl.sending) {
          ctl.ta.value = ctl.mem.draft;
          convAttachPaint(ctl);
        }
      }
      const caps = convCaps(ctl);
      const panelUp = (ctl.mem.panels || []).some((p) => p.live && p.screen);
      const mode = sendMode({ session: ctl.src.session(), shell: ctl.src.shell, caps, asking: !!ctl.question, panel: panelUp });
      const was = ctl.mode ? ctl.mode.state : "";
      ctl.mode = mode;
      const hasText = !!ctl.ta.value.trim() || ctl.mem.attachments.length > 0;
      const now = Date.now();
      const stopIn = { mode, tone: ctl.tone, sending: !!ctl.sending, caps, locked: now < (ctl.stopLockUntil || 0) };
      // A disabled button may never hear the pointer leave: ask where it is.
      const over = typeof ctl.sendBtn.matches === "function" ? ctl.sendBtn.matches(":hover") : true;
      const armed = stopArmed({ sentAt: ctl.sentAt, now, hovering: !!ctl.hoverSend && over });
      const act = primaryAction({ ...stopIn, hasText, armed });
      ctl.primary = act;
      const stop = stopControl(stopIn);
      ctl.canStop = !!stop && !stop.disabled;
      const side = draftStop({ ...stopIn, hasText });
      ctl.stopBtn.classList.toggle("hidden", !side);
      if (side) {
        ctl.stopBtn.disabled = side.disabled;
        ctl.stopBtn.title = stopTitle(caps);
      }
      ctl.ta.disabled = !mode.canType;
      ctl.attachBtn.disabled = !mode.canType;
      // Names the agent: on a phone the field is where it is said.
      const who = caps && caps.label ? caps.label : "the session";
      ctl.ta.placeholder = mode.canType ? (mode.state === "asleep" ? `Message ${who}: it wakes up to read it…` : `Message ${who}…`) : "";
      const btn = ctl.sendBtn;
      if (btn.dataset.kind !== act.kind) {
        btn.dataset.kind = act.kind;
        btn.innerHTML = svgIcon(act.kind === "stop" ? "square" : "arrow-up", act.kind === "stop" ? 14 : 18);
      }
      btn.classList.toggle("stop", act.kind === "stop");
      btn.disabled = act.disabled;
      btn.title = act.kind === "stop" ? stopTitle(caps) : mode.canSend ? `${act.label} (↵)` : mode.note;
      btn.setAttribute("aria-label", act.label);
      ctl.altBtn.classList.toggle("hidden", !(mode.alt && hasText));
      if (mode.alt) {
        // A narrow composer shows the icon alone (CSS); the label stays its name.
        if (ctl.altBtn.dataset.kind !== mode.alt.kind || ctl.altBtn.dataset.label !== mode.alt.label) {
          ctl.altBtn.dataset.kind = mode.alt.kind;
          ctl.altBtn.dataset.label = mode.alt.label;
          ctl.altBtn.replaceChildren();
          const icon = keeperEl("span", "conv-alt-icon");
          icon.innerHTML = svgIcon(mode.alt.kind === "interject" ? "zap" : "clock", 13);
          ctl.altBtn.append(icon, keeperEl("span", "conv-alt-label", mode.alt.label));
          ctl.altBtn.setAttribute("aria-label", mode.alt.label);
        }
        ctl.altBtn.disabled = !mode.canSend || !hasText || !!ctl.sending;
        ctl.altBtn.title = altTitle(ctl.mode, caps);
      }
      ctl.keysEl.textContent = keyHints(caps, mode, { canStop: ctl.canStop, empty: !hasText, paletteOpen: !!ctl.pal, panelOpen: !!openPanel(ctl.mem.panels), modeChord: convModeChord(ctl) });
      convPanelBarPaint(ctl);
      const note = mode.note;
      ctl.noteEl.textContent = note;
      ctl.noteEl.classList.toggle("hidden", !note);
      ctl.noteEl.classList.toggle("blocked", !mode.canType);
      if (was !== mode.state) convQuestionPaint(ctl);
    }

    /// Enter in the field and the other keys the model names.
    function convComposerKey(ctl, e) {
      const ta = ctl.ta;
      const caret = ta.selectionStart == null ? ta.value.length : ta.selectionStart;
      const sel = ta.selectionStart !== ta.selectionEnd;
      const pal = ctl.pal;
      const act = keyAction(e, {
        modeChord: convModeChord(ctl),
        paletteOpen: !!pal,
        paletteHasItems: !!(pal && pal.items.length),
        paletteWaiting: !!ctl.palWaiting || !!(pal && pal.loading),
        touch: touchKeyboard(),
        onFirstLine: !sel && !ta.value.slice(0, caret).includes("\n"),
        onLastLine: !sel && !ta.value.slice(caret).includes("\n"),
        browsing: ctl.mem.history.index >= 0,
        canStop: !!ctl.canStop,
        panelOpen: !!openPanel(ctl.mem.panels),
        empty: !ta.value.trim() && !ctl.mem.attachments.length,
      });
      if (act === "none") return;
      if (act === "history-prev" || act === "history-next") {
        const r = historyStep(ctl.mem.history, act === "history-prev" ? -1 : 1, ta.value, caret);
        if (!r) return;
        e.preventDefault();
        ctl.mem.history = { items: r.items, index: r.index, stash: r.stash };
        ctl.recalling = true;
        convSetText(ctl, r.text, r.text.length);
        ctl.recalling = false;
        return;
      }
      e.preventDefault();
      if (act === "mode") return busyButton(ctl.stripEls.mode, () => convCycleMode(ctl));
      if (act === "send" || act === "send-alt") return convSendClick(ctl, act === "send-alt");
      if (act === "panel-close") return convPanelClose(ctl);
      if (act === "stop") return convStopClick(ctl, ctl.sendBtn);
      if (act === "palette-close") {
        if (pal.token) ctl.palHidden = `${pal.kind}:${pal.token.from}`;
        return convPaletteSet(ctl, null);
      }
      if (act === "palette-wait") return void (ctl.palEnter = ta.value);
      if (act === "palette-accept") return convPaletteAccept(ctl, pal.active);
      pal.active = paletteMove(pal.active, pal.items.length, act === "palette-next" ? 1 : -1);
      convPaletteMark(ctl);
    }

    /// The round button: Stop while the agent works and the field is empty,
    /// else a send. (Enter never stops: it goes through `convSendClick`.)
    function convPrimaryClick(ctl) {
      if (ctl.primary && ctl.primary.kind === "stop") return convStopClick(ctl, ctl.sendBtn);
      return convSendClick(ctl, false);
    }

    /// Stop from a button or Esc: interrupt, then bring the controls in step.
    function convStopClick(ctl, btn) {
      if (!ctl.canStop) return;
      return busyButton(btn, () => convInterrupt(ctl)).then(() => convComposerSync(ctl));
    }

    /// Enter or a click on a send button: the main mode, or the other one.
    function convSendClick(ctl, alt) {
      const mode = ctl.mode;
      if (!mode.canSend) return flashToast(mode.note);
      const when = whenFor(mode, alt);
      if (!when) return convSendClick(ctl, false);
      const btn = alt ? ctl.altBtn : ctl.sendBtn;
      // busyButton re-enables the button when it ends: bring it back in step.
      return busyButton(btn, () => convSend(ctl, when)).then(() => convComposerSync(ctl));
    }

    /// Send the field's text. Whatever the outcome, the field keeps its text when
    /// the send failed, and a prompt that went in shows at once as a bubble until
    /// the transcript has it.
    async function convSend(ctl, when) {
      if (ctl.attaching) return flashToast("A file is still being added: send once it shows.");
      const files = [...ctl.mem.attachments];
      const typed = ctl.ta.value;
      const text = withAttachments(files.length ? dropPasteText(files.map((a) => a.path)) : "", typed);
      if (!text.trim() || !ctl.mode.canSend || ctl.sending) return;
      const sid = ctl.src.sessionId;
      ctl.sending = true;
      // The message leaves the field and shows as sending at once; a refusal
      // puts it back. Waiting on the round trip read as a slow composer.
      const slash = /^\s*\//.test(text);
      ctl.mem.pending = pendingAdd(ctl.mem.pending, text, Date.now(), files.length ? typed : null);
      const mine = ctl.mem.pending[ctl.mem.pending.length - 1].id;
      // The field is free at once: what is typed meanwhile is the next message.
      convComposerSync(ctl);
      ctl.ta.value = "";
      ctl.mem.draft = "";
      ctl.follow = true;
      convSyncFollow(ctl);
      convTailPaint(ctl);
      try {
        // A command may answer on the terminal, not in the transcript: in a
        // panel, which the screen is followed for once it is sent, or in
        // print (`printsAnswers`), told from the screen read before it.
        const caps = convCaps(ctl);
        ctl.mem.panels = panelsRest(ctl.mem.panels);
        const before = slash && caps.printsAnswers && builtinCommand(text, await convCommands(ctl)) ? await convScreen(ctl, null, true) : null;
        const r = await invoke("conversation_send", { sessionId: sid, text, when });
        ctl.sentAt = Date.now();
        // ↑ recalls the words, not the paths of files that are no longer attached.
        ctl.mem.history = { items: pushHistory(ctl.mem.history.items, typed), index: -1, stash: "" };
        ctl.mem.draft = ctl.ta.value;
        convDetachSent(ctl, files);
        // A view of this session mounted meanwhile shows the draft just sent.
        ctl.mem.sends = (ctl.mem.sends || 0) + 1;
        ctl.seenSends = ctl.mem.sends;
        const later = r && (r.outcome === "queued" || r.outcome === "started");
        // Queued (`started` enqueued it too): the queue shows it, not a sending
        // bubble. A command with a card is told by the card.
        if (later || before) ctl.mem.pending = ctl.mem.pending.filter((p) => p.id !== mine);
        if (later) await refreshQueuedPrompts({ repaint: false });
        else if (before) convPanelOpen(ctl, text, before);
        else if (slash && caps.screenPanels) convPanelExpect(ctl, text, mine);
        ctl.follow = true;
        convSyncFollow(ctl);
        convTailPaint(ctl);
        convLoad(ctl, true);
        convHold(ctl);
        refreshSessions();
      } catch (e) {
        // Not sent: the bubble goes and the words come back to the field.
        ctl.mem.pending = ctl.mem.pending.filter((p) => p.id !== mine);
        ctl.ta.value = [typed, ctl.ta.value].filter(Boolean).join("\n");
        ctl.mem.draft = ctl.ta.value;
        convTailPaint(ctl);
        const r = refusal(e);
        flashToast(r.text || `Could not send it: ${e}`);
        if (r.code) refreshSessions();
      } finally {
        ctl.sending = false;
        convGrow(ctl);
        convComposerSync(ctl);
      }
    }

    /// What the session's agent can do (`agentCaps` in composer.js, from the caps
    /// every `get_session_turns` reply carries): the only place the composer asks
    /// which agent it talks to. Until reported, Stop, the mode key and Interject
    /// stay away.
    // ── What a command drew on the terminal ─────────────────────────

    /// The session's screen; null when it cannot be read. `last`, a screen
    /// already read: the backend holds the answer until it differs from that
    /// one, SCREEN_HOLD_S at most. `early` marks the same one back at once, from
    /// a backend that does not hold. `above`: its lines lead with the
    /// scrollback, for an answer longer than the screen.
    async function convScreen(ctl, last = null, above = false) {
      const at = Date.now();
      try {
        const screen = await invoke("conversation_screen", { sessionId: ctl.src.sessionId, after: last && last.hash, waitSecs: last ? SCREEN_HOLD_S : null, above });
        if (!screen) return null;
        return { ...screen, early: !!last && screen.hash === last.hash && Date.now() - at < SCREEN_HOLD_S * 500 };
      } catch (e) {
        return null;
      }
    }

    /// A command was sent to a console whose panels are read by their rule:
    /// the panel that shows next is named after it, in place of its bubble
    /// (`pending`, by id).
    function convPanelExpect(ctl, text, pending) {
      ctl.lastCommand = { text: text.trim(), at: Date.now(), pending };
      convPanelFollow(ctl);
    }

    /// Whether the screen is worth following: a command was just sent, or a
    /// panel shows.
    function convPanelDue(ctl) {
      if (ctl.lastCommand && Date.now() - ctl.lastCommand.at < PANEL_SETTLE_MS) return true;
      return (ctl.mem.panels || []).some((p) => p.live && p.screen);
    }

    /// Follow the screen for as long as it is due, each change as it is drawn.
    /// The tick starts it again when a read failed or came back early.
    async function convPanelFollow(ctl) {
      if (ctl.following) return;
      ctl.following = true;
      try {
        let last = null;
        while (convShown(ctl) && convPanelDue(ctl)) {
          last = await convScreen(ctl, last);
          if (!last || ctl.stopped) return;
          convPanelsSync(ctl, last);
          // A command that asks (a picker) has the question card, not a panel.
          if (last.prompt) convQuestionSync(ctl, last);
          if (last.early) return;
          await new Promise((done) => setTimeout(done, SCREEN_GAP_MS));
        }
      } finally {
        ctl.following = false;
      }
    }

    /// The panel the terminal holds in place of its input box, as a card in
    /// the thread: whoever opened it, from here or in the terminal. A
    /// question on screen is the question card's.
    function convPanelsSync(ctl, screen) {
      if (!ctl.mem) return;
      const lines = screen && !screen.prompt && Array.isArray(screen.panel) ? screen.panel : [];
      const sent = ctl.lastCommand && Date.now() - ctl.lastCommand.at < PANEL_SETTLE_MS ? ctl.lastCommand.text : "";
      const after = ctl.views && ctl.views.length ? ctl.views[ctl.views.length - 1].key : "";
      const next = panelsFollow(ctl.mem.panels, lines, { after, command: sent });
      if (next === ctl.mem.panels) return;
      if (lines.length && ctl.lastCommand) {
        const { pending } = ctl.lastCommand;
        ctl.mem.pending = ctl.mem.pending.filter((p) => p.id !== pending);
        ctl.lastCommand = null;
      }
      ctl.mem.panels = next;
      if (ctl.data) convPaint(ctl);
      convTailPaint(ctl);
      convComposerSync(ctl);
    }

    /// A card for the command just sent, after the last turn, and a watch on
    /// the screen that fills it.
    function convPanelOpen(ctl, text, before) {
      const last = ctl.views && ctl.views.length ? ctl.views[ctl.views.length - 1].key : "";
      const { panel, list } = panelAdd(ctl.mem.panels, text, last);
      ctl.mem.panels = list;
      if (ctl.data) convPaint(ctl);
      convPanelWatch(ctl, panel.id, before);
    }

    /// Follow the screen while the panel is the latest one, for PANEL_WATCH_MS
    /// at most. What it showed stays when the terminal moves on. `before` is the
    /// screen ahead of the command. A command that opened a panel instead of
    /// printing hands its card to `convPanelFollow`; one that started a turn
    /// leaves what follows to the thread.
    async function convPanelWatch(ctl, id, before) {
      const started = Date.now();
      const panel = () => (ctl.mem.panels || []).find((p) => p.id === id);
      const set = (patch) => {
        ctl.mem.panels = (ctl.mem.panels || []).map((p) => (p.id === id ? { ...p, ...patch } : p));
        if (ctl.stopped) return;
        if (ctl.data) convPaint(ctl);
        convComposerSync(ctl);
      };
      const turned = () => ((ctl.data && ctl.data.turns) || []).some((t) => (t.startedAt || 0) >= started);
      let last = before;
      for (;;) {
        const p = panel();
        if (!p || !p.live || ctl.stopped || turned() || Date.now() - started > PANEL_WATCH_MS) break;
        ctl.watching = true;
        const now = await convScreen(ctl, last, true);
        ctl.watching = false;
        const opened = now && !now.prompt && Array.isArray(now.panel) && now.panel.length ? now.panel : null;
        if (opened) {
          const card = panel();
          if (!card || !card.live || card.lines.length) break;
          set({ screen: true, lines: opened });
          return void convPanelFollow(ctl);
        }
        await new Promise((done) => setTimeout(done, !now || now.early ? CONV_TICK_MS : SCREEN_GAP_MS));
        const cur = panel();
        if (!now || !cur || !cur.live) continue;
        last = now;
        const lines = panelLines(before.lines, now.lines);
        // Closed on the terminal: the card keeps what it read.
        if (!lines.length && cur.lines.length) break;
        if (lines.join("\n") !== cur.lines.join("\n")) set({ lines });
      }
      if (panel() && panel().live) set({ live: false });
    }

    /// Leave the open panel, as Esc does on the terminal: its card keeps the text.
    async function convPanelClose(ctl) {
      const open = openPanel(ctl.mem.panels);
      if (!open) return;
      try {
        await invoke("conversation_key", { sessionId: ctl.src.sessionId, key: "esc" });
      } catch (e) {
        flashToast(refusal(e).text || String(e));
        return;
      }
      ctl.mem.panels = ctl.mem.panels.map((p) => (p.id === open.id ? { ...p, live: false } : p));
      if (ctl.data) convPaint(ctl);
      convComposerSync(ctl);
      refreshSessions();
    }

    function convPanelCloseBtn(ctl) {
      const close = keeperEl("button", "act-btn small", "Close");
      close.type = "button";
      close.title = "Press Esc in the session: the panel closes there, and its text stays here";
      close.onclick = () => busyButton(close, () => convPanelClose(ctl));
      return close;
    }

    /// The bar over the field while a panel is up: the way back to the
    /// session, wherever the thread is scrolled. Rebuilt only when the panel
    /// changes, so a moving one never takes the button from under a tap.
    function convPanelBarPaint(ctl) {
      const open = openPanel(ctl.mem.panels);
      const id = open ? open.id : "";
      if (ctl.panelBar.dataset.panel === id) return;
      ctl.panelBar.dataset.panel = id;
      ctl.panelBar.classList.toggle("hidden", !open);
      if (!open) return ctl.panelBar.replaceChildren();
      ctl.panelBar.replaceChildren(keeperEl("span", "conv-panel-cmd", open.text === PANEL_NAMELESS ? "A panel" : open.text), keeperEl("span", "conv-panel-note", "is open on the terminal"), convPanelCloseBtn(ctl));
    }

    /// A panel's card: the command, where its text comes from, the text, and
    /// Close while the terminal holds a panel that says Esc leaves it.
    function convPanelEl(ctl, p) {
      const v = panelView(p);
      const el = keeperEl("section", `conv-panel${p.live ? " live" : ""}`);
      el.dataset.panel = p.id;
      const head = keeperEl("div", "conv-panel-head");
      head.append(keeperEl("span", "conv-panel-cmd", p.text), keeperEl("span", "conv-panel-note", v.note));
      if (v.closable) {
        const close = convPanelCloseBtn(ctl);
        head.appendChild(close);
      }
      el.appendChild(head);
      if (v.text) el.appendChild(keeperEl("pre", "conv-panel-text", v.text));
      return el;
    }

    function convCaps(ctl) {
      const sess = ctl.src.session ? ctl.src.session() : null;
      return agentCaps(sess && sess.agent, ctl.reportedCaps);
    }

    /// Stop: the agent's own interrupt key, as in its terminal. Where a second
    /// press does harm (`stopGuardMs`), Stop stays disabled for that long.
    async function convInterrupt(ctl) {
      const caps = convCaps(ctl);
      if (!caps.stopKey) return;
      ctl.stopLockUntil = Date.now() + (caps.stopGuardMs || 0);
      try {
        await invoke("conversation_key", { sessionId: ctl.src.sessionId, key: caps.stopKey });
        refreshSessions();
      } catch (e) {
        ctl.stopLockUntil = 0;
        flashToast(refusal(e).text || `Could not stop it: ${e}`);
      }
    }

    /// The keys that switch the agent's mode from the field: its console's
    /// chord while the mode chip is offered, "" otherwise.
    function convModeChord(ctl) {
      const mode = convCaps(ctl).mode;
      return mode && ctl.canCycle ? mode.chord || "" : "";
    }

    /// Switch the agent's mode the way its console does: a key (Claude Code's
    /// Shift+Tab, OMP's Alt+Shift+P) or a command (Hermes' /yolo).
    async function convCycleMode(ctl) {
      const mode = convCaps(ctl).mode;
      if (!mode) return;
      try {
        const sent = mode.command
          ? await invoke("conversation_send", { sessionId: ctl.src.sessionId, text: `/${mode.command}`, when: "auto" })
          : await invoke("conversation_key", { sessionId: ctl.src.sessionId, key: mode.key });
        const outcome = (sent && sent.outcome) || "";
        if (outcome === "queued" || outcome === "started") await refreshQueuedPrompts({ repaint: false });
        // The agent redraws its footer; then the chip says where it landed.
        await new Promise((done) => setTimeout(done, MODE_SETTLE_MS));
        const was = ctl.modeName;
        await convPollScreen(ctl);
        if (ctl.stopped) return;
        flashToast(modeNotice({ mode, was, now: ctl.modeName, outcome }));
        convLiveTick(ctl, Date.now());
      } catch (e) {
        flashToast(refusal(e).text || `Could not change the mode: ${e}`);
      }
    }

    /// The mode chip: a menu of the agent's modes, switched from here. A machine
    /// that lists none (an older clash) cycles instead.
    function convModeClick(ctl) {
      const rows = modeRows(convCaps(ctl).mode, convModeName(ctl));
      if (!rows.length) return busyButton(ctl.stripEls.mode, () => convCycleMode(ctl));
      if (ctl.pal && ctl.pal.kind === "mode") return convPaletteSet(ctl, null);
      if (!touchKeyboard()) ctl.ta.focus();
      convPaletteSet(ctl, { kind: "mode", items: rows, active: Math.max(0, rows.findIndex((r) => r.current)) });
    }

    /// The mode the session is in: the screen's word, else the one its
    /// transcript last recorded.
    const convModeName = (ctl) => ctl.modeName || (ctl.data && ctl.data.mode) || "";

    /// Switch to the picked mode. A command toggles it, so it is sent only when
    /// the screen names another mode and no toggle already waits: sent blind, it
    /// could turn on the mode being left.
    async function convModeSend(ctl, row) {
      const mode = convCaps(ctl).mode;
      if (!mode || row.current) return;
      try {
        if (mode.command) {
          const screen = await invoke("conversation_screen", { sessionId: ctl.src.sessionId });
          if (ctl.stopped) return;
          const seen = String((screen && screen.mode) || "").slice(0, 40);
          if (!seen) return flashToast("The session's screen does not show its mode: nothing was changed");
          ctl.modeName = seen;
          convLiveTick(ctl, Date.now());
          if (queuedFor(ctl.src.sessionId).some((q) => String(q).trim() === `/${mode.command}`)) return flashToast("A mode change is already waiting for this session");
          if (seen === row.value) return flashToast(modePicked(mode, row.value, seen));
          return await convCycleMode(ctl);
        }
        const now = await invoke("conversation_mode", { sessionId: ctl.src.sessionId, mode: row.value });
        if (ctl.stopped) return;
        ctl.modeName = String(now || "").slice(0, 40);
        flashToast(modePicked(mode, row.value, ctl.modeName));
        convLiveTick(ctl, Date.now());
      } catch (e) {
        flashToast(refusal(e).text || `Could not change the mode: ${e}`);
      }
    }

    /// The model chip: a menu of the agent's models, switched from here.
    async function convModelClick(ctl) {
      const sw = convCaps(ctl).modelSwitch;
      if (!sw) return;
      if (ctl.pal && ctl.pal.kind === "model") return convPaletteSet(ctl, null);
      // A phone keeps its keyboard down: the rows are tapped there.
      if (!touchKeyboard()) ctl.ta.focus();
      convPaletteSet(ctl, { kind: "model", loading: true, items: [], active: 0 });
      let rows = [];
      try {
        rows = modelRows(await invoke("conversation_models", { sessionId: ctl.src.sessionId }), ctl.data && ctl.data.model);
      } catch (e) {
        dlog(`conversation models failed: ${e}`);
      }
      if (!ctl.pal || ctl.pal.kind !== "model") return;
      if (!rows.length) {
        convPaletteSet(ctl, null);
        return flashToast(`No model list for this agent: type /${sw.command} and its name`);
      }
      convModelPalette(ctl, rows, "");
      if (ctl.palFilter && !touchKeyboard()) ctl.palFilter.focus();
    }

    /// The model menu: its rows by provider (`modelGroups`), narrowed to
    /// `query`, the current one first picked.
    function convModelPalette(ctl, all, query) {
      const view = modelGroups(all, "", query);
      const items = view.groups.flatMap((g) => g.models.map((m) => ({ ...m, name: m.label, groupLabel: g.label })));
      convPaletteSet(ctl, { kind: "model", all, query, filtered: view.catalog || all.length > 8, items, active: Math.max(0, items.findIndex((r) => r.current)) });
    }

    /// The model menu's filter field: kept across repaints, so typing never
    /// loses it; ↑↓ Enter and Esc work from it as from the composer.
    function convModelFilter(ctl) {
      if (ctl.palFilter) return ctl.palFilter;
      const f = Object.assign(document.createElement("input"), { type: "search", spellcheck: false });
      f.className = "conv-pal-filter";
      f.onblur = (e) => {
        if (e.relatedTarget !== ctl.ta) convPaletteSet(ctl, null);
      };
      f.oninput = () => ctl.pal && ctl.pal.kind === "model" && convModelPalette(ctl, ctl.pal.all, f.value);
      f.onkeydown = (e) => {
        const pal = ctl.pal;
        if (!pal) return;
        if (e.key === "ArrowDown" || e.key === "ArrowUp") {
          e.preventDefault();
          pal.active = paletteMove(pal.active, pal.items.length, e.key === "ArrowDown" ? 1 : -1);
          convPaletteMark(ctl);
        } else if (e.key === "Enter") {
          e.preventDefault();
          convPaletteAccept(ctl, pal.active);
        } else if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          convPaletteSet(ctl, null);
          ctl.ta.focus();
        }
      };
      return (ctl.palFilter = f);
    }

    /// Send a switch from a chip: the console's own command, which stays out
    /// of the thread (`withoutSilent`) — the chip and its toast tell it.
    async function convChipSend(ctl, text) {
      if (ctl.mem) ctl.mem.silent = silentAdd(ctl.mem.silent, text);
      return invoke("conversation_send", { sessionId: ctl.src.sessionId, text, when: "auto" });
    }

    /// Send the agent's model command with `row`'s model.
    async function convModelSend(ctl, row) {
      const sw = convCaps(ctl).modelSwitch;
      const text = modelCommand(sw, row.value);
      if (!text) return flashToast(`${row.name} cannot be named in a command`);
      try {
        const r = await convChipSend(ctl, text);
        const outcome = r ? r.outcome : "";
        if (outcome === "queued" || outcome === "started") await refreshQueuedPrompts({ repaint: false });
        flashToast(modelNotice(outcome, row.name));
        convLoad(ctl, true);
        refreshSessions();
      } catch (e) {
        flashToast(refusal(e).text || `Could not switch the model: ${e}`);
      }
    }

    /// The chips a narrow composer folds into "…", as menu rows: those shown
    /// and usable now.
    function convMoreRows(ctl) {
      const els = ctl.stripEls;
      const usable = (b) => !b.classList.contains("hidden") && !b.disabled;
      const rows = [];
      if (usable(els.model) && els.model.classList.contains("switch")) rows.push({ id: "model", name: "Model", detail: els.modelName.textContent });
      if (usable(els.effort)) rows.push({ id: "effort", name: "Effort", detail: els.effortName.textContent.replace(/^Effort:?\s*/, "") });
      return rows;
    }

    /// "…": the folded chips as a menu, each row doing what its chip does.
    function convMoreClick(ctl) {
      if (ctl.pal && ctl.pal.kind === "more") return convPaletteSet(ctl, null);
      const rows = convMoreRows(ctl);
      if (!rows.length) return;
      const label = convCaps(ctl).label || "";
      if (label) rows[0] = { ...rows[0], groupLabel: label };
      convPaletteSet(ctl, { kind: "more", items: rows, active: 0 });
    }

    /// The effort chip: a menu of the agent's levels, set from here.
    async function convEffortClick(ctl) {
      const sw = convCaps(ctl).effortSwitch;
      if (!sw) return;
      if (ctl.pal && ctl.pal.kind === "effort") return convPaletteSet(ctl, null);
      if (!touchKeyboard()) ctl.ta.focus();
      // Only the levels the session's model takes, where its CLI says them.
      const opened = { kind: "effort", loading: true, items: [], active: 0 };
      convPaletteSet(ctl, opened);
      let model = null;
      try {
        model = modelRows(await invoke("conversation_models", { sessionId: ctl.src.sessionId }), ctl.data && ctl.data.model).find((r) => r.current);
      } catch (e) {
        dlog(`conversation models failed: ${e}`);
      }
      if (ctl.pal !== opened) return;
      const rows = effortRows(sw, ctl.data && ctl.data.effort, model && model.efforts);
      if (!rows.length) {
        convPaletteSet(ctl, null);
        return flashToast(`${model.name} has no effort setting`);
      }
      convPaletteSet(ctl, { kind: "effort", items: rows, active: Math.max(0, rows.findIndex((r) => r.current)) });
    }

    /// Send the agent's effort command with `row`'s level.
    async function convEffortSend(ctl, row) {
      const text = effortCommand(convCaps(ctl).effortSwitch, row.value);
      if (!text) return;
      try {
        const r = await convChipSend(ctl, text);
        const outcome = r ? r.outcome : "";
        if (outcome === "queued" || outcome === "started") await refreshQueuedPrompts({ repaint: false });
        flashToast(effortNotice(outcome, row.name));
        convLoad(ctl, true);
        refreshSessions();
      } catch (e) {
        flashToast(refusal(e).text || `Could not set the effort: ${e}`);
      }
    }

    // ── Palette: slash commands and file mentions ───────────────────

    /// The session's slash commands, cached for a minute.
    async function convCommands(ctl) {
      const c = ctl.cmds || (ctl.cmds = { list: [], at: 0, loading: null });
      if (c.at && Date.now() - c.at < 60000) return c.list;
      if (!c.loading) {
        c.loading = invoke("conversation_commands", { sessionId: ctl.src.sessionId })
          .then((list) => {
            c.list = Array.isArray(list) ? list : [];
            c.at = Date.now();
          })
          .catch((e) => dlog(`conversation_commands failed: ${e}`))
          .finally(() => {
            c.loading = null;
          });
      }
      await c.loading;
      return c.list;
    }

    /// Open, move or close the palette for the token at the caret.
    async function convPaletteRefresh(ctl) {
      const tok = activeToken(ctl.ta.value, ctl.ta.selectionStart);
      const id = tok ? `${tok.kind}:${tok.from}` : "";
      if (!tok || !ctl.mode.canType || ctl.palHidden === id) {
        if (!tok) ctl.palHidden = "";
        return convPaletteSet(ctl, null);
      }
      const seq = (ctl.palSeq = (ctl.palSeq || 0) + 1);
      ctl.palEnter = null;
      const keep = ctl.pal && ctl.pal.kind === tok.kind && ctl.pal.token.query === tok.query ? ctl.pal.active : 0;
      if (tok.kind === "slash") {
        if (!ctl.cmds || !ctl.cmds.at) convPaletteSet(ctl, { kind: "slash", token: tok, items: [], active: 0, loading: true });
        ctl.palWaiting = true;
        const list = await convCommands(ctl);
        if (seq !== ctl.palSeq) return;
        const items = withSaveRow(rankCommands(list, tok.query), tok.query);
        return convPaletteSettle(ctl, items.length ? { kind: "slash", token: tok, items, active: Math.min(keep, items.length - 1) } : null);
      }
      const root = ctl.src.cwd && ctl.src.cwd();
      if (!root) return convPaletteSet(ctl, null);
      clearTimeout(ctl.palTimer);
      ctl.palWaiting = true;
      ctl.palTimer = setTimeout(async () => {
        try {
          const res = await invoke("explorer_find", { root, query: tok.query, limit: MENTION_LIMIT });
          if (seq !== ctl.palSeq) return;
          const items = ((res && res.matches) || []).map((m) => fileRow(m.rel));
          convPaletteSettle(ctl, items.length ? { kind: "mention", token: tok, items, active: Math.min(keep, items.length - 1) } : null);
        } catch (e) {
          dlog(`explorer_find failed: ${e}`);
          if (seq === ctl.palSeq) convPaletteSettle(ctl, null);
        }
      }, tok.query ? 90 : 0);
    }

    /// The list a word was waiting for is here. An Enter pressed meanwhile
    /// sends when nothing matches; otherwise the list opens to be picked from.
    function convPaletteSettle(ctl, pal) {
      const held = ctl.palEnter;
      ctl.palEnter = null;
      convPaletteSet(ctl, pal);
      if (!pal && held != null && held === ctl.ta.value) convSendClick(ctl, false);
    }

    /// Show `pal` (`{ kind, token, items, active }`) or hide the palette.
    function convPaletteSet(ctl, pal) {
      // Closing drops any search still on its way: its answer would reopen it.
      if (!pal) {
        ctl.palSeq = (ctl.palSeq || 0) + 1;
        clearTimeout(ctl.palTimer);
      }
      ctl.pal = pal;
      ctl.palWaiting = false;
      const box = ctl.palette;
      box.classList.toggle("hidden", !pal);
      if (!pal) {
        if (ctl.palFilter) ctl.palFilter.value = "";
        return box.replaceChildren();
      }
      if (pal.loading) return box.replaceChildren(keeperEl("div", "conv-pal-empty", { model: "Loading models…", effort: "Loading levels…" }[pal.kind] || "Loading commands…"));
      // A long model list gets its filter on top, the same node every repaint.
      const filter = pal.kind === "model" && pal.filtered ? convModelFilter(ctl) : null;
      if (filter) filter.placeholder = `Filter ${pal.all.length} models…`;
      let group = null;
      ctl.palRows = [];
      const rows = pal.items.flatMap((it, i) => {
        const grouped = pal.kind === "model" || pal.kind === "more";
        const head = grouped && it.groupLabel && it.groupLabel !== group ? keeperEl("div", "conv-pal-group", it.groupLabel) : null;
        if (grouped && it.groupLabel) group = it.groupLabel;
        const b = keeperEl("button", "conv-pal-row");
        b.type = "button";
        ctl.palRows.push(b);
        b.setAttribute("role", "option");
        if (it.save) {
          b.classList.add("save");
          b.append(keeperEl("span", "conv-pal-name", it.name), keeperEl("span", "conv-pal-detail", "Yours, from this menu in any session"));
        } else if (pal.kind === "slash") {
          b.appendChild(keeperEl("span", "conv-pal-name", `/${it.name}`));
          if (it.description) b.appendChild(keeperEl("span", "conv-pal-detail", it.description));
          if (it.source && it.source !== "builtin") b.appendChild(keeperEl("span", "conv-pal-source", it.source));
        } else if (pal.kind === "model" || pal.kind === "effort" || pal.kind === "mode" || pal.kind === "more") {
          b.appendChild(keeperEl("span", "conv-pal-name", it.name));
          b.appendChild(keeperEl("span", "conv-pal-detail", it.detail));
          if (it.current) b.appendChild(keeperEl("span", "conv-pal-source current", "current"));
        } else {
          b.appendChild(keeperEl("span", "conv-pal-name", it.name));
          if (it.dir) b.appendChild(keeperEl("span", "conv-pal-detail", it.dir));
        }
        // Keep the field's focus: a click on a row must not blur it first.
        b.onmousedown = (e) => e.preventDefault();
        b.onclick = () => convPaletteAccept(ctl, i);
        b.onmousemove = () => {
          if (pal.active !== i) {
            pal.active = i;
            convPaletteMark(ctl);
          }
        };
        // A row and its pencil side by side: a button holds no other button.
        if (it.source === "saved") {
          const pen = keeperEl("button", "icon-btn mini conv-pal-edit");
          pen.type = "button";
          pen.innerHTML = svgIcon("pencil", 12);
          pen.title = pen.ariaLabel = `Edit /${it.name}`;
          pen.onmousedown = (e) => e.preventDefault();
          pen.onclick = () => convPromptForm(ctl, pal, it);
          const line = keeperEl("div", "conv-pal-line");
          line.append(b, pen);
          return [line];
        }
        return head ? [head, b] : [b];
      });
      if (filter && !rows.length) rows.push(keeperEl("div", "conv-pal-empty", "No model matches"));
      // The filter stays in place, so typing in it keeps its focus.
      if (filter) {
        const list = ctl.palList || (ctl.palList = keeperEl("div", "conv-pal-list"));
        if (box.children[0] !== filter) box.replaceChildren(filter, list);
        list.replaceChildren(...rows);
      } else box.replaceChildren(...rows);
      convPaletteMark(ctl);
    }

    /// Light the active row and keep it in view.
    function convPaletteMark(ctl) {
      const pal = ctl.pal;
      if (!pal) return;
      ctl.palRows.forEach((row, i) => {
        row.classList.toggle("active", i === pal.active);
        row.setAttribute("aria-selected", i === pal.active ? "true" : "false");
        if (i === pal.active) row.scrollIntoView({ block: "nearest" });
      });
    }

    /// Type the picked command or file in place of the token.
    function convPaletteAccept(ctl, index) {
      const pal = ctl.pal;
      const it = pal && pal.items[index];
      if (!it) return;
      if (pal.kind === "model") {
        convPaletteSet(ctl, null);
        return convModelSend(ctl, it);
      }
      if (pal.kind === "effort") {
        convPaletteSet(ctl, null);
        return convEffortSend(ctl, it);
      }
      if (pal.kind === "mode") {
        convPaletteSet(ctl, null);
        return busyButton(ctl.stripEls.mode, () => convModeSend(ctl, it));
      }
      if (pal.kind === "more") {
        convPaletteSet(ctl, null);
        if (it.id === "model") return convModelClick(ctl);
        return convEffortClick(ctl);
      }
      if (it.save) return convPromptForm(ctl, pal, null);
      const insert = it.text || (pal.kind === "slash" ? `/${it.name}` : atMention(it.rel));
      const r = applyCompletion(ctl.ta.value, pal.token, insert);
      convPaletteSet(ctl, null);
      convSetText(ctl, r.text, r.caret);
    }

    /// The palette as a form: a new saved prompt, or `it` to edit or delete.
    /// A new one starts from what the message already says after the `/`.
    function convPromptForm(ctl, pal, it) {
      // The slash token goes: what is typed next is not a query.
      convPaletteSet(ctl, null);
      const said = ctl.ta.value.slice(pal.token.to).trim();
      const form = keeperEl("form", "conv-prompt-form");
      const name = Object.assign(document.createElement("input"), { type: "text", placeholder: "Name, typed as /name", spellcheck: false, value: it ? it.name : "" });
      name.setAttribute("aria-label", "Name");
      name.autocapitalize = "off";
      const text = Object.assign(document.createElement("textarea"), { rows: 5, placeholder: "What it types into the message", value: it ? it.text : said });
      text.setAttribute("aria-label", "Prompt");
      const error = keeperEl("div", "conv-prompt-error hidden");
      const foot = keeperEl("div", "conv-prompt-foot");
      const close = () => {
        ctl.palette.classList.add("hidden");
        ctl.palette.replaceChildren();
        ctl.ta.focus();
      };
      const act = (label, cls, run) => {
        const b = keeperEl("button", `act-btn small${cls}`, label);
        b.type = "button";
        b.onclick = () => run(b);
        return b;
      };
      const send = (b, prompt, done) =>
        busyButton(b, async () => {
          try {
            await invoke("edit_saved_prompt", { sessionId: ctl.src.sessionId, was: it ? it.name : "", prompt });
          } catch (e) {
            error.textContent = String(e);
            error.classList.remove("hidden");
            return;
          }
          ctl.cmds = null;
          // The `/` that opened the menu is not part of the message.
          if (ctl.ta.value.slice(0, pal.token.to).trim().startsWith("/")) convSetText(ctl, ctl.ta.value.slice(pal.token.to).trimStart(), 0);
          close();
          flashToast(done);
        });
      const save = act("Save", " primary", (b) => send(b, { name: name.value, text: text.value }, "Prompt saved: type / to use it"));
      if (it) {
        let armed = false;
        foot.append(
          act("Delete", " danger", (b) => {
            if (armed) return send(b, null, `/${it.name} deleted`);
            armed = true;
            b.textContent = "Delete it for good?";
          })
        );
      }
      foot.append(keeperEl("span", "spacer"), act("Cancel", "", close), save);
      form.onsubmit = (e) => {
        e.preventDefault();
        save.onclick();
      };
      form.onkeydown = (e) => {
        e.stopPropagation();
        if (e.key === "Escape") close();
        else if (e.key === "Enter" && e.metaKey) save.onclick();
      };
      form.append(name, text, error, foot);
      ctl.palette.replaceChildren(form);
      ctl.palette.classList.remove("hidden");
      name.focus();
    }

    /// A pasted image's bytes as an object URL for its chip; "" for anything else.
    function convThumb(file) {
      const url = typeof URL !== "undefined" && URL.createObjectURL;
      return url && /^image\//.test((file && file.type) || "") ? URL.createObjectURL(file) : "";
    }

    function convRevoke(thumb) {
      if (String(thumb).startsWith("blob:") && typeof URL !== "undefined" && URL.revokeObjectURL) URL.revokeObjectURL(thumb);
    }

    /// Dropped or pasted files: attached to the message as chips above the
    /// field. Their paths go in ahead of the text when it is sent.
    async function convAttachFiles(ctl, dt) {
      const files = [...((dt && dt.files) || [])];
      // A send waits for it: the message would go without the file.
      ctl.attaching = (ctl.attaching || 0) + 1;
      try {
        const paths = await droppedPaths(dt);
        convAttach(ctl, paths, paths.length === files.length ? files.map(convThumb) : []);
      } catch (e) {
        uiAlert(`Could not add the file: ${e}`);
      } finally {
        ctl.attaching -= 1;
      }
    }

    /// Attach `paths` (`thumbs[i]`: an object URL of path i's image, when the
    /// page has its bytes).
    function convAttach(ctl, paths, thumbs) {
      if (!paths.length || !ctl.mode.canType) return;
      const r = attachmentsAdd(ctl.mem.attachments, paths.map((p, i) => attachmentOf(p, thumbs[i])));
      for (const t of thumbs) if (!r.list.some((a) => a.thumb === t)) convRevoke(t);
      ctl.mem.attachments = r.list;
      if (r.dropped) flashToast(`${ATTACH_MAX} files at most in one message: ${r.dropped} left out`);
      convAttachPaint(ctl);
      convComposerSync(ctl);
      ctl.ta.focus();
    }

    /// An attached image the page has only the path of: its picture, from the host.
    async function convLoadThumb(ctl, a) {
      a.thumbTried = true;
      try {
        const url = await imageUrl(a.path);
        if (url && ctl.mem.attachments.includes(a)) {
          a.thumb = url;
          convAttachPaint(ctl);
        }
      } catch (e) {
        dlog(`attachment preview failed: ${e}`);
      }
    }

    /// Take attached file `index` off the message.
    function convDetach(ctl, index) {
      const [gone] = ctl.mem.attachments.splice(index, 1);
      if (gone) convRevoke(gone.thumb);
      convAttachPaint(ctl);
      convComposerSync(ctl);
    }

    /// Take off the files whose message went in; one attached meanwhile stays.
    function convDetachSent(ctl, sent) {
      for (const a of sent) convRevoke(a.thumb);
      ctl.mem.attachments = ctl.mem.attachments.filter((a) => !sent.includes(a));
      convAttachPaint(ctl);
    }

    /// The attached files as chips: an image's thumbnail or the file's icon,
    /// its name, and ✕ to take it off.
    function convAttachPaint(ctl) {
      const list = ctl.mem.attachments;
      for (const a of list) if (a.image && !a.thumb && !a.thumbTried) convLoadThumb(ctl, a);
      ctl.attachEl.classList.toggle("hidden", !list.length);
      ctl.attachEl.replaceChildren(
        ...list.map((a, i) => {
          const chip = keeperEl("div", `conv-att${a.thumb ? " thumb" : ""}`);
          chip.title = a.path;
          if (a.thumb) {
            const img = document.createElement("img");
            img.src = a.thumb;
            img.alt = "";
            const pictures = list.filter((x) => x.thumb);
            const view = () => showPictures(pictures.map((x) => ({ alt: x.name, load: async () => x.thumb })), pictures.indexOf(a));
            const open = keeperEl("button", "conv-att-open");
            open.type = "button";
            open.title = `${a.path}\nClick to open in the viewer`;
            open.setAttribute("aria-label", `Open ${a.name} in the viewer`);
            open.onclick = view;
            open.oncontextmenu = (ev) => {
              ev.preventDefault();
              ev.stopPropagation();
              pictureMenu(ev, { load: async () => a.thumb, view });
            };
            open.appendChild(img);
            chip.appendChild(open);
          } else {
            const icon = keeperEl("span", "conv-att-icon");
            icon.innerHTML = svgIcon(a.image ? "file-image" : "file", 16);
            chip.appendChild(icon);
          }
          chip.appendChild(keeperEl("span", "conv-att-name", a.name));
          const x = keeperEl("button", "conv-att-remove");
          x.type = "button";
          x.innerHTML = svgIcon("x", 12);
          x.setAttribute("aria-label", `Remove ${a.name}`);
          x.onmousedown = (e) => e.preventDefault();
          x.onclick = () => convDetach(ctl, i);
          chip.appendChild(x);
          return chip;
        }),
      );
    }

    // ── The question card ───────────────────────────────────────────

    /// Read the screen: its panel goes to the thread, and with `asks` its
    /// question to the card, repainted when it changed.
    async function convPollScreen(ctl, asks = true) {
      if (ctl.screenBusy) return;
      ctl.screenBusy = true;
      ctl.screenAt = Date.now();
      try {
        const screen = await invoke("conversation_screen", { sessionId: ctl.src.sessionId });
        if (ctl.stopped) return;
        if (screen && screen.mode) ctl.modeName = String(screen.mode).slice(0, 40);
        // While the screen is followed, this read may be older than the last one.
        if (!ctl.standalone && !ctl.following && !ctl.watching) convPanelsSync(ctl, screen);
        if (!ctl.standalone) convDraftSync(ctl, screen);
        if (asks) convQuestionSync(ctl, screen);
      } catch (e) {
        // The screen could not be read this second; the card stays as it was.
      } finally {
        ctl.screenBusy = false;
      }
    }

    /// The bar over the field for what the terminal's input box holds unsent:
    /// a draft typed there, or messages the agent gave back when stopped.
    function convDraftSync(ctl, screen) {
      const before = ctl.draft.shown;
      ctl.draft = terminalDraft(ctl.draft.read, screen);
      const text = ctl.draft.shown;
      if (text === before) return;
      ctl.draftBar.classList.toggle("hidden", !text);
      if (!text) return ctl.draftBar.replaceChildren();
      const words = keeperEl("span", "conv-draft-text", text);
      words.title = text;
      const send = keeperEl("button", "act-btn small", "Send");
      send.type = "button";
      send.title = "Press Enter in the terminal: it goes as it is there";
      send.onclick = () =>
        busyButton(send, async () => {
          try {
            await invoke("conversation_key", { sessionId: ctl.src.sessionId, key: "enter" });
            convDraftSync(ctl, null);
          } catch (e) {
            flashToast(refusal(e).text || String(e));
          }
        });
      const parts = [keeperEl("span", "conv-panel-note", "In the terminal, not sent"), words, send];
      if (ctl.src.openSession) {
        const edit = keeperEl("button", "act-btn small", "Edit");
        edit.type = "button";
        edit.title = "Open the terminal, where it is typed";
        edit.onclick = ctl.src.openSession;
        parts.push(edit);
      }
      ctl.draftBar.replaceChildren(...parts);
    }

    /// The question a read of the screen holds, as the card shows it.
    function convQuestionSync(ctl, screen) {
      const view = questionView(screen);
      const key = view ? view.key : "-";
      const answering = ctl.answered && Date.now() - ctl.answered.at < ANSWER_SETTLE_MS;
      if (answering && view && view.key === ctl.answered.key) return;
      if (key === ctl.questionKey) return;
      ctl.question = view;
      ctl.questionKey = key;
      // The composer's state follows the card: a question found on a
      // session that reads as working blocks sending like any other.
      if (!ctl.standalone) convComposerSync(ctl);
      convQuestionPaint(ctl);
    }

    /// The card above the strip: the question and one button per choice, never
    /// answered for you. When the options cannot be read it says so and offers the
    /// terminal.
    function convQuestionPaint(ctl) {
      const box = ctl.questionEl;
      const asking = ctl.mode.state === "question";
      box.classList.toggle("hidden", !asking);
      if (!asking) return box.replaceChildren();
      const q = ctl.question;
      const head = keeperEl("div", "conv-question-head");
      head.appendChild(keeperEl("span", "conv-ask-k", "Asking you"));
      head.appendChild(keeperEl("span", "conv-question-text", q && q.question ? q.question : q ? (q.choices.length ? "Choose an option" : "Check your answers") : "A question is waiting on screen."));
      const parts = [head];
      // A repaint rebuilds the typed option's field: its focus is given back.
      const at = document.activeElement;
      const typing = !!at && box.contains(at) && String(at.className || "").includes("conv-choice-input");
      if (q) {
        // A step with no question of its own (a dialog's review) shows what
        // it is about instead.
        if (!q.question && q.about) parts.push(keeperEl("div", "conv-question-about", q.about));
        const row = keeperEl("div", "conv-choices");
        for (const c of q.choices) row.appendChild(c.typed ? convTypedChoice(ctl, q, c) : convChoice(ctl, c));
        parts.push(row);
        const acts = keeperEl("div", "conv-question-acts");
        const act = (label, cls, op) => {
          const b = keeperEl("button", cls, label);
          b.type = "button";
          b.onclick = () => busyButton(b, () => convDialog(ctl, op));
          acts.appendChild(b);
        };
        if (q.steps) act("‹ Back", "act-btn small", { kind: "back" });
        if (q.action) act(q.action, "act-btn small primary", { kind: "submit" });
        else if (q.steps) act("Next ›", "act-btn small", { kind: "next" });
        if (acts.children.length) parts.push(acts);
        ctl.questionHintEl = keeperEl("div", "conv-question-hint", questionHint(q, { inField: !!ctl.inField }));
        parts.push(ctl.questionHintEl);
      } else if (ctl.answered && Date.now() - ctl.answered.at < ANSWER_SETTLE_MS) {
        parts.push(keeperEl("div", "conv-question-hint", "Answer sent…"));
      } else {
        const row = keeperEl("div", "conv-choices");
        if (ctl.src.openSession) {
          const open = keeperEl("button", "act-btn small", ctl.src.openLabel || "Open session");
          open.type = "button";
          open.onclick = ctl.src.openSession;
          row.appendChild(open);
        }
        parts.push(keeperEl("div", "conv-question-hint", "Its options could not be read from the screen. Answer in the session's terminal."), row);
      }
      box.replaceChildren(...parts);
      if (typing && ctl.typedEl) ctl.typedEl.focus();
    }

    /// The tick of a checkbox option; an option that is simply picked has none.
    function convChoiceBox(row, c) {
      if (c.checked !== null) row.appendChild(keeperEl("span", "conv-choice-box", c.checked ? "✓" : ""));
    }

    /// One option of the card: its key, its label over its description, and
    /// its tick when the question takes several.
    function convChoice(ctl, c) {
      const b = keeperEl("button", `conv-choice${c.checked ? " on" : ""}`);
      b.type = "button";
      if (c.checked !== null) b.setAttribute("aria-pressed", String(c.checked));
      b.appendChild(keeperEl("kbd", "conv-choice-key", c.key));
      const body = keeperEl("span", "conv-choice-body");
      body.appendChild(keeperEl("span", "conv-choice-label", c.label));
      if (c.detail) body.appendChild(keeperEl("span", "conv-choice-detail", c.detail));
      b.appendChild(body);
      convChoiceBox(b, c);
      b.onclick = () => busyButton(b, () => convAnswer(ctl, c.key));
      return b;
    }

    /// The option that takes an answer of your own: a field in its place. What
    /// is typed is kept on the controller, so a repaint loses nothing.
    function convTypedChoice(ctl, q, c) {
      const row = keeperEl("div", `conv-choice typed${c.checked ? " on" : ""}`);
      row.appendChild(keeperEl("kbd", "conv-choice-key", c.key));
      const input = keeperEl("input", "conv-choice-input");
      input.type = "text";
      input.placeholder = `${c.label}…`;
      input.maxLength = 2000;
      input.value = ctl.typedDraft || c.detail || "";
      const send = keeperEl("button", "act-btn small", q.multi ? "Add" : "Answer");
      send.type = "button";
      send.disabled = !input.value.trim();
      const go = () => {
        if (input.value.trim()) busyButton(send, () => convDialog(ctl, { kind: "type", key: c.key, text: input.value }));
      };
      input.oninput = () => {
        ctl.typedDraft = input.value;
        send.disabled = !input.value.trim();
      };
      input.onkeydown = (e) => {
        if (e.key !== "Enter" || composingKey(e)) return;
        e.preventDefault();
        e.stopPropagation();
        go();
      };
      send.onclick = go;
      ctl.typedEl = input;
      row.appendChild(input);
      row.appendChild(send);
      convChoiceBox(row, c);
      return row;
    }

    /// Answer the question with a numbered key: an option picked, or a
    /// checkbox ticked.
    function convAnswer(ctl, key) {
      const asked = ctl.question;
      return convDialogSend(ctl, "conversation_key", { key }, !!asked && asked.multi);
    }

    /// Act on the dialog beyond a numbered key: a typed answer (`type`), a
    /// checkbox list's confirmation (`submit`), its questions (`back`, `next`).
    async function convDialog(ctl, op) {
      const asked = ctl.question;
      const stays = op.kind !== "submit" && (op.kind !== "type" || (!!asked && asked.multi));
      const sent = await convDialogSend(ctl, "conversation_dialog", { op }, stays);
      if (sent && op.kind === "type") ctl.typedDraft = "";
    }

    /// Send one action on the dialog the card shows, then read the screen
    /// again. An action that ends the question (`stays` false) clears the card
    /// before it goes out, so a second tap finds nothing to answer (a parallel
    /// tool call shows its own dialog next, which the card has not shown), and
    /// the screen read that still shows the old question is ignored for a few
    /// seconds. One that leaves the dialog up keeps the card until that read.
    async function convDialogSend(ctl, command, args, stays) {
      const asked = ctl.question;
      if (!asked) return false;
      // Repainting removes the button that was clicked, and its focus with it.
      const held = !stays && ctl.questionEl.contains(document.activeElement);
      if (!stays) {
        ctl.question = null;
        ctl.questionKey = "";
        ctl.answered = { key: asked.key, at: Date.now() };
        convQuestionPaint(ctl);
      }
      try {
        await invoke(command, { sessionId: ctl.src.sessionId, ...args, shown: asked.shown });
        // The card gave the keyboard up on its own; give it back to the field.
        if (held && ctl.ta) ctl.ta.focus();
        refreshSessions();
        await new Promise((done) => setTimeout(done, DIALOG_SETTLE_MS));
        if (!ctl.stopped) await convPollScreen(ctl);
        return true;
      } catch (e) {
        ctl.answered = null;
        const r = refusal(e);
        flashToast(r.text || (r.code === "screen-changed" ? "The screen changed: read it again." : `Could not answer: ${e}`));
        convPollScreen(ctl);
        return false;
      }
    }

    /// A session's question card away from its conversation (the inbox, a
    /// keeper's page): the same card and answers, read from its screen every
    /// CONV_POLL_MS while the card is on the page and the window shows, and
    /// shown only while a question is read. `src`: `{ sessionId, openSession,
    /// openLabel }`. The caller places `el` and calls `stop` when done with it.
    function mountQuestion(src) {
      const ctl = { src, question: null, questionKey: "", standalone: true, stopped: false };
      ctl.mode = { get state() { return ctl.question ? "question" : ""; } };
      ctl.questionEl = keeperEl("div", "conv-question conv-question-alone hidden");
      const tick = () => {
        if (!ctl.stopped && ctl.questionEl.isConnected && !document.hidden) convPollScreen(ctl);
      };
      const timer = setInterval(tick, CONV_POLL_MS);
      setTimeout(tick, 0);
      return {
        el: ctl.questionEl,
        stop() {
          ctl.stopped = true;
          clearInterval(timer);
        },
      };
    }

    // ── The thread's end: pending, working and queued ───────────────

    /// What you sent that sits in the agent's own queue.
    function convWaiting(ctl) {
      return waitingView(ctl.data && ctl.data.waiting, ctl.mem && ctl.mem.silent, ctl.src.live());
    }

    function convSettlePending(ctl, now) {
      const busy = isWorkingStatus(ctl.src.session ? ctl.src.session() : null);
      ctl.mem.pending = reconcilePending(ctl.mem.pending, ctl.data ? ctl.data.turns : [], now, { waiting: convWaiting(ctl), busy });
    }

    /// What the agent has yet to read, prompts sent and not yet in the
    /// transcript, then the queued ones, each
    /// rebuilt only when it changed (the live line is its own node, so a click on
    /// Cancel is never swallowed by a repaint).
    function convTailPaint(ctl) {
      if (!ctl.mem) return;
      convHeadSync(ctl);
      const queued = queuedView(queuedFor(ctl.src.sessionId));
      const until = limitHold(ctl.src.session());
      const waiting = convWaiting(ctl);
      const sig = JSON.stringify([waiting, ctl.mem.pending.map((p) => [p.id, p.late]), queued, until]);
      if (sig === ctl.tailSig) return;
      ctl.tailSig = sig;
      const tailKeys = [...waiting.map((w) => `w:${w.at}`), ...ctl.mem.pending.map((p) => `p:${p.id}`), ...queued.map((q) => `q:${q.text}`)];
      const fresh = new Set(newKeys(ctl.tailSeen, tailKeys));
      ctl.tailSeen = new Set(tailKeys);
      const bubble = (cls, text, note, key) => {
        const el = keeperEl("div", `conv-prompt ${cls}`);
        if (fresh.has(key)) convEnter(el);
        el.appendChild(keeperEl("div", "conv-prompt-text", text));
        el.appendChild(keeperEl("div", "conv-prompt-note", note));
        return el;
      };
      const waits = waiting.map((w) => bubble("pending", w.text, "Sent: the agent reads it at its next step", `w:${w.at}`));
      ctl.tailPending.replaceChildren(...waits, ...ctl.mem.pending.map((p) => bubble("pending", p.text, p.late ? "Sent: not in the transcript yet" : "Sending…", `p:${p.id}`)));
      const cards = queued.map((q) => {
        const el = bubble("queued", q.text, until ? `Queued: goes in at ${clockWords(until)}, once the usage limit resets` : "Queued: goes in when the session is next idle", `q:${q.text}`);
        const cancel = keeperEl("button", "act-btn small conv-cancel", "Cancel");
        cancel.type = "button";
        cancel.onclick = () =>
          busyButton(cancel, async () => {
            try {
              await invoke("cancel_queued_prompt", { sessionId: ctl.src.sessionId, index: q.index });
            } catch (e) {
              // A delivery can land between the paint and the click.
              flashToast(String(e));
            }
            await refreshQueuedPrompts({ repaint: false });
            convTailPaint(ctl);
          });
        el.appendChild(cancel);
        return el;
      });
      // Nothing waits for the reset yet: offer to go on by itself then.
      if (until && !queued.length) cards.push(convLimitCard(ctl, until));
      ctl.tailQueued.replaceChildren(...cards);
      if (ctl.follow) {
        ctl.programmatic = true;
        ctl.main.scrollTop = ctl.main.scrollHeight;
        requestAnimationFrame(() => {
          ctl.programmatic = false;
        });
      }
    }

    /// A session stopped on its usage limit: until when, and *Continue when it
    /// resets*.
    function convLimitCard(ctl, until) {
      const el = keeperEl("div", "conv-limit");
      const icon = keeperEl("span", "conv-limit-icon");
      icon.innerHTML = svgIcon("clock", 15);
      const words = keeperEl("div", "conv-limit-words");
      words.append(keeperEl("strong", "", `Stopped on its usage limit until ${clockWords(ctl.src.session().limit.resetsAt)}`), keeperEl("span", "", ctl.src.session().limit.message));
      const go = keeperEl("button", "act-btn small primary", "Continue when it resets");
      go.type = "button";
      go.title = `Sends “continue where you left off” at ${clockWords(until)}`;
      go.onclick = () =>
        busyButton(go, async () => {
          try {
            await invoke("resume_after_limit", { sessionId: ctl.src.sessionId });
          } catch (e) {
            flashToast(String(e));
          }
          await refreshQueuedPrompts({ repaint: false });
          convTailPaint(ctl);
        });
      el.append(icon, words, go);
      return el;
    }

    /// The session's plan under the live line, while a task is left; whether
    /// it shows.
    function convPlanPaint(ctl) {
      const view = ctl.mem ? planView(ctl.data && ctl.data.plan, ctl.planOpen) : null;
      const sig = JSON.stringify(view);
      if (sig === ctl.planSig) return !!view;
      ctl.planSig = sig;
      ctl.planEl.classList.toggle("hidden", !view);
      if (!view) {
        ctl.planEl.replaceChildren();
        return false;
      }
      const head = keeperEl("div", "conv-plan-head");
      head.append(keeperEl("span", "conv-fact-k", "Tasks"), keeperEl("span", "conv-plan-count", view.count));
      if (view.folds) {
        const all = keeperEl("button", "act-btn small", view.open ? "Hide done" : "Show done");
        all.type = "button";
        all.onclick = () => {
          ctl.planOpen = !ctl.planOpen;
          convPlanPaint(ctl);
        };
        head.appendChild(all);
      }
      ctl.planEl.replaceChildren(head, convTasksEl(view.rows));
      return true;
    }

    /// The strip and the live line, once a second: nodes updated in place.
    function convLiveTick(ctl, now) {
      if (!ctl.stripEls) return;
      const sess = ctl.src.session();
      const last = ctl.data && ctl.data.turns.length ? ctl.data.turns[ctl.data.turns.length - 1] : null;
      const queued = queuedFor(ctl.src.sessionId).length;
      const caps = convCaps(ctl);
      const v = stripView({ session: sess, mode: ctl.mode, agentName: sess ? caps.label : "", model: (ctl.data && (ctl.data.modelName || ctl.data.model)) || "", last, queued, now });
      const els = ctl.stripEls;
      const glyph = agentGlyph(caps);
      convGlyphSet(els.agentMark, glyph);
      const moreName = `${caps.label ? `${caps.label}: ` : ""}model and effort`;
      els.more.setAttribute("aria-label", moreName);
      els.more.title = moreName;
      els.agentName.textContent = v.agent;
      els.agent.title = v.agent;
      els.agent.classList.toggle("hidden", !v.agent);
      const sw = caps.modelSwitch || null;
      els.modelName.textContent = v.model || (sw ? "Model" : "");
      els.model.classList.toggle("hidden", !v.model && !sw);
      els.model.classList.toggle("switch", !!sw);
      els.model.disabled = !sw || !ctl.mode.canSend;
      els.model.title = sw ? "Switch the model" : "";
      const effort = caps.effortSwitch || null;
      els.effort.classList.toggle("hidden", !effort);
      if (effort) {
        els.effortName.textContent = effortLabel(ctl.data && ctl.data.effort);
        els.effort.disabled = !ctl.mode.canSend;
        els.effort.title = `Set the reasoning effort (/${effort.command})`;
      }
      els.dot.className = `conv-dot ${v.tone}${v.text ? "" : " hidden"}`;
      els.text.textContent = v.text;
      els.text.classList.toggle("hidden", !v.text);
      if (els.queued.dataset.n !== String(v.queued)) {
        els.queued.dataset.n = String(v.queued);
        els.queued.innerHTML = svgIcon("clock", 11);
        els.queued.append(keeperEl("span", "", String(v.queued)), keeperEl("span", "conv-chip-word", " queued"));
        els.queued.title = `${v.queued} queued: sent when it is next idle`;
      }
      els.queued.classList.toggle("hidden", !v.queued);
      ctl.compose.dataset.tone = composeTone(v.tone);
      if (ctl.tone !== v.tone) {
        ctl.tone = v.tone;
        ctl.modeAsked = false;
        convComposerSync(ctl);
      }
      const cycles = !!caps.mode && !caps.blocked && ctl.mode.canSend && (v.tone === "working" || v.tone === "waiting");
      const modeName = caps.mode && !caps.blocked ? convModeName(ctl) : "";
      els.mode.classList.toggle("hidden", !cycles && !modeName);
      els.mode.disabled = !cycles;
      els.modeName.textContent = modeLabel(caps.mode, modeName);
      els.mode.title = (caps.mode && caps.mode.title) || "";
      els.mode.setAttribute("aria-label", modeName ? `Mode: ${els.modeName.textContent}` : "Mode");
      ctl.canCycle = cycles;
      els.more.classList.toggle("hidden", !convMoreRows(ctl).length);
      if (cycles) {
        // Read when the chip appears, each time the session changes state,
        // and again while the screen has not named one (it may not be drawn).
        if (!ctl.modeAsked || (!ctl.modeName && now - (ctl.screenAt || 0) >= PANEL_POLL_MS)) {
          ctl.modeAsked = true;
          convPollScreen(ctl).then(() => !ctl.stopped && ctl.modeName && convLiveTick(ctl, Date.now()));
        }
      } else {
        ctl.modeAsked = false;
      }

      const lastView = ctl.views && ctl.views[ctl.views.length - 1];
      const line = liveLine(lastView, now) || (v.tone === "working" ? { text: "Working…", step: "" } : null);
      ctl.liveEl.classList.toggle("hidden", !line);
      if (line) {
        if (!ctl.liveText) {
          ctl.liveText = keeperEl("span", "conv-live-text");
          ctl.liveStep = keeperEl("span", "conv-live-step");
          ctl.liveEl.append(keeperEl("span", "keeper-run-spin"), ctl.liveText, ctl.liveStep);
        }
        ctl.liveText.textContent = line.text;
        ctl.liveStep.textContent = line.step;
      }
    }

    /// The Subagents tab: every subagent as a card, the one picked read in full
    /// beside them with the conversation's own reader.
    function buildSubagentsView(el, s, key, pick) {
      if (el._convStop) el._convStop();
      el.className = "view-wrap conv-host";
      el.replaceChildren();
      const view = { cards: [], sig: "", pick, detail: null, timer: null };
      const root = keeperEl("div", "subs");
      const head = keeperEl("div", "conv-head");
      const top = keeperEl("div", "conv-head-top");
      top.appendChild(keeperEl("span", "conv-kind", "Subagents"));
      const title = keeperEl("h2", "conv-title", displayName(s));
      top.appendChild(title);
      view.count = keeperEl("span", "conv-hits");
      top.appendChild(view.count);
      head.appendChild(top);
      root.appendChild(head);
      const body = keeperEl("div", "subs-body");
      view.list = keeperEl("div", "subs-list");
      view.list.innerHTML = loaderMarkup("Reading the subagents…", { rows: 3 });
      view.pane = keeperEl("div", "subs-detail");
      body.append(view.list, view.pane);
      root.appendChild(body);
      el.appendChild(root);

      const select = (id) => {
        if (view.detail && view.pick === id) return;
        view.pick = id;
        if (view.detail) view.detail.stop();
        const card = view.cards.find((c) => c.id === id);
        if (!card) return;
        view.detail = mountConversation(view.pane, {
          tools: "always",
          tabKey: key,
          project: s.project,
          sessionId: s.id,
          agentId: id,
          title: card.title,
          kind: [card.type || "Subagent", card.model].filter(Boolean).join(" · "),
          live: () => (view.cards.find((c) => c.id === id) || {}).state === "working",
        });
        paintList();
      };
      const paintList = () => {
        const counts = subagentCounts(view.cards);
        view.count.textContent = counts.line;
        view.list.replaceChildren();
        if (!view.cards.length) {
          view.list.appendChild(keeperEl("p", "hint conv-empty", "No subagents: they appear when this session hands work to an agent (the Task / Agent tool)."));
          view.pane.replaceChildren();
          return;
        }
        for (const c of view.cards) {
          const b = keeperEl("button", `sub-card ${c.state}${c.id === view.pick ? " on" : ""}`);
          b.type = "button";
          const row = keeperEl("span", "sub-card-top");
          row.appendChild(keeperEl("span", `keeper-run-badge ${c.state}`, `${c.glyph} ${c.label}`));
          if (c.type) row.appendChild(keeperEl("span", "sub-card-chip", c.type));
          if (c.model) row.appendChild(keeperEl("span", "sub-card-chip", c.model));
          row.appendChild(keeperEl("span", "spacer"));
          row.appendChild(keeperEl("span", "conv-turn-when", c.when));
          b.appendChild(row);
          b.appendChild(keeperEl("span", "sub-card-title", c.title));
          if (c.line) b.appendChild(keeperEl("span", "sub-card-line", c.line));
          const facts = [c.tools ? `${c.tools} tool call${c.tools === 1 ? "" : "s"}` : "", c.files ? `${c.files} file${c.files === 1 ? "" : "s"} changed` : "", c.took ? `took ${c.took}` : ""].filter(Boolean);
          if (facts.length) b.appendChild(keeperEl("span", "sub-card-facts", facts.join(" · ")));
          b.title = c.task;
          b.onclick = () => select(c.id);
          view.list.appendChild(b);
        }
      };
      const load = async () => {
        if (view.loading) return;
        view.loading = true;
        try {
          const cards = subagentList(await invoke("get_subagent_cards", { project: s.project, sessionId: s.id }));
          const sig = JSON.stringify(cards.map((c) => ({ ...c, when: "" })));
          // A card at work counts its time: repainted though nothing else moved.
          if (sig === view.sig && !cards.some((c) => c.state === "working")) return;
          const same = sig === view.sig;
          view.sig = sig;
          view.cards = cards;
          paintList();
          if (same) return;
          if (!view.detail && cards.length) select(cards.some((c) => c.id === view.pick) ? view.pick : cards[0].id);
        } catch (e) {
          if (!view.cards.length) view.list.replaceChildren(keeperEl("p", "hint conv-empty", `Could not read them: ${e}`));
        } finally {
          view.loading = false;
        }
      };
      view.timer = setInterval(() => {
        if (!tabOpen(key)) return el._convStop();
        if (el.isConnected && !document.hidden) load();
      }, CONV_POLL_MS);
      el._convStop = () => {
        clearInterval(view.timer);
        if (view.detail) view.detail.stop();
      };
      load();
    }

    return { mountConversation, buildSubagentsView, mountQuestion };
  }

  root.ConvView = { create, HOST };
})(typeof window !== "undefined" ? window : globalThis);
