// ── Guided tour ─────────────────────────────────────────────────
// The GUI twin of the TUI's tour widget: a scrim, a spotlight ring on one
// area at a time, and a tooltip placed by the pure `tourPlacement` (tour.js).
// Runs once on first launch (persisted top-level in gui-state.json) and any
// time from Settings › General › Guided tours.

/// The window tour (tour.js windowTourSteps): anchors are element ids, revealed
/// under the current layout first (`tourAnchorFor`).
function startGuiTour() {
  // The tour switches views and slides panels out to point at things; it
  // leaves the sidebar the way it found it.
  const layoutBefore = {
    view: sidebarView,
    stack: stackViews,
    panelOut,
    collapsed: $("sidebar").classList.contains("collapsed"),
  };
  // The steps' text follows the layout: chips or rail buttons, docked panels
  // or drawers (tour.js windowTourSteps).
  return runTour(windowTourSteps(currentLayout().stacking ? "railstack" : currentLayout().id), {
    // A step about a view turned off (Teams, while agent teams are off) is skipped.
    exists: (step) =>
      !!document.getElementById(step.target) &&
      !sidebarHidden().some((id) => SidebarLayout.viewOf(id).elements.includes(step.target)),
    resolve: (step) => {
      const a = tourAnchorFor(step.target);
      return { find: () => document.getElementById(a.id), revealed: a.revealed };
    },
    onEnd: () => {
      sidebarView = layoutBefore.view;
      stackViews = layoutBefore.stack;
      panelOut = layoutBefore.panelOut;
      setSidebarCollapsed(layoutBefore.collapsed);
      if (railSettingsOpen) toggleRailSettings(false);
      applySidebarLayout();
      // Completed or skipped, the tour has been seen — never auto-runs again.
      tourSeen = true;
    },
  });
}

/// The tour of one workflow item's tab (tour.js ITEM_TOUR_STEPS) in the view
/// it is showing. Anchors are found inside that tab: several items can be
/// open at once. Runs once on its own (the first item opened), and on the
/// **?** in the item header or Settings › General.
function startItemTour(root) {
  const view = root.classList.contains("wf-bench-view") ? "workbench" : "tabs";
  return runTour(itemTourSteps(view), {
    exists: (step) => !!root.querySelector(step.selector),
    resolve: (step) => ({ find: () => root.querySelector(step.selector), revealed: false }),
    onEnd: () => {
      itemTourSeen = true;
    },
  });
}

/// The spotlight overlay both tours share. `exists(step)` keeps the steps
/// whose anchor is there now; `resolve(step)` reveals it if it must
/// (`revealed`: measure next frame) and says how to `find` it; `onEnd` runs
/// once when the tour is completed or skipped. Returns whether it started —
/// one tour at a time.
function runTour(allSteps, { exists, resolve, onEnd }) {
  if (document.querySelector(".tour-backdrop")) return false; // one at a time
  // Steps whose anchor exists right now; a hidden/removed element would ring
  // nothing.
  const steps = allSteps.filter(exists);
  if (!steps.length) return false;

  const backdrop = document.createElement("div");
  backdrop.className = "tour-backdrop";
  backdrop.tabIndex = -1; // focusable, so Esc/arrows land here
  const ring = document.createElement("div");
  ring.className = "tour-ring";
  const tip = document.createElement("div");
  tip.className = "tour-tip";
  backdrop.append(ring, tip);

  let i = 0;
  let placeSeq = 0;
  const done = () => {
    window.removeEventListener("resize", show);
    document.removeEventListener("keydown", onKey, true);
    backdrop.remove();
    onEnd();
    saveWorkspaces();
    if (typeof fitAll === "function") fitAll();
  };
  const move = (delta) => {
    i = Math.min(Math.max(i + delta, 0), steps.length - 1);
    show();
  };
  const onKey = (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      done();
    } else if (e.key === "ArrowRight" || e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      e.stopPropagation();
      if (i === steps.length - 1) done();
      else move(1);
    } else if (e.key === "ArrowLeft") {
      e.preventDefault();
      e.stopPropagation();
      move(-1);
    }
  };

  const show = () => {
    const step = steps[i];
    const anchor = resolve(step);
    // When the layout had to change what is on screen, measure next frame —
    // unless a newer step has been shown meanwhile (Next pressed within a
    // frame), whose ring must not be overwritten by this stale one.
    const token = ++placeSeq;
    if (anchor.revealed) requestAnimationFrame(() => token === placeSeq && place(step, anchor.find));
    else place(step, anchor.find);
  };
  const place = (step, find) => {
    const target = find();
    if (!target) {
      if (i < steps.length - 1) move(1);
      else done();
      return;
    }
    const r = target.getBoundingClientRect();
    const pad = 6;
    ring.style.left = `${r.left - pad}px`;
    ring.style.top = `${r.top - pad}px`;
    ring.style.width = `${r.width + pad * 2}px`;
    ring.style.height = `${r.height + pad * 2}px`;

    tip.innerHTML =
      `<div class="tour-tip-title">${escapeHtml(step.title)}</div>` +
      `<div class="tour-tip-body">${escapeHtml(step.body)}</div>`;
    const nav = document.createElement("div");
    nav.className = "tour-tip-nav";
    const count = document.createElement("span");
    count.className = "dim";
    count.textContent = `${i + 1} / ${steps.length}`;
    nav.appendChild(count);
    const spacer = document.createElement("span");
    spacer.className = "spacer";
    nav.appendChild(spacer);
    const skip = document.createElement("button");
    skip.textContent = "Skip tour";
    skip.onclick = done;
    nav.appendChild(skip);
    if (i > 0) {
      const back = document.createElement("button");
      back.textContent = "← Back";
      back.onclick = () => move(-1);
      nav.appendChild(back);
    }
    const next = document.createElement("button");
    next.className = "primary";
    next.textContent = i === steps.length - 1 ? "Done" : "Next →";
    next.onclick = () => (i === steps.length - 1 ? done() : move(1));
    nav.appendChild(next);
    tip.appendChild(nav);

    // Place after the tooltip has a size: measure, then run the pure math.
    tip.style.visibility = "hidden";
    requestAnimationFrame(() => {
      const placed = tourPlacement(
        { left: r.left, top: r.top, width: r.width, height: r.height },
        { width: tip.offsetWidth, height: tip.offsetHeight },
        { width: window.innerWidth, height: window.innerHeight },
        "right"
      );
      tip.style.left = `${placed.left}px`;
      tip.style.top = `${placed.top}px`;
      tip.style.visibility = "visible";
      next.focus();
    });
  };

  // Native browser webviews paint over all DOM — same rule as every dialog.
  if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
  document.body.appendChild(backdrop);
  // Click on the scrim advances (the tooltip's own buttons stop propagation
  // by being children of `tip`); Esc / Skip end it.
  wireBackdropDismiss(
    backdrop,
    () => (i === steps.length - 1 ? done() : move(1)),
    (t) => t === backdrop || t === ring
  );
  document.addEventListener("keydown", onKey, true);
  window.addEventListener("resize", show);
  show();
  return true;
}
