// What `clash browser console` reads: the page's console and uncaught
// errors since it loaded, in a ring the page world keeps (docs/gui.md →
// Agents in the browser), on every page an agent touches. MAX matches
// `MAX_CONSOLE` in `application::browser_agent`.
(() => {
  if (window.__clashConsole) return;
  const MAX = 200;
  const ring = { entries: [], dropped: 0 };
  Object.defineProperty(window, "__clashConsole", { value: ring, enumerable: false });
  const text = (args) =>
    args
      .map((a) => {
        if (typeof a === "string") return a;
        if (a instanceof Error) {
          // Chrome's stack starts with the message, WebKit's leaves it out.
          const head = `${a.name}: ${a.message}`;
          return a.stack && a.stack.startsWith(head) ? a.stack : `${head}${a.stack ? "\n" + a.stack : ""}`;
        }
        try {
          return JSON.stringify(a);
        } catch (e) {
          return String(a);
        }
      })
      .join(" ")
      .slice(0, 2000);
  const push = (level, args) => {
    ring.entries.push({ level, text: text(args) });
    if (ring.entries.length > MAX) {
      ring.entries.shift();
      ring.dropped++;
    }
  };
  for (const level of ["log", "info", "warn", "error", "debug"]) {
    const orig = console[level];
    console[level] = function (...args) {
      push(level, args);
      return orig.apply(this, args);
    };
  }
  addEventListener("error", (e) =>
    push("error", [e.error instanceof Error ? e.error : `${e.message || "error"} (${e.filename || "?"}:${e.lineno || 0})`]),
  );
  addEventListener("unhandledrejection", (e) => push("error", ["unhandled rejection:", e.reason]));
})();
