// node --test gui/tests/*.test.js — keys read the same on every keyboard layout.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const K = require("../dist/keys.js");

test("a digit is the physical key, whatever the layout types", () => {
  // AZERTY: the 1 key types "&", with ⌘ held as well.
  assert.equal(K.keyDigit({ code: "Digit1", key: "&" }), "1");
  assert.equal(K.keyDigit({ code: "Digit0", key: "à" }), "0");
  assert.equal(K.keyDigit({ code: "Numpad7", key: "7" }), "7");
  // No code (some on-screen keyboards): the typed character.
  assert.equal(K.keyDigit({ key: "4" }), "4");
  assert.equal(K.keyDigit({ code: "KeyA", key: "a" }), "");
  assert.equal(K.keyDigit({ code: "", key: "&" }), "");
  assert.equal(K.keyDigit(null), "");
});

test("a slash is a slash on a layout that shifts it", () => {
  assert.ok(K.slashKey({ key: "/" }));
  assert.ok(K.slashKey({ key: ":", shiftKey: true }));
  assert.ok(!K.slashKey({ key: ":" }));
});

test("no handler reads a digit from the typed character, and both pages load the helper", () => {
  const dist = path.join(__dirname, "..", "dist");
  const files = [...fs.readdirSync(dist).filter((f) => f.endsWith(".js")), ...fs.readdirSync(path.join(dist, "app")).map((f) => `app/${f}`)];
  const bad = [];
  for (const f of files) {
    const src = fs.readFileSync(path.join(dist, f), "utf8");
    if (/e\.key >= "[0-9]"|\/\^\[[0-9]-9\]\$\/\.test\(e\.key\)|Number\(e\.key\)|e\.key === "[0-9]"/.test(src)) bad.push(f);
  }
  assert.deepEqual(bad, []);
  for (const page of ["index.html", "remote/index.html"])
    assert.match(fs.readFileSync(path.join(dist, page), "utf8"), /<script src="keys\.js"><\/script>/, page);
});

test("a key of a composition is told apart, WebKit's late Enter included", () => {
  assert.equal(K.composingKey({ key: "Enter", isComposing: true }), true);
  assert.equal(K.composingKey({ key: "Enter", isComposing: false, keyCode: 229 }), true);
  assert.equal(K.composingKey({ key: "Enter", keyCode: 13 }), false);
  assert.equal(K.composingKey(null), false);
});
