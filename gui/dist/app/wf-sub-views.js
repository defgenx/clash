async function renderWfSubView(body, root, item, ts) {
  const { project, slug } = item;
  // The plan is the one doc with versions, so it gets two readers of its own:
  // the live document, and its history.
  if (ts.subView === "plan") return renderWfPlanView(body, root, item, ts);
  if (ts.subView === "revisions") return renderWfRevisionsView(body, root, item, ts);
  if (ts.subView === "waves") return renderWfWavesView(body, root, item, ts);
  if (ts.subView === "prs") return renderWfPrsView(body, root, item, ts);
  if (ts.subView === "decisions") return renderWfDecisionsView(body, root, item, ts);
  if (ts.subView === "explainPlan") return renderWfExplainView(body, root, item, ts, "plan");
  if (ts.subView === "explainDiff") return renderWfExplainView(body, root, item, ts, "diff");
  if (ts.subView === "drift") return renderWfExplainView(body, root, item, ts, "drift");
  if (ts.subView === "review" || ts.subView === "agentReview" || ts.subView === "handoff") {
    const doc =
      ts.subView === "review"
        ? "review.md"
        : ts.subView === "handoff"
          ? "handoff.md"
          : "agent-review.md";
    body.innerHTML = loaderMarkup(`Reading ${doc}…`);
    let text = "";
    try {
      text = await invoke("get_workflow_doc", { project, slug, doc });
    } catch (e) {
      body.innerHTML = `<p class='hint'>failed: ${escapeHtml(e)}</p>`;
      return;
    }
    body.innerHTML = "";
    // What this document is and who writes it. The two review tabs are the
    // reason: their names alone left "which of these is which" to be inferred
    // from the contents.
    const caption = document.createElement("p");
    caption.className = "wf-doc-caption dim";
    caption.textContent =
      ts.subView === "review"
        ? "Your change requests, one section per round — written when you press ✎ Request changes, and the first thing the next agent round reads. clash appends; agents only read."
        : ts.subView === "handoff"
          ? "The workflow agent's note from the end of its last phase — what it did, what it is unsure about, what it checked, and the step it suggests next. Rewritten every phase; clash only reads it."
          : "What the agent review rounds found: verdict, findings and what each round published. Appended by the reviewer, never edited by clash — code findings also arrive as comments on the Diff tab.";
    body.appendChild(caption);

    const tools = document.createElement("div");
    tools.className = "wf-doc-tools";
    const edit = document.createElement("button");
    edit.className = "icon-btn wide";
    edit.innerHTML = `${svgIcon("pencil", 12)}<span>Edit ${doc}</span>`;
    edit.onclick = (ev) =>
      openScratchInEditor(
        { path: `${item.path}/${doc}`, title: `${slug} ${doc}` },
        ev.clientX,
        ev.clientY
      );
    tools.appendChild(edit);
    body.appendChild(tools);
    const md = document.createElement("div");
    md.className = "wf-md";
    if (text.trim()) {
      // review.md is your notes; the hand-off and the reviews are the agents'.
      renderMarkdown(md, text, { agent: ts.subView !== "review" });
      if (ts.subView === "agentReview") wfDecorateConfidence(md);
      // Structure documents carry mermaid diagrams; other docs may too.
      renderMermaidIn(md);
    } else
      md.innerHTML = `<p class="hint">${
        ts.subView === "review"
          ? "no review notes yet — they accumulate when you request changes"
          : ts.subView === "handoff"
            ? "no hand-off yet — the workflow agent writes one at the end of each phase"
            : "no agent reviews yet — each round appends its findings here"
      }</p>`;

    // Rounds accumulate top-down, so a long report opens on round 1 — the one
    // the user has already read. Jump chips per section + land on the latest.
    if (ts.subView === "agentReview" && text.trim()) {
      const heads = [...md.querySelectorAll("h2")];
      if (heads.length > 1) {
        const nav = document.createElement("div");
        nav.className = "wf-round-nav";
        heads.forEach((h) => {
          const chip = document.createElement("button");
          const m = /^Review (\d+)/.exec(h.textContent || "");
          chip.textContent = m ? `Round ${m[1]}` : wfShort(h.textContent, 24);
          chip.onclick = () => h.scrollIntoView({ block: "start" });
          nav.appendChild(chip);
        });
        body.appendChild(nav);
      }
      if (heads.length)
        requestAnimationFrame(() => heads[heads.length - 1].scrollIntoView({ block: "start" }));
    }
    body.appendChild(md);
    return;
  }

  // Timeline: one newest-first feed joining the change rounds (with the note
  // that caused each — the "why" the flat history list never showed), the
  // agent review rounds (verdict + published), the snapshots and the item's
  // creation. Merge/ordering is the pure timelineModel (wf-timeline.js).
  if (ts.subView === "history") {
    body.innerHTML = "<p class='hint'>loading timeline…</p>";
    let data = null;
    try {
      data = await invoke("get_workflow_timeline", { project, slug });
    } catch (e) {
      body.innerHTML = `<p class='hint'>failed: ${escapeHtml(e)}</p>`;
      return;
    }
    body.innerHTML = "";
    const events = timelineModel({
      iterations: data.iterations,
      reviews: data.reviews,
      history: data.history,
      planSnapshots: data.planSnapshots,
      hasPlanPhase: wfHasPlanPhase(item),
      createdAt: item.meta.createdAt || 0,
      mode: item.meta.mode || "full",
    });
    if (events.length <= 1) {
      body.innerHTML =
        "<p class='hint'>nothing here yet — each Request-changes and each agent review round adds a card (the diff, the plan and the note of every round stay reachable here)</p>";
      return;
    }
    const feed = document.createElement("div");
    feed.className = "wf-timeline";
    const current = item.meta.iteration || 1;
    const drill = (links, label, subView, iteration, title) => {
      const a = document.createElement("span");
      a.className = "wf-history-link";
      a.textContent = label;
      if (title) a.title = title;
      a.onclick = () => {
        ts.subView = subView;
        ts.iteration = iteration;
        buildWorkflowView(root, project, slug);
      };
      links.appendChild(a);
    };
    // A plan link opens the Plan tab at the revision that iteration ended
    // with. The mapping is resolved on click, not now: revisions are recorded
    // continuously, so the answer changes while this card is on screen, and
    // rendering it into every link would go stale.
    const planDrill = (links, label, iteration, compare, title) => {
      const a = document.createElement("span");
      a.className = "wf-history-link";
      a.textContent = label;
      if (title) a.title = title;
      a.onclick = async () => {
        let n = null;
        try {
          const versions = await invoke("list_workflow_plan_versions", { project, slug });
          n = planVersionForIteration(versions, iteration);
        } catch (e) {
          console.error("list_workflow_plan_versions failed:", e);
        }
        // Nothing recorded for that iteration: land on the live plan rather
        // than on an empty comparison.
        ts.subView = n == null ? "plan" : "revisions";
        ts.iteration = null;
        ts.planVersion = compare ? null : n;
        ts.planCompare = compare && n != null;
        ts.planBase = compare ? n : null;
        buildWorkflowView(root, project, slug);
      };
      links.appendChild(a);
    };
    for (const ev of events) {
      const card = document.createElement("div");
      card.className = `wf-tl-card ${ev.kind}`;
      const head = document.createElement("div");
      head.className = "wf-tl-head";
      card.appendChild(head);

      if (ev.kind === "change-round") {
        head.innerHTML =
          `<span class="wf-tl-dot">✎</span>` +
          `<span class="wf-tl-title">Change round — iteration ${ev.iteration}</span>` +
          `<span class="dim">${
            ev.iteration === current ? "current" : `superseded by it.${ev.iteration + 1}`
          }</span>` +
          `<span class="spacer"></span>` +
          `<span class="wf-tl-date">${escapeHtml(ev.date)}</span>`;
        if (ev.note.trim()) {
          const note = document.createElement("div");
          note.className = "wf-md wf-tl-note";
          renderMarkdown(note, ev.note);
          card.appendChild(note);
        } else {
          card.appendChild(
            Object.assign(document.createElement("p"), {
              className: "hint",
              textContent: "no note recorded for this round",
            })
          );
        }
        if (ev.annotations.length) {
          card.appendChild(
            Object.assign(document.createElement("div"), {
              className: "wf-tl-annotations dim",
              textContent: `💬 ${ev.annotations.length} annotation${
                ev.annotations.length > 1 ? "s" : ""
              } sent with this round`,
            })
          );
        }
        const links = document.createElement("div");
        links.className = "wf-tl-links";
        // Both plan links land on the Plan tab, selected at this version —
        // one reader for the plan, versions and all, instead of two
        // look-alike drill-downs that could drift apart.
        if (ev.hasPlanDiff)
          planDrill(
            links,
            "plan diff →",
            ev.iteration,
            true,
            "What this round changed in the plan"
          );
        if (ev.hasPlanSnapshot)
          planDrill(
            links,
            `plan @ it.${ev.iteration} →`,
            ev.iteration,
            false,
            "The full plan text as it stood at this iteration"
          );
        if (ev.hasCodeDiff)
          drill(links, "code diff →", "diff", ev.iteration, "The diff as reviewed at this iteration");
        if (links.childNodes.length) card.appendChild(links);
      } else if (ev.kind === "agent-review") {
        const what = [ev.target, ev.depth].filter(Boolean).join(" · ");
        head.innerHTML =
          `<span class="wf-tl-dot">⌕</span>` +
          `<span class="wf-tl-title">Agent review — round ${ev.round}${
            what ? ` · ${escapeHtml(what)}` : ""
          }</span>` +
          `<span class="spacer"></span>` +
          `<span class="wf-tl-date">${escapeHtml(ev.date)}</span>`;
        if (ev.verdict) {
          card.appendChild(
            Object.assign(document.createElement("div"), {
              className: "wf-tl-verdict",
              textContent: ev.verdict,
            })
          );
        }
        card.appendChild(
          Object.assign(document.createElement("div"), {
            className: "wf-tl-published dim",
            textContent: ev.published.length
              ? `Published: ${ev.published.join(" · ")}`
              : "Nothing published — findings are local to this item",
          })
        );
        const links = document.createElement("div");
        links.className = "wf-tl-links";
        const a = document.createElement("span");
        a.className = "wf-history-link";
        a.textContent = "open report →";
        a.onclick = () => {
          ts.subView = "agentReview";
          buildWorkflowView(root, project, slug);
        };
        links.appendChild(a);
        card.appendChild(links);
      } else {
        const when = ev.stamp ? new Date(ev.stamp).toLocaleString() : "";
        head.innerHTML =
          `<span class="wf-tl-dot">＋</span>` +
          `<span class="wf-tl-title">Item created — ${escapeHtml(ev.mode || "full")} mode</span>` +
          `<span class="spacer"></span>` +
          `<span class="wf-tl-date">${escapeHtml(when)}</span>`;
      }
      feed.appendChild(card);
    }
    body.appendChild(feed);
    return;
  }

  // Per-item settings: the knobs that differ item by item (global ones live
  // in the sidebar SETTINGS panel), plus the item's facts in one place.
  if (ts.subView === "settings") {
    body.innerHTML = "";
    const wrap = document.createElement("div");
    wrap.className = "wf-settings";

    // One patch command serves every knob on this tab. It deliberately does
    // NOT rebuild the view: nothing here is derived from the values being
    // edited (the session-name hint shows both cases), and a rebuild lands
    // after `change` has already moved focus to the next field — which would
    // then be torn out from under the caret. `committed` is what a failed save
    // reverts to; the `item.meta` this tab was built from goes stale the
    // moment any other knob saves.
    const committed = {
      title: item.meta.title || "",
      base: item.meta.base || "",
      description: item.meta.description || "",
      bareSessionNames: !!item.meta.bareSessionNames,
      interactionDefault: ["interactive", "autonomous"].includes(item.meta.interactionDefault)
        ? item.meta.interactionDefault
        : "",
      prSkill: item.meta.prSkill || "",
      ticket: item.meta.ticket || "",
      agentSetting: item.meta.agentSetting || "",
      workInPlace: !!item.meta.workInPlace,
      prStacking: item.meta.prStacking || "",
      team: item.meta.team || "",
      drive: item.meta.drive || "",
      after: item.meta.after || [],
    };
    const save = async (patch, revert) => {
      try {
        const meta = await invoke("set_workflow_item_settings", { project, slug, ...patch });
        wfSelfWriteAt = Date.now();
        // The backend normalizes some values (title whitespace, an `origin/`
        // prefix on the base); commit what it stored.
        for (const k of Object.keys(patch)) if (k in meta) patch[k] = meta[k];
        Object.assign(committed, patch);
        await refreshWorkflows();
      } catch (e) {
        if (revert) revert();
        uiAlert(`Save failed: ${e}`);
      }
    };

    // The Settings modal's own rows: a label over its explanation, the control
    // beside it (or under it, for a wide one).
    const setGroup = (title, note) => {
      const set = keeperEl("div", "settings-set");
      set.appendChild(keeperEl("div", "settings-group", title));
      if (note) set.appendChild(keeperEl("p", "settings-note", note));
      const card = keeperEl("div", "settings-card");
      set.appendChild(card);
      wrap.appendChild(set);
      return card;
    };
    const setRow = (label, hint, control, { wide = false, check = false } = {}) => {
      const row = document.createElement("label");
      row.className = check ? "setting-check" : `setting-row${wide ? "" : " inline"}`;
      // The hint is a cell: an override note goes under its text.
      const cell = keeperEl("span", "setting-hint");
      cell.appendChild(keeperEl("span", "", hint));
      row.append(keeperEl("span", "setting-label", label), cell, control);
      return row;
    };
    const pick = (choices, value) => {
      const sel = document.createElement("select");
      for (const [v, l] of choices) sel.appendChild(new Option(l, v));
      sel.value = value;
      return sel;
    };
    const textField = (value, placeholder) => {
      const input = document.createElement("input");
      input.type = "text";
      input.spellcheck = false;
      input.autocomplete = "off";
      input.placeholder = placeholder;
      input.value = value;
      return input;
    };
    const agentName = (id) => (id === "ask" ? "ask at every step" : agentLabel(id));

    // What this item changes, said first: the page is mostly defaults.
    const head = keeperEl("div", "wf-settings-head");
    head.appendChild(keeperEl("div", "wf-settings-head-title", "This item's settings"));
    const summary = keeperEl("p", "wf-settings-summary");
    head.appendChild(summary);
    wrap.appendChild(head);
    const paintSummary = () => {
      const changed = WfOutline.itemOverrides(committed);
      summary.replaceChildren(
        keeperEl(
          "span",
          "",
          changed.length
            ? "Set for this item only:"
            : "Nothing is set for this item only: it follows clash's settings. A change here applies to the rounds launched from now on."
        ),
        ...changed.map((label) => keeperEl("span", "wf-override-badge", label))
      );
    };
    const saved = (patch, revert) => save(patch, revert).then(paintSummary);

    const about = setGroup("About this item");
    const titleInput = textField(committed.title, "A name for this work");
    titleInput.classList.add("wf-settings-title");
    titleInput.onchange = () => {
      if (!titleInput.value.trim()) {
        titleInput.value = committed.title;
        return;
      }
      save({ title: titleInput.value }, () => (titleInput.value = committed.title)).then(() => {
        titleInput.value = committed.title;
        const tab = state.open.get(`view:workflow:${wfKey(project, slug)}`);
        if (tab) {
          tab.name = `⧉ ${committed.title}`;
          renderTabs();
          const h = tab.el.querySelector(".wf-head .wf-title");
          if (h) h.textContent = committed.title;
        }
      });
    };
    about.appendChild(
      setRow("Title", "Shown on its card, tab and header, and on the sessions launched from now on. Its folder keeps the name it was created with.", titleInput, { wide: true })
    );
    const desc = document.createElement("textarea");
    desc.className = "wf-settings-desc";
    desc.rows = 4;
    desc.spellcheck = false;
    desc.placeholder = "What is being built and why.";
    desc.value = committed.description;
    desc.onchange = () => save({ description: desc.value.trim() }, () => (desc.value = committed.description));
    about.appendChild(
      setRow("What it is for", "In your words. The planning agent reads this first; refine it any time before a plan round.", desc, { wide: true })
    );

    const agents = setGroup("Agents");
    const agentDefault = $("set-wf-agent").value || baseAgent();
    const agentSel = pick(
      [
        ["", `Follow the default (${agentName(agentDefault)})`],
        ["ask", "Ask at every step"],
        ...agentChoices().map((c) => [c.value, c.label]),
      ],
      committed.agentSetting
    );
    const agentRow = setRow("Agent", "The agent CLI this item's sessions run on. Asking pre-selects the one used last.", agentSel);
    const agentNote = wfOverrideNote(agentRow, {
      value: () => agentSel.value,
      fallback: agentName(agentDefault),
      from: "Workflows",
      open: "workflows.agent",
      reset: () => {
        agentSel.value = "";
        agentSel.onchange();
      },
    });
    agentSel.onchange = () =>
      saved({ agentSetting: agentSel.value }, () => (agentSel.value = committed.agentSetting)).then(agentNote.paint);
    agentRow.querySelector(".setting-hint").appendChild(agentNote.el);
    agents.appendChild(agentRow);

    const modeSel = pick(
      [
        ["", "Ask me when a round starts"],
        ["interactive", "Interactive"],
        ["autonomous", "Autonomous"],
      ],
      committed.interactionDefault
    );
    modeSel.onchange = () =>
      saved({ interactionDefault: modeSel.value }, () => (modeSel.value = committed.interactionDefault));
    agents.appendChild(
      setRow("How rounds run", "With you in the session, or on their own. The review composer starts on this, and one-click rounds use it as is.", modeSel)
    );

    // Implement rounds as a team (docs/teams.md → With the rest of clash).
    if (teamsOn() || committed.team) {
      const teamSel = pick(
        teamWorkflowChoices(teamPresetList().map((r) => r.preset), committed.team).map((c) => [c.value, c.label]),
        committed.team
      );
      const teamRow = setRow(
        "Implement rounds",
        teamsOn()
          ? "As one agent, or as a team led by the round's agent, each member a session on its role's agent. A team costs several times a solo round; plan and explain rounds always run solo."
          : "Teams are off (Settings › Teams), so rounds run solo whatever this says.",
        teamSel
      );
      agents.appendChild(teamRow);
      // The preset the item names was deleted (`item.teamMissing`; before the
      // backend says, the loaded preset list): say so, and offer the way out.
      const missing =
        item.teamMissing === true ||
        (item.teamMissing === undefined &&
          !!committed.team &&
          Array.isArray(state.teamPresets) &&
          !teamPresetList().some((r) => r.preset.id === committed.team));
      const gone = document.createElement("div");
      gone.className = "team-note warn wf-team-missing";
      const goneText = document.createElement("span");
      goneText.textContent = `The “${committed.team}” team preset no longer exists. Pick another preset above, or run implement rounds solo.`;
      const solo = document.createElement("button");
      solo.type = "button";
      solo.className = "act-btn small";
      solo.textContent = "Run solo";
      solo.title = "Implement rounds run as one agent, as on an item with no team";
      gone.append(goneText, solo);
      gone.classList.toggle("hidden", !missing);
      agents.appendChild(gone);
      const settle = () => {
        teamSel.value = committed.team;
        if (committed.team !== item.meta.team) gone.classList.add("hidden");
      };
      teamSel.onchange = () => saved({ team: teamSel.value }, () => (teamSel.value = committed.team)).then(settle);
      solo.onclick = () => busyButton(solo, () => saved({ team: "" }).then(settle));
    }

    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.checked = !committed.bareSessionNames;
    cb.onchange = () => saved({ bareSessionNames: !cb.checked }, () => (cb.checked = !committed.bareSessionNames));
    agents.appendChild(
      setRow(
        "Name sessions after the item",
        `On: “${wfSessionName({ ...item, meta: { ...item.meta, bareSessionNames: false } }, "implement")}”. Off: “implement”. For sessions launched from now on.`,
        cb,
        { check: true }
      )
    );

    // How far it moves without a click, and what it waits for.
    const pace = setGroup(
      "How it moves",
      "clash never approves code for you: an item on its own stops at code review."
    );
    const follows = DRIVES.find((d) => d.id === driveOf({ meta: {} }, state.wfAssist)).label.toLowerCase();
    const driveSel = pick([["", `Follow the default (${follows})`], ...DRIVES.map((d) => [d.id, d.label])], committed.drive);
    const driveHint = () => (DRIVES.find((d) => d.id === driveSel.value) || { hint: "What Settings → Workflows → Next-step assist says" }).hint;
    const driveRow = setRow("Drive", driveHint(), driveSel);
    driveSel.onchange = () =>
      saved({ drive: driveSel.value }, () => (driveSel.value = committed.drive)).then(() => {
        driveRow.querySelector(".setting-hint > span").textContent = driveHint();
      });
    pace.appendChild(driveRow);
    const others = afterChoices(item, state.workflows);
    const waits = keeperEl("div", "wf-after");
    if (!others.length) waits.appendChild(keeperEl("span", "hint", "No other open item to wait on."));
    for (const o of others) {
      const row = keeperEl("label", "wf-after-row");
      const box = document.createElement("input");
      box.type = "checkbox";
      box.checked = o.checked;
      box.onchange = () => {
        const next = box.checked ? [...committed.after, o.key] : committed.after.filter((k) => k !== o.key);
        saved({ after: next }, () => (box.checked = !box.checked));
      };
      row.append(box, keeperEl("span", "", o.label));
      waits.appendChild(row);
    }
    pace.appendChild(
      setRow(
        "Waits on",
        "It starts only once each ticked item is done. On its own, it then starts without a click.",
        waits,
        { wide: true }
      )
    );

    const prs = setGroup("Pull requests");
    const prDefault = $("set-wf-pr-skill").value.trim();
    const prInput = textField(committed.prSkill, prDefault || "none");
    const prRow = setRow("PR skill", "The skill this item's agents open pull requests with. “none” uses plain gh.", prInput, { wide: true });
    const prNote = wfOverrideNote(prRow, {
      value: () => prInput.value,
      fallback: prDefault,
      from: "Connections",
      open: "workflows.pr_skill",
      reset: () => {
        prInput.value = "";
        prInput.onchange();
      },
    });
    prInput.onchange = () =>
      saved({ prSkill: prInput.value.trim() }, () => (prInput.value = committed.prSkill)).then(prNote.paint);
    prRow.querySelector(".setting-hint").appendChild(prNote.el);
    prs.appendChild(prRow);

    const stackDefault = $("set-wf-pr-stacking").value === "on" ? "on" : "off";
    const stackSel = pick(
      [
        ["", `Follow the default (${stackDefault})`],
        ["on", "On: order the PRs into a stack"],
        ["off", "Off"],
      ],
      committed.prStacking
    );
    const stackRow = setRow(
      "PR stacking",
      "GitHub only. PRs that build on each other are ordered base to tip: chips show the layer, PR actions take the whole stack, and reviews read each layer against the one below.",
      stackSel
    );
    const stackNote = wfOverrideNote(stackRow, {
      value: () => stackSel.value,
      fallback: stackDefault,
      from: "Workflows",
      open: "workflows.pr_stacking",
      reset: () => {
        stackSel.value = "";
        stackSel.onchange();
      },
    });
    stackSel.onchange = () =>
      saved({ prStacking: stackSel.value }, () => (stackSel.value = committed.prStacking)).then(stackNote.paint);
    stackRow.querySelector(".setting-hint").appendChild(stackNote.el);
    prs.appendChild(stackRow);
    if (item.prStacking) {
      prs.appendChild(
        keeperEl(
          "div",
          "setting-status",
          item.prStack
            ? `Stack: ${itemPrs(item.meta, item.prStack, item.prNames)
                .filter((p) => p.stack)
                .map((p) => prChipLabel(p))
                .join(" → ")}`
            : item.prStackIssue
              ? `Stack unclear: ${item.prStackIssue}.`
              : "No stack: none of this item's PRs builds on another (branches are read on each PR refresh)."
        )
      );
    }

    const baseInput = textField(committed.base, "origin's default branch");
    baseInput.onchange = () =>
      saved({ base: baseInput.value.trim() }, () => (baseInput.value = committed.base)).then(
        () => (baseInput.value = committed.base)
      );
    prs.appendChild(
      setRow("Diff base", "The branch on origin this item's diff is taken against. Set it when the work targets another branch, like a release branch.", baseInput, { wide: true })
    );

    const sharing = setGroup("Sharing");
    const detected = detectTicketKey(item.meta.title, item.meta.branch, item.slug) || "";
    const jiraInput = textField(committed.ticket, detected || "PROJ-123");
    // Which tracker the key goes to is decided once, in Connections: the
    // item names a key, never a tracker, a token or who posts.
    const route = keeperEl("div", "wf-override");
    const paintRoute = () => {
      route.replaceChildren(keeperEl("span", "", ticketRouteNote(jiraInput.value, detected, connShare || {})));
      const open = keeperEl("button", "act-btn", "Trackers…");
      open.type = "button";
      open.title = "Sites, key prefixes and who posts: Settings › Connections › Tickets";
      open.onclick = () => openConnection(ticketTracker(jiraInput.value.trim() || detected, connShare || {}) || "jira");
      route.appendChild(open);
    };
    paintRoute();
    jiraInput.oninput = paintRoute;
    jiraInput.onchange = () =>
      save({ ticket: jiraInput.value.trim() }, () => (jiraInput.value = committed.ticket)).then(paintRoute);
    const ticketRow = setRow("Ticket", "Where ↗ Share posts. Remembered after a post; empty looks for a key in the title and the branch.", jiraInput, { wide: true });
    ticketRow.querySelector(".setting-hint").appendChild(route);
    sharing.appendChild(ticketRow);

    // Where the agents work. Once a worktree exists it is the item's checkout,
    // so the choice is only offered before that (the backend refuses it too).
    const workspace = setGroup("Workspace");
    const hasWorktree = !!(item.meta.worktree || "").trim();
    const wsCb = document.createElement("input");
    wsCb.type = "checkbox";
    wsCb.checked = committed.workInPlace;
    wsCb.disabled = hasWorktree;
    wsCb.onchange = () => saved({ workInPlace: wsCb.checked }, () => (wsCb.checked = committed.workInPlace));
    workspace.appendChild(
      setRow(
        "Work in the repository itself",
        hasWorktree
          ? "This item already works in its worktree, so this can no longer change."
          : "Never create a worktree. Off: planning reads the repository in place, and the first round that writes code creates a worktree and a branch.",
        wsCb,
        { check: true }
      )
    );
    const dl = document.createElement("dl");
    dl.className = "wf-settings-facts";
    const fact = (label, value) => {
      if (!value) return;
      const dt = document.createElement("dt");
      dt.textContent = label;
      const dd = document.createElement("dd");
      dd.textContent = value;
      dl.append(dt, dd);
    };
    fact("Mode", item.meta.mode || "full");
    fact("Repository", item.meta.repoPath);
    fact("Branch", item.meta.branch);
    fact("Worktree", item.meta.worktree);
    fact("Created", item.meta.createdAt ? new Date(item.meta.createdAt).toLocaleString() : "");
    workspace.appendChild(dl);

    paintSummary();
    body.appendChild(wrap);
    return;
  }

  // diff sub-view
  renderWfDiffView(body, root, item, ts);
}

// Collapse guards for big diffs: files above this many changed lines render
// collapsed; a whole diff above the total starts with every file collapsed.
const WF_FILE_COLLAPSE_LINES = 1500;
const WF_DIFF_COLLAPSE_TOTAL = 20000;

/// Diff sub-view: source/iteration switcher + per-file hunks with line
/// numbers. Sources are the item's own diff (live or a history iteration,
/// annotatable) and — multi-repo work — any linked PR's diff, fetched from
/// the forge and **view-only**: annotations anchor to the item's diff, never
/// to a repository clash has no checkout of.
/// Above a workspace item's diff: one row per repository it touches, each
/// worktree opening in the diff viewer (its changes since it left the base).
/// The diff below holds every repository, its files under the repository's
/// name, and takes comments like any item's.
function wfRepoStrip(item) {
  const body = document.createElement("div");
  body.className = "wf-repo-strip";
  const intro = document.createElement("p");
  intro.className = "hint";
  intro.textContent =
    "This item's code is in several repositories: below, every file is under its repository's name, and comments work as anywhere. Open one repository in the diff viewer:";
  body.appendChild(intro);
  const base = (item.meta.base || "").trim() || "origin/HEAD";
  for (const r of item.repos) {
    const row = document.createElement("div");
    row.className = "wf-repo-row";
    const name = document.createElement("strong");
    name.textContent = r.name;
    row.appendChild(name);
    const facts = document.createElement("span");
    facts.className = "hint";
    facts.textContent = r.worktrees.length
      ? ` ${r.worktrees.map((w) => w.branch).join(", ")}`
      : r.branches.length
        ? ` branch ${r.branches.join(", ")} (no worktree)`
        : " PRs only";
    row.appendChild(facts);
    for (const w of r.worktrees) {
      const b = document.createElement("button");
      b.textContent = r.worktrees.length > 1 ? `± ${w.branch}` : "± Open changes";
      b.title = `${w.path} — changes since it left ${base}`;
      b.onclick = () =>
        openDiffViewer({
          key: `view:changes:${w.path}@${base}`,
          title: `${r.name} · ${w.branch}`,
          dir: w.path,
          target: "merge-base",
          rev: base,
        });
      row.appendChild(b);
    }
    body.appendChild(row);
  }
  return body;
}

async function renderWfDiffView(body, root, item, ts) {
  const { project, slug } = item;
  const linkedPrs = itemPrs(item.meta, null, item.prNames).filter((p) => !p.primary);
  // A restored tab can point at a PR that has since been unlinked.
  if (ts.diffSource && !linkedPrs.some((p) => p.url === ts.diffSource)) ts.diffSource = null;
  const linkedView = !!ts.diffSource;
  body.innerHTML = "<p class='hint'>loading diff…</p>";
  let text = "";
  let anchored = [];
  try {
    if (linkedView) {
      text = await invoke("get_linked_pr_diff", { project, slug, url: ts.diffSource });
    } else {
      text = await invoke("get_workflow_diff", { project, slug, iteration: ts.iteration });
      anchored = await invoke("get_anchored_annotations", { project, slug, iteration: ts.iteration });
    }
  } catch (e) {
    body.innerHTML = `<p class='hint'>diff failed: ${escapeHtml(e)}</p>`;
    if (String(e).startsWith("worktree-missing:")) {
      const b = document.createElement("button");
      b.textContent = "Recreate the worktree…";
      b.onclick = () =>
        wfWorktreeRecovery(item, e, () => buildWorkflowView(root, project, slug)).catch((x) =>
          uiAlert(`${x}`)
        );
      body.appendChild(b);
    }
    return;
  }
  body.innerHTML = "";
  // A workspace item: the repositories in play, above their combined diff.
  if ((item.repos || []).length && !linkedView && ts.iteration == null) body.appendChild(wfRepoStrip(item));

  // Header controls: source/iteration switcher + unresolved count.
  const head = document.createElement("div");
  head.className = "wf-diff-head";
  const sel = document.createElement("select");
  const cur = document.createElement("option");
  cur.value = "";
  cur.textContent = `current (it.${item.meta.iteration || 1})`;
  sel.appendChild(cur);
  for (const it of [...item.historyIterations].reverse()) {
    const o = document.createElement("option");
    o.value = String(it);
    o.textContent = `iteration ${it}`;
    sel.appendChild(o);
  }
  for (const p of linkedPrs) {
    const o = document.createElement("option");
    o.value = `pr:${p.url}`;
    const state = prStateLabel(p);
    o.textContent = `PR ${prChipLabel(p)}${state ? ` · ${state}` : ""} (linked)`;
    sel.appendChild(o);
  }
  sel.value = linkedView ? `pr:${ts.diffSource}` : ts.iteration === null ? "" : String(ts.iteration);
  sel.onchange = () => {
    if (sel.value.startsWith("pr:")) {
      ts.diffSource = sel.value.slice(3);
    } else {
      ts.diffSource = null;
      ts.iteration = sel.value === "" ? null : parseInt(sel.value, 10);
    }
    buildWorkflowView(root, project, slug);
  };
  head.appendChild(sel);
  const openCount = anchored.filter((a) => a.annotation.status === "open").length;
  const count = document.createElement("span");
  count.className = "wf-diff-count";
  count.textContent = openCount > 0 ? `💬 ${openCount} unresolved` : "";
  head.appendChild(count);
  // Comment navigation: open comments scattered across a long diff were
  // effectively lost once written — these cycle through them (expanding
  // collapsed files on the way).
  if (openCount > 0) {
    const openIds = anchored
      .filter((a) => a.annotation.status === "open")
      .map((a) => a.annotation.id);
    let at = -1;
    const nav = (dir) => {
      at = (at + dir + openIds.length) % openIds.length;
      wfRevealAnnotation(body, openIds[at]);
    };
    const mk = (glyph, dir, tip) => {
      const b = document.createElement("button");
      b.className = "icon-btn";
      b.textContent = glyph;
      b.title = tip;
      b.onclick = () => nav(dir);
      head.appendChild(b);
    };
    mk("↑", -1, "Previous open comment");
    mk("↓", +1, "Next open comment");
  }
  body.appendChild(head);

  // Phase lock (review A2): the agent owns annotations.json while it works;
  // editing re-opens when the item returns to a review state. The backend
  // enforces the same rule — this banner just explains it. Linked-PR diffs
  // are always read-only: their repo has no local checkout, so a comment
  // could never become a fix round here.
  const locked = wfAnnotationsLocked(item) || linkedView;
  if (linkedView) {
    const banner = document.createElement("div");
    banner.className = "wf-lock-banner";
    banner.textContent =
      "linked PR — view only; comments belong on the item's own diff, or on the PR (⇄ Answer PR comments reads them)";
    body.appendChild(banner);
  } else if (locked) {
    const banner = document.createElement("div");
    banner.className = "wf-lock-banner";
    banner.textContent = "agent is working — comments are locked until it finishes";
    body.appendChild(banner);
  }

  const files = parseUnifiedDiff(text);
  if (!files.length) {
    body.appendChild(Object.assign(document.createElement("p"), {
      className: "hint",
      textContent: linkedView
        ? "the PR's diff is empty (or gh could not serve it)"
        : ts.iteration === null
          ? "no changes yet"
          : "empty snapshot",
    }));
    return;
  }
  const totalLines = files.reduce((n, f) => n + diffFileChangedLines(f), 0);
  const layout = document.createElement("div");
  layout.className = "wf-diff-layout" + (diffPrefs.nav ? "" : " dv-no-nav");
  layout.innerHTML = `<nav class="wf-diff-nav"><input class="dv-filter" type="search" placeholder="Filter files…" autocomplete="off" spellcheck="false" /><div class="dv-tree"></div></nav>`;
  const container = document.createElement("div");
  container.className = "wf-diff" + (locked ? " locked" : "") + (diffPrefs.wrap ? " dv-wrap" : "");
  layout.appendChild(container);
  body.appendChild(layout);
  wfDiffTools(head, layout, container, files);
  buildWorkflowDiff(container, files, anchored, {
    item,
    ts,
    root,
    locked,
    collapseAll: totalLines > WF_DIFF_COLLAPSE_TOTAL,
  });

  // Restore the scroll position a rebuild-after-mutation saved.
  if (ts.scrollTop) {
    body.scrollTop = ts.scrollTop;
    ts.scrollTop = 0;
  }
}

/// The workflow diff's navigator and view controls, shared with the diff
/// viewer (`renderDiffNav`, `diffPrefs`): filter, jump to a file, expand or
/// collapse every file, soft-wrap, hide the file list.
function wfDiffTools(head, layout, container, files) {
  const nav = { el: layout, files, navClosed: new Set(), query: "", active: null };
  const fileEl = (path) => [...container.querySelectorAll(".wf-file")].find((x) => x.dataset.file === path);
  const setOpen = (el, open) => {
    const bodyEl = el.querySelector(".wf-file-body");
    if (bodyEl.classList.contains("hidden") === open) el.querySelector(".wf-file-head").click();
  };
  nav.onPick = (path) => {
    const el = fileEl(path);
    if (!el) return;
    setOpen(el, true);
    el.scrollIntoView({ block: "start" });
  };
  const filter = layout.querySelector(".dv-filter");
  filter.addEventListener("input", () => {
    nav.query = filter.value.trim();
    renderDiffNav(nav);
    for (const el of container.querySelectorAll(".wf-file")) {
      el.classList.toggle("hidden", !DiffView.matchesQuery(el.dataset.file, nav.query));
    }
  });
  renderDiffNav(nav);
  const tool = (icon, title, fn, on) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "icon-btn mini" + (on ? " on" : "");
    b.innerHTML = svgIcon(icon, 13);
    b.title = title;
    b.onclick = () => fn(b);
    head.appendChild(b);
  };
  const spacer = document.createElement("span");
  spacer.className = "spacer";
  head.appendChild(spacer);
  tool("expand", "Expand all files", () => container.querySelectorAll(".wf-file").forEach((el) => setOpen(el, true)));
  tool("collapse", "Collapse all files", () => container.querySelectorAll(".wf-file").forEach((el) => setOpen(el, false)));
  tool("wrap", "Soft-wrap long lines", (b) => {
    diffPrefs.wrap = !diffPrefs.wrap;
    saveWorkspaces();
    b.classList.toggle("on", diffPrefs.wrap);
    container.classList.toggle("dv-wrap", diffPrefs.wrap);
  }, diffPrefs.wrap);
  tool("sidebar", "Show the file list", (b) => {
    diffPrefs.nav = !diffPrefs.nav;
    saveWorkspaces();
    b.classList.toggle("on", diffPrefs.nav);
    layout.classList.toggle("dv-no-nav", !diffPrefs.nav);
  }, diffPrefs.nav);
}

/// The agent owns annotations.json in these phases (review A2). Mirrors
/// `ensure_annotations_unlocked` — a review round writes its findings as
/// annotations, so the human's editor is locked while one runs.
function wfAnnotationsLocked(item) {
  return (
    item.meta.status === "changes-requested" ||
    item.meta.status === "implementing" ||
    item.meta.status === "reviewing"
  );
}

/// Build the diff DOM: .wf-file > head + hunks > numbered lines. One
/// delegated click listener on the container handles collapse (and, next
/// commit, comment composition/threads) — no per-line listeners, so large
/// diffs stay cheap.
function buildWorkflowDiff(container, files, anchored, opts) {
  container.innerHTML = "";
  opts._files = files;
  opts._anchored = anchored;
  container.onclick = (ev) => wfDiffClick(container, ev, opts);

  for (const f of files) {
    const path = diffFilePath(f);
    const changed = diffFileChangedLines(f);
    const fileAnns = anchored.filter((a) => a.currentFile === path);
    const openHere = fileAnns.filter((a) => a.annotation.status === "open").length;

    const fileEl = document.createElement("div");
    fileEl.className = "wf-file";
    fileEl.dataset.file = path;

    const collapsed = opts.collapseAll || changed > WF_FILE_COLLAPSE_LINES;
    const head = document.createElement("div");
    head.className = "wf-file-head";
    head.dataset.wfAct = "toggle-file";
    let adds = 0;
    let dels = 0;
    for (const h of f.hunks)
      for (const l of h.lines) {
        if (l.kind === "add") adds++;
        else if (l.kind === "del") dels++;
      }
    const status = DiffView.fileStatus(f);
    const blocks = DiffView.statBlocks(adds, dels)
      .map((b) => `<i class="dv-block ${b}"></i>`)
      .join("");
    head.innerHTML =
      `<span class="wf-file-caret">${collapsed ? "▸" : "▾"}</span>` +
      `<span class="dv-badge s-${status}" title="${status}">${DiffView.STATUS_LETTERS[status]}</span>` +
      `<span class="wf-file-path">${escapeHtml(path)}</span>` +
      (f.renamedFrom ? `<span class="dim">← ${escapeHtml(f.renamedFrom)}</span>` : "") +
      `<span class="wf-file-stats"><span class="add">+${adds}</span> <span class="del">−${dels}</span><span class="dv-blocks">${blocks}</span>` +
      (openHere ? ` · 💬${openHere}` : "") +
      (collapsed && changed > WF_FILE_COLLAPSE_LINES ? ` · big file (${changed} lines)` : "") +
      `</span>`;
    fileEl.appendChild(head);

    const bodyEl = document.createElement("div");
    bodyEl.className = "wf-file-body" + (collapsed ? " hidden" : "");
    if (!collapsed) wfFillFileBody(bodyEl, f, fileAnns, opts);
    else bodyEl.dataset.lazy = "1";
    fileEl.appendChild(bodyEl);
    container.appendChild(fileEl);
  }
  wfRenderOrphans(container, files, anchored, opts);
}

/// Fill a file's hunks (lazily for collapsed big files).
function wfFillFileBody(bodyEl, f, fileAnns, opts) {
  const frag = document.createDocumentFragment();
  const path = diffFilePath(f);
  for (const h of f.hunks) {
    const hunkEl = document.createElement("div");
    hunkEl.className = "wf-hunk";
    const hh = document.createElement("div");
    hh.className = "wf-hunk-head";
    hh.textContent = h.header;
    hunkEl.appendChild(hh);
    const marks = DiffView.hunkWordMarks(h.lines);
    for (const [k, l] of h.lines.entries()) {
      const side = l.kind === "del" ? "old" : "new";
      const lineNo = side === "old" ? l.oldNo : l.newNo;
      const row = document.createElement("div");
      row.className = `wf-line ${l.kind}`;
      row.dataset.file = path;
      row.dataset.side = side;
      row.dataset.line = String(lineNo ?? "");
      row.dataset.hunk = h.header;
      row.innerHTML =
        `<span class="wf-gut">${l.oldNo ?? ""}</span>` +
        `<span class="wf-gut">${l.newNo ?? ""}</span>` +
        `<span class="wf-plus" data-wf-act="compose" title="Comment on this line">+</span>` +
        `<span class="wf-text">${DiffView.markedHtml(l.text, marks.get(k))}</span>`;
      hunkEl.appendChild(row);
      // Threads anchored to this exact line render right under it.
      for (const a of fileAnns) {
        if (a.orphaned || a.currentLine !== lineNo) continue;
        if ((a.annotation.side === "old" ? "old" : "new") !== side) continue;
        hunkEl.appendChild(wfBuildThread(a, opts));
      }
    }
    frag.appendChild(hunkEl);
  }
  bodyEl.appendChild(frag);
}

/// Annotations whose anchor no longer resolves — never dropped, rendered in
/// a tray at the end of the diff with their stored context.
function wfRenderOrphans(container, files, anchored, opts) {
  const orphans = anchored.filter((a) => a.orphaned);
  if (!orphans.length) return;
  const tray = document.createElement("div");
  tray.className = "wf-orphans";
  tray.innerHTML = `<div class="wf-orphans-head">💬 ${orphans.length} comment${
    orphans.length > 1 ? "s" : ""
  } no longer anchored to the current diff</div>`;
  for (const a of orphans) {
    const wrap = document.createElement("div");
    wrap.className = "wf-orphan";
    wrap.innerHTML = `<div class="wf-orphan-ctx">${escapeHtml(a.annotation.file)}:${
      a.annotation.line
    } — <code>${escapeHtml(a.annotation.lineContent || "")}</code></div>`;
    wrap.appendChild(wfBuildThread(a, opts));
    tray.appendChild(wrap);
  }
  container.appendChild(tray);
}

/// A finding's confidence (`{ level, basis }`) as a small badge, the basis as
/// its tooltip. Null when there is none, so callers can append it blindly.
function wfConfidenceBadge(c) {
  if (!c) return null;
  const b = document.createElement("span");
  b.className = `wf-conf ${c.level}`;
  b.textContent = confidenceLabel(c.level);
  b.title = confidenceTooltip(c);
  return b;
}

/// An agent finding's grade (`findingGrade`) as a coloured badge, what it asks
/// of the author as its tooltip. Null for a human comment or an ungraded body.
function wfGradeBadge(ann) {
  const g = ann && ann.author === "agent" ? findingGrade(ann.body) : null;
  if (!g) return null;
  const b = document.createElement("span");
  b.className = `wf-grade ${g.grade}`;
  b.textContent = [...g.tags, g.label].join(" · ");
  b.title = `${g.label}: ${g.hint}`;
  return b;
}

/// Badge every `**Confidence:** <level> — <basis>` line of a rendered round
/// report: the level becomes a badge, the basis stays readable after it.
function wfDecorateConfidence(root) {
  for (const strong of root.querySelectorAll("strong")) {
    if (strong.textContent.trim() !== "Confidence:") continue;
    const text = strong.nextSibling;
    if (!text || text.nodeType !== Node.TEXT_NODE) continue;
    const c = parseConfidenceText(text.textContent);
    if (!c) continue;
    const badge = wfConfidenceBadge(c);
    // The badge carries the level; the text keeps only the basis.
    text.textContent = c.basis ? ` ${c.basis}` : "";
    strong.replaceWith(badge);
  }
}

/// Thread rendering + composer land in the next commit; the read-only view
/// shows existing comments inline.
function wfBuildThread(a, opts) {
  const ann = a.annotation;
  const t = document.createElement("div");
  t.className = `wf-thread ${ann.status}`;
  t.dataset.annId = ann.id;
  const moved =
    !a.orphaned && a.currentLine !== null && a.currentLine !== ann.line
      ? `<span class="dim" title="re-anchored by content">moved from L${ann.line}</span>`
      : "";
  t.innerHTML =
    `<div class="wf-thread-head"><span class="wf-ann-state ${ann.status}">${escapeHtml(
      ann.status
    )}</span><span class="wf-ann-author">${escapeHtml(ann.author || "user")}</span>` +
    `<span class="dim">it.${ann.iteration || 1}</span>${moved}</div>`;
  const conf = wfConfidenceBadge(annotationConfidence(ann));
  if (conf) t.querySelector(".wf-ann-author").after(conf);
  const grade = wfGradeBadge(ann);
  if (grade) t.querySelector(".wf-ann-author").after(grade);
  const bodyEl = document.createElement("div");
  bodyEl.className = "wf-thread-body wf-md";
  // The badge carries the grade; the body keeps only what follows it.
  renderMarkdown(bodyEl, grade ? findingGrade(ann.body).text : ann.body || "", { agent: ann.author !== "user" });
  t.appendChild(bodyEl);
  for (const r of ann.replies || []) {
    const rep = document.createElement("div");
    rep.className = "wf-reply";
    const repBody = document.createElement("span");
    repBody.className = "wf-md";
    renderMarkdown(repBody, r.body || "", { agent: r.author !== "user" });
    rep.innerHTML = `<span class="wf-ann-author">${escapeHtml(r.author || "")}</span>`;
    rep.appendChild(repBody);
    t.appendChild(rep);
  }
  if (!opts.locked) {
    const actions = document.createElement("div");
    actions.className = "wf-thread-actions";
    const btn = (act, label, danger = false) =>
      `<button data-wf-act="${act}" data-ann-id="${escapeHtml(ann.id)}"${
        danger ? ' class="danger"' : ""
      }>${label}</button>`;
    actions.innerHTML =
      btn("ann-reply", "Reply") +
      btn("ann-edit", "Edit") +
      (ann.status === "open"
        ? btn("ann-resolve", "Resolve ✓") + btn("ann-wontfix", "Wontfix") + btn("ann-park", "Park")
        : btn("ann-reopen", "Reopen")) +
      btn("ann-delete", "Delete", true);
    t.appendChild(actions);
  }
  return t;
}

/// Delegated click handler for the whole diff container.
function wfDiffClick(container, ev, opts) {
  const act = ev.target.closest("[data-wf-act]");
  if (!act) return;
  const kind = act.dataset.wfAct;
  if (kind === "toggle-file") {
    const fileEl = act.closest(".wf-file");
    const bodyEl = fileEl.querySelector(".wf-file-body");
    const caret = act.querySelector(".wf-file-caret");
    const hidden = bodyEl.classList.toggle("hidden");
    caret.textContent = hidden ? "▸" : "▾";
    if (!hidden && bodyEl.dataset.lazy) {
      delete bodyEl.dataset.lazy;
      // Lazy-fill big files on first expand.
      const path = fileEl.dataset.file;
      const f = opts._files?.find((x) => diffFilePath(x) === path);
      if (f) wfFillFileBody(bodyEl, f, (opts._anchored || []).filter((a) => a.currentFile === path), opts);
    }
    return;
  }
  if (opts.locked) return;
  if (kind === "compose") {
    wfOpenComposer(container, act.closest(".wf-line"), opts);
    return;
  }
  if (kind.startsWith("ann-")) {
    const id = act.dataset.annId;
    const a = (opts._anchored || []).find((x) => x.annotation.id === id);
    if (a) wfThreadAction(container, kind, a, act.closest(".wf-thread"), opts);
  }
}

/// Scroll a comment thread into view, expanding the lazy-collapsed file that
/// holds it when needed, and flash it. Open comments in a long diff are
/// otherwise effectively lost once written.
function wfRevealAnnotation(container, annId) {
  const find = () => container.querySelector(`.wf-thread[data-ann-id="${CSS.escape(annId)}"]`);
  let el = find();
  if (!el) {
    // Big-diff files render collapsed and empty until first expand — the
    // thread may simply not be in the DOM yet. Expand lazy bodies until it is.
    for (const lazy of container.querySelectorAll(".wf-file-body[data-lazy]")) {
      const toggle = lazy.closest(".wf-file")?.querySelector('[data-wf-act="toggle-file"]');
      if (toggle) toggle.click();
      el = find();
      if (el) break;
    }
  }
  if (!el) return false;
  el.scrollIntoView({ block: "center" });
  el.classList.remove("flash");
  void el.offsetWidth; // restart the animation on repeat visits
  el.classList.add("flash");
  return true;
}

/// Jump from anywhere (the change-request composer, mainly) to a comment in
/// the diff sub-view: switch the tab there, then reveal once the async render
/// has produced the thread.
function wfJumpToAnnotation(root, project, slug, annId) {
  const ts = wfTabState.get(wfKey(project, slug));
  if (ts) {
    ts.subView = "diff";
    ts.iteration = null;
  }
  buildWorkflowView(root, project, slug);
  let tries = 0;
  const poll = () => {
    const body = root.querySelector(".wf-body");
    if (body && wfRevealAnnotation(body, annId)) return;
    if (++tries < 25) setTimeout(poll, 120);
  };
  setTimeout(poll, 120);
}

/// Rebuild the item tab after an annotation mutation, keeping the diff
/// sub-view scroll position (composer focus is gone by then by design).
function wfReloadAfterMutation(opts) {
  const body = opts.root.querySelector(".wf-body");
  if (body) opts.ts.scrollTop = body.scrollTop;
  refreshWorkflows();
  buildWorkflowView(opts.root, opts.item.project, opts.item.slug);
}

/// A single composer at a time, inserted right under the clicked line (or a
/// thread for replies/edits). `submit(text)` performs the save.
function wfComposer({ placeholder, initial = "", okLabel = "Comment", onSubmit }) {
  document.querySelectorAll(".wf-composer").forEach((el) => el.remove());
  const box = document.createElement("div");
  box.className = "wf-composer";
  const ta = document.createElement("textarea");
  ta.placeholder = placeholder;
  ta.value = initial;
  ta.rows = 3;
  const actions = document.createElement("div");
  actions.className = "wf-composer-actions";
  const ok = document.createElement("button");
  ok.className = "primary";
  ok.textContent = okLabel;
  const cancel = document.createElement("button");
  cancel.textContent = "Cancel";
  cancel.onclick = () => box.remove();
  ok.onclick = async () => {
    const text = ta.value.trim();
    if (!text) return;
    ok.disabled = true;
    try {
      await onSubmit(text);
    } catch (e) {
      ok.disabled = false;
      uiAlert(`Save failed: ${e}`);
      return;
    }
    box.remove();
  };
  ta.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) ok.click();
    else if (e.key === "Escape") box.remove();
  });
  actions.append(cancel, ok);
  box.append(ta, actions);
  setTimeout(() => ta.focus(), 0);
  return box;
}

/// New line-level comment on the clicked diff row.
function wfOpenComposer(container, row, opts) {
  if (!row) return;
  const { item } = opts;
  const box = wfComposer({
    placeholder: `Comment on ${row.dataset.file}:${row.dataset.line}…`,
    onSubmit: async (text) => {
      await invoke("save_workflow_annotation", {
        project: item.project,
        slug: item.slug,
        annotation: {
          id: "",
          file: row.dataset.file,
          side: row.dataset.side,
          line: parseInt(row.dataset.line || "0", 10),
          hunkHeader: row.dataset.hunk || "",
          lineContent: row.querySelector(".wf-text")?.textContent ?? "",
          lineContentHash: "", // backend computes — single hash impl in Rust
          body: text,
          status: "open",
          author: "user",
          iteration: opts.ts.iteration ?? item.meta.iteration ?? 1,
          createdAt: 0,
          updatedAt: 0,
          replies: [],
        },
      });
      wfReloadAfterMutation(opts);
    },
  });
  row.after(box);
}

/// Thread buttons: reply / edit / resolve / wontfix / reopen / delete.
async function wfThreadAction(container, kind, anchoredAnn, threadEl, opts) {
  const { item } = opts;
  const ann = anchoredAnn.annotation;
  const setStatus = async (status) => {
    await invoke("set_workflow_annotation_status", {
      project: item.project,
      slug: item.slug,
      id: ann.id,
      status,
    });
    wfReloadAfterMutation(opts);
  };
  switch (kind) {
    case "ann-resolve":
      return setStatus("addressed").catch((e) => uiAlert(`Update failed: ${e}`));
    case "ann-wontfix":
      return setStatus("wontfix").catch((e) => uiAlert(`Update failed: ${e}`));
    // Parked = kept but not sent: the agent acts on `open` comments only, so
    // a parked one waits without riding the next change round. Reopen unparks.
    case "ann-park":
      return setStatus("parked").catch((e) => uiAlert(`Update failed: ${e}`));
    case "ann-reopen":
      return setStatus("open").catch((e) => uiAlert(`Update failed: ${e}`));
    case "ann-delete": {
      if (!(await uiConfirm("Delete this comment thread?", "Delete"))) return;
      try {
        await invoke("delete_workflow_annotation", {
          project: item.project,
          slug: item.slug,
          id: ann.id,
        });
        wfReloadAfterMutation(opts);
      } catch (e) {
        uiAlert(`Delete failed: ${e}`);
      }
      return;
    }
    case "ann-edit": {
      const box = wfComposer({
        placeholder: "Edit comment…",
        initial: ann.body || "",
        okLabel: "Save",
        onSubmit: async (text) => {
          await invoke("save_workflow_annotation", {
            project: item.project,
            slug: item.slug,
            annotation: { ...ann, body: text },
          });
          wfReloadAfterMutation(opts);
        },
      });
      threadEl.after(box);
      return;
    }
    case "ann-reply": {
      const box = wfComposer({
        placeholder: "Reply…",
        okLabel: "Reply",
        onSubmit: async (text) => {
          const replies = [...(ann.replies || []), { author: "user", body: text, createdAt: Date.now() }];
          await invoke("save_workflow_annotation", {
            project: item.project,
            slug: item.slug,
            annotation: { ...ann, replies },
          });
          wfReloadAfterMutation(opts);
        },
      });
      threadEl.after(box);
      return;
    }
  }
}
