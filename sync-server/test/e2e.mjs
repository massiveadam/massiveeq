// End-to-end checks against a local `wrangler dev` (local D1 and KV, codes
// echoed). Run: npm test
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import assert from "node:assert/strict";

const PORT = 8799;
const BASE = `http://127.0.0.1:${PORT}`;
const sha = (b) => createHash("sha256").update(b).digest("hex");
const state = mkdtempSync(join(tmpdir(), "massiveeq-sync-e2e-"));
process.on("exit", () => rmSync(state, { recursive: true, force: true }));

// Public sign-up with a daily cap on new addresses, as deployed.
const stamp = Date.now();
const email = `e2e-${stamp}@example.com`;
const limited = `limit-${stamp}@example.com`;
const stranger = `stranger-${stamp}@example.com`;

const migrate = spawn("npx", ["wrangler", "d1", "migrations", "apply", "massiveeq-sync", "--local", "--persist-to", state], { stdio: ["ignore", "inherit", "inherit"], env: { ...process.env, CI: "1" } });
await new Promise((r, j) => migrate.on("exit", (c) => (c === 0 ? r() : j(new Error("migrate failed")))));

const dev = spawn("npx", [
  "wrangler", "dev", "--port", String(PORT), "--ip", "127.0.0.1",
  "--no-infer-origin-from-routes", "--persist-to", state,
  "--var", "EMAIL_PROVIDER:log",
  "--var", "DEV_ECHO_CODE:1",
  "--var", "NEW_ACCOUNTS_PER_DAY:2",
  "--test-scheduled",
], { stdio: ["ignore", "pipe", "pipe"], env: { ...process.env, CI: "1" }, detached: true });
let log = "";
dev.stdout.on("data", (d) => (log += d));
dev.stderr.on("data", (d) => (log += d));
// npx starts wrangler, which starts workerd: stop the whole group, or the
// children keep the output pipes (and this script) alive.
const stop = () => {
  try { process.kill(-dev.pid, "SIGINT"); } catch {}
};
process.prependListener("exit", stop);

async function call(method, path, { token, body, raw } = {}) {
  const headers = {};
  if (token) headers.Authorization = `Bearer ${token}`;
  if (body !== undefined) headers["Content-Type"] = "application/json";
  const r = await fetch(BASE + path, { method, headers, body: raw ?? (body === undefined ? undefined : JSON.stringify(body)) });
  const type = r.headers.get("content-type") ?? "";
  return { status: r.status, body: type.includes("json") ? await r.json() : new Uint8Array(await r.arrayBuffer()) };
}

for (let i = 0; ; i++) {
  try { if ((await fetch(BASE + "/v1")).ok) break; } catch {}
  if (i > 120) { console.error(log); throw new Error("wrangler dev did not start"); }
  await new Promise((r) => setTimeout(r, 500));
}

async function signIn(email, device) {
  const start = await call("POST", "/v1/auth/start", { body: { email } });
  assert.equal(start.status, 200, JSON.stringify(start.body));
  assert.match(start.body.code, /^\d{6}$/);
  const wrong = await call("POST", "/v1/auth/verify", { body: { email, code: start.body.code === "000000" ? "111111" : "000000", device } });
  assert.equal(wrong.status, 401);
  const ok = await call("POST", "/v1/auth/verify", { body: { email, code: start.body.code, device } });
  assert.equal(ok.status, 200, JSON.stringify(ok.body));
  return ok.body.token;
}

try {
  const pc = await signIn(email, "PC");
  const phone = await signIn(email.toUpperCase(), "Phone");
  assert.equal((await call("GET", "/v1/changes")).status, 401);

  // Files: upload once, reject a bad hash.
  const ir = new TextEncoder().encode("RIFF fake impulse response");
  const irHash = sha(ir);
  assert.deepEqual((await call("POST", "/v1/files/missing", { token: pc, body: { sha256: [irHash] } })).body.missing, [irHash]);
  assert.equal((await call("PUT", `/v1/files/${"0".repeat(64)}`, { token: pc, raw: ir })).status, 400);
  assert.equal((await call("PUT", `/v1/files/${irHash}`, { token: pc, raw: ir })).status, 200);
  assert.deepEqual((await call("POST", "/v1/files/missing", { token: pc, body: { sha256: [irHash] } })).body.missing, []);

  // Create, then read from the other device.
  const profile = { base_revision: 0, name: "HD 600", trim_db: -1, text: "Preamp: -3 dB\n", files: { "assets/ir.wav": { sha256: irHash, size: ir.length } } };
  const created = await call("PUT", "/v1/profiles/p1", { token: pc, body: profile });
  assert.equal(created.status, 200, JSON.stringify(created.body));
  const rev1 = created.body.revision;
  const pulled = await call("GET", "/v1/changes?since=0", { token: phone });
  assert.equal(pulled.body.profiles.length, 1);
  assert.equal(pulled.body.profiles[0].device, "PC");
  assert.equal(pulled.body.cursor, rev1);
  const file = await call("GET", `/v1/files/${irHash}`, { token: phone });
  assert.equal(sha(file.body), irHash);

  // Creating the same id again conflicts; a stale base conflicts.
  assert.equal((await call("PUT", "/v1/profiles/p1", { token: phone, body: profile })).status, 409);
  const edit = await call("PUT", "/v1/profiles/p1", { token: phone, body: { ...profile, base_revision: rev1, text: "Preamp: -4 dB\n" } });
  assert.equal(edit.status, 200);
  const stale = await call("PUT", "/v1/profiles/p1", { token: pc, body: { ...profile, base_revision: rev1, text: "Preamp: -5 dB\n" } });
  assert.equal(stale.status, 409);
  assert.equal(stale.body.current.text, "Preamp: -4 dB\n");

  // Unknown files are refused; bad paths are refused.
  const ghost = await call("PUT", "/v1/profiles/p2", { token: pc, body: { ...profile, files: { "assets/x.wav": { sha256: "a".repeat(64), size: 1 } } } });
  assert.equal(ghost.status, 409);
  assert.deepEqual(ghost.body.missing, ["a".repeat(64)]);
  assert.equal((await call("PUT", "/v1/profiles/p2", { token: pc, body: { ...profile, files: { "../x": { sha256: irHash, size: 1 } } } })).status, 400);

  // Tombstones travel as changes.
  const gone = await call("PUT", "/v1/profiles/p1", { token: pc, body: { base_revision: edit.body.revision, deleted: true } });
  assert.equal(gone.status, 200);
  const after = await call("GET", `/v1/changes?since=${rev1}`, { token: phone });
  assert.equal(after.body.profiles.at(-1).deleted, true);

  // Parallel guesses share the attempt limit; the real code then fails too.
  const again = await call("POST", "/v1/auth/start", { body: { email } });
  assert.equal(again.status, 200);
  const bad = again.body.code === "000000" ? "111111" : "000000";
  const guesses = await Promise.all(Array.from({ length: 20 }, () => call("POST", "/v1/auth/verify", { body: { email, code: bad, device: "x" } })));
  assert.ok(guesses.every((g) => g.status === 401));
  assert.equal(guesses.filter((g) => /not right/.test(g.body.error)).length, 5);
  assert.equal((await call("POST", "/v1/auth/verify", { body: { email, code: again.body.code, device: "x" } })).status, 401);

  // The profile limit also covers restoring a deleted profile.
  for (let i = 0; i < 500; i += 25) {
    const batch = await Promise.all(Array.from({ length: 25 }, (_, j) => call("PUT", `/v1/profiles/q${i + j}`, { token: pc, body: { base_revision: 0, name: `Q${i + j}`, text: "" } })));
    assert.ok(batch.every((r) => r.status === 200), JSON.stringify(batch.find((r) => r.status !== 200)?.body));
  }
  assert.equal((await call("PUT", "/v1/profiles/over", { token: pc, body: { base_revision: 0, name: "Over", text: "" } })).status, 413);
  const restore = await call("PUT", "/v1/profiles/p1", { token: pc, body: { ...profile, base_revision: gone.body.revision } });
  assert.equal(restore.status, 413, JSON.stringify(restore.body));
  const q0 = (await call("GET", "/v1/changes?since=0", { token: pc })).body.profiles.find((p) => p.id === "q0");
  assert.equal((await call("PUT", "/v1/profiles/q0", { token: pc, body: { base_revision: q0.revision, name: "Q0 edited", text: "" } })).status, 200);

  // Account overview, logout, delete.
  const account = await call("GET", "/v1/account", { token: pc });
  assert.equal(account.body.devices.length, 2);
  assert.equal((await call("POST", "/v1/auth/logout", { token: phone })).status, 200);
  assert.equal((await call("GET", "/v1/changes", { token: phone })).status, 401);
  assert.equal((await call("DELETE", "/v1/account", { token: pc })).status, 200);
  assert.equal((await call("GET", "/v1/changes", { token: pc })).status, 401);

  // Rate limit: the sixth code for one address in an hour is refused.
  for (let i = 0; i < 5; i++) assert.equal((await call("POST", "/v1/auth/start", { body: { email: limited } })).status, 200);
  const over = await call("POST", "/v1/auth/start", { body: { email: limited } });
  assert.equal(over.status, 429);

  // Two new addresses a day in this test (email, limited): a third is turned
  // away, but an existing account still gets its code.
  const full = await call("POST", "/v1/auth/start", { body: { email: stranger } });
  assert.equal(full.status, 429, JSON.stringify(full.body));
  assert.match(full.body.error, /full for new accounts/);

  // Housekeeping runs cleanly (wrangler's test route for the cron).
  assert.equal((await fetch(`${BASE}/__scheduled?cron=17+4+*+*+*`)).status, 200);

  console.log("sync server e2e: all checks passed");
  process.exitCode = 0;
} catch (error) {
  console.error(log.split("\n").slice(-40).join("\n"));
  throw error;
} finally {
  stop();
  setTimeout(() => process.exit(), 500);
}
