// node --test gui/tests/ — clash's OMP status extension (src/infrastructure/hooks/omp-status.js):
// a conversation switch re-keys the registry under clash's registry lock.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { spawn } = require("node:child_process");
const { pathToFileURL } = require("node:url");

const SOURCE = path.join(__dirname, "..", "..", "src", "infrastructure", "hooks", "omp-status.js");

// The extension as installed into `dir`, and the switch handler it registers.
async function install(dir) {
  const file = path.join(dir, "omp-status.mjs");
  fs.writeFileSync(file, fs.readFileSync(SOURCE, "utf8").replaceAll("{DATA_DIR}", dir));
  const handlers = {};
  (await import(pathToFileURL(file).href)).default({ on: (event, f) => (handlers[event] = f) });
  return (prevId, newId) =>
    handlers.session_switch(
      { previousSessionFile: `/s/1_${prevId}.jsonl` },
      { sessionManager: { getSessionFile: () => `/s/2_${newId}.jsonl` } },
    );
}

const entry = (id, cwd) => ({ session_id: id, claude_session_id: id, cwd });
const registry = (dir) => JSON.parse(fs.readFileSync(path.join(dir, "sessions.json"), "utf8"));

test("a conversation switch re-keys the entry and leaves no lock behind", async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "omp-hook-"));
  fs.writeFileSync(path.join(dir, "sessions.json"), JSON.stringify({ old: entry("old", "/w/a") }));
  const sw = await install(dir);
  sw("old", "new");
  const reg = registry(dir);
  assert.equal(reg.old, undefined);
  assert.equal(reg.new.claude_session_id, "new");
  assert.deepEqual(reg.new.previous_ids, ["old"]);
  assert.equal(fs.existsSync(path.join(dir, "sessions.json.lock")), false);
});

test("the re-key waits for a held lock and keeps the holder's write", async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "omp-hook-"));
  const reg = path.join(dir, "sessions.json");
  fs.writeFileSync(reg, JSON.stringify({ old: entry("old", "/w/a") }));
  const sw = await install(dir);
  fs.writeFileSync(`${reg}.lock`, "1");
  // Another process holds the lock, writes, then lets go.
  const after = JSON.stringify({ old: entry("old", "/w/a"), added: entry("added", "/w/b") });
  const holder = spawn("sh", ["-c", 'sleep 0.4; printf "%s" "$1" > "$2"; rm -f "$2.lock"', "sh", after, reg]);
  const done = new Promise((resolve) => holder.on("exit", resolve));
  sw("old", "new");
  await done;
  const out = registry(dir);
  assert.equal(out.new.claude_session_id, "new");
  assert.equal(out.added.claude_session_id, "added");
});
