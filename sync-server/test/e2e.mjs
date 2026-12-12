// End-to-end checks against a local `wrangler dev` (local D1 and KV, codes
// echoed). Run: npm test
import { spawn, execFile } from "node:child_process";
import { DatabaseSync } from "node:sqlite";
import { createHash, createHmac } from "node:crypto";
import { mkdtempSync, rmSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { promisify } from "node:util";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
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

// Exercise the accounting migration with existing UTF-8 text and small files.
const migrationDb = new DatabaseSync(":memory:");
migrationDb.exec("PRAGMA foreign_keys = ON");
for (const name of ["0001_init.sql", "0002_invites.sql"]) migrationDb.exec(readFileSync(`migrations/${name}`, "utf8"));
migrationDb.exec(`INSERT INTO users (id,email,bytes,created_at) VALUES ('old','old@example.com',3,0);
  INSERT INTO profiles (user_id,id,revision,name,text,updated_at) VALUES ('old','p',1,'Old','é',0);
  INSERT INTO files (user_id,sha256,size,created_at) VALUES ('old','hash',3,0);`);
migrationDb.exec(readFileSync("migrations/0003_storage.sql", "utf8"));
assert.equal(migrationDb.prepare("SELECT bytes FROM users").get().bytes, 65538);
assert.equal(migrationDb.prepare("SELECT bytes FROM service_usage").get().bytes, 65538);
migrationDb.exec("DELETE FROM users");
assert.equal(migrationDb.prepare("SELECT bytes FROM service_usage").get().bytes, 0);
migrationDb.close();

const runFile = promisify(execFile);
const localKv = async (action, ...args) => (await runFile("npx", ["wrangler", "kv", "key", action, ...args, "--binding", "FILES", "--local", "--persist-to", state], { encoding: "utf8", env: { ...process.env, CI: "1" } })).stdout;
const kvKeys = async prefix => JSON.parse(await localKv("list", "--prefix", prefix));

const migrate = spawn("npx", ["wrangler", "d1", "migrations", "apply", "massiveeq-sync", "--local", "--persist-to", state], { stdio: ["ignore", "inherit", "inherit"], env: { ...process.env, CI: "1" } });
await new Promise((r, j) => migrate.on("exit", (c) => (c === 0 ? r() : j(new Error("migrate failed")))));

const r2Config = join(state, "r2.jsonc");
writeFileSync(r2Config, readFileSync("wrangler.jsonc", "utf8")
  .replace('"main": "src/index.ts"', `"main": ${JSON.stringify(resolve("src/index.ts"))}`)
  .replace('"migrations_dir": "migrations"', `"migrations_dir": ${JSON.stringify(resolve("migrations"))}`)
  .replace('// "r2_buckets":', '"r2_buckets":'));
let log = "";
function startDev(signups = "open", r2 = false, provider = "log") {
  const child = spawn("npx", [
    "wrangler", "dev", ...(r2 ? ["--config", r2Config] : []), "--port", String(PORT), "--ip", "127.0.0.1",
    "--no-infer-origin-from-routes", "--persist-to", state,
    "--var", `EMAIL_PROVIDER:${provider}`,
    "--var", `SIGNUPS:${signups}`,
    "--var", "DEV_ECHO_CODE:1",
    "--var", "NEW_ACCOUNTS_PER_DAY:2",
    "--var", "DAILY_CODE_LIMIT:2",
    "--var", "AUTH_SECRET:local-e2e-only",
    "--var", "ACCOUNT_MB:8",
    "--test-scheduled",
  ], { stdio: ["ignore", "pipe", "pipe"], env: { ...process.env, CI: "1" }, detached: true });
  child.stdout.on("data", (d) => (log += d));
  child.stderr.on("data", (d) => (log += d));
  return child;
}
let dev = startDev();
// npx starts wrangler, which starts workerd: stop the whole group, or the
// children keep the output pipes (and this script) alive.
const stop = () => {
  try { process.kill(-dev.pid, "SIGINT"); } catch {}
};
process.prependListener("exit", stop);

async function call(method, path, { token, body, raw, headers: extra = {}, ip } = {}) {
  const headers = { ...extra };
  if (ip) headers["CF-Connecting-IP"] = ip;
  if (token) headers.Authorization = `Bearer ${token}`;
  if (body !== undefined) headers["Content-Type"] = "application/json";
  const r = await fetch(BASE + path, { method, headers, body: raw ?? (body === undefined ? undefined : JSON.stringify(body)), ...(raw instanceof ReadableStream ? { duplex: "half" } : {}) });
  const type = r.headers.get("content-type") ?? "";
  return { status: r.status, headers: r.headers, body: type.includes("json") ? await r.json() : new Uint8Array(await r.arrayBuffer()) };
}

async function waitReady() {
  for (let i = 0; ; i++) {
    try { if ((await fetch(BASE + "/v1")).ok) break; } catch {}
    if (i > 120) { console.error(log); throw new Error("wrangler dev did not start"); }
    await new Promise((r) => setTimeout(r, 500));
  }
}
await waitReady();

const sqlitePath = readdirSync(join(state, "v3/d1"), { recursive: true }).find(p => p.endsWith(".sqlite"));
assert.ok(sqlitePath);
const db = new DatabaseSync(join(state, "v3/d1", sqlitePath));
db.exec("PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;");
const rateKey = key => createHmac("sha256", "local-e2e-only").update(`rate:${key}`).digest("hex");
const setRate = (key, count) => db.prepare("INSERT OR REPLACE INTO rate (key, window_start, count) VALUES (?, ?, ?)").run(rateKey(key), Date.now(), count);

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

  // Request bodies and profile paths follow the shared protocol.
  assert.equal((await call("POST", "/v1/files/missing", { token: pc, raw: "{}" })).status, 415);
  assert.equal((await call("PUT", "/v1/profiles/%ZZ", { token: pc, body: profile })).status, 400);
  for (const path of ["assets/.hidden", "assets/a/b", "assets/", "assets/../x", "curves/é.json", "assets/a.wav\n", "assets/a.wav\r", "curves/a.json\u2028"]) {
    assert.equal((await call("PUT", "/v1/profiles/bad-path", { token: pc, body: { ...profile, files: { [path]: { sha256: irHash, size: ir.length } } } })).status, 400, path);
  }
  assert.equal((await call("PUT", "/v1/profiles/plain-path", { token: pc, body: { ...profile, files: { "assets/a..b.wav": { sha256: irHash, size: ir.length } } } })).status, 200);
  const stream = new ReadableStream({ start(controller) { controller.enqueue(ir); controller.close(); } });
  assert.equal((await call("PUT", `/v1/files/${irHash}`, { token: pc, raw: stream })).status, 411);

  const userId = db.prepare("SELECT id FROM users WHERE email = ?").get(email).id;
  const usage = () => db.prepare("SELECT bytes FROM users WHERE id = ?").get(userId).bytes;
  const cached = () => db.prepare("SELECT bytes FROM service_usage").get().bytes;
  assert.equal(usage(), 65536 + Buffer.byteLength(profile.text));
  assert.equal(cached(), usage());

  // Concurrent writes and restoring a deleted profile respect account limits.
  db.exec(`WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 498)
    INSERT INTO profiles (user_id,id,revision,name,text,updated_at) SELECT '${userId}', 'seed-' || x, 1000 + x, 'Seed', '', 0 FROM n;`);
  db.prepare("UPDATE users SET seq = 2000 WHERE id = ?").run(userId);
  const creates = await Promise.all(Array.from({ length: 20 }, (_, n) => call("PUT", `/v1/profiles/concurrent-${n}`, { token: pc, body: { base_revision: 0, name: "Concurrent" } })));
  assert.equal(creates.filter(r => r.status === 200).length, 1);
  assert.ok(creates.every(r => r.status === 200 || r.status === 413));
  assert.equal((await call("PUT", "/v1/profiles/p1", { token: pc, body: { ...profile, base_revision: gone.body.revision } })).status, 413);
  const current = db.prepare("SELECT revision FROM profiles WHERE user_id = ? AND id = 'plain-path'").get(userId).revision;
  assert.equal((await call("PUT", "/v1/profiles/plain-path", { token: pc, body: { ...profile, base_revision: current } })).status, 200);
  db.prepare("DELETE FROM profiles WHERE user_id = ? AND id != 'p1'").run(userId);
  assert.equal(usage(), 65536);

  // Text shares the byte quota with files. JSON escaping stays below the page cap.
  const largeText = "\u0000".repeat(256 * 1024);
  for (let n = 0; n < 32; n++) {
    const result = await call("PUT", `/v1/profiles/large-${n}`, { token: pc, body: { base_revision: 0, name: "Large", text: largeText } });
    assert.equal(result.status, n < 31 ? 200 : 413, JSON.stringify(result.body));
  }
  assert.equal(cached(), usage());
  let cursor = 0;
  let received = 0;
  for (;;) {
    const result = await call("GET", `/v1/changes?since=${cursor}`, { token: pc });
    assert.equal(result.status, 200);
    assert.ok(Buffer.byteLength(JSON.stringify(result.body)) <= 4 * 1024 * 1024);
    assert.ok(result.body.cursor > cursor);
    received += result.body.profiles.length;
    cursor = result.body.cursor;
    if (!result.body.more) break;
  }
  assert.equal(received, 32);
  db.prepare("DELETE FROM profiles WHERE user_id = ? AND deleted = 0").run(userId);

  // Upload counts, daily budgets, and minimum file accounting.
  db.exec(`WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 1999)
    INSERT INTO files (user_id,sha256,size,billed_size,created_at) SELECT '${userId}', printf('%064x', x), 0, 0, 0 FROM n;`);
  const tiny = new TextEncoder().encode("tiny");
  assert.equal((await call("PUT", `/v1/files/${sha(tiny)}`, { token: pc, raw: tiny })).status, 413);
  db.prepare("DELETE FROM files WHERE user_id = ? AND billed_size = 0").run(userId);
  setRate(`uploads:${userId}`, 200);
  assert.equal((await call("PUT", `/v1/files/${sha(tiny)}`, { token: pc, raw: tiny })).status, 429);
  db.prepare("DELETE FROM rate WHERE key = ?").run(rateKey(`uploads:${userId}`));
  assert.equal((await call("PUT", `/v1/files/${sha(tiny)}`, { token: pc, raw: tiny })).status, 200);
  assert.equal(usage(), 2 * 65536);
  assert.equal(cached(), usage());
  setRate("service:uploads", 800);
  const moreTiny = new TextEncoder().encode("more tiny");
  assert.equal((await call("PUT", `/v1/files/${sha(moreTiny)}`, { token: pc, raw: moreTiny })).status, 429);
  db.prepare("DELETE FROM rate WHERE key = ?").run(rateKey("service:uploads"));
  db.prepare("INSERT INTO files (user_id,sha256,size,billed_size,created_at) VALUES (?,?,0,?,?)")
    .run(userId, "quota-fixture", 8 * 1024 * 1024 - usage() - 65536, Date.now());
  const fileCreates = await Promise.all(Array.from({ length: 10 }, (_, n) => {
    const raw = new TextEncoder().encode(`parallel-file-${n}`);
    return call("PUT", `/v1/files/${sha(raw)}`, { token: pc, raw });
  }));
  assert.equal(fileCreates.filter(r => r.status === 200).length, 1);
  assert.ok(fileCreates.every(r => r.status === 200 || r.status === 413));
  assert.equal(usage(), 8 * 1024 * 1024);
  db.prepare("DELETE FROM files WHERE user_id = ? AND sha256 = 'quota-fixture'").run(userId);
  db.prepare("INSERT INTO users (id,email,created_at) VALUES ('quota-other','quota@example.com',0)").run();
  db.prepare("UPDATE users SET bytes = ? WHERE id = 'quota-other'").run(900 * 1024 * 1024 - cached() - 1);
  assert.equal((await call("PUT", `/v1/files/${sha(moreTiny)}`, { token: pc, raw: moreTiny })).status, 413);
  db.prepare("DELETE FROM users WHERE id = 'quota-other'").run();
  assert.equal(cached(), usage());

  // Prefix sweeps remove stored objects that have no file row.
  const orphanKey = `${userId}/${"f".repeat(64)}`;
  await localKv("put", orphanKey, "orphan", "--metadata", JSON.stringify({ created_at: Date.now() - 2 * 86400000 }));
  assert.ok((await kvKeys(`${userId}/`)).some(k => k.name === orphanKey));

  // An old unreferenced file is removed, unless a device was just told the
  // server has it (it is about to be referenced again).
  const reused = new TextEncoder().encode("reused file");
  const dropped = new TextEncoder().encode("dropped file");
  for (const raw of [reused, dropped]) assert.equal((await call("PUT", `/v1/files/${sha(raw)}`, { token: pc, raw })).status, 200);
  db.prepare("UPDATE files SET created_at = 0 WHERE user_id = ? AND sha256 IN (?, ?)").run(userId, sha(reused), sha(dropped));
  assert.deepEqual((await call("POST", "/v1/files/missing", { token: pc, body: { sha256: [sha(reused)] } })).body.missing, []);
  const fileRow = raw => db.prepare("SELECT 1 FROM files WHERE user_id = ? AND sha256 = ?").get(userId, sha(raw));

  // Tombstones are bounded and retained for 90 days.
  db.exec(`WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 1999)
    INSERT INTO profiles (user_id,id,revision,deleted,name,text,updated_at) SELECT '${userId}', 'deleted-' || x, 3000 + x, 1, '', '', 0 FROM n;`);
  assert.equal((await call("PUT", "/v1/profiles/extra-deleted", { token: pc, body: { base_revision: 0, deleted: true } })).status, 413);
  assert.equal((await fetch(`${BASE}/__scheduled?cron=17+4+*+*+*`)).status, 200);
  assert.equal(db.prepare("SELECT COUNT(*) AS n FROM profiles WHERE deleted = 1").get().n, 1);
  assert.ok(!(await kvKeys(`${userId}/`)).some(k => k.name === orphanKey));
  assert.ok(fileRow(reused));
  assert.ok((await kvKeys(`${userId}/`)).some(k => k.name.startsWith(`${userId}/${sha(reused)}/`)));
  assert.ok(!fileRow(dropped));
  assert.ok(!(await kvKeys(`${userId}/`)).some(k => k.name.startsWith(`${userId}/${sha(dropped)}/`)));

  // Recreate the same hash after cleanup, then repair missing bytes.
  assert.equal((await call("PUT", `/v1/files/${sha(dropped)}`, { token: pc, raw: dropped })).status, 200);
  const generation = () => db.prepare("SELECT generation FROM files WHERE user_id = ? AND sha256 = ?").get(userId, sha(dropped)).generation;
  const previous = generation();
  await localKv("delete", `${userId}/${sha(dropped)}/${previous}`);
  assert.equal((await call("GET", `/v1/files/${sha(dropped)}`, { token: pc })).status, 404);
  assert.deepEqual((await call("POST", "/v1/files/missing", { token: pc, body: { sha256: [sha(dropped)] } })).body.missing, [sha(dropped)]);
  assert.equal((await call("PUT", `/v1/files/${sha(dropped)}`, { token: pc, raw: dropped })).status, 200);
  assert.notEqual(generation(), previous);
  assert.equal((await call("GET", `/v1/files/${sha(dropped)}`, { token: pc })).status, 200);

  // Session listing, individual revocation, other sessions, and absolute expiry.
  const listed = await call("GET", "/v1/sessions", { token: pc });
  assert.equal(listed.body.sessions.length, 2);
  const other = listed.body.sessions.find(s => !s.current);
  assert.equal((await call("DELETE", `/v1/sessions/${other.id}`, { token: pc })).status, 200);
  assert.equal((await call("GET", "/v1/changes", { token: phone })).status, 401);
  setRate("service:codes", 2);
  setRate("service:new-accounts", 2);
  const replacement = await signIn(email, "Replacement");
  assert.equal((await call("DELETE", "/v1/sessions/others", { token: pc })).status, 200);
  assert.equal((await call("GET", "/v1/changes", { token: replacement })).status, 401);
  const oldToken = "old-local-test-session";
  db.prepare("INSERT INTO sessions (token_hash,user_id,device,created_at,last_seen) VALUES (?,?,?,?,?)")
    .run(sha(oldToken), userId, "Old", Date.now() - 366 * 86400000, Date.now());
  assert.equal((await call("GET", "/v1/account", { token: oldToken })).status, 401);
  setRate(`account:${userId}`, 3000);
  const throttled = await call("GET", "/v1/account", { token: pc });
  assert.equal(throttled.status, 429);
  assert.equal(throttled.headers.get("Retry-After"), "3600");
  db.prepare("DELETE FROM rate WHERE key = ?").run(rateKey(`account:${userId}`));

  // Account overview, logout, delete.
  const account = await call("GET", "/v1/account", { token: pc });
  assert.equal(account.body.devices.length, 1);
  db.prepare("INSERT INTO invites (email, created_at) VALUES (?, ?)").run(email, Date.now());
  const logoutToken = await signIn(email, "Logout");
  assert.equal((await call("POST", "/v1/auth/logout", { token: logoutToken })).status, 200);
  assert.equal((await call("GET", "/v1/changes", { token: logoutToken })).status, 401);
  assert.equal((await call("GET", "/v1/changes", { token: phone })).status, 401);
  assert.equal((await call("DELETE", "/v1/account", { token: pc })).status, 200);
  assert.equal((await call("GET", "/v1/changes", { token: pc })).status, 401);
  assert.equal(db.prepare("SELECT COUNT(*) AS n FROM invites WHERE email = ?").get(email).n, 0);
  assert.equal(cached(), 0);
  assert.equal((await kvKeys(`${userId}/`)).length, 0);
  // A late storage write is removed on the next scheduled sweep.
  await localKv("put", orphanKey, "late orphan");
  assert.equal((await fetch(`${BASE}/__scheduled?cron=17+4+*+*+*`)).status, 200);
  assert.equal((await kvKeys(`${userId}/`)).length, 0);

  db.prepare("DELETE FROM rate WHERE key IN (?, ?)").run(rateKey("service:codes"), rateKey("service:new-accounts"));
  setRate("service:new-accounts", 1);
  // Rate limit: the sixth code for one address in an hour is refused.
  for (let i = 0; i < 5; i++) assert.equal((await call("POST", "/v1/auth/start", { body: { email: limited } })).status, 200);
  const over = await call("POST", "/v1/auth/start", { body: { email: limited } });
  assert.equal(over.status, 429);

  // New-account acknowledgments keep the same response shape at capacity.
  const full = await call("POST", "/v1/auth/start", { body: { email: stranger } });
  assert.equal(full.status, 200, JSON.stringify(full.body));
  assert.equal(full.body.ok, true);
  assert.equal(db.prepare("SELECT COUNT(*) AS n FROM codes WHERE email = ?").get(stranger).n, 0);

  // A code has five atomic claims even when guesses arrive together.
  db.prepare("DELETE FROM rate").run();
  const pending = await call("POST", "/v1/auth/start", { body: { email: limited } });
  const wrongCode = pending.body.code === "000000" ? "111111" : "000000";
  const guesses = await Promise.all(Array.from({ length: 40 }, () => call("POST", "/v1/auth/verify", { body: { email: limited, code: wrongCode } })));
  assert.ok(guesses.every(r => r.status === 401));
  assert.equal(db.prepare("SELECT attempts FROM codes WHERE email = ?").get(limited).attempts, 5);
  const locked = await call("POST", "/v1/auth/verify", { body: { email: limited, code: pending.body.code } });
  const absent = await call("POST", "/v1/auth/verify", { body: { email: stranger, code: wrongCode } });
  assert.deepEqual(locked.body, absent.body);
  assert.deepEqual(guesses[0].body, absent.body);

  // IPv6 addresses in the same /64 share both sign-in rate windows.
  db.prepare("DELETE FROM rate").run();
  setRate("verify-ip:2001:db8:abcd:1::/64", 60);
  assert.equal((await call("POST", "/v1/auth/verify", { ip: "2001:0db8:abcd:0001::99", body: { email: limited, code: wrongCode } })).status, 429);
  assert.equal((await call("POST", "/v1/auth/verify", { ip: "2001:db8:abcd:2::99", body: { email: limited, code: wrongCode } })).status, 401);
  setRate("start-ip:2001:db8:abcd:1::/64", 30);
  assert.equal((await call("POST", "/v1/auth/start", { ip: "2001:db8:abcd:1::1234", body: { email: stranger } })).status, 429);

  // Housekeeping runs cleanly (wrangler's test route for the cron).
  assert.equal((await fetch(`${BASE}/__scheduled?cron=17+4+*+*+*`)).status, 200);

  // Invite mode gives the same acknowledgment for every account state.
  const exited = new Promise(resolve => dev.once("exit", resolve));
  stop();
  await exited;
  db.prepare("DELETE FROM rate").run();
  dev = startDev("invite");
  await waitReady();
  const existingEmail = `existing-${stamp}@example.com`;
  db.prepare("INSERT INTO users (id,email,created_at) VALUES (?,?,?)").run("existing-local", existingEmail, Date.now());
  setRate("service:codes", 2);
  setRate("service:new-accounts", 2);
  const existingStart = await call("POST", "/v1/auth/start", { body: { email: existingEmail } });
  const deniedStart = await call("POST", "/v1/auth/start", { body: { email: stranger } });
  assert.equal(existingStart.status, 200);
  assert.equal(deniedStart.status, 200);
  assert.deepEqual(Object.keys(existingStart.body), Object.keys(deniedStart.body));
  assert.equal(db.prepare("SELECT COUNT(*) AS n FROM codes WHERE email = ?").get(stranger).n, 0);
  const successes = await Promise.all(Array.from({ length: 10 }, () => call("POST", "/v1/auth/verify", { body: { email: existingEmail, code: existingStart.body.code } })));
  assert.equal(successes.filter(r => r.status === 200).length, 1);
  assert.ok(successes.every(r => r.status === 200 || r.status === 401));
  db.prepare("DELETE FROM rate").run();
  db.prepare("INSERT INTO invites (email, created_at) VALUES (?, ?)").run(stranger, Date.now());
  const invited = await call("POST", "/v1/auth/start", { body: { email: stranger } });
  assert.equal(invited.status, 200);
  assert.equal(db.prepare("SELECT COUNT(*) AS n FROM codes WHERE email = ?").get(stranger).n, 1);
  assert.notEqual(db.prepare("SELECT code_hash FROM codes WHERE email = ?").get(stranger).code_hash, sha(`${stranger}:${invited.body.code}`));
  db.prepare("UPDATE codes SET expires_at = 0 WHERE email = ?").run(stranger);
  assert.deepEqual((await call("POST", "/v1/auth/verify", { body: { email: stranger, code: invited.body.code } })).body, absent.body);

  // An optional R2 binding takes precedence and has no KV daily upload budget.
  const inviteExited = new Promise(resolve => dev.once("exit", resolve));
  stop();
  await inviteExited;
  dev = startDev("invite", true);
  await waitReady();
  const r2Token = successes.find(r => r.status === 200).body.token;
  const r2Raw = new TextEncoder().encode("R2 local file");
  const r2Hash = sha(r2Raw);
  setRate("service:uploads", 800);
  assert.equal((await call("PUT", `/v1/files/${r2Hash}`, { token: r2Token, raw: r2Raw })).status, 200);
  assert.equal(sha((await call("GET", `/v1/files/${r2Hash}`, { token: r2Token })).body), r2Hash);
  assert.equal((await kvKeys("existing-local/")).length, 0);
  assert.equal((await call("DELETE", "/v1/account", { token: r2Token })).status, 200);
  assert.equal((await fetch(`${BASE}/__scheduled?cron=17+4+*+*+*`)).status, 200);

  const r2Exited = new Promise(resolve => dev.once("exit", resolve));
  stop();
  await r2Exited;
  dev = startDev("open", false, "invalid");
  await waitReady();
  const invalid = "invalid-provider@example.com";
  assert.equal((await call("POST", "/v1/auth/start", { body: { email: invalid } })).status, 503);
  assert.equal(db.prepare("SELECT 1 FROM codes WHERE email = ?").get(invalid), undefined);
  assert.ok(!log.includes(`sign-in code for ${invalid}`));
  console.log("sync server e2e: all checks passed");
  process.exitCode = 0;
} catch (error) {
  console.error(log.split("\n").slice(-40).join("\n"));
  throw error;
} finally {
  db.close();
  stop();
  setTimeout(() => process.exit(), 500);
}
