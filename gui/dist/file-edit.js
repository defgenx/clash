// The in-app file editor's decisions — pure, no DOM.
//
// The editor is a transparent <textarea> over highlighted code (app.js,
// *File preview tabs*). Everything it decides lives here: what a key does to
// the text and selection, the undo history, the line-ending round trip and
// how a refused save is read.
//
// An edit is `{ text, start, end }`: the whole text and the selection.
//
// Loaded before app.js (plain script, no build step) and unit-tested with
// `node --test gui/tests/`.
(function () {
  const TAB_SIZE = 4;
  // Mirrors `application::explorer::CHANGED_ON_DISK`.
  const CHANGED_ON_DISK = "changed-on-disk:";

  /// The line ending a file uses, by majority; LF for a file with none.
  function eolOf(text) {
    const crlf = (String(text).match(/\r\n/g) || []).length;
    const lf = (String(text).match(/\n/g) || []).length - crlf;
    return crlf > lf ? "\r\n" : "\n";
  }

  /// What the textarea holds: LF only (a textarea normalizes on its own, and
  /// offsets must agree with it).
  function toEditorText(text) {
    return String(text ?? "").replace(/\r\n?/g, "\n");
  }

  /// What is written back: the editor's LF text in the file's own ending.
  function toFileText(text, eol) {
    return eol === "\r\n" ? text.replace(/\n/g, "\r\n") : text;
  }

  /// One indentation step for this file: a tab, or the smallest run of
  /// leading spaces any line uses. Two spaces when nothing is indented.
  function detectIndent(text) {
    let spaces = 0;
    let tabs = 0;
    let min = 0;
    for (const line of String(text).split("\n", 2000)) {
      if (line[0] === "\t") tabs++;
      else if (line[0] === " ") {
        const n = line.length - line.trimStart().length;
        if (n === line.length) continue; // whitespace only
        spaces++;
        if (n > 1 && (!min || n < min)) min = n;
      }
    }
    if (tabs > spaces) return "\t";
    return " ".repeat(min && min <= 8 ? min : 2);
  }

  const lineStart = (text, pos) => text.lastIndexOf("\n", pos - 1) + 1;
  function lineEnd(text, pos) {
    const i = text.indexOf("\n", pos);
    return i < 0 ? text.length : i;
  }

  /// Replace the selection with `str`, caret after it.
  function insertText(s, str) {
    const text = s.text.slice(0, s.start) + str + s.text.slice(s.end);
    const at = s.start + str.length;
    return { text, start: at, end: at };
  }

  /// Visual column of `pos` on its line, tabs expanded.
  function columnAt(text, pos) {
    let col = 0;
    for (let i = lineStart(text, pos); i < pos; i++) {
      col = text[i] === "\t" ? col + TAB_SIZE - (col % TAB_SIZE) : col + 1;
    }
    return col;
  }

  /// Zero-based line and visual column of `pos`.
  function caretPosition(text, pos) {
    let line = 0;
    for (let i = text.indexOf("\n"); i >= 0 && i < pos; i = text.indexOf("\n", i + 1)) line++;
    return { line, col: columnAt(text, pos) };
  }

  // The lines a selection touches: [from, to) in text offsets. A selection
  // ending right at a line's start does not include that line.
  function selectedLines(s) {
    const from = lineStart(s.text, s.start);
    const last = s.end > s.start && s.text[s.end - 1] === "\n" ? s.end - 1 : s.end;
    return { from, to: lineEnd(s.text, last) };
  }

  /// Indent every line the selection touches by one `unit`.
  function indentLines(s, unit) {
    const { from, to } = selectedLines(s);
    const lines = s.text.slice(from, to).split("\n");
    const out = lines.map((l) => (l.length ? unit + l : l));
    const block = out.join("\n");
    const firstGrew = out[0].length - lines[0].length;
    return {
      text: s.text.slice(0, from) + block + s.text.slice(to),
      start: s.start + firstGrew,
      end: s.end + (block.length - (to - from)),
    };
  }

  /// Remove one `unit` (or what leading whitespace there is, up to one step)
  /// from every line the selection touches.
  function outdentLines(s, unit) {
    const { from, to } = selectedLines(s);
    const width = unit === "\t" ? TAB_SIZE : unit.length;
    const lines = s.text.slice(from, to).split("\n");
    const cut = lines.map((l) => {
      if (l[0] === "\t") return 1;
      let n = 0;
      while (n < width && l[n] === " ") n++;
      return n;
    });
    const block = lines.map((l, i) => l.slice(cut[i])).join("\n");
    const removed = cut.reduce((a, b) => a + b, 0);
    // The caret never moves before its line's start.
    const start = Math.max(from, s.start - cut[0]);
    return {
      text: s.text.slice(0, from) + block + s.text.slice(to),
      start,
      end: Math.max(start, s.end - removed),
    };
  }

  /// Tab: indent the selected lines when the selection spans lines, outdent
  /// with Shift, otherwise insert one step (spaces go to the next stop).
  function tabKey(s, unit, shift = false) {
    if (shift) return outdentLines(s, unit);
    if (s.text.slice(s.start, s.end).includes("\n")) return indentLines(s, unit);
    if (unit === "\t") return insertText(s, "\t");
    const col = columnAt(s.text, s.start);
    return insertText(s, " ".repeat(unit.length - (col % unit.length)));
  }

  /// Enter: a new line carrying the current line's indentation, one step
  /// deeper after an opening bracket.
  function enterKey(s, unit) {
    const from = lineStart(s.text, s.start);
    const before = s.text.slice(from, s.start);
    const indent = before.match(/^[ \t]*/)[0];
    const deeper = /[{[(]\s*$/.test(before) ? unit : "";
    return insertText(s, "\n" + indent + deeper);
  }

  /// Number of lines the gutter shows (a trailing newline opens a last one).
  function lineCount(text) {
    let n = 1;
    for (let i = text.indexOf("\n"); i >= 0; i = text.indexOf("\n", i + 1)) n++;
    return n;
  }

  // Typing within this window extends the current undo step.
  const COALESCE_MS = 800;
  const HISTORY_LIMIT = 400;

  /// Undo history over edits. The editor keeps its own because clash's paste
  /// and cut assign `value`, which empties the field's native undo stack.
  function createHistory(initial) {
    let past = [];
    let future = [];
    let current = initial;
    let lastKind = null;
    let lastAt = 0;
    return {
      /// `kind` "type" marks plain typing, which coalesces into one step.
      record(edit, kind = "edit", now = Date.now()) {
        if (edit.text === current.text) {
          current = edit; // a selection move is not a step
          return;
        }
        const joins = kind === "type" && lastKind === "type" && now - lastAt < COALESCE_MS;
        if (!joins) {
          past.push(current);
          if (past.length > HISTORY_LIMIT) past.shift();
        }
        current = edit;
        future = [];
        lastKind = kind;
        lastAt = now;
      },
      undo() {
        if (!past.length) return null;
        future.push(current);
        current = past.pop();
        lastKind = null;
        return current;
      },
      redo() {
        if (!future.length) return null;
        past.push(current);
        current = future.pop();
        lastKind = null;
        return current;
      },
      get current() {
        return current;
      },
    };
  }

  // Past this many matches the count says "1000+" and only those are marked.
  const MAX_MATCHES = 1000;

  /// Start offsets of every match of `query` in `text`, single-line queries
  /// only (a newline would cross the line boxes the marks are drawn on).
  /// Case-insensitive unless the query has an upper-case letter (smart case).
  function findMatches(text, query) {
    const q = String(query || "");
    if (!q || q.includes("\n")) return [];
    const smart = q !== q.toLowerCase();
    const hay = smart ? text : text.toLowerCase();
    const needle = smart ? q : q.toLowerCase();
    const out = [];
    for (let i = hay.indexOf(needle); i >= 0 && out.length < MAX_MATCHES; i = hay.indexOf(needle, i + needle.length)) {
      out.push(i);
    }
    return out;
  }

  /// Index of the match to go to from `pos`: the first at or after it going
  /// forward (`dir` 1), the last before it going back; wraps around. -1 when
  /// there is none.
  function nextMatch(matches, pos, dir = 1) {
    if (!matches.length) return -1;
    if (dir > 0) {
      const i = matches.findIndex((m) => m >= pos);
      return i < 0 ? 0 : i;
    }
    for (let i = matches.length - 1; i >= 0; i--) if (matches[i] < pos) return i;
    return matches.length - 1;
  }

  /// The count line of the find bar.
  function matchLabel(matches, current) {
    if (!matches.length) return "no results";
    const total = matches.length >= MAX_MATCHES ? `${MAX_MATCHES}+` : String(matches.length);
    return current >= 0 ? `${current + 1} of ${total}` : `${total} found`;
  }

  /// `12` or `12:5` (one-based line and column) → the text offset, clamped
  /// to the text; null when it is not a position.
  function gotoOffset(text, input) {
    const m = /^\s*(\d+)(?:\s*[:,]\s*(\d+))?\s*$/.exec(String(input || ""));
    if (!m) return null;
    const lines = text.split("\n");
    const line = Math.min(Math.max(Number(m[1]), 1), lines.length) - 1;
    let offset = 0;
    for (let i = 0; i < line; i++) offset += lines[i].length + 1;
    const col = Math.min(Math.max(Number(m[2] || 1), 1) - 1, lines[line].length);
    return offset + col;
  }

  /// Why a preview cannot be edited here, or null when it can.
  function editBlocker(preview) {
    if (!preview) return "nothing loaded";
    if (preview.kind !== "text" && preview.kind !== "markdown") return "only text files can be edited here";
    if (preview.lossy) return "not UTF-8 text — editing here would corrupt it";
    if (!preview.stamp) return "this file cannot be saved from here";
    return null;
  }

  /// A refused save: `changed` when the file moved under the editor (offer
  /// overwrite / reload), `failed` otherwise. `message` is what to show.
  function saveFailure(err) {
    const raw = String(err ?? "");
    if (raw.startsWith(CHANGED_ON_DISK)) {
      return { kind: "changed", message: raw.slice(CHANGED_ON_DISK.length).trim() };
    }
    return { kind: "failed", message: raw };
  }

  /// The toolbar's state line.
  function editStatus({ dirty, saving }) {
    if (saving) return "saving…";
    return dirty ? "● unsaved" : "saved";
  }

  const api = {
    TAB_SIZE,
    eolOf,
    toEditorText,
    toFileText,
    detectIndent,
    insertText,
    columnAt,
    caretPosition,
    indentLines,
    outdentLines,
    tabKey,
    enterKey,
    lineCount,
    createHistory,
    MAX_MATCHES,
    findMatches,
    nextMatch,
    matchLabel,
    gotoOffset,
    editBlocker,
    saveFailure,
    editStatus,
  };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
