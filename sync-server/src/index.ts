// MassiveEQ profile sync server. See docs/sync.md for the protocol.

export interface Env {
  DB: D1Database;
  /** Profile files: R2 when bound (preferred), otherwise KV. */
  BLOBS?: R2Bucket;
  FILES?: KVNamespace;
  EMAIL?: SendEmail;
  EMAIL_PROVIDER?: string;
  EMAIL_FROM?: string;
  RESEND_API_KEY?: string;
  /** "open" (default): anyone can sign up, within the limits below. "invite": only invited or existing accounts. */
  SIGNUPS?: string;
  /** Sign-in emails the whole service sends per day (default 80, under Resend's free 100/day). */
  DAILY_CODE_LIMIT?: string;
  /** New addresses that may start signing up per day (default 40). Existing accounts are never held back by it. */
  NEW_ACCOUNTS_PER_DAY?: string;
  /** Storage per account in MiB (default 100). */
  ACCOUNT_MB?: string;
  /** Storage for the whole service in MiB (default 900, inside KV's free 1 GB). */
  TOTAL_MB?: string;
  /** Local development only: return sign-in codes in the response. */
  DEV_ECHO_CODE?: string;
}

const LIMITS = {
  profiles: 500,
  textBytes: 256 * 1024,
  filesPerProfile: 32,
  fileBytes: 24 * 1024 * 1024,
  nameChars: 200,
  deviceChars: 100,
  codesPerEmailPerHour: 5,
  codesPerIpPerHour: 30,
  codeTries: 5,
  verifiesPerIpPerHour: 60,
  codeTtlMs: 10 * 60 * 1000,
  changesPage: 200,
  /** A changes page stops growing past this many bytes of profile data. */
  changesPageBytes: 4 * 1024 * 1024,
};

const HOUR = 60 * 60 * 1000;
const DAY = 24 * HOUR;

function accountBytes(env: Env): number {
  const mb = Number(env.ACCOUNT_MB ?? "100");
  return (Number.isFinite(mb) && mb > 0 ? mb : 100) * 1024 * 1024;
}

function setting(value: string | undefined, fallback: number): number {
  const n = Number(value ?? fallback);
  return Number.isFinite(n) && n > 0 ? n : fallback;
}

const dailyCodeLimit = (env: Env) => setting(env.DAILY_CODE_LIMIT, 80);
const newAccountsPerDay = (env: Env) => setting(env.NEW_ACCOUNTS_PER_DAY, 40);
const totalBytes = (env: Env) => setting(env.TOTAL_MB, 900) * 1024 * 1024;
const SHA256 = /^[0-9a-f]{64}$/;
const PROFILE_ID = /^[A-Za-z0-9-]{1,64}$/;
// Files live inside the profile folder: assets/ and curves/, no traversal.
const FILE_PATH = /^(assets|curves)\/[A-Za-z0-9 ._()+,-]{1,200}$/;

class HttpError extends Error {
  constructor(
    readonly status: number,
    message: string,
    readonly body?: unknown,
    readonly headers?: Record<string, string>,
  ) {
    super(message);
  }
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    try {
      return await route(request, env);
    } catch (error) {
      if (error instanceof HttpError) {
        return json(error.body ?? { error: error.message }, error.status, error.headers);
      }
      console.error("unhandled", error);
      return json({ error: "internal error" }, 500);
    }
  },

  /** Daily housekeeping (cron in wrangler.jsonc). */
  async scheduled(_event: ScheduledController, env: Env): Promise<void> {
    await cleanUp(env);
  },
} satisfies ExportedHandler<Env>;

async function route(request: Request, env: Env): Promise<Response> {
  const url = new URL(request.url);
  const path = url.pathname.replace(/\/+$/, "");
  const method = request.method;

  if (path === "" || path === "/v1") {
    return json({ service: "massiveeq-sync", version: 1 });
  }
  if (method === "POST" && path === "/v1/auth/start") return authStart(request, env);
  if (method === "POST" && path === "/v1/auth/verify") return authVerify(request, env);

  const session = await authenticate(request, env);
  if (method === "POST" && path === "/v1/auth/logout") {
    await env.DB.prepare("DELETE FROM sessions WHERE token_hash = ?").bind(session.tokenHash).run();
    return json({ ok: true });
  }
  if (method === "GET" && path === "/v1/account") return account(env, session);
  if (method === "DELETE" && path === "/v1/account") return deleteAccount(env, session);
  if (method === "GET" && path === "/v1/changes") return changes(url, env, session);
  if (method === "POST" && path === "/v1/files/missing") return missingFiles(request, env, session);

  const file = path.match(/^\/v1\/files\/([0-9a-f]{64})$/);
  if (file && method === "PUT") return putFile(request, env, session, file[1]);
  if (file && method === "GET") return getFile(env, session, file[1]);

  const profile = path.match(/^\/v1\/profiles\/([^/]+)$/);
  if (profile && method === "PUT") return putProfile(request, env, session, decodeURIComponent(profile[1]));

  throw new HttpError(404, "not found");
}

// --- sign-in --------------------------------------------------------------

async function authStart(request: Request, env: Env): Promise<Response> {
  const body = await readJson(request);
  const email = normalizeEmail(body.email);
  // Without a mail provider the code would only reach the server log: refuse
  // rather than pretend, except for local development.
  if ((env.EMAIL_PROVIDER ?? "log") === "log" && !isLocal(request)) {
    throw new HttpError(503, "sign-in email is not set up on this server");
  }
  const ip = request.headers.get("CF-Connecting-IP") ?? "local";
  await rateLimit(env, `ip:${await sha256Hex(ip)}`, LIMITS.codesPerIpPerHour, HOUR, "too many codes requested; try again in an hour");
  const existing = await env.DB.prepare("SELECT 1 AS ok FROM users WHERE email = ?").bind(email).first<{ ok: number }>();
  if (!existing) {
    if ((env.SIGNUPS ?? "open") === "invite") {
      const invited = await env.DB.prepare("SELECT 1 AS ok FROM invites WHERE email = ?").bind(email).first<{ ok: number }>();
      if (!invited) throw new HttpError(403, "sync is invite-only right now");
    }
  }
  await rateLimit(env, `email:${await sha256Hex(email)}`, LIMITS.codesPerEmailPerHour, HOUR, "too many codes requested; try again in an hour");
  // Public sign-up, metered: only so many new addresses a day. Existing
  // accounts always get their codes (within the daily email ceiling).
  if (!existing) {
    // Count each new address once, not each resend of its code.
    const pending = await env.DB.prepare("SELECT 1 AS ok FROM codes WHERE email = ?").bind(email).first<{ ok: number }>();
    if (!pending) {
      await rateLimit(env, "service:new-accounts", newAccountsPerDay(env), DAY, "sync is full for new accounts today; try again tomorrow");
    }
  }
  // A ceiling for the whole service, so nobody can spend the day's email quota.
  await rateLimit(env, "service:codes", dailyCodeLimit(env), DAY, "sign-in is busy today; try again tomorrow");

  const code = sixDigits();
  await env.DB.prepare(
    `INSERT INTO codes (email, code_hash, expires_at, attempts) VALUES (?, ?, ?, 0)
     ON CONFLICT(email) DO UPDATE SET code_hash = excluded.code_hash,
       expires_at = excluded.expires_at, attempts = 0`,
  )
    .bind(email, await sha256Hex(`${email}:${code}`), Date.now() + LIMITS.codeTtlMs)
    .run();
  await sendCode(env, email, code);

  const echo = env.DEV_ECHO_CODE === "1" && isLocal(request);
  return json(echo ? { ok: true, code } : { ok: true });
}

async function authVerify(request: Request, env: Env): Promise<Response> {
  const body = await readJson(request);
  const email = normalizeEmail(body.email);
  const code = String(body.code ?? "").trim();
  const device = cleanText(body.device, LIMITS.deviceChars) || "Unknown device";

  const ip = request.headers.get("CF-Connecting-IP") ?? "local";
  await rateLimit(env, `verify:${await sha256Hex(ip)}`, LIMITS.verifiesPerIpPerHour, HOUR, "too many attempts; try again in an hour");

  // Count the attempt before comparing, in one statement, so parallel
  // requests can't get more than codeTries guesses.
  const row = await env.DB.prepare(
    "UPDATE codes SET attempts = attempts + 1 WHERE email = ? AND attempts < ? AND expires_at >= ? RETURNING code_hash",
  )
    .bind(email, LIMITS.codeTries, Date.now())
    .first<{ code_hash: string }>();
  if (!row) throw new HttpError(401, "the code has expired; ask for a new one");
  const hash = await sha256Hex(`${email}:${code}`);
  if (!/^\d{6}$/.test(code) || hash !== row.code_hash) {
    throw new HttpError(401, "that code is not right");
  }
  // A code signs in once.
  const claimed = await env.DB.prepare("DELETE FROM codes WHERE email = ? AND code_hash = ? RETURNING email")
    .bind(email, hash)
    .first<{ email: string }>();
  if (!claimed) throw new HttpError(401, "the code has expired; ask for a new one");

  const now = Date.now();
  await env.DB.prepare("INSERT INTO users (id, email, created_at) VALUES (?, ?, ?) ON CONFLICT(email) DO NOTHING")
    .bind(crypto.randomUUID(), email, now)
    .run();
  const user = await env.DB.prepare("SELECT id FROM users WHERE email = ?").bind(email).first<{ id: string }>();
  if (!user) throw new HttpError(500, "account could not be created");

  const token = randomToken();
  await env.DB.prepare(
    "INSERT INTO sessions (token_hash, user_id, device, created_at, last_seen) VALUES (?, ?, ?, ?, ?)",
  )
    .bind(await sha256Hex(token), user.id, device, now, now)
    .run();
  return json({ token, email });
}

interface Session {
  userId: string;
  email: string;
  device: string;
  tokenHash: string;
}

async function authenticate(request: Request, env: Env): Promise<Session> {
  const header = request.headers.get("Authorization") ?? "";
  const token = header.startsWith("Bearer ") ? header.slice(7).trim() : "";
  if (!token) throw new HttpError(401, "sign in first");
  const tokenHash = await sha256Hex(token);
  const row = await env.DB.prepare(
    `SELECT s.user_id, s.device, s.last_seen, u.email FROM sessions s JOIN users u ON u.id = s.user_id
     WHERE s.token_hash = ?`,
  )
    .bind(tokenHash)
    .first<{ user_id: string; device: string; last_seen: number; email: string }>();
  if (!row) throw new HttpError(401, "signed out; sign in again");
  // Touch at most hourly to keep writes down.
  if (Date.now() - row.last_seen > HOUR) {
    await env.DB.prepare("UPDATE sessions SET last_seen = ? WHERE token_hash = ?").bind(Date.now(), tokenHash).run();
  }
  return { userId: row.user_id, email: row.email, device: row.device, tokenHash };
}

async function sendCode(env: Env, email: string, code: string): Promise<void> {
  const from = env.EMAIL_FROM ?? "MassiveEQ <noreply@example.com>";
  const subject = `${code} is your MassiveEQ code`;
  const text =
    `Your MassiveEQ sign-in code is ${code}\n\n` +
    "It works for 10 minutes. If you didn't ask for it, ignore this email; nobody can sign in without the code.\n";
  switch (env.EMAIL_PROVIDER ?? "log") {
    case "cloudflare": {
      if (!env.EMAIL) throw new HttpError(500, "email is not configured");
      try {
        await env.EMAIL.send({ to: email, from: parseAddress(from), subject, text });
      } catch (error) {
        console.error("email send failed", error);
        throw new HttpError(502, "the code could not be emailed; try again later");
      }
      return;
    }
    case "resend": {
      const response = await fetch("https://api.resend.com/emails", {
        method: "POST",
        headers: { Authorization: `Bearer ${env.RESEND_API_KEY}`, "Content-Type": "application/json" },
        body: JSON.stringify({ from, to: [email], subject, text }),
      });
      if (!response.ok) {
        console.error("resend failed", response.status, await response.text());
        throw new HttpError(502, "the code could not be emailed; try again later");
      }
      return;
    }
    default:
      console.log(`sign-in code for ${email}: ${code}`);
  }
}

// --- account --------------------------------------------------------------

async function account(env: Env, session: Session): Promise<Response> {
  const usage = await env.DB.prepare(
    "SELECT bytes, (SELECT COUNT(*) FROM profiles WHERE user_id = ? AND deleted = 0) AS profiles FROM users WHERE id = ?",
  )
    .bind(session.userId, session.userId)
    .first<{ bytes: number; profiles: number }>();
  const devices = await env.DB.prepare("SELECT device, last_seen FROM sessions WHERE user_id = ? ORDER BY last_seen DESC")
    .bind(session.userId)
    .all<{ device: string; last_seen: number }>();
  return json({
    email: session.email,
    device: session.device,
    bytes: usage?.bytes ?? 0,
    profiles: usage?.profiles ?? 0,
    devices: devices.results,
  });
}

async function deleteAccount(env: Env, session: Session): Promise<Response> {
  // The files table lists every stored blob, so no bucket listing is needed.
  for (;;) {
    const rows = await env.DB.prepare("SELECT sha256 FROM files WHERE user_id = ? LIMIT 200")
      .bind(session.userId)
      .all<{ sha256: string }>();
    if (rows.results.length === 0) break;
    await Promise.all(rows.results.map((r) => blobDelete(env, `${session.userId}/${r.sha256}`)));
    await env.DB.prepare(
      `DELETE FROM files WHERE user_id = ? AND sha256 IN (${rows.results.map(() => "?").join(",")})`,
    )
      .bind(session.userId, ...rows.results.map((r) => r.sha256))
      .run();
  }
  await env.DB.batch([
    env.DB.prepare("DELETE FROM profiles WHERE user_id = ?").bind(session.userId),
    env.DB.prepare("DELETE FROM files WHERE user_id = ?").bind(session.userId),
    env.DB.prepare("DELETE FROM sessions WHERE user_id = ?").bind(session.userId),
    env.DB.prepare("DELETE FROM users WHERE id = ?").bind(session.userId),
  ]);
  return json({ ok: true });
}

// --- profiles -------------------------------------------------------------

interface FileRef {
  sha256: string;
  size: number;
}

interface ProfileRow {
  id: string;
  revision: number;
  deleted: number;
  name: string;
  trim_db: number;
  text: string;
  files: string;
  updated_at: number;
  device: string;
}

function profileJson(row: ProfileRow) {
  return {
    id: row.id,
    revision: row.revision,
    deleted: row.deleted === 1,
    name: row.name,
    trim_db: row.trim_db,
    text: row.text,
    files: JSON.parse(row.files) as Record<string, FileRef>,
    updated_at: row.updated_at,
    device: row.device,
  };
}

async function changes(url: URL, env: Env, session: Session): Promise<Response> {
  const since = Number(url.searchParams.get("since") ?? "0");
  if (!Number.isSafeInteger(since) || since < 0) throw new HttpError(400, "since must be a revision");
  const rows = await env.DB.prepare(
    `SELECT id, revision, deleted, name, trim_db, text, files, updated_at, device FROM profiles
     WHERE user_id = ? AND revision > ? ORDER BY revision LIMIT ?`,
  )
    .bind(session.userId, since, LIMITS.changesPage + 1)
    .all<ProfileRow>();
  // Bounded by count and by bytes, so a catch-up never builds a huge response.
  const page: ProfileRow[] = [];
  let bytes = 0;
  for (const row of rows.results.slice(0, LIMITS.changesPage)) {
    bytes += row.text.length + row.files.length + row.name.length;
    if (page.length > 0 && bytes > LIMITS.changesPageBytes) break;
    page.push(row);
  }
  const cursor = page.length > 0 ? page[page.length - 1].revision : since;
  return json({ cursor, more: rows.results.length > page.length, profiles: page.map(profileJson) });
}

async function putProfile(request: Request, env: Env, session: Session, id: string): Promise<Response> {
  if (!PROFILE_ID.test(id)) throw new HttpError(400, "bad profile id");
  const body = await readJson(request);
  const base = Number(body.base_revision ?? 0);
  if (!Number.isSafeInteger(base) || base < 0) throw new HttpError(400, "bad base_revision");
  const deleted = body.deleted === true;
  const name = cleanText(body.name, LIMITS.nameChars);
  const trim = Number(body.trim_db ?? 0);
  const text = typeof body.text === "string" ? body.text : "";
  if (!deleted && !name) throw new HttpError(400, "a profile needs a name");
  if (!Number.isFinite(trim) || Math.abs(trim) > 24) throw new HttpError(400, "trim must be within ±24 dB");
  if (new TextEncoder().encode(text).length > LIMITS.textBytes) throw new HttpError(413, "profile text is too large");
  const files = deleted ? {} : validateFiles(body.files);

  // Every referenced file must already be uploaded by this account.
  const hashes = [...new Set(Object.values(files).map((f) => f.sha256))];
  if (hashes.length > 0) {
    const known = await knownFiles(env, session.userId, hashes);
    const missing = hashes.filter((h) => !known.has(h));
    if (missing.length > 0) throw new HttpError(409, "files missing", { error: "files missing", missing });
  }

  if (base === 0 && !deleted) {
    const count = await env.DB.prepare("SELECT COUNT(*) AS n FROM profiles WHERE user_id = ? AND deleted = 0")
      .bind(session.userId)
      .first<{ n: number }>();
    if ((count?.n ?? 0) >= LIMITS.profiles) throw new HttpError(413, `an account holds at most ${LIMITS.profiles} profiles`);
  }

  const now = Date.now();
  // One transaction: take the next revision, then write only if the base is
  // still current. A new profile (base 0) must not exist yet.
  const results = await env.DB.batch([
    env.DB.prepare("UPDATE users SET seq = seq + 1 WHERE id = ?").bind(session.userId),
    env.DB.prepare(
      `INSERT INTO profiles (user_id, id, revision, deleted, name, trim_db, text, files, updated_at, device)
       SELECT ?1, ?2, seq, ?3, ?4, ?5, ?6, ?7, ?8, ?9 FROM users WHERE id = ?1 AND ?10 = 0
         AND (?3 = 1 OR (SELECT COUNT(*) FROM profiles WHERE user_id = ?1 AND deleted = 0) < ?11)
       ON CONFLICT(user_id, id) DO NOTHING`,
    ).bind(session.userId, id, deleted ? 1 : 0, name, trim, deleted ? "" : text, JSON.stringify(files), now, session.device, base, LIMITS.profiles),
    env.DB.prepare(
      `UPDATE profiles SET revision = (SELECT seq FROM users WHERE id = ?1), deleted = ?3, name = ?4,
         trim_db = ?5, text = ?6, files = ?7, updated_at = ?8, device = ?9
       WHERE user_id = ?1 AND id = ?2 AND revision = ?10 AND ?10 > 0
         AND (?3 = 1 OR deleted = 0 OR (SELECT COUNT(*) FROM profiles WHERE user_id = ?1 AND deleted = 0) < ?11)`,
    ).bind(session.userId, id, deleted ? 1 : 0, name, trim, deleted ? "" : text, JSON.stringify(files), now, session.device, base, LIMITS.profiles),
  ]);
  const written = (results[1].meta.changes ?? 0) + (results[2].meta.changes ?? 0);
  const current = await env.DB.prepare(
    "SELECT id, revision, deleted, name, trim_db, text, files, updated_at, device FROM profiles WHERE user_id = ? AND id = ?",
  )
    .bind(session.userId, id)
    .first<ProfileRow>();
  if (written === 0) {
    // Not a conflict: the write would have gone over the profile limit.
    const sameBase = current ? current.revision === base : base === 0;
    if (!deleted && sameBase) throw new HttpError(413, `an account holds at most ${LIMITS.profiles} profiles`);
    throw new HttpError(409, "changed elsewhere", { error: "changed elsewhere", current: current ? profileJson(current) : null });
  }
  return json(profileJson(current!));
}

function validateFiles(value: unknown): Record<string, FileRef> {
  if (value === undefined || value === null) return {};
  if (typeof value !== "object" || Array.isArray(value)) throw new HttpError(400, "files must be an object");
  const entries = Object.entries(value as Record<string, unknown>);
  if (entries.length > LIMITS.filesPerProfile) throw new HttpError(413, "too many files in one profile");
  const files: Record<string, FileRef> = {};
  for (const [path, ref] of entries) {
    if (!FILE_PATH.test(path) || path.includes("..")) throw new HttpError(400, `bad file path: ${path}`);
    const r = ref as Partial<FileRef>;
    if (typeof r?.sha256 !== "string" || !SHA256.test(r.sha256) || !Number.isSafeInteger(r.size) || (r.size ?? -1) < 0) {
      throw new HttpError(400, `bad file entry: ${path}`);
    }
    files[path] = { sha256: r.sha256, size: r.size! };
  }
  return files;
}

// --- files ----------------------------------------------------------------

async function knownFiles(env: Env, userId: string, hashes: string[]): Promise<Set<string>> {
  const known = new Set<string>();
  for (let i = 0; i < hashes.length; i += 50) {
    const chunk = hashes.slice(i, i + 50);
    const rows = await env.DB.prepare(
      `SELECT sha256 FROM files WHERE user_id = ? AND sha256 IN (${chunk.map(() => "?").join(",")})`,
    )
      .bind(userId, ...chunk)
      .all<{ sha256: string }>();
    rows.results.forEach((r) => known.add(r.sha256));
  }
  return known;
}

async function missingFiles(request: Request, env: Env, session: Session): Promise<Response> {
  const body = await readJson(request);
  const hashes = Array.isArray(body.sha256) ? body.sha256.filter((h: unknown) => typeof h === "string" && SHA256.test(h)) : [];
  if (hashes.length > 1000) throw new HttpError(413, "too many hashes");
  const known = await knownFiles(env, session.userId, hashes);
  return json({ missing: hashes.filter((h: string) => !known.has(h)) });
}

async function putFile(request: Request, env: Env, session: Session, sha256: string): Promise<Response> {
  const declared = Number(request.headers.get("Content-Length") ?? "-1");
  if (declared > LIMITS.fileBytes) throw new HttpError(413, "file is too large");
  const bytes = new Uint8Array(await request.arrayBuffer());
  if (bytes.length > LIMITS.fileBytes) throw new HttpError(413, "file is too large");
  if ((await sha256Hex(bytes)) !== sha256) throw new HttpError(400, "file does not match its hash");

  const existing = await knownFiles(env, session.userId, [sha256]);
  if (existing.has(sha256)) return json({ ok: true });

  // Reserve the space first, in one statement, so parallel uploads can't
  // overshoot the quota; give it back if anything after this fails.
  const reserved = await env.DB.prepare(
    `UPDATE users SET bytes = bytes + ?2 WHERE id = ?1 AND bytes + ?2 <= ?3
       AND (SELECT COALESCE(SUM(bytes), 0) FROM users) + ?2 <= ?4`,
  )
    .bind(session.userId, bytes.length, accountBytes(env), totalBytes(env))
    .run();
  if ((reserved.meta.changes ?? 0) === 0) {
    const mine = await env.DB.prepare("SELECT bytes FROM users WHERE id = ?").bind(session.userId).first<{ bytes: number }>();
    throw new HttpError(
      413,
      (mine?.bytes ?? 0) + bytes.length > accountBytes(env)
        ? "account storage is full"
        : "sync storage is full right now; profile text still syncs, files will follow later",
    );
  }
  const refund = () =>
    env.DB.prepare("UPDATE users SET bytes = MAX(bytes - ?, 0) WHERE id = ?").bind(bytes.length, session.userId).run();
  try {
    await blobPut(env, `${session.userId}/${sha256}`, bytes);
    const inserted = await env.DB.prepare(
      "INSERT INTO files (user_id, sha256, size, created_at) VALUES (?, ?, ?, ?) ON CONFLICT DO NOTHING",
    )
      .bind(session.userId, sha256, bytes.length, Date.now())
      .run();
    // Another upload of the same file won the race and already counted it.
    if ((inserted.meta.changes ?? 0) === 0) await refund();
  } catch (error) {
    await refund();
    throw error;
  }
  return json({ ok: true });
}

async function getFile(env: Env, session: Session, sha256: string): Promise<Response> {
  const data = await blobGet(env, `${session.userId}/${sha256}`);
  if (!data) throw new HttpError(404, "file not found");
  return new Response(data, { headers: { "Content-Type": "application/octet-stream" } });
}

// Profile files: R2 if the bucket is bound, else KV.

async function blobPut(env: Env, key: string, bytes: Uint8Array): Promise<void> {
  if (env.BLOBS) await env.BLOBS.put(key, bytes);
  else if (env.FILES) await env.FILES.put(key, bytes);
  else throw new HttpError(500, "file storage is not configured");
}

async function blobGet(env: Env, key: string): Promise<ArrayBuffer | null> {
  if (env.BLOBS) return (await env.BLOBS.get(key))?.arrayBuffer() ?? null;
  if (env.FILES) return env.FILES.get(key, "arrayBuffer");
  return null;
}

async function blobDelete(env: Env, key: string): Promise<void> {
  if (env.BLOBS) await env.BLOBS.delete(key);
  if (env.FILES) await env.FILES.delete(key);
}

// --- housekeeping ---------------------------------------------------------

/**
 * Removes what nothing needs any more: files no live profile references (a
 * day after upload, so an upload waiting for its profile isn't caught),
 * expired codes, old rate windows, and sessions unused for a year.
 */
export async function cleanUp(env: Env, now = Date.now()): Promise<{ files: number }> {
  let removed = 0;
  for (let round = 0; round < 20; round++) {
    const orphans = await env.DB.prepare(
      `SELECT f.user_id, f.sha256, f.size FROM files f
       WHERE f.created_at < ? AND NOT EXISTS (
         SELECT 1 FROM profiles p WHERE p.user_id = f.user_id AND p.deleted = 0 AND instr(p.files, f.sha256) > 0)
       LIMIT 100`,
    )
      .bind(now - DAY)
      .all<{ user_id: string; sha256: string; size: number }>();
    if (orphans.results.length === 0) break;
    for (const file of orphans.results) {
      await blobDelete(env, `${file.user_id}/${file.sha256}`);
      await env.DB.batch([
        env.DB.prepare("DELETE FROM files WHERE user_id = ? AND sha256 = ?").bind(file.user_id, file.sha256),
        env.DB.prepare("UPDATE users SET bytes = MAX(bytes - ?, 0) WHERE id = ?").bind(file.size, file.user_id),
      ]);
      removed++;
    }
  }
  await env.DB.batch([
    env.DB.prepare("DELETE FROM codes WHERE expires_at < ?").bind(now),
    env.DB.prepare("DELETE FROM rate WHERE window_start < ?").bind(now - 2 * DAY),
    env.DB.prepare("DELETE FROM sessions WHERE last_seen < ?").bind(now - 365 * DAY),
  ]);
  return { files: removed };
}

// --- helpers --------------------------------------------------------------

async function rateLimit(env: Env, key: string, max: number, window: number, message: string): Promise<void> {
  const now = Date.now();
  const row = await env.DB.prepare(
    `INSERT INTO rate (key, window_start, count) VALUES (?1, ?2, 1)
     ON CONFLICT(key) DO UPDATE SET
       count = CASE WHEN rate.window_start < ?2 - ?3 THEN 1 ELSE rate.count + 1 END,
       window_start = CASE WHEN rate.window_start < ?2 - ?3 THEN ?2 ELSE rate.window_start END
     RETURNING count`,
  )
    .bind(key, now, window)
    .first<{ count: number }>();
  if ((row?.count ?? 0) > max) {
    throw new HttpError(429, message, undefined, { "Retry-After": String(Math.ceil(window / 1000)) });
  }
}

async function readJson(request: Request): Promise<Record<string, any>> {
  const length = Number(request.headers.get("Content-Length") ?? "0");
  if (length > LIMITS.textBytes + 64 * 1024) throw new HttpError(413, "request is too large");
  try {
    const value = await request.json();
    if (typeof value !== "object" || value === null || Array.isArray(value)) throw new Error();
    return value as Record<string, any>;
  } catch {
    throw new HttpError(400, "expected a JSON object");
  }
}

function normalizeEmail(value: unknown): string {
  const email = String(value ?? "").trim().toLowerCase();
  if (email.length > 254 || !/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(email)) {
    throw new HttpError(400, "enter a valid email address");
  }
  return email;
}

function cleanText(value: unknown, max: number): string {
  return String(value ?? "")
    .replace(/[\u0000-\u001f\u007f]/g, " ")
    .trim()
    .slice(0, max);
}

function parseAddress(value: string): string | { email: string; name: string } {
  const match = value.match(/^\s*(.*?)\s*<([^>]+)>\s*$/);
  return match ? { name: match[1], email: match[2] } : value;
}

function sixDigits(): string {
  // Rejection sampling keeps the digits uniform.
  const buffer = new Uint32Array(1);
  let value: number;
  do {
    crypto.getRandomValues(buffer);
    value = buffer[0];
  } while (value >= 4_294_000_000);
  return String(value % 1_000_000).padStart(6, "0");
}

function randomToken(): string {
  const bytes = new Uint8Array(32);
  crypto.getRandomValues(bytes);
  return btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

async function sha256Hex(data: string | Uint8Array): Promise<string> {
  const bytes = typeof data === "string" ? new TextEncoder().encode(data) : data;
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

function isLocal(request: Request): boolean {
  const host = new URL(request.url).hostname;
  return host === "localhost" || host === "127.0.0.1";
}

function json(body: unknown, status = 200, extra: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json; charset=utf-8", "Cache-Control": "no-store", ...extra },
  });
}
