// The in-app file editor's decisions — pure, no DOM.
//
// The editor is a transparent <textarea> over highlighted code
// (app/files.js, *File preview tabs*). Everything it decides lives here: what a key does to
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
  /// deeper after an opening bracket. Between a bracket pair the closer goes
  /// to a line of its own.
  function enterKey(s, unit) {
    const from = lineStart(s.text, s.start);
    const before = s.text.slice(from, s.start);
    const indent = before.match(/^[ \t]*/)[0];
    const opener = before.slice(-1);
    if (s.start === s.end && BRACKETS[opener] && s.text[s.end] === BRACKETS[opener]) {
      const head = "\n" + indent + unit;
      const text = s.text.slice(0, s.start) + head + "\n" + indent + s.text.slice(s.end);
      const at = s.start + head.length;
      return { text, start: at, end: at };
    }
    const deeper = /[{[(]\s*$/.test(before) ? unit : "";
    return insertText(s, "\n" + indent + deeper);
  }

  const BRACKETS = { "(": ")", "[": "]", "{": "}" };
  const QUOTES = new Set(['"', "'", "`"]);
  const CLOSERS = new Set([")", "]", "}"]);
  const isWordChar = (c) => !!c && /[\w$]/.test(c);

  /// A typed bracket or quote: closes itself, wraps a selection, and a closer
  /// typed in front of the same closer steps over it. Null when the key does
  /// what it always does.
  function typeChar(s, ch) {
    const close = BRACKETS[ch] || (QUOTES.has(ch) ? ch : null);
    const next = s.text[s.end];
    if (s.start !== s.end) {
      if (!close) return null;
      const inner = s.text.slice(s.start, s.end);
      return {
        text: s.text.slice(0, s.start) + ch + inner + close + s.text.slice(s.end),
        start: s.start + 1,
        end: s.end + 1,
      };
    }
    if ((CLOSERS.has(ch) || QUOTES.has(ch)) && next === ch) {
      return { text: s.text, start: s.start + 1, end: s.start + 1 };
    }
    if (!close) return null;
    const prev = s.text[s.start - 1];
    // A bracket closes itself before a gap; a quote also needs one behind it
    // (so an apostrophe stays an apostrophe).
    const gapAfter = !next || /[\s)\]},;:]/.test(next);
    if (!gapAfter || (QUOTES.has(ch) && (isWordChar(prev) || prev === ch))) return null;
    return { text: s.text.slice(0, s.start) + ch + close + s.text.slice(s.end), start: s.start + 1, end: s.start + 1 };
  }

  /// Backspace between an empty pair removes both; in a line's leading spaces
  /// it goes back one indentation step. Null for a plain backspace.
  function backspaceKey(s, unit) {
    if (s.start !== s.end || s.start === 0) return null;
    const prev = s.text[s.start - 1];
    const pair = BRACKETS[prev] || (QUOTES.has(prev) ? prev : null);
    if (pair && s.text[s.start] === pair) {
      return { text: s.text.slice(0, s.start - 1) + s.text.slice(s.start + 1), start: s.start - 1, end: s.start - 1 };
    }
    const from = lineStart(s.text, s.start);
    const lead = s.text.slice(from, s.start);
    if (unit === "\t" || lead.length < 2 || /[^ ]/.test(lead)) return null;
    const cut = lead.length % unit.length || unit.length;
    return { text: s.text.slice(0, s.start - cut) + s.text.slice(s.start), start: s.start - cut, end: s.start - cut };
  }

  // Comment marks by file extension: line comments, or a wrapping pair where
  // the language has no line comment.
  const COMMENT_MARKS = new Map();
  for (const [open, close, exts] of [
    ["//", "", "rs js mjs cjs jsx ts tsx go java kt kts swift c h cc cpp cxx hpp cs m php scala dart zig proto jsonc json5 scss less sass v gradle groovy"],
    ["#", "", "py rb sh bash zsh fish pl r yaml yml toml ini cfg conf ex exs nim tf dockerfile makefile mk gitignore env properties ps1 graphql gql"],
    ["--", "", "sql lua hs elm"],
    [";", "", "clj cljs lisp el scm asm s"],
    ["%", "", "tex erl"],
    ["/*", "*/", "css"],
    ["<!--", "-->", "html htm xml svg vue svelte md markdown mdx"],
  ])
    for (const e of exts.split(" ")) COMMENT_MARKS.set(e, { open, close });

  /// `{ open, close }` for a file's comments, null when the kind is unknown
  /// or has none (JSON).
  function commentMarks(path) {
    const name = String(path || "").split("/").pop().toLowerCase();
    const dot = name.lastIndexOf(".");
    return COMMENT_MARKS.get(dot >= 0 ? name.slice(dot + 1) : name) || null;
  }

  /// Comment the lines the selection touches, or uncomment them when every
  /// one already is. Blank lines are left alone.
  function toggleComment(s, marks) {
    if (!marks) return null;
    const { open, close } = marks;
    const { from, to } = selectedLines(s);
    const lines = s.text.slice(from, to).split("\n");
    const live = lines.filter((l) => l.trim());
    if (!live.length) return null;
    const indentOf = (l) => l.length - l.trimStart().length;
    const isOn = (l) => l.trimStart().startsWith(open) && (!close || l.trimEnd().endsWith(close));
    const all = live.every(isOn);
    const col = Math.min(...live.map(indentOf));
    const out = lines.map((l) => {
      if (!l.trim()) return l;
      if (all) {
        const i = indentOf(l);
        let rest = l.slice(i + open.length);
        if (rest[0] === " ") rest = rest.slice(1);
        if (close) rest = rest.trimEnd().slice(0, -close.length).replace(/ $/, "");
        return l.slice(0, i) + rest;
      }
      return l.slice(0, col) + open + " " + l.slice(col) + (close ? " " + close : "");
    });
    const block = out.join("\n");
    const text = s.text.slice(0, from) + block + s.text.slice(to);
    if (s.start !== s.end) return { text, start: from, end: from + block.length };
    // The caret stays on its character.
    const within = s.start - from;
    const delta = out[0].length - lines[0].length;
    const mark = all ? indentOf(lines[0]) : col;
    const at = within <= mark ? within : Math.max(mark, within + (close && !all ? open.length + 1 : close ? -(open.length + 1) : delta));
    return { text, start: from + Math.min(at, out[0].length), end: from + Math.min(at, out[0].length) };
  }

  /// Duplicate the selection after itself, or the caret's line below it.
  function duplicateLines(s) {
    if (s.start !== s.end) {
      const sel = s.text.slice(s.start, s.end);
      return { text: s.text.slice(0, s.end) + sel + s.text.slice(s.end), start: s.end, end: s.end + sel.length };
    }
    const from = lineStart(s.text, s.start);
    const to = lineEnd(s.text, s.start);
    const line = s.text.slice(from, to);
    const at = s.start + line.length + 1;
    return { text: s.text.slice(0, to) + "\n" + line + s.text.slice(to), start: at, end: at };
  }

  /// Move the lines the selection touches one line up (`dir` -1) or down.
  /// Null at the edge of the text.
  function moveLines(s, dir) {
    const { from, to } = selectedLines(s);
    if (dir < 0) {
      if (from === 0) return null;
      const prevFrom = lineStart(s.text, from - 1);
      const prev = s.text.slice(prevFrom, from - 1);
      const block = s.text.slice(from, to);
      const shift = prev.length + 1;
      return {
        text: s.text.slice(0, prevFrom) + block + "\n" + prev + s.text.slice(to),
        start: s.start - shift,
        end: s.end - shift,
      };
    }
    if (to >= s.text.length) return null;
    const nextTo = lineEnd(s.text, to + 1);
    const next = s.text.slice(to + 1, nextTo);
    const block = s.text.slice(from, to);
    const shift = next.length + 1;
    return {
      text: s.text.slice(0, from) + next + "\n" + block + s.text.slice(nextTo),
      start: s.start + shift,
      end: s.end + shift,
    };
  }

  /// Delete the lines the selection touches; the caret lands on the line that
  /// takes their place.
  function deleteLines(s) {
    const { from, to } = selectedLines(s);
    if (to < s.text.length) return { text: s.text.slice(0, from) + s.text.slice(to + 1), start: from, end: from };
    const cut = Math.max(0, from - 1);
    const text = s.text.slice(0, cut);
    const at = lineStart(text, cut);
    return { text, start: at, end: at };
  }

  /// The identifier around `pos`: `{ start, end, word }`, or null on anything
  /// else.
  function wordAt(text, pos) {
    let start = pos;
    let end = pos;
    while (start > 0 && isWordChar(text[start - 1])) start--;
    while (end < text.length && isWordChar(text[end])) end++;
    if (start === end || /\d/.test(text[start])) return null;
    return { start, end, word: text.slice(start, end) };
  }

  // How far a bracket's partner is looked for.
  const BRACKET_SCAN = 20000;

  /// The bracket next to the caret and its partner, `[a, b]` as offsets, or
  /// null. Counts brackets only: one inside a string can mislead it.
  function matchingBracket(text, pos) {
    for (const at of [pos, pos - 1]) {
      const ch = text[at];
      if (BRACKETS[ch]) {
        let depth = 0;
        const stop = Math.min(text.length, at + BRACKET_SCAN);
        for (let i = at; i < stop; i++) {
          if (text[i] === ch) depth++;
          else if (text[i] === BRACKETS[ch] && --depth === 0) return [at, i];
        }
        return null;
      }
      if (CLOSERS.has(ch)) {
        const open = Object.keys(BRACKETS).find((k) => BRACKETS[k] === ch);
        let depth = 0;
        const stop = Math.max(0, at - BRACKET_SCAN);
        for (let i = at; i >= stop; i--) {
          if (text[i] === ch) depth++;
          else if (text[i] === open && --depth === 0) return [i, at];
        }
        return null;
      }
    }
    return null;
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

  /// Replace the selected match with `by` and select what follows it, so the
  /// next press replaces that one. Null when the selection is not a match.
  function replaceMatch(s, matches, len, by) {
    if (!matches.includes(s.start) || s.end - s.start !== len) return null;
    const text = s.text.slice(0, s.start) + by + s.text.slice(s.end);
    const at = s.start + by.length;
    return { text, start: at, end: at };
  }

  /// Replace every match (start offsets, each `len` long) with `by`.
  function replaceAll(s, matches, len, by) {
    if (!matches.length) return null;
    let text = "";
    let from = 0;
    let caret = s.start;
    for (const m of matches) {
      text += s.text.slice(from, m) + by;
      from = m + len;
      if (m < s.start) caret += by.length - Math.min(len, s.start - m);
    }
    text += s.text.slice(from);
    const at = Math.max(0, Math.min(caret, text.length));
    return { text, start: at, end: at };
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

  /// Where the caret goes for a place asked of a file: `{ offset, len }`, or
  /// a one-based `line` with a zero-based `col` and a `len`. `{ start, end }`
  /// clamped to the text, or null when no place is named.
  function caretFor(text, place) {
    if (!place) return null;
    let start = null;
    if (place.offset != null) start = Math.max(0, Math.min(Number(place.offset) || 0, text.length));
    else if (place.line) start = gotoOffset(text, `${place.line}:${(Number(place.col) || 0) + 1}`);
    if (start === null) return null;
    return { start, end: Math.min(text.length, start + Math.max(0, Number(place.len) || 0)) };
  }

  /// Why a file cannot be edited here, or null when it can.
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

  /// The editor's footer: where the caret is, what is selected, and how the
  /// file is written.
  function editorFooter({ text, start, end, indent, eol, language }) {
    const { line, col } = caretPosition(text, end);
    const out = [`Ln ${line + 1}, Col ${col + 1}`];
    if (end !== start) {
      const sel = text.slice(Math.min(start, end), Math.max(start, end));
      const rows = sel.split("\n").length;
      out.push(rows > 1 ? `${rows} lines selected` : `${sel.length} selected`);
    }
    out.push(indent === "\t" ? "Tabs" : `Spaces: ${indent.length}`);
    out.push(eol === "\r\n" ? "CRLF" : "LF");
    if (language) out.push(language);
    return out;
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
    typeChar,
    backspaceKey,
    commentMarks,
    toggleComment,
    duplicateLines,
    moveLines,
    deleteLines,
    wordAt,
    matchingBracket,
    lineCount,
    createHistory,
    MAX_MATCHES,
    findMatches,
    nextMatch,
    matchLabel,
    replaceMatch,
    replaceAll,
    gotoOffset,
    caretFor,
    editBlocker,
    saveFailure,
    editStatus,
    editorFooter,
  };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
