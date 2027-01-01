// node --test gui/tests/ — the picture viewer's zoom (gui/dist/image-viewer.js).
const test = require("node:test");
const assert = require("node:assert/strict");
const V = require("../dist/image-viewer.js");

const BOX = { w: 1000, h: 500 };
const LARGE = { w: 4000, h: 1000 };
const SMALL = { w: 200, h: 100 };

test("a picture opens whole, and a small one at its own size", () => {
  assert.deepEqual(V.fitView(LARGE, BOX), { scale: 0.25, x: 0, y: 0 });
  assert.equal(V.fitScale(SMALL, BOX), 1);
  assert.equal(V.fitScale({ w: 0, h: 0 }, BOX), 1, "one not loaded yet");
});

test("a zoom keeps the point under the pointer in place", () => {
  const from = V.zoomTo(V.fitView(LARGE, BOX), 1, { x: 0, y: 0 }, LARGE, BOX);
  const at = { x: 120, y: -40 };
  const to = V.zoomTo(from, 2, at, LARGE, BOX);
  const under = (v) => [(at.x - v.x) / v.scale, (at.y - v.y) / v.scale];
  assert.deepEqual(under(to), under(from));
});

test("a zoom stops at the whole picture and at 8 times its size", () => {
  const fit = V.fitView(LARGE, BOX);
  assert.equal(V.zoomTo(fit, 0, { x: 300, y: 0 }, LARGE, BOX).scale, 0.25);
  assert.equal(V.zoomTo(fit, 99, { x: 0, y: 0 }, LARGE, BOX).scale, V.MAX_SCALE);
});

test("a picture is dragged to its edges and no further", () => {
  // At 1 it is 4000 × 1000 in a 1000 × 500 box: 1500 and 250 to spare.
  assert.deepEqual(V.clampView({ scale: 1, x: 9999, y: -9999 }, LARGE, BOX), { scale: 1, x: 1500, y: -250 });
  assert.deepEqual(V.clampView({ scale: 1, x: 50, y: 50 }, SMALL, BOX), { scale: 1, x: 0, y: 0 }, "one that fits stays centred");
});

test("a double tap goes between the whole picture and a closer look", () => {
  const fit = V.fitView(LARGE, BOX);
  assert.equal(V.doubleTapScale(fit, LARGE, BOX), 1);
  assert.equal(V.doubleTapScale({ ...fit, scale: 1 }, LARGE, BOX), 0.25);
  assert.equal(V.doubleTapScale(V.fitView(SMALL, BOX), SMALL, BOX), 2);
});

test("a scroll pans; with ⌘, or a trackpad pinch, it zooms by a bounded step", () => {
  assert.equal(V.wheelFactor({ deltaY: 10 }), null);
  assert.ok(V.wheelFactor({ deltaY: -10, ctrlKey: true }) > 1);
  assert.ok(V.wheelFactor({ deltaY: 10, metaKey: true }) < 1);
  assert.equal(V.wheelFactor({ deltaY: -5000, metaKey: true }), 1.25);
});
