const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const T = require("../dist/tunnels.js");

const info = (tunnel, extra = {}) => ({ enabled: true, listening: "127.0.0.1:7878", publicUrl: "", ...extra, tunnel });

test("every tunnel the backend can run has a descriptor, and each a card", () => {
  const html = fs.readFileSync(path.join(__dirname, "../dist/index.html"), "utf8");
  const schema = fs.readFileSync(path.join(__dirname, "../../src/infrastructure/config/schema.rs"), "utf8");
  const modes = schema.match(/"remote\.tunnel"[\s\S]*?Kind::Enum\(&\[([^\]]*)\]/)[1].match(/"([a-z]+)"/g).map((m) => m.slice(1, -1));
  for (const m of modes.filter((m) => m !== "off" && m !== "ssh")) {
    assert.ok(T.tunnelOf(m), `descriptor for ${m}`);
    assert.ok(html.includes(`data-tunnel="${m}"`), `card for ${m}`);
  }
  const mod = fs.readFileSync(path.join(__dirname, "../src-tauri/src/tunnel/mod.rs"), "utf8");
  for (const d of T.TUNNELS) assert.ok(fs.existsSync(path.join(__dirname, "../src-tauri/src/tunnel", `${d.id}.rs`)) && mod.includes(`mod ${d.id};`), `provider for ${d.id}`);
});

test("each card's fields are the ones its descriptor fills", () => {
  const html = fs.readFileSync(path.join(__dirname, "../dist/index.html"), "utf8");
  for (const d of T.TUNNELS) {
    const card = html.slice(html.indexOf(`data-tunnel="${d.id}"`));
    const body = card.slice(0, card.indexOf('<div class="settings-card conn"', 10));
    const inCard = [...body.matchAll(/data-patch="([A-Za-z]+)"/g)].map((m) => m[1]).sort();
    const filled = Object.keys(d.fields({}, {})).sort();
    assert.deepEqual(inCard, filled, d.id);
  }
});

test("the status line follows the tunnel's state, in its own words", () => {
  const st = (state, more = {}) => ({ mode: "cloudflare", status: { state, ...more } });
  assert.equal(T.tunnelLine(info(st("starting")), "cloudflare"), "Starting Cloudflare Tunnel…");
  assert.equal(T.tunnelLine(info(st("starting")), "ngrok"), "", "another tunnel says nothing");
  assert.match(T.tunnelLine(info(st("online", { url: "https://a.trycloudflare.com" })), "cloudflare"), /changes when it restarts/);
  assert.match(
    T.tunnelLine(info(st("online", { url: "https://b.trycloudflare.com", previous: "https://a.trycloudflare.com" })), "cloudflare"),
    /it was https:\/\/a\.trycloudflare\.com/
  );
  assert.match(T.tunnelLine(info(st("missing")), "cloudflare"), /brew install cloudflared/);
  assert.equal(T.tunnelLine(info(st("error", { error: "boom." })), "cloudflare"), "Cloudflare Tunnel stopped: boom.");
  assert.match(T.tunnelLine(info(st("starting"), { enabled: false }), "cloudflare"), /Starts with the remote page/);
  const ts = { mode: "tailscale", status: { state: "online", url: "https://mac.tail1.ts.net" } };
  assert.match(T.tunnelLine(info(ts), "tailscale"), /tailnet/);
  assert.match(T.tunnelLine(info({ ...ts, tailscaleFunnel: true }), "tailscale"), /Funnel/);
});

test("a refusal with a fix-it page offers it, and Retry only after a failure", () => {
  const t = { mode: "tailscale", status: { state: "error", error: "HTTPS is off", link: "https://login.tailscale.com/admin/dns" } };
  const card = T.tunnelCard(info(t), "tailscale");
  assert.equal(card.link, "https://login.tailscale.com/admin/dns");
  assert.equal(card.retry, true);
  assert.equal(T.tunnelCard(info({ ...t, status: { state: "online" } }), "tailscale").retry, false);
  assert.equal(T.tunnelCard(info(t), "ngrok").link, null, "another card shows no link");
});

test("only a public tunnel asks before it starts", () => {
  assert.equal(T.tunnelConfirm(info({ mode: "off" }), "tailscale"), null, "Serve stays on the tailnet");
  assert.match(T.tunnelConfirm(info({ mode: "off" }), "tailscale", { tailscaleFunnel: true }), /through Tailscale\?/);
  assert.match(T.tunnelConfirm(info({ mode: "off" }), "cloudflare"), /public internet/);
  assert.match(T.tunnelConfirm(info({ mode: "off" }), "ngrok"), /through ngrok\?/);
});

test("a named Cloudflare tunnel takes its hostname; a quick one has none", () => {
  const quick = T.tunnelCard(info({ mode: "cloudflare" }, { publicUrl: "https://x.example.com" }), "cloudflare");
  assert.equal(quick.fields.publicUrl.disabled, true);
  assert.equal(quick.fields.publicUrl.value, "");
  const named = T.tunnelCard(info({ mode: "cloudflare", cloudflareTokenSet: true }, { publicUrl: "https://x.example.com" }), "cloudflare");
  assert.deepEqual([named.fields.publicUrl.disabled, named.fields.publicUrl.value], [false, "https://x.example.com"]);
  assert.match(named.fields.cloudflareToken.placeholder, /stored/);
});

test("the reach line names whichever tunnel holds the public address", () => {
  assert.equal(T.tunnelReach(info({ mode: "ngrok", status: { state: "starting" } })).line, "ngrok: Starting ngrok…");
  assert.equal(T.tunnelReach(info({ mode: "ssh", status: { state: "online", url: "https://c.example.com" } })).line, "Your own server: connected at https://c.example.com.");
  const none = T.tunnelReach(info({ mode: "off" }, { publicUrl: "https://p.example.com" }));
  assert.deepEqual([none.publicTaken, none.line], [false, "Public address: https://p.example.com"]);
});

test("a tunnel switch keeps the choice it asks to confirm", () => {
  // The card repaints from the saved setting whenever the remote info
  // refreshes; a switch read after its question was read as it was before.
  const js = require("./app-src.js").appSource();
  const handlers = js.slice(js.indexOf("/// Every tunnel card's controls, bound once."), js.indexOf("async function setRemote("));
  const asks = [...handlers.matchAll(/const want = (\w+)\.checked;[\s\S]*?askFor\(\1,/g)];
  assert.equal(asks.length, 2, "both switches read their choice before asking");
  assert.match(js, /input\.dataset\.asking \? input\.checked :/);
  assert.match(js, /if \(!switchOn\.dataset\.asking\) switchOn\.checked = v\.on;/);
});
