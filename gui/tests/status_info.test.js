// node --test gui/tests/ — status-info.js's shared text helpers.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { escapeHtml } = require("../dist/status-info.js");

test("escapeHtml is safe in element content and in attribute values", () => {
  assert.equal(escapeHtml(`<a href="x" title='y'>&</a>`), "&lt;a href=&quot;x&quot; title=&#39;y&#39;&gt;&amp;&lt;/a&gt;");
  assert.equal(escapeHtml(42), "42");
});

test("no page module carries an HTML escaper of its own", () => {
  const dist = path.join(__dirname, "..", "dist");
  const files = [
    ...fs.readdirSync(dist).filter((f) => f.endsWith(".js")),
    ...fs.readdirSync(path.join(dist, "remote")).filter((f) => f.endsWith(".js")).map((f) => `remote/${f}`),
  ].filter((f) => f !== "status-info.js");
  for (const f of files) {
    const src = fs.readFileSync(path.join(dist, f), "utf8");
    assert.doesNotMatch(src, /function escapeHtml\s*\(/, `${f} defines escapeHtml; use status-info.js's`);
  }
});
