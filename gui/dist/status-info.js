// Status vocabulary, relative times and HTML escaping shared by the desktop
// GUI and the phone page (gui/dist/remote/), so both read the same.
(function () {
  "use strict";

  // Mirror of SessionStatus serde values (Stashed -> "idle", Done -> "done").
  // Same status vocabulary as the TUI (src/adapters/format.rs).
  function statusInfo(s) {
    if (s.is_running || s.status === "Starting") {
      switch (s.status) {
        case "Prompting":
          return { cls: "prompting", icon: "◆", label: "PROMPTING" };
        case "Waiting": {
          const bg = backgroundWords(s.background);
          if (bg) return { cls: "background", icon: "◐", label: "BACKGROUND", detail: `At its prompt; ${bg} still running` };
          return { cls: "waiting", icon: "◉", label: "WAITING", detail: "At its prompt, waiting for you" };
        }
        case "Thinking":
          return { cls: "thinking", icon: "◉", label: "THINKING" };
        case "Starting":
          return { cls: "starting", icon: "◔", label: "STARTING" };
        default:
          return { cls: "running", icon: "⟳", label: "RUNNING" };
      }
    }
    if (s.status === "Errored") return { cls: "errored", icon: "✗", label: "ERRORED" };
    if (s.status === "idle") return { cls: "stashed", icon: "○", label: "STASHED" };
    return { cls: "done", icon: "✓", label: "DONE" };
  }

  /// `1 shell, 2 background tasks, 2 teammates`; "" for none
  /// (`Session.background`). `background_words` in src/adapters/format.rs.
  function backgroundWords(bg) {
    if (!bg) return "";
    const part = (n, one, many) => (n > 0 ? `${n} ${n === 1 ? one : many}` : null);
    return [
      part(Number(bg.shells) || 0, "shell", "shells"),
      part(Number(bg.tasks) || 0, "background task", "background tasks"),
      part(Number(bg.teammates) || 0, "teammate", "teammates"),
    ].filter(Boolean).join(", ");
  }

  function statusClass(s) {
    return statusInfo(s).cls;
  }

  function sectionOf(s) {
    if (s.is_running || s.status === "Starting") return "ACTIVE";
    if (s.status === "Errored") return "FAILED";
    if (s.status === "idle") return "STASHED";
    return "DONE";
  }

  function displayName(s) {
    return s.name || s.summary || s.first_prompt || s.id.slice(0, 8);
  }

  function wfStatusInfo(status) {
    switch (status) {
      case "draft":
        return { cls: "wf-draft", icon: "○", label: "DRAFT" };
      case "planning":
        return { cls: "wf-active", icon: "◔", label: "PLANNING" };
      case "plan-review":
        return { cls: "wf-review", icon: "◆", label: "PLAN REVIEW" };
      case "changes-requested":
        return { cls: "wf-changes", icon: "↺", label: "CHANGES REQUESTED" };
      case "implementing":
        return { cls: "wf-active", icon: "⟳", label: "IMPLEMENTING" };
      case "reviewing":
        return { cls: "wf-active", icon: "⌕", label: "REVIEWING" };
      case "diff-review":
        return { cls: "wf-review", icon: "◆", label: "DIFF REVIEW" };
      case "pr-draft":
        return { cls: "wf-pr", icon: "⇄", label: "PR DRAFT" };
      case "pr-ready":
        return { cls: "wf-pr-ready", icon: "⇄", label: "PR READY" };
      case "done":
        return { cls: "wf-done", icon: "✓", label: "DONE" };
      case "abandoned":
        return { cls: "wf-dead", icon: "⌀", label: "ABANDONED" };
      default:
        return { cls: "wf-draft", icon: "?", label: String(status || "?").toUpperCase() };
    }
  }

  /// How each agent CLI (`Session.agent`) is named: the row badge, its
  /// tooltip, and the name used in prose.
  const AGENT_BADGES = {
    claude: { short: "CC", name: "Claude Code", title: "Runs on Claude Code" },
    omp: { short: "OMP", name: "OMP", title: "Runs on OMP (oh-my-pi)" },
    hermes: { short: "HM", name: "Hermes", title: "Runs on Hermes Agent" },
  };

  /// How long ago `at` (epoch millis or an ISO stamp) was: "just now",
  /// "5 min ago", "3 h ago", "2 d ago", "4 mo ago", "1 y ago"; "" when
  /// unknown. The one relative time of both pages; the TUI's is
  /// `application::time_words::ago` in the same words.
  function agoWords(at, now = Date.now()) {
    const t = typeof at === "number" ? at : Date.parse(at || "");
    if (!Number.isFinite(t) || t <= 0) return "";
    const s = Math.max(0, Math.floor((now - t) / 1000));
    if (s < 60) return "just now";
    if (s < 3600) return `${Math.floor(s / 60)} min ago`;
    if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
    const d = Math.floor(s / 86400);
    if (d < 30) return `${d} d ago`;
    if (d < 365) return `${Math.floor(d / 30)} mo ago`;
    return `${Math.floor(d / 365)} y ago`;
  }

  /// `21 s`, `4 min`, `2 h 5 min`.
  function runDuration(ms) {
    const s = Math.max(0, Math.round(ms / 1000));
    if (s < 60) return `${s} s`;
    const m = Math.round(s / 60);
    if (m < 60) return `${m} min`;
    return `${Math.floor(m / 60)} h${m % 60 ? ` ${m % 60} min` : ""}`;
  }

  /// A transcript step in one line: a command by what the agent said it is
  /// for, when it said so, else its verb and object. `current`: it is the
  /// step under way. `step_line` in src/application/activity.rs.
  function stepLine(step, current) {
    if (!step) return "";
    if (step.kind !== "say" && String(step.what || "").startsWith("`") && step.detail) return step.detail;
    return `${current ? step.doing : step.done} ${step.what || ""}`.trim();
  }

  /// What goes beside [`stepLine`]: the command itself when the line is its
  /// description, else the step's detail — never a text's whole body.
  function stepAside(step) {
    if (!step || step.kind === "say") return "";
    if (String(step.what || "").startsWith("`") && step.detail) return step.what;
    return step.detail || "";
  }

  /// The provider usage limit `s` stopped on, while it holds at `now`; null
  /// otherwise. `usage_limit::active` in src/application/usage_limit.rs.
  function usageLimit(s, now = Date.now()) {
    const l = s && s.limit;
    if (!l || !l.message) return null;
    return !l.resetsAt || l.resetsAt > now ? l : null;
  }

  /// Text made safe for HTML, in element content and in attribute values
  /// alike. The one escaper of both pages.
  function escapeHtml(s) {
    return String(s)
      .replaceAll("&", "&amp;")
      .replaceAll("<", "&lt;")
      .replaceAll(">", "&gt;")
      .replaceAll('"', "&quot;")
      .replaceAll("'", "&#39;");
  }

  const api = { statusInfo, statusClass, backgroundWords, sectionOf, displayName, wfStatusInfo, agoWords, runDuration, stepLine, stepAside, usageLimit, escapeHtml, AGENT_BADGES };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
