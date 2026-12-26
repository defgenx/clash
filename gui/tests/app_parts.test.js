// node --test gui/tests/ — the desktop's wiring is split into gui/dist/app/*.js,
// classic scripts sharing one global scope. A function is hoisted only inside
// its own file, so a part's top-level code must never call a function of a
// part loaded after it: that would throw at boot in the webview, where the only
// symptom is a blank window.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const { appParts, DIST } = require("./app-src");

/// Run `files` in order in one context whose window, document and every other
/// page global is an inert stub. The names the parts declare are left
/// unresolved until declared, so one used too early — called, or only read,
/// as a listener passed by name is — is reported as the page would throw.
/// Returns the errors, one line per failing file.
function loadInOrder(files) {
  const srcs = files.map((f) => fs.readFileSync(path.join(DIST, f), "utf8"));
  // name → index of the first part declaring it
  const ours = new Map();
  srcs.forEach((s, i) => {
    const add = (n) => ours.has(n) || ours.set(n, i);
    for (const m of s.matchAll(/^(?:async\s+)?function\s*\*?\s*([A-Za-z_$][\w$]*)/gm)) add(m[1]);
    for (const m of s.matchAll(/^(?:const|let|var|class)\s+([A-Za-z_$][\w$]*)/gm)) add(m[1]);
    for (const m of s.matchAll(/^(?:const|let|var)\s*\{([^}]*)\}/gm))
      for (const p of m[1].split(",")) {
        const n = p.split(":").pop().trim();
        if (n) add(n);
      }
  });
  const realm = vm.runInNewContext("globalThis");
  const intrinsics = new Set(Object.getOwnPropertyNames(realm));
  // Absorbs every call, read and write; a never-settling thenable, so the
  // boot's awaits park instead of spinning.
  const stub = new Proxy(function () {}, {
    get(_, p) {
      if (p === Symbol.toPrimitive) return () => "";
      if (p === Symbol.iterator) return function* () {};
      if (p === "then") return () => stub;
      if (p === "length") return 0;
      return stub;
    },
    apply: () => stub,
    construct: () => stub,
    set: () => true,
  });
  const defined = {};
  const early = new Set(); // names read before the part declaring them ran
  let running = -1; // index of the part running
  const global = new Proxy(defined, {
    // undefined = not intercepted: the name resolves as in a real page —
    // where reading it is a ReferenceError, which vm would not raise.
    get(t, p) {
      if (p in t) return t[p];
      if (intrinsics.has(p)) return realm[p];
      if (typeof p === "symbol") return undefined;
      // Only a later part's name counts: some Node versions also read a
      // part's own names while declaring them.
      if (ours.has(p)) {
        if (ours.get(p) > running) early.add(`${files[running]}: ${p} is not defined yet`);
        return undefined;
      }
      return stub;
    },
    set(t, p, v) {
      t[p] = v;
      return true;
    },
    defineProperty(t, p, d) {
      Object.defineProperty(t, p, d);
      return true;
    },
    getOwnPropertyDescriptor: (t, p) => Object.getOwnPropertyDescriptor(t, p),
  });
  const ctx = vm.createContext(global);
  const errors = [];
  files.forEach((f, i) => {
    running = i;
    try {
      vm.runInContext(srcs[i], ctx, { filename: f });
    } catch (e) {
      errors.push(`${f}: ${e && e.message}`);
    }
  });
  return [...errors, ...early];
}

test("index.html loads every app part, each once, and nothing else lives in app/", () => {
  const parts = appParts();
  assert.ok(parts.length > 20, "the parts are listed");
  assert.equal(new Set(parts).size, parts.length);
  const onDisk = fs.readdirSync(path.join(DIST, "app")).map((f) => `app/${f}`).sort();
  assert.deepEqual([...parts].sort(), onDisk);
  assert.equal(parts[0], "app/core.js");
  assert.equal(parts[parts.length - 1], "app/boot.js");
});

test("no part's top-level code reaches a function of a part loaded after it", () => {
  assert.deepEqual(loadInOrder(appParts()), []);
});

test("the load check catches a part loaded too early", () => {
  const parts = appParts();
  const settings = parts.indexOf("app/settings.js");
  const early = [parts[settings], ...parts.filter((_, i) => i !== settings)];
  assert.ok(loadInOrder(early).some((e) => e.startsWith("app/settings.js:")));
});

test("no two shared modules put the same name on the window", () => {
  // The later script would silently replace the earlier one's function.
  // attention.js loads last and its parseStamp is the page's (docs/gui.md → *Attention inbox*).
  const known = ["parseStamp"];
  for (const page of ["index.html", "remote/index.html"]) {
    const owner = new Map();
    for (const [, src] of fs.readFileSync(path.join(DIST, page), "utf8").matchAll(/<script src="([\w-]+\.js)"/g)) {
      const file = path.join(DIST, src);
      if (!fs.existsSync(file) || !fs.readFileSync(file, "utf8").includes("Object.assign(window, api)")) continue;
      for (const name of Object.keys(require(file))) {
        assert.ok(!owner.has(name) || known.includes(name), `${page}: ${name} is in ${owner.get(name)} and ${src}`);
        owner.set(name, src);
      }
    }
    assert.ok(owner.size > 100, `${page}: the modules were read`);
  }
});

test("a resize of the panes is observed only once every part is loaded", () => {
  const part = (f) => fs.readFileSync(path.join(DIST, f), "utf8");
  const files = appParts();
  const last = files[files.length - 1];
  assert.match(part(last), /^new ResizeObserver\(\(\) => syncBrowserWebviews\(\)\)/m);
  for (const f of files.slice(0, -1)) assert.doesNotMatch(part(f), /^new ResizeObserver\(/m, `${f} observes before the page is whole`);
});
