const test = require("node:test");
const assert = require("node:assert/strict");
const { loaderMarkup } = require("../dist/loader.js");

test("a loader says what it reads, as text", () => {
  const html = loaderMarkup('Reading <b>"x"</b>…');
  assert.match(html, /class="loader"/);
  assert.match(html, /role="status"/);
  assert.ok(html.includes("Reading &#60;b&#62;&#34;x&#34;&#60;/b&#62;…"));
  assert.ok(!html.includes("loader-skel"));
});

test("a list's loader carries placeholder cards, a bounded number", () => {
  assert.equal(loaderMarkup("x", { rows: 4 }).match(/<span><\/span>/g).length, 4);
  assert.equal(loaderMarkup("x", { rows: 50 }).match(/<span><\/span>/g).length, 8);
});

test("an inline loader sits in a row of its own", () => {
  assert.match(loaderMarkup("x", { inline: true }), /class="loader inline"/);
});
