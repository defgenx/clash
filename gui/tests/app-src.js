// The desktop frontend's wiring is split into `gui/dist/app/*.js`, loaded in
// the order index.html lists them. Tests read it whole, in that order, as the
// page runs it.
const fs = require("node:fs");
const path = require("node:path");

const DIST = path.join(__dirname, "..", "dist");

/// The app parts, in load order, as paths relative to gui/dist.
function appParts() {
  const html = fs.readFileSync(path.join(DIST, "index.html"), "utf8");
  return [...html.matchAll(/<script src="(app\/[a-z0-9-]+\.js)"><\/script>/g)].map((m) => m[1]);
}

/// Every part's source, joined in load order.
function appSource() {
  return appParts()
    .map((p) => fs.readFileSync(path.join(DIST, p), "utf8"))
    .join("\n");
}

module.exports = { appParts, appSource, DIST };
