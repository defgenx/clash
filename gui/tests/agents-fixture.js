// The agent registry the tests run on: the backend's descriptors
// (gui/tests/fixtures/agents.json, pinned to `harness::descriptors()` by a
// Rust test), loaded into agents.js. `withInstalled` gives the
// `get_agent_settings` shape, with `installed` per id.
const fs = require("node:fs");
const path = require("node:path");

const AGENTS = JSON.parse(fs.readFileSync(path.join(__dirname, "fixtures", "agents.json"), "utf8"));
const AGENTS_JS = fs.readFileSync(path.join(__dirname, "..", "dist", "agents.js"), "utf8");

/// `AGENTS` with `installed` (default true) and `bin` from `over[id]`.
const withInstalled = (over = {}) => AGENTS.map((a) => ({ installed: true, bin: a.id, ...a, ...(over[a.id] || {}) }));

require("../dist/agents.js").setAgents(AGENTS);

module.exports = { AGENTS, AGENTS_JS, withInstalled };
