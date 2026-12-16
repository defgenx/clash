// What `clash browser console` reads: the page's console and uncaught
// errors since it loaded, in a ring the page world keeps (docs/gui.md →
// Agents in the browser). Installed in every browser tab at document start.
(() => {
  if (window.__clashConsole) return;
  const MAX = 200;
  const ring = { entries: [], dropped: 0 };
  Object.defineProperty(window, "__clashConsole", { value: ring, enumerable: false });
  const text = (args) =>
    args
      .map((a) => {
        if (typeof a === "string") return a;
        // WebKit's stack leaves the message out.
        if (a instanceof Error) return `${a.name}: ${a.message}${a.stack ? "\n" + a.stack : ""}`;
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
