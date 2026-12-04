// Design mode's element picker, injected into an embedded browser page by
// `browser_pick_start` ({{KEY}} is a fresh random key). Hover outlines an
// element, a click picks it, Esc cancels; the answer waits in window[KEY]
// for `browser_pick_poll`. It runs in the page, so clash treats what it
// writes as untrusted (`application::design_pick`).
(() => {
  const KEY = "__clashPick_{{KEY}}";
  if (typeof window.__clashPickStop === "function") window.__clashPickStop(true);
  const PROPS = {{PROPS}};
  const layer = (css) => {
    const d = document.createElement("div");
    d.style.cssText = "position:fixed;pointer-events:none;z-index:2147483647;display:none;" + css;
    (document.body || document.documentElement).appendChild(d);
    return d;
  };
  const box = layer("border:2px solid #e8a33a;background:rgba(232,163,58,0.14);border-radius:2px;box-sizing:border-box;");
  const tip = layer("font:600 11px/1.5 -apple-system,system-ui,sans-serif;background:#1d1d1f;color:#fff;padding:2px 7px;border-radius:4px;white-space:nowrap;");
  let current = null;
  const label = (el) => {
    let s = el.tagName.toLowerCase();
    if (el.id) s += "#" + el.id;
    const cls = [...el.classList].slice(0, 2);
    if (cls.length) s += "." + cls.join(".");
    return s;
  };
  const unique = (sel) => {
    try {
      return document.querySelectorAll(sel).length === 1;
    } catch (e) {
      return false;
    }
  };
  const selectorOf = (el) => {
    if (el.id && unique("#" + CSS.escape(el.id))) return "#" + CSS.escape(el.id);
    const parts = [];
    for (let n = el; n && n.nodeType === 1 && n !== document.documentElement; n = n.parentElement) {
      if (n !== el && n.id && unique("#" + CSS.escape(n.id))) {
        parts.unshift("#" + CSS.escape(n.id));
        break;
      }
      let p = n.tagName.toLowerCase();
      const cls = [...n.classList].filter((c) => /^[A-Za-z_-][\w-]{0,39}$/.test(c)).slice(0, 2);
      if (cls.length) p += "." + cls.map((c) => CSS.escape(c)).join(".");
      const parent = n.parentElement;
      if (parent) {
        const same = [...parent.children].filter((c) => c.tagName === n.tagName);
        if (same.length > 1) p += ":nth-of-type(" + (same.indexOf(n) + 1) + ")";
      }
      parts.unshift(p);
      if (unique(parts.join(" > "))) break;
    }
    return parts.join(" > ");
  };
  const show = (el) => {
    const r = el.getBoundingClientRect();
    Object.assign(box.style, { display: "block", left: r.left + "px", top: r.top + "px", width: r.width + "px", height: r.height + "px" });
    tip.textContent = label(el) + "  " + Math.round(r.width) + "×" + Math.round(r.height);
    tip.style.display = "block";
    tip.style.left = Math.max(0, r.left) + "px";
    tip.style.top = (r.top > 22 ? r.top - 22 : r.bottom + 4) + "px";
  };
  const pickOf = (el) => {
    const r = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    const styles = {};
    for (const p of PROPS) styles[p] = cs.getPropertyValue(p);
    const ancestors = [];
    for (let n = el.parentElement; n && ancestors.length < 5; n = n.parentElement) ancestors.push(label(n));
    return {
      url: location.href,
      selector: selectorOf(el),
      tag: el.tagName,
      html: el.outerHTML.slice(0, 8000),
      text: (el.innerText || el.textContent || "").trim().slice(0, 600),
      styles,
      width: r.width,
      height: r.height,
      ancestors,
    };
  };
  const swallow = (e) => {
    e.preventDefault();
    e.stopImmediatePropagation();
  };
  const onMove = (e) => {
    const el = document.elementFromPoint(e.clientX, e.clientY);
    if (el && el !== current) {
      current = el;
      show(el);
    }
  };
  const onClick = (e) => {
    swallow(e);
    const el = document.elementFromPoint(e.clientX, e.clientY) || current;
    stop(false, el ? pickOf(el) : { cancelled: true });
  };
  const onKey = (e) => {
    if (e.key === "Escape") {
      swallow(e);
      stop(false, { cancelled: true });
    }
  };
  const blocked = ["mousedown", "mouseup", "pointerdown", "pointerup", "auxclick", "dblclick", "contextmenu"];
  const timer = setTimeout(() => stop(false, { cancelled: true }), 120000);
  function stop(silent, answer) {
    clearTimeout(timer);
    window.removeEventListener("mousemove", onMove, true);
    window.removeEventListener("click", onClick, true);
    window.removeEventListener("keydown", onKey, true);
    for (const t of blocked) window.removeEventListener(t, swallow, true);
    box.remove();
    tip.remove();
    window.__clashPickStop = null;
    if (!silent) window[KEY] = answer || { cancelled: true };
  }
  window.addEventListener("mousemove", onMove, true);
  window.addEventListener("click", onClick, true);
  window.addEventListener("keydown", onKey, true);
  for (const t of blocked) window.addEventListener(t, swallow, true);
  window.__clashPickStop = (silent) => stop(silent, { cancelled: true });
})();
