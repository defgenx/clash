// Page-side tools for `clash browser` (docs/gui.md → Agents in the browser).
// Runs in an isolated world of the page: it shares the page's DOM, not its
// scripts, so the page can neither see nor change it. Every answer is
// untrusted to clash and bounded in `application::browser_agent`, whose
// MAX_ITEMS and MAX_TEXT match the limits below.
if (!window.__clashAgent) {
  const refs = new Map();
  const ids = new WeakMap();
  let nextRef = 1;
  const MAX_ITEMS = 400;
  const MAX_FIND = 40;
  const MAX_TEXT = 50000;

  const refOf = (el) => {
    let id = ids.get(el);
    if (!id) {
      id = nextRef++;
      ids.set(el, id);
    }
    refs.set(id, new WeakRef(el));
    return id;
  };
  const byRef = (id) => {
    const el = refs.get(id)?.deref();
    return el && el.isConnected ? el : null;
  };
  const squash = (s, n) => {
    const t = String(s || "").replace(/\s+/g, " ").trim();
    return t.length > n ? t.slice(0, n) + "…" : t;
  };

  // Every element, open shadow roots included, in document order.
  function* walk(root) {
    const tw = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT);
    let n = tw.currentNode;
    while (n) {
      if (n.nodeType === 1) {
        yield n;
        if (n.shadowRoot) yield* walk(n.shadowRoot);
      }
      n = tw.nextNode();
    }
  }

  const shown = (el) => {
    if (typeof el.checkVisibility === "function") {
      if (!el.checkVisibility({ checkOpacity: false, checkVisibilityCSS: true })) return false;
    }
    const r = el.getBoundingClientRect();
    return r.width > 0 || r.height > 0 || el.getClientRects().length > 0;
  };
  const inView = (el) => {
    const r = el.getBoundingClientRect();
    return r.bottom > 0 && r.right > 0 && r.top < innerHeight && r.left < innerWidth;
  };

  const FIELD_TYPES = new Set(["text", "search", "email", "url", "tel", "password", "number", "date", "datetime-local", "time", "month", "week", ""]);
  function roleOf(el) {
    const explicit = (el.getAttribute("role") || "").split(" ")[0];
    if (explicit) return explicit;
    const tag = el.tagName.toLowerCase();
    if (/^h[1-6]$/.test(tag)) return "heading";
    if (tag === "a" && el.hasAttribute("href")) return "link";
    if (tag === "button" || tag === "summary") return "button";
    if (tag === "select") return el.multiple ? "listbox" : "combobox";
    if (tag === "textarea") return "textbox";
    if (tag === "input") {
      const t = (el.getAttribute("type") || "").toLowerCase();
      if (t === "hidden") return "";
      if (t === "checkbox") return "checkbox";
      if (t === "radio") return "radio";
      if (t === "range") return "slider";
      if (t === "file") return "file";
      if (["button", "submit", "reset", "image"].includes(t)) return "button";
      return FIELD_TYPES.has(t) ? (t === "search" ? "searchbox" : "textbox") : t;
    }
    if (el.isContentEditable && (!el.parentElement || !el.parentElement.isContentEditable)) return "textbox";
    return "";
  }
  const LISTED = new Set(["heading", "link", "button", "textbox", "searchbox", "combobox", "listbox", "checkbox", "radio", "switch", "slider", "tab", "menuitem", "menuitemcheckbox", "menuitemradio", "option", "file", "spinbutton", "treeitem"]);

  const textOfIds = (ids) =>
    ids
      .split(/\s+/)
      .map((i) => document.getElementById(i))
      .filter(Boolean)
      .map((e) => e.innerText || e.textContent)
      .join(" ");
  // A label's own words: the field inside it (a <select>'s options) left out.
  const labelText = (l) => {
    const c = l.cloneNode(true);
    for (const f of c.querySelectorAll("input,select,textarea,button")) f.remove();
    return c.textContent || "";
  };
  function nameOf(el) {
    const aria = el.getAttribute("aria-label");
    if (aria) return aria;
    const by = el.getAttribute("aria-labelledby");
    if (by) {
      const t = textOfIds(by);
      if (t.trim()) return t;
    }
    if (el.labels && el.labels.length) return [...el.labels].map(labelText).join(" ");
    const tag = el.tagName.toLowerCase();
    if (tag === "input") {
      const t = (el.getAttribute("type") || "").toLowerCase();
      if (["button", "submit", "reset"].includes(t)) return el.value || t;
      if (t === "image") return el.alt || "image";
      return el.getAttribute("placeholder") || el.title || el.name || "";
    }
    if (tag === "textarea" || tag === "select") return el.getAttribute("placeholder") || el.title || el.name || "";
    const own = el.innerText || el.textContent || "";
    if (own.trim()) return own;
    const img = el.querySelector && el.querySelector("img[alt],svg[aria-label]");
    if (img) return img.getAttribute("alt") || img.getAttribute("aria-label") || "";
    return el.title || "";
  }
  function valueOf(el, role) {
    const tag = el.tagName.toLowerCase();
    if (tag === "select") return [...el.selectedOptions].map((o) => o.text).join(", ");
    if (tag === "input" && (el.type === "password")) return el.value ? "•••" : "";
    if ((tag === "input" || tag === "textarea") && !["checkbox", "radio", "button", "submit", "reset", "image"].includes(el.type)) return el.value;
    if (role === "textbox" && el.isContentEditable) return squash(el.innerText, 200);
    if (role === "slider") return el.value ?? el.getAttribute("aria-valuenow");
    return null;
  }
  function statesOf(el) {
    const s = [];
    const a = (k) => el.getAttribute(k);
    if (el.checked === true || a("aria-checked") === "true") s.push("checked");
    if (el.disabled || a("aria-disabled") === "true") s.push("disabled");
    if (a("aria-expanded") === "true") s.push("expanded");
    if (a("aria-expanded") === "false") s.push("collapsed");
    if (el.selected === true || a("aria-selected") === "true") s.push("selected");
    if (a("aria-current") && a("aria-current") !== "false") s.push("current");
    if (el.required || a("aria-required") === "true") s.push("required");
    if (el.readOnly) s.push("read-only");
    if (document.activeElement === el) s.push("focused");
    return s;
  }
  function itemOf(el, role) {
    const it = { ref: refOf(el), role, name: squash(nameOf(el), 160), states: statesOf(el), off: !inView(el) };
    const v = valueOf(el, role);
    if (v !== null && v !== undefined) it.value = squash(v, 240);
    if (role === "heading") it.level = Number(el.getAttribute("aria-level")) || Number(el.tagName.slice(1)) || 2;
    if (role === "link") it.href = el.getAttribute("href");
    return it;
  }
  function listed(viewport) {
    const out = [];
    for (const el of walk(document.documentElement)) {
      const role = roleOf(el);
      if (!LISTED.has(role)) continue;
      if (!shown(el)) continue;
      if (viewport && !inView(el)) continue;
      out.push([el, role]);
    }
    return out;
  }

  function resolve(t) {
    if (!t) return document.activeElement || document.body;
    if (t.ref !== undefined) {
      const el = byRef(t.ref);
      if (!el) throw new Error(`ref ${t.ref} is gone (the page changed): run \`read\` again`);
      return el;
    }
    if (t.css !== undefined) {
      let el;
      try {
        el = document.querySelector(t.css);
      } catch (e) {
        throw new Error(`bad selector: ${t.css}`);
      }
      if (!el) throw new Error(`nothing matches the CSS selector \`${t.css}\`: \`read\` or \`find\` gives refs`);
      return el;
    }
    if (t.at) {
      const el = document.elementFromPoint(t.at.x, t.at.y);
      if (!el) throw new Error(`nothing at ${t.at.x},${t.at.y} (the viewport is ${innerWidth}×${innerHeight})`);
      return el;
    }
    throw new Error("unknown target");
  }
  const describe = (el) => {
    const role = roleOf(el) || el.tagName.toLowerCase();
    const name = squash(nameOf(el), 60);
    return name ? `${role} "${name}"` : role;
  };
  const centerOf = (el, t) => {
    if (t && t.at) return { x: t.at.x, y: t.at.y };
    const r = el.getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  };
  const editable = (el) =>
    el && (el.isContentEditable || (el.tagName === "TEXTAREA" && !el.readOnly) || (el.tagName === "INPUT" && !el.readOnly && !["checkbox", "radio", "button", "submit", "reset", "image", "file", "range", "color"].includes(el.type)));

  function fire(el, type, init, Kind = MouseEvent) {
    return el.dispatchEvent(new Kind(type, { bubbles: true, cancelable: true, composed: true, view: window, ...init }));
  }
  function click(el, t, double) {
    if (!t || !t.at) el.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
    const p = centerOf(el, t);
    const top = document.elementFromPoint(p.x, p.y);
    const covered = top && top !== el && !el.contains(top) && !top.contains(el) ? describe(top) : null;
    const at = { clientX: p.x, clientY: p.y, button: 0 };
    const target = t && t.at ? top || el : el;
    const times = double ? 2 : 1;
    for (let i = 1; i <= times; i++) {
      fire(target, "pointerdown", { ...at, buttons: 1, pointerType: "mouse", isPrimary: true }, PointerEvent);
      fire(target, "mousedown", { ...at, buttons: 1, detail: i });
      if (typeof target.focus === "function" && i === 1) target.focus({ preventScroll: true });
      fire(target, "pointerup", { ...at, pointerType: "mouse", isPrimary: true }, PointerEvent);
      fire(target, "mouseup", { ...at, detail: i });
      fire(target, "click", { ...at, detail: i });
    }
    if (double) fire(target, "dblclick", { ...at, detail: 2 });
    return {
      did: `${double ? "Double-clicked" : "Clicked"} ${describe(target)}`,
      note: covered ? `${covered} covers that spot; the click went to the element anyway` : "",
    };
  }

  function insert(el, text) {
    el.focus({ preventScroll: true });
    if (document.execCommand("insertText", false, text)) return true;
    if (el.isContentEditable) return false;
    const proto = el.tagName === "TEXTAREA" ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
    const set = Object.getOwnPropertyDescriptor(proto, "value").set;
    const start = el.selectionStart ?? el.value.length;
    const end = el.selectionEnd ?? el.value.length;
    set.call(el, el.value.slice(0, start) + text + el.value.slice(end));
    el.dispatchEvent(new InputEvent("input", { bubbles: true, composed: true, inputType: "insertText", data: text }));
    return true;
  }
  function fill(el, value) {
    const tag = el.tagName;
    if (tag === "SELECT") {
      const want = String(value).trim().toLowerCase();
      const opt = [...el.options].find((o) => o.value.toLowerCase() === want) || [...el.options].find((o) => o.text.trim().toLowerCase() === want) || [...el.options].find((o) => o.text.toLowerCase().includes(want));
      if (!opt) throw new Error(`no option "${value}" in ${describe(el)}: ${[...el.options].map((o) => o.text.trim()).slice(0, 20).join(", ")}`);
      el.value = opt.value;
      el.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
      el.dispatchEvent(new Event("change", { bubbles: true, composed: true }));
      return { did: `Chose "${squash(opt.text, 60)}" in ${describe(el)}` };
    }
    if (tag === "INPUT" && (el.type === "checkbox" || el.type === "radio")) {
      const want = !/^(false|no|off|0|unchecked)$/i.test(String(value).trim());
      if (el.checked !== want) click(el, null, false);
      return { did: `${describe(el)} is ${el.checked ? "checked" : "unchecked"}` };
    }
    if (!editable(el)) throw new Error(`${describe(el)} is not a field you can fill`);
    el.focus({ preventScroll: true });
    if (el.isContentEditable) {
      const range = document.createRange();
      range.selectNodeContents(el);
      const sel = getSelection();
      sel.removeAllRanges();
      sel.addRange(range);
    } else {
      el.select();
    }
    if (value === "") document.execCommand("delete");
    else insert(el, value);
    if (!el.isContentEditable && el.value !== value) {
      const proto = tag === "TEXTAREA" ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
      Object.getOwnPropertyDescriptor(proto, "value").set.call(el, value);
      el.dispatchEvent(new InputEvent("input", { bubbles: true, composed: true }));
    }
    el.dispatchEvent(new Event("change", { bubbles: true, composed: true }));
    const now = el.isContentEditable ? el.innerText : el.value;
    return { did: `Filled ${describe(el)}`, note: now !== value && !el.isContentEditable ? `the field now holds "${squash(now, 80)}"` : "" };
  }

  const KEYS = { enter: "Enter", return: "Enter", tab: "Tab", escape: "Escape", esc: "Escape", backspace: "Backspace", delete: "Delete", space: " ", arrowup: "ArrowUp", arrowdown: "ArrowDown", arrowleft: "ArrowLeft", arrowright: "ArrowRight", up: "ArrowUp", down: "ArrowDown", left: "ArrowLeft", right: "ArrowRight", home: "Home", end: "End", pageup: "PageUp", pagedown: "PageDown" };
  const focusables = () => [...walk(document.documentElement)].filter((el) => el.tabIndex >= 0 && !el.disabled && shown(el) && (el.tabIndex > 0 || el.matches("a[href],button,input,select,textarea,summary,[tabindex],[contenteditable='true']")));
  function key(spec) {
    const parts = String(spec).split("+");
    const raw = parts.pop();
    const mods = new Set(parts.map((m) => m.toLowerCase()));
    const k = KEYS[raw.toLowerCase()] || (raw.length === 1 ? raw : raw);
    const init = { key: k, code: k.length === 1 ? (/[a-z]/i.test(k) ? "Key" + k.toUpperCase() : "") : k, metaKey: mods.has("meta") || mods.has("cmd"), ctrlKey: mods.has("control") || mods.has("ctrl"), altKey: mods.has("alt") || mods.has("option"), shiftKey: mods.has("shift") };
    const el = document.activeElement || document.body;
    const go = fire(el, "keydown", init, KeyboardEvent);
    if (k.length === 1 && !init.metaKey && !init.ctrlKey) fire(el, "keypress", init, KeyboardEvent);
    let effect = "";
    if (go) {
      const cmd = init.metaKey || init.ctrlKey;
      if (k === "Enter") {
        if (el.tagName === "INPUT" && el.form) {
          el.form.requestSubmit();
          effect = " (submitted the form)";
        } else if (el.tagName === "TEXTAREA" || el.isContentEditable) {
          document.execCommand("insertParagraph") || insert(el, "\n");
        } else if (el.matches && el.matches("a[href],button,summary,[role=button],[role=link]")) {
          el.click();
          effect = ` (activated ${describe(el)})`;
        }
      } else if (k === "Tab") {
        const list = focusables();
        const i = list.indexOf(el);
        const next = list[(i + (init.shiftKey ? -1 : 1) + list.length) % list.length];
        if (next) {
          next.focus();
          effect = ` (focus on ${describe(next)})`;
        }
      } else if (k === "Backspace" && editable(el)) document.execCommand("delete");
      else if (k === "Delete" && editable(el)) document.execCommand("forwardDelete");
      else if (cmd && k.toLowerCase() === "a") document.execCommand("selectAll");
      else if (k === " " && !editable(el) && el.matches && el.matches("button,summary,input[type=checkbox],input[type=radio],[role=button],[role=checkbox]")) el.click();
      else if (k.length === 1 && !cmd && editable(el)) insert(el, k);
      else if (!editable(el) && ["ArrowDown", "ArrowUp", "PageDown", "PageUp", "Home", "End", " "].includes(k)) {
        const s = scroller();
        const step = { ArrowDown: 40, ArrowUp: -40, PageDown: innerHeight * 0.9, " ": innerHeight * 0.9, PageUp: -innerHeight * 0.9 }[k];
        if (k === "Home") s.scrollTop = 0;
        else if (k === "End") s.scrollTop = s.scrollHeight;
        else s.scrollBy(0, step);
      }
    }
    fire(el, "keyup", init, KeyboardEvent);
    return { did: `Pressed ${spec} on ${describe(el)}${go ? effect : " (the page handled it)"}` };
  }

  // The page's scroller: the document, or — in apps whose body does not
  // scroll — the scrollable box at the middle of the viewport.
  function scroller() {
    const doc = document.scrollingElement || document.documentElement;
    if (doc.scrollHeight > doc.clientHeight + 1) return doc;
    let el = document.elementFromPoint(innerWidth / 2, innerHeight / 2);
    while (el && el !== document.body) {
      const st = getComputedStyle(el);
      if (/(auto|scroll)/.test(st.overflowY) && el.scrollHeight > el.clientHeight + 1) return el;
      el = el.parentElement;
    }
    return doc;
  }
  function where() {
    const s = scroller();
    return { scrollY: Math.round(s.scrollTop), scrollHeight: Math.round(s.scrollHeight) };
  }

  const pageText = () => (document.body ? document.body.innerText : document.documentElement.innerText) || "";
  const matches = (el, q) => (nameOf(el) + " " + (el.getAttribute("title") || "")).toLowerCase().includes(q);

  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

  const tools = {
    outline({ viewport }) {
      const all = listed(viewport);
      const items = all.slice(0, MAX_ITEMS).map(([el, role]) => itemOf(el, role));
      const w = where();
      return { url: location.href, title: document.title, width: innerWidth, height: innerHeight, scroll_y: w.scrollY, scroll_height: w.scrollHeight, items, more: Math.max(0, all.length - MAX_ITEMS) };
    },
    text({ target }) {
      const el = target ? resolve(target) : null;
      const t = el ? el.innerText || el.textContent || "" : pageText();
      return { text: t.length > MAX_TEXT ? t.slice(0, MAX_TEXT) : t, cut: t.length > MAX_TEXT, url: location.href, title: document.title };
    },
    find({ query }) {
      const q = String(query).toLowerCase().trim();
      const hits = [];
      const seen = new Set();
      for (const [el, role] of listed(false)) {
        if (matches(el, q)) {
          hits.push(itemOf(el, role));
          seen.add(el);
        }
      }
      // Plain text: the smallest element holding it.
      const tw = document.createTreeWalker(document.body || document.documentElement, NodeFilter.SHOW_TEXT);
      let n;
      while ((n = tw.nextNode())) {
        if (!n.data.toLowerCase().includes(q)) continue;
        const el = n.parentElement;
        if (!el || seen.has(el) || [...seen].some((s) => s.contains(el)) || !shown(el)) continue;
        if (hits.length > 200) break;
        seen.add(el);
        hits.push({ ref: refOf(el), role: "text", name: squash(el.innerText || n.data, 160), states: [], off: !inView(el) });
      }
      return { items: hits.slice(0, MAX_FIND), more: Math.max(0, hits.length - MAX_FIND) };
    },
    click({ target, double }) {
      return click(resolve(target), target, double);
    },
    fill({ target, value }) {
      return fill(resolve(target), value);
    },
    type({ text }) {
      const el = document.activeElement;
      if (!editable(el)) throw new Error("nothing focused takes text: `fill` a field, or `click` one first");
      insert(el, text);
      return { did: `Typed ${text.length} characters into ${describe(el)}` };
    },
    key({ key: k }) {
      return key(k);
    },
    scroll({ to }) {
      if (to && typeof to === "object" && to.element) {
        const el = resolve(to.element);
        el.scrollIntoView({ block: "center", behavior: "instant" });
        return { did: `Scrolled ${describe(el)} into view` };
      }
      const s = scroller();
      if (to === "top") s.scrollTop = 0;
      else if (to === "bottom") s.scrollTop = s.scrollHeight;
      else s.scrollBy(0, (to === "up" ? -1 : 1) * innerHeight * 0.8);
      const w = where();
      return { did: `Scrolled ${to}: at ${w.scrollY} of ${w.scrollHeight}` };
    },
    async wait({ text, gone, selector, url, secs }) {
      const until = Date.now() + secs * 1000;
      const ok = () =>
        document.readyState === "complete" &&
        (!text || pageText().includes(text)) &&
        (!gone || !pageText().includes(gone)) &&
        (!selector || document.querySelector(selector)) &&
        (!url || location.href.includes(url));
      while (!ok()) {
        if (Date.now() > until) {
          const what = [text && `text "${text}"`, gone && `"${gone}" to go`, selector && `selector ${selector}`, url && `a URL with ${url}`].filter(Boolean).join(" and ") || "the page to load";
          throw new Error(`timed out after ${secs}s waiting for ${what}`);
        }
        await sleep(150);
      }
      return { did: "Done waiting", url: location.href, title: document.title };
    },
    where() {
      return { url: location.href, title: document.title, ready: document.readyState, width: innerWidth, height: innerHeight };
    },
  };

  window.__clashAgent = {
    async run(op, args) {
      try {
        const tool = tools[op];
        if (!tool) return { error: `unknown tool ${op}` };
        return await tool(args || {});
      } catch (e) {
        return { error: String((e && e.message) || e) };
      }
    },
  };
}
