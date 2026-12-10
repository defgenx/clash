// node --test gui/tests/ — icons.js's logo fit.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const path = require("path");
const { LOGO_VIEWBOX, logoCompact } = require("../dist/icons.js");

test("the logo keeps its name while the header has room for all of it", () => {
  // 26px tall: the full logo is 83.2px wide.
  assert.equal(logoCompact({ height: 26, logoWidth: 83.2, spareWidth: 0 }), false);
  assert.equal(logoCompact({ height: 26, logoWidth: 83.2, spareWidth: 40 }), false);
  // Compact with enough free room grows back.
  assert.equal(logoCompact({ height: 26, logoWidth: 26, spareWidth: 58 }), false);
});

test("a squeezed logo drops to the mark alone, and stays there until the name fits", () => {
  assert.equal(logoCompact({ height: 26, logoWidth: 60, spareWidth: 0 }), true);
  assert.equal(logoCompact({ height: 26, logoWidth: 26, spareWidth: 40 }), true);
});

test("a logo not laid out is left as it is", () => {
  assert.equal(logoCompact({ height: 0, logoWidth: 0, spareWidth: 0 }), null);
});

test("both pages fit their header logo, and the mark's framing is the rings' centre", () => {
  const [x, y, w, h] = LOGO_VIEWBOX.mark.split(" ").map(Number);
  assert.deepEqual([x + w / 2, y + h / 2], [96, 100]);
  for (const f of ["app", "remote/remote.js"]) {
    const src = f === "app" ? require("./app-src").appSource() : fs.readFileSync(path.join(__dirname, "..", "dist", f), "utf8");
    assert.match(src, /fitLogo\(document\.querySelector\("#sidebar-header > \.logo"\)\)/, f);
  }
  for (const f of ["index.html", "remote/index.html"]) {
    const html = fs.readFileSync(path.join(__dirname, "..", "dist", f), "utf8");
    assert.match(html, /<svg class="logo" viewBox="0 0 640 200"/, f);
    assert.match(html, /translate\(96,100\)/, f);
  }
});
