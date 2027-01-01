// The picture viewer, shared by the desktop and the phone page: one picture
// over the whole window, zoomed around the pointer and dragged about, with the
// others of its row a step away. Behaviour: docs/gui.md → *Conversation and
// subagents*.
(function () {
  "use strict";

  const STEP = 1.25;
  /// The deepest zoom: 8 times the picture's own size, or its fit if larger.
  const MAX_SCALE = 8;
  /// A press that moves less is a tap.
  const TAP_PX = 6;
  const DOUBLE_TAP_MS = 320;
  const SWIPE_PX = 60;

  // ── The zoom, pure ──────────────────────────────────────────────
  // A view is { scale, x, y }: the picture's scale (1 = its own pixels) and
  // its centre's offset from the box's. `size` and `box` are { w, h }.

  /// The scale showing the whole picture; a small one is not blown up.
  function fitScale(size, box) {
    if (!(size.w > 0 && size.h > 0 && box.w > 0 && box.h > 0)) return 1;
    return Math.min(1, box.w / size.w, box.h / size.h);
  }

  const fitView = (size, box) => ({ scale: fitScale(size, box), x: 0, y: 0 });

  /// `view` with the picture kept in reach: centred on an axis it does not
  /// fill, its edge never past the box's on one it does.
  function clampView(view, size, box) {
    const hold = (at, shown, room) => {
      const spare = Math.max(0, (shown - room) / 2);
      return spare ? Math.min(spare, Math.max(-spare, at)) : 0;
    };
    return { scale: view.scale, x: hold(view.x, size.w * view.scale, box.w), y: hold(view.y, size.h * view.scale, box.h) };
  }

  /// `view` at `scale`, the point `at` (from the box's centre) staying put.
  function zoomTo(view, scale, at, size, box) {
    const next = Math.min(MAX_SCALE, Math.max(fitScale(size, box), scale));
    const k = next / view.scale;
    return clampView({ scale: next, x: at.x - (at.x - view.x) * k, y: at.y - (at.y - view.y) * k }, size, box);
  }

  const isFit = (view, size, box) => view.scale <= fitScale(size, box) * 1.001;

  /// Where a double tap goes: from the fit to the picture's own size, or to
  /// twice the fit when that is nearly the same; from anywhere else to the fit.
  function doubleTapScale(view, size, box) {
    const fit = fitScale(size, box);
    if (!isFit(view, size, box)) return fit;
    return fit < 0.8 ? 1 : fit * 2;
  }

  /// What a wheel event does: null for a scroll (it pans), else the factor of
  /// a zoom. A trackpad pinch arrives as a wheel with Ctrl held.
  function wheelFactor(e) {
    if (!e.ctrlKey && !e.metaKey) return null;
    return Math.min(STEP, Math.max(1 / STEP, Math.exp(-e.deltaY * 0.01)));
  }

  // ── The viewer ──────────────────────────────────────────────────

  /// `host`: `svgIcon`, `overlay(open)` (the window is covered / free again)
  /// and, where the machine has one, `openApp(url)` for its own image app.
  function create(host) {
    const { svgIcon, overlay } = host;
    let open = null;

    const close = () => open && open.close();

    /// Show `pictures` ([{ alt, load() → Promise<url> }]) from the one at `at`.
    function show(pictures, at = 0) {
      close();
      const before = document.activeElement;
      const el = (tag, cls, text) => {
        const e = document.createElement(tag);
        e.className = cls;
        if (text) e.textContent = text;
        return e;
      };
      const button = (icon, label, act, cls = "") => {
        const b = el("button", `img-viewer-btn${cls}`);
        b.type = "button";
        b.title = label;
        b.setAttribute("aria-label", label);
        b.innerHTML = svgIcon(icon, 16);
        b.onclick = act;
        return b;
      };

      // `dialog-backdrop`: what the page's own Esc handlers stand down for.
      const root = el("div", "dialog-backdrop img-viewer");
      root.tabIndex = -1;
      root.setAttribute("role", "dialog");
      root.setAttribute("aria-modal", "true");
      root.setAttribute("aria-label", "Picture");
      const stage = el("div", "img-viewer-stage");
      const img = el("img", "img-viewer-img");
      img.draggable = false;
      const note = el("p", "img-viewer-note");
      stage.append(img, note);

      let size = { w: 0, h: 0 };
      let view = { scale: 1, x: 0, y: 0 };
      let url = "";
      let fitted = true;
      const box = () => ({ w: stage.clientWidth, h: stage.clientHeight });
      const ready = () => size.w > 0;

      const count = el("span", "img-viewer-count");
      const percent = el("button", "img-viewer-btn img-viewer-percent");
      percent.type = "button";
      percent.title = "Actual size (1)";
      percent.onclick = () => zoom(1);
      const openApp = host.openApp && button("external-link", "Open in the default app", () => host.openApp(url));
      const bar = el("div", "img-viewer-bar");
      bar.append(
        count,
        button("minus", "Zoom out (-)", () => zoom(view.scale / STEP)),
        percent,
        button("plus", "Zoom in (+)", () => zoom(view.scale * STEP)),
        button("collapse", "Fit to the window (0)", () => zoom(0)),
        ...(openApp ? [openApp] : []),
        button("x", "Close (Esc)", close),
      );
      const prev = button("arrow-left", "Previous picture (←)", () => step(-1), " img-viewer-prev");
      const next = button("arrow-right", "Next picture (→)", () => step(1), " img-viewer-next");
      root.append(stage, prev, next, bar);

      const paint = () => {
        img.style.width = `${size.w * view.scale}px`;
        img.style.height = `${size.h * view.scale}px`;
        img.style.transform = `translate(-50%, -50%) translate(${view.x}px, ${view.y}px)`;
        percent.textContent = ready() ? `${Math.round(view.scale * 100)}%` : "–";
        fitted = isFit(view, size, box());
        stage.classList.toggle("pannable", ready() && !fitted);
      };
      const zoom = (scale, from = { x: 0, y: 0 }) => {
        if (!ready()) return;
        view = zoomTo(view, scale, from, size, box());
        paint();
      };
      const pan = (dx, dy) => {
        if (!ready()) return;
        view = clampView({ scale: view.scale, x: view.x + dx, y: view.y + dy }, size, box());
        paint();
      };
      /// A point of the window, from the stage's centre.
      const fromCentre = (e) => {
        const r = stage.getBoundingClientRect();
        return { x: e.clientX - r.left - r.width / 2, y: e.clientY - r.top - r.height / 2 };
      };

      const say = (text) => {
        note.textContent = text;
        img.classList.toggle("hidden", !!text);
      };
      const load = async () => {
        const pic = pictures[at];
        size = { w: 0, h: 0 };
        url = "";
        if (openApp) openApp.disabled = true;
        count.textContent = pictures.length > 1 ? `${at + 1} / ${pictures.length}` : "";
        prev.classList.toggle("hidden", at === 0);
        next.classList.toggle("hidden", at >= pictures.length - 1);
        say("Loading…");
        paint();
        const current = () => open && open.root === root && pictures[at] === pic;
        try {
          const read = await pic.load();
          if (!current()) return;
          img.onload = () => {
            if (!current()) return;
            size = { w: img.naturalWidth, h: img.naturalHeight };
            view = fitView(size, box());
            url = read;
            if (openApp) openApp.disabled = false;
            say("");
            paint();
          };
          img.onerror = () => current() && say("This picture cannot be shown");
          img.alt = pic.alt || "";
          img.src = read;
        } catch (e) {
          if (current()) say("This picture is no longer in the transcript");
        }
      };
      const step = (by) => {
        const to = at + by;
        if (to < 0 || to >= pictures.length) return;
        at = to;
        load();
      };

      // Fingers and mouse alike: one pointer drags, two pinch.
      const held = new Map();
      let press = null;
      let lastTap = null;
      const middle = () => {
        const [a, b] = [...held.values()];
        return { clientX: (a.clientX + b.clientX) / 2, clientY: (a.clientY + b.clientY) / 2, apart: Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY) || 1 };
      };
      stage.addEventListener("pointerdown", (e) => {
        if (e.button) return;
        held.set(e.pointerId, e);
        stage.setPointerCapture(e.pointerId);
        press = held.size === 1 ? { x: e.clientX, y: e.clientY, onPicture: e.target === img, moved: false } : null;
      });
      stage.addEventListener("pointermove", (e) => {
        const was = held.get(e.pointerId);
        if (!was) return;
        if (held.size === 2) {
          const a = middle();
          held.set(e.pointerId, e);
          const b = middle();
          pan(b.clientX - a.clientX, b.clientY - a.clientY);
          zoom((view.scale * b.apart) / a.apart, fromCentre(b));
          return;
        }
        held.set(e.pointerId, e);
        if (press && Math.hypot(e.clientX - press.x, e.clientY - press.y) > TAP_PX) press.moved = true;
        if (press && press.moved) pan(e.clientX - was.clientX, e.clientY - was.clientY);
      });
      stage.addEventListener("pointerup", (e) => {
        if (!held.delete(e.pointerId) || !press) return;
        const p = press;
        press = null;
        if (p.moved) {
          const dx = e.clientX - p.x;
          const swiped = e.pointerType === "touch" && Math.abs(dx) > SWIPE_PX && Math.abs(dx) > 2 * Math.abs(e.clientY - p.y);
          if (swiped && fitted) step(dx < 0 ? 1 : -1);
          return;
        }
        if (!p.onPicture) return close();
        const twice = lastTap && e.timeStamp - lastTap.at < DOUBLE_TAP_MS && Math.hypot(e.clientX - lastTap.x, e.clientY - lastTap.y) < 30;
        lastTap = twice ? null : { at: e.timeStamp, x: e.clientX, y: e.clientY };
        if (twice) zoom(doubleTapScale(view, size, box()), fromCentre(e));
      });
      stage.addEventListener("pointercancel", (e) => {
        held.delete(e.pointerId);
        press = null;
      });
      root.addEventListener(
        "wheel",
        (e) => {
          e.preventDefault();
          e.stopPropagation();
          const factor = wheelFactor(e);
          if (factor) zoom(view.scale * factor, fromCentre(e));
          else pan(-e.deltaX, -e.deltaY);
        },
        { passive: false },
      );
      // WebKit reports a trackpad pinch as gesture events, and on a phone
      // would zoom the page itself: there the pointers above do the work.
      let pinchFrom = 1;
      root.addEventListener("gesturestart", (e) => {
        e.preventDefault();
        pinchFrom = view.scale;
      });
      root.addEventListener("gesturechange", (e) => {
        e.preventDefault();
        if (!held.size) zoom(pinchFrom * e.scale, fromCentre(e));
      });
      // The margin around the stage is beside the picture too.
      root.addEventListener("click", (e) => e.target === root && close());
      // The page under it swipes and pulls to refresh.
      for (const t of ["touchstart", "touchmove", "touchend"]) root.addEventListener(t, (e) => e.stopPropagation(), { passive: true });

      root.addEventListener("keydown", (e) => {
        e.stopPropagation();
        const digit = window.keyDigit(e);
        if (e.key === "Escape") close();
        else if (e.key === "ArrowLeft") step(-1);
        else if (e.key === "ArrowRight") step(1);
        else if (e.key === "+" || e.key === "=") zoom(view.scale * STEP);
        else if (e.key === "-") zoom(view.scale / STEP);
        else if (digit === "0") zoom(0);
        else if (digit === "1") zoom(1);
        else return;
        e.preventDefault();
      });
      // A picture shown whole stays whole when the window changes size.
      const observer = new ResizeObserver(() => zoom(fitted ? 0 : view.scale));

      open = {
        root,
        close: () => {
          open = null;
          observer.disconnect();
          root.remove();
          overlay(false);
          if (before && before.isConnected && before.focus) before.focus({ preventScroll: true });
        },
      };
      overlay(true);
      document.body.appendChild(root);
      observer.observe(stage);
      root.focus({ preventScroll: true });
      load();
    }

    return { show, close };
  }

  const ImageViewer = { create, fitScale, fitView, clampView, zoomTo, isFit, doubleTapScale, wheelFactor, MAX_SCALE };
  if (typeof module !== "undefined" && module.exports) module.exports = ImageViewer;
  else window.ImageViewer = ImageViewer;
})();
