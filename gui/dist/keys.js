// Keys read the same on every keyboard layout, for the desktop and the phone page.
(function () {
  /// The digit a key event stands for, "0"–"9", or "" when it is none. The
  /// physical key decides (`code`), so ⌘& on AZERTY is ⌘1; `key` is the fallback
  /// where no code is given (some on-screen keyboards).
  function keyDigit(e) {
    const m = /^(?:Digit|Numpad)([0-9])$/.exec((e && e.code) || "");
    if (m) return m[1];
    const k = (e && e.key) || "";
    return /^[0-9]$/.test(k) ? k : "";
  }

  /// Whether a key event is "/". On layouts where "/" is a shifted key (AZERTY:
  /// ⇧ and ":"), a modifier makes the event carry the unshifted character.
  function slashKey(e) {
    return e.key === "/" || (e.shiftKey && e.key === ":");
  }

  /// Whether a key belongs to a composition (an accent, an IME, a suggestion):
  /// its Enter picks a word and sends nothing. WebKit ends the composition
  /// before that Enter, which only its keyCode 229 still tells apart.
  function composingKey(e) {
    return !!(e && (e.isComposing || e.keyCode === 229));
  }

  /// Whether typing is done on an on-screen keyboard, which has no ⇧↵.
  function touchKeyboard() {
    return typeof matchMedia === "function" && matchMedia("(pointer: coarse)").matches;
  }

  const api = { keyDigit, slashKey, composingKey, touchKeyboard };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
