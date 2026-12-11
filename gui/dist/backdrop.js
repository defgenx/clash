// The backdrop of an animated theme, shared by the desktop and the phone page:
// up to three drifting layers and a glow. With the living backdrop on, its tempo follows
// what the agents are doing (docs/gui.md → *Living backdrop*).
(function () {
  "use strict";

  const CALM_RATE = 0.3; // nothing at work: barely drifting
  const BUSY_STEP = 0.35; // each further session at work adds this much
  const MAX_RATE = 2.2;

  /// Whether a session is at work: thinking, running, starting, or at its
  /// prompt while its background jobs still run.
  function atWork(s) {
    if (!(s.is_running || s.status === "Starting")) return false;
    if (s.status === "Thinking" || s.status === "Running" || s.status === "Starting") return true;
    const bg = s.background;
    return s.status === "Waiting" && !!bg && (Number(bg.shells) || 0) + (Number(bg.tasks) || 0) + (Number(bg.teammates) || 0) > 0;
  }

  /// What the sessions add up to: `calm` (nothing at work), `busy` or `needs`
  /// (a session holds a tool call for your approval), with the layers'
  /// playback rate.
  function backdropMood(sessions) {
    let working = 0;
    let needs = 0;
    for (const s of sessions || []) {
      if (!s) continue;
      if (s.is_running && s.status === "Prompting") needs += 1;
      else if (atWork(s)) working += 1;
    }
    const rate = working ? Math.min(MAX_RATE, 1 + BUSY_STEP * (working - 1)) : CALM_RATE;
    return { mood: needs ? "needs" : working ? "busy" : "calm", rate, working, needs };
  }

  /// One step of the tempo ramp: an eighth of the way to the target, so a
  /// change of mood eases in over a second or two instead of cutting.
  function rampStep(rate, target) {
    const next = rate + (target - rate) / 8;
    return Math.abs(target - next) < 0.01 ? target : next;
  }

  /// The layers, made once per page, and the driver of their tempo.
  /// `update(mood)` takes `backdropMood`'s answer, or null when the backdrop
  /// is not living (no animated theme, or the setting off): plain tempo, no glow.
  function create(doc) {
    let root = doc.getElementById("fx-backdrop");
    if (!root) {
      root = doc.createElement("div");
      root.id = "fx-backdrop";
      root.setAttribute("aria-hidden", "true");
      for (const cls of ["fx-back", "fx-mid", "fx-front", "fx-glow"]) {
        const layer = doc.createElement("div");
        layer.className = cls;
        root.appendChild(layer);
      }
      doc.body.prepend(root);
    }
    const html = doc.documentElement;
    let rate = 1;
    let target = 1;
    let timer = null;

    // Changing the theme's motion restarts its animations at rate 1, so the
    // rate is set on whatever animations run now.
    const apply = () => {
      for (const el of root.querySelectorAll(".fx-back, .fx-mid, .fx-front")) {
        for (const a of el.getAnimations ? el.getAnimations() : []) {
          if (a.updatePlaybackRate) a.updatePlaybackRate(rate);
          else a.playbackRate = rate;
        }
      }
    };
    const tick = () => {
      rate = rampStep(rate, target);
      apply();
      if (rate === target) {
        clearInterval(timer);
        timer = null;
      }
    };

    return {
      update(mood) {
        html.classList.toggle("fx-needs", !!(mood && mood.mood === "needs"));
        target = mood ? mood.rate : 1;
        if (rate !== target && !timer) timer = setInterval(tick, 120);
      },
      refresh: apply,
    };
  }

  const api = { backdropMood, rampStep, create, CALM_RATE, MAX_RATE };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  if (typeof window !== "undefined") window.Backdrop = api;
})();
