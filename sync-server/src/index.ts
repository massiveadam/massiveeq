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
  AUTH_SECRET?: string;
  RATE_LIMIT_SECRET?: string;
  /** "open" (default): anyone can sign up, within the limits below. "invite": only invited or existing accounts. */
  SIGNUPS?: string;
  /** Sign-in emails for new accounts per day (default 80). */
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
  tombstones: 2000,
  tombstoneDays: 90,
  filesPerAccount: 2000,
  uploadsPerDay: 200,
  minimumFileBytes: 64 * 1024,
  requestsPerHour: 3000,
  verifyPerIpPerHour: 60,
  sessionDays: 365,
  textBytes: 256 * 1024,
  filesPerProfile: 32,
  fileBytes: 24 * 1024 * 1024,
  nameChars: 200,
  deviceChars: 100,
  codesPerEmailPerHour: 5,
  codesPerIpPerHour: 30,
  codeTries: 5,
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
const FILE_PATH = /^(assets|curves)\/(?!\.)[A-Za-z0-9 ._()+,-]{1,200}(?![\s\S])/;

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
  await rateLimit(env, `account:${session.userId}`, LIMITS.requestsPerHour, HOUR, "too many requests; try again later");
  if (method === "GET" && path === "/v1/sessions") return listSessions(env, session);
  if (method === "DELETE" && path === "/v1/sessions/others") {
    await env.DB.prepare("DELETE FROM sessions WHERE user_id = ? AND token_hash != ?").bind(session.userId, session.tokenHash).run();
    return json({ ok: true });
  }
  const deviceSession = path.match(/^\/v1\/sessions\/([0-9a-f]{64})$/);
  if (method === "DELETE" && deviceSession) {
    await env.DB.prepare("DELETE FROM sessions WHERE user_id = ? AND token_hash = ?").bind(session.userId, deviceSession[1]).run();
    return json({ ok: true });
  }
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
  if (profile && method === "PUT") {
    let id: string;
    try { id = decodeURIComponent(profile[1]); } catch { throw new HttpError(400, "bad profile id"); }
    return putProfile(request, env, session, id);
  }

  throw new HttpError(404, "not found");
}

// --- sign-in --------------------------------------------------------------

async function authStart(request: Request, env: Env): Promise<Response> {
  const body = await readJson(request);
  const email = normalizeEmail(body.email);
  // Without a mail provider the code would only reach the server log: refuse
  // rather than pretend, except for local development.
  const localLog = env.EMAIL_PROVIDER === "log" && isLocal(request);
  if (!localLog && env.EMAIL_PROVIDER !== "cloudflare" && env.EMAIL_PROVIDER !== "resend") {
    throw new HttpError(503, "sign-in email is not set up on this server");
  }
  await rateLimit(env, `start-ip:${ipPrefix(request)}`, LIMITS.codesPerIpPerHour, HOUR, "too many codes requested; try again in an hour");
  await rateLimit(env, `email:${email}`, LIMITS.codesPerEmailPerHour, HOUR, "too many codes requested; try again in an hour");
  const existing = await env.DB.prepare("SELECT 1 AS ok FROM users WHERE email = ?").bind(email).first();
  let allowed = true;
  if (existing) {
    allowed = await withinRate(env, `existing-codes:${email}`, 20, DAY);
  } else {
    if ((env.SIGNUPS ?? "open") === "invite") {
      allowed = !!await env.DB.prepare("SELECT 1 AS ok FROM invites WHERE email = ?").bind(email).first();
    }
    const pending = await env.DB.prepare("SELECT 1 AS ok FROM codes WHERE email = ?").bind(email).first();
    if (allowed && !pending) allowed = await withinRate(env, "service:new-accounts", newAccountsPerDay(env), DAY);
    if (allowed) allowed = await withinRate(env, "service:codes", dailyCodeLimit(env), DAY);
  }
  if (!allowed) return json(env.DEV_ECHO_CODE === "1" && isLocal(request) ? { ok: true, code: sixDigits() } : { ok: true });

  const code = sixDigits();
  await env.DB.prepare(
    `INSERT INTO codes (email, code_hash, expires_at, attempts) VALUES (?, ?, ?, 0)
     ON CONFLICT(email) DO UPDATE SET code_hash = excluded.code_hash,
       expires_at = excluded.expires_at, attempts = 0`,
  )
    .bind(email, await keyedHash(env, "code", `${email}:${code}`), Date.now() + LIMITS.codeTtlMs)
    .run();
  await sendCode(env, email, code, localLog);

  const echo = env.DEV_ECHO_CODE === "1" && isLocal(request);
  return json(echo ? { ok: true, code } : { ok: true });
}

async function authVerify(request: Request, env: Env): Promise<Response> {
  const body = await readJson(request);
  const email = normalizeEmail(body.email);
  const code = String(body.code ?? "").trim();
  const device = cleanText(body.device, LIMITS.deviceChars) || "Unknown device";

  await rateLimit(env, `verify-ip:${ipPrefix(request)}`, LIMITS.verifyPerIpPerHour, HOUR, "too many attempts; try again later");
  const row = await env.DB.prepare(
    "UPDATE codes SET attempts = attempts + 1 WHERE email = ? AND attempts < ? AND expires_at > ? RETURNING code_hash",
  ).bind(email, LIMITS.codeTries, Date.now()).first<{ code_hash: string }>();
  const invalid = () => new HttpError(401, "invalid code; ask for a new one or try again");
  if (!row) throw invalid();
  if (!/^\d{6}$/.test(code) || (await keyedHash(env, "code", `${email}:${code}`)) !== row.code_hash) throw invalid();
  const consumed = await env.DB.prepare("DELETE FROM codes WHERE email = ? AND code_hash = ? RETURNING email")
    .bind(email, row.code_hash).first();
  if (!consumed) throw invalid();

  const now = Date.now();
  await env.DB.prepare("INSERT INTO users (id, email, created_at) VALUES (?, ?, ?) ON CONFLICT(email) DO NOTHING")
    .bind(crypto.randomUUID(), email, now)
    .run();
  const user = await env.DB.prepare("SELECT id FROM users WHERE email = ?").bind(email).first<{ id: string }>();
  if (!user) throw new HttpError(500, "account could not be created");

  const token = randomToken();
  await env.DB.prepare(
    "INSERT INTO sessions (token_hash, user_id, device, created_at, last_seen) VALUES (?, ?, ?, ?, ?)",
  ).bind(await sha256Hex(token), user.id, device, now, now).run();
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
     WHERE s.token_hash = ? AND s.created_at > ? AND s.last_seen > ?`,
  )
    .bind(tokenHash, Date.now() - LIMITS.sessionDays * DAY, Date.now() - LIMITS.sessionDays * DAY)
    .first<{ user_id: string; device: string; last_seen: number; email: string }>();
  if (!row) throw new HttpError(401, "signed out; sign in again");
  // Touch at most hourly to keep writes down.
  if (Date.now() - row.last_seen > HOUR) {
    await env.DB.prepare("UPDATE sessions SET last_seen = ? WHERE token_hash = ?").bind(Date.now(), tokenHash).run();
  }
  return { userId: row.user_id, email: row.email, device: row.device, tokenHash };
}

async function sendCode(env: Env, email: string, code: string, localLog: boolean): Promise<void> {
  const from = env.EMAIL_FROM ?? "MassiveEQ <noreply@example.com>";
  const subject = `${code} is your MassiveEQ code`;
  const text =
    `Your MassiveEQ sign-in code is ${code}\n\n` +
    "It works for 10 minutes. If you didn't ask for it, ignore this email; nobody can sign in without the code.\n";
  switch (env.EMAIL_PROVIDER) {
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
        console.error("resend failed", response.status);
        throw new HttpError(502, "the code could not be emailed; try again later");
      }
      return;
    }
    case "log":
      if (localLog) {
        console.log(`sign-in code for ${email}: ${code}`);
        return;
      }
  }
  throw new HttpError(503, "sign-in email is not set up on this server");
}

// --- account --------------------------------------------------------------

async function account(env: Env, session: Session): Promise<Response> {
  const usage = await env.DB.prepare(
    "SELECT bytes, (SELECT COUNT(*) FROM profiles WHERE user_id = ? AND deleted = 0) AS profiles FROM users WHERE id = ?",
  )
    .bind(session.userId, session.userId)
    .first<{ bytes: number; profiles: number }>();
  const devices = await env.DB.prepare("SELECT device, last_seen FROM sessions WHERE user_id = ? AND created_at > ? AND last_seen > ? ORDER BY last_seen DESC")
    .bind(session.userId, Date.now() - LIMITS.sessionDays * DAY, Date.now() - LIMITS.sessionDays * DAY)
    .all<{ device: string; last_seen: number }>();
  return json({
    email: session.email,
    device: session.device,
    bytes: usage?.bytes ?? 0,
    profiles: usage?.profiles ?? 0,
    devices: devices.results,
  });
}

async function listSessions(env: Env, session: Session): Promise<Response> {
  const rows = await env.DB.prepare(
    "SELECT token_hash AS id, device, created_at, last_seen FROM sessions WHERE user_id = ? AND created_at > ? AND last_seen > ? ORDER BY last_seen DESC",
  ).bind(session.userId, Date.now() - LIMITS.sessionDays * DAY, Date.now() - LIMITS.sessionDays * DAY)
    .all<{ id: string; device: string; created_at: number; last_seen: number }>();
  return json({ sessions: rows.results.map(row => ({ ...row, current: row.id === session.tokenHash })) });
}

async function deleteAccount(env: Env, session: Session): Promise<Response> {
  await env.DB.batch([
    env.DB.prepare("INSERT OR IGNORE INTO deleted_blob_users (user_id, deleted_at) VALUES (?, ?)").bind(session.userId, Date.now()),
    env.DB.prepare("DELETE FROM invites WHERE email = ?").bind(session.email),
    env.DB.prepare("DELETE FROM codes WHERE email = ?").bind(session.email),
    env.DB.prepare("DELETE FROM users WHERE id = ?").bind(session.userId),
  ]);
  await sweepBlobs(env, session.userId, true, Date.now());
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
  const sizes = await env.DB.prepare(
    `SELECT revision, length(CAST(text AS BLOB)) * 6 + length(CAST(files AS BLOB)) * 6 + 8192 AS size
     FROM profiles WHERE user_id = ? AND revision > ? ORDER BY revision LIMIT ?`,
  ).bind(session.userId, since, LIMITS.changesPage + 1).all<{ revision: number; size: number }>();
  let estimated = 128;
  let through = since;
  for (const row of sizes.results.slice(0, LIMITS.changesPage)) {
    if (through !== since && estimated + row.size > LIMITS.changesPageBytes) break;
    estimated += row.size;
    through = row.revision;
  }
  const rows = await env.DB.prepare(
    `SELECT id, revision, deleted, name, trim_db, text, files, updated_at, device FROM profiles
     WHERE user_id = ? AND revision > ? AND revision <= ? ORDER BY revision LIMIT ?`,
  ).bind(session.userId, since, through, LIMITS.changesPage).all<ProfileRow>();
  const page: ReturnType<typeof profileJson>[] = [];
  let bytes = 128;
  for (const row of rows.results) {
    const profile = profileJson(row);
    const size = new TextEncoder().encode(JSON.stringify(profile)).length + 1;
    if (bytes + size > LIMITS.changesPageBytes) break;
    bytes += size;
    page.push(profile);
  }
  const cursor = page.at(-1)?.revision ?? since;
  return json({ cursor, more: sizes.results.some(row => row.revision > cursor), profiles: page });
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
    const known = await knownFiles(env, session.userId, hashes, true);
    const missing = hashes.filter((h) => !known.has(h));
    if (missing.length > 0) throw new HttpError(409, "files missing", { error: "files missing", missing });
  }

  const now = Date.now();
  // One transaction: take the next revision, then write only if the base is
  // still current. A new profile (base 0) must not exist yet.
  const guard = `
    AND (SELECT COUNT(*) FROM profiles WHERE user_id = ?1 AND id != ?2 AND deleted = ?3) < ?11
    AND (?12 <= COALESCE((SELECT length(CAST(text AS BLOB)) FROM profiles WHERE user_id = ?1 AND id = ?2), 0)
      OR ((SELECT bytes FROM users WHERE id = ?1) + ?12 - COALESCE((SELECT length(CAST(text AS BLOB)) FROM profiles WHERE user_id = ?1 AND id = ?2), 0) <= ?13
      AND (SELECT bytes FROM service_usage WHERE id = 1) + ?12 - COALESCE((SELECT length(CAST(text AS BLOB)) FROM profiles WHERE user_id = ?1 AND id = ?2), 0) <= ?14))`;
  const args = [session.userId, id, deleted ? 1 : 0, name, trim, deleted ? "" : text, JSON.stringify(files), now, session.device, base,
    deleted ? LIMITS.tombstones : LIMITS.profiles, deleted ? 0 : new TextEncoder().encode(text).length, accountBytes(env), totalBytes(env)];
  const results = await env.DB.batch([
    env.DB.prepare("UPDATE users SET seq = seq + 1 WHERE id = ?").bind(session.userId),
    env.DB.prepare(
      `INSERT INTO profiles (user_id, id, revision, deleted, name, trim_db, text, files, updated_at, device)
       SELECT ?1, ?2, seq, ?3, ?4, ?5, ?6, ?7, ?8, ?9 FROM users WHERE id = ?1 AND ?10 = 0 ${guard}
       ON CONFLICT(user_id, id) DO NOTHING`,
    ).bind(...args),
    env.DB.prepare(
      `UPDATE profiles SET revision = (SELECT seq FROM users WHERE id = ?1), deleted = ?3, name = ?4,
         trim_db = ?5, text = ?6, files = ?7, updated_at = ?8, device = ?9
       WHERE user_id = ?1 AND id = ?2 AND revision = ?10 AND ?10 > 0 ${guard}`,
    ).bind(...args),
    env.DB.prepare(
      "SELECT id, revision, deleted, name, trim_db, text, files, updated_at, device FROM profiles WHERE user_id = ? AND id = ?",
    ).bind(session.userId, id),
  ]);
  const written = (results[1].meta.changes ?? 0) + (results[2].meta.changes ?? 0);
  // Read the acknowledged revision inside the conditional write transaction.
  const current = results[3].results[0] as ProfileRow | undefined;
  if (written === 0) {
    if ((!current && base === 0) || current?.revision === base) throw new HttpError(413, "account profile or storage limit reached");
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
    if (!FILE_PATH.test(path)) throw new HttpError(400, `bad file path: ${path}`);
    if (typeof ref !== "object" || ref === null) throw new HttpError(400, `bad file entry: ${path}`);
    if (!("sha256" in ref) || typeof ref.sha256 !== "string" || !SHA256.test(ref.sha256)
      || !("size" in ref) || typeof ref.size !== "number" || !Number.isSafeInteger(ref.size) || ref.size < 0) {
      throw new HttpError(400, `bad file entry: ${path}`);
    }
    files[path] = { sha256: ref.sha256, size: ref.size };
  }
  return files;
}

// --- files ----------------------------------------------------------------

/**
 * The hashes this account has stored. With `touch`, each one found counts as
 * freshly used, so cleanUp leaves it for a day while a profile that relies on
 * it is written.
 */
async function knownFiles(env: Env, userId: string, hashes: string[], touch = false): Promise<Set<string>> {
  const known = new Set<string>();
  for (let i = 0; i < hashes.length; i += 50) {
    const chunk = hashes.slice(i, i + 50);
    const marks = chunk.map(() => "?").join(",");
    const query = touch
      ? env.DB.prepare(`UPDATE files SET created_at = ? WHERE user_id = ? AND ready = 1 AND missing = 0 AND sha256 IN (${marks}) RETURNING sha256`)
        .bind(Date.now(), userId, ...chunk)
      : env.DB.prepare(`SELECT sha256 FROM files WHERE user_id = ? AND ready = 1 AND missing = 0 AND sha256 IN (${marks})`)
        .bind(userId, ...chunk);
    const rows = await query.all<{ sha256: string }>();
    rows.results.forEach((r) => known.add(r.sha256));
  }
  return known;
}

async function missingFiles(request: Request, env: Env, session: Session): Promise<Response> {
  const body = await readJson(request);
  const hashes = Array.isArray(body.sha256) ? body.sha256.filter((h): h is string => typeof h === "string" && SHA256.test(h)) : [];
  if (hashes.length > 1000) throw new HttpError(413, "too many hashes");
  // A file reported as present will be referenced soon: keep it from cleanUp.
  const known = await knownFiles(env, session.userId, hashes, true);
  return json({ missing: hashes.filter((h: string) => !known.has(h)) });
}

function objectKey(user: string, hash: string, generation: string): string {
  return `${user}/${hash}${generation ? `/${generation}` : ""}`;
}

async function putFile(request: Request, env: Env, session: Session, sha256: string): Promise<Response> {
  const length = request.headers.get("Content-Length");
  if (length === null) throw new HttpError(411, "Content-Length is required");
  const declared = Number(length);
  if (!/^\d+$/.test(length) || !Number.isSafeInteger(declared)) throw new HttpError(400, "bad Content-Length");
  if (declared > LIMITS.fileBytes) throw new HttpError(413, "file is too large");
  const bytes = await readBounded(request, Math.min(declared, LIMITS.fileBytes));
  if (bytes.length !== declared) throw new HttpError(400, "Content-Length does not match file");
  if ((await sha256Hex(bytes)) !== sha256) throw new HttpError(400, "file does not match its hash");
  const existing = await env.DB.prepare(
    "UPDATE files SET created_at = ? WHERE user_id = ? AND sha256 = ? AND ready = 1 RETURNING generation, missing",
  ).bind(Date.now(), session.userId, sha256).first<{ generation: string; missing: number }>();
  if (existing && !existing.missing && await blobGet(env, objectKey(session.userId, sha256, existing.generation))) {
    return json({ ok: true });
  }
  await rateLimit(env, `uploads:${session.userId}`, LIMITS.uploadsPerDay, DAY, "daily file upload limit reached");
  if (!env.BLOBS) await rateLimit(env, "service:uploads", 800, DAY, "file storage is busy today; try again tomorrow");
  const billed = Math.max(bytes.length, LIMITS.minimumFileBytes);
  const generation = crypto.randomUUID();
  const key = objectKey(session.userId, sha256, generation);
  // Repair preserves accounting and leaves the previous row readable until
  // the replacement is stored. Concurrent repairs cannot publish over it.
  if (existing) {
    await blobPut(env, key, bytes);
    const repaired = await env.DB.prepare(
      "UPDATE files SET generation = ?, missing = 0 WHERE user_id = ? AND sha256 = ? AND generation = ? AND ready = 1 RETURNING sha256",
    ).bind(generation, session.userId, sha256, existing.generation).first();
    if (!repaired) {
      await blobDelete(env, key);
      throw new HttpError(409, "file changed; retry upload");
    }
    return json({ ok: true });
  }
  const inserted = await env.DB.prepare(
    `INSERT INTO files (user_id, sha256, size, billed_size, ready, created_at, generation)
     SELECT ?1, ?2, ?3, ?4, 0, ?5, ?9 FROM users WHERE id = ?1 AND bytes + ?4 <= ?6
       AND (SELECT bytes FROM service_usage WHERE id = 1) + ?4 <= ?7
       AND (SELECT COUNT(*) FROM files WHERE user_id = ?1) < ?8
     ON CONFLICT DO NOTHING`,
  ).bind(session.userId, sha256, bytes.length, billed, Date.now(), accountBytes(env), totalBytes(env), LIMITS.filesPerAccount, generation).run();
  if ((inserted.meta.changes ?? 0) === 0) throw new HttpError(413, "account file or storage limit reached; retry pending uploads later");
  try {
    await blobPut(env, key, bytes);
    const ready = await env.DB.prepare("UPDATE files SET ready = 1 WHERE user_id = ? AND sha256 = ? AND generation = ? RETURNING sha256")
      .bind(session.userId, sha256, generation).first();
    if (!ready) {
      await blobDelete(env, key);
      throw new HttpError(401, "signed out; sign in again");
    }
  } catch (error) {
    await env.DB.prepare("DELETE FROM files WHERE user_id = ? AND sha256 = ? AND generation = ?").bind(session.userId, sha256, generation).run();
    throw error;
  }
  return json({ ok: true });
}

async function getFile(env: Env, session: Session, sha256: string): Promise<Response> {
  const row = await env.DB.prepare("SELECT generation FROM files WHERE user_id = ? AND sha256 = ? AND ready = 1")
    .bind(session.userId, sha256).first<{ generation: string }>();
  if (!row) throw new HttpError(404, "file not found");
  const data = await blobGet(env, objectKey(session.userId, sha256, row.generation));
  if (!data) {
    await env.DB.prepare("UPDATE files SET missing = 1 WHERE user_id = ? AND sha256 = ? AND generation = ?")
      .bind(session.userId, sha256, row.generation).run();
    throw new HttpError(404, "file not found");
  }
  return new Response(data, { headers: { "Content-Type": "application/octet-stream" } });
}

// Profile files: R2 if the bucket is bound, else KV.

async function blobPut(env: Env, key: string, bytes: Uint8Array): Promise<void> {
  if (env.BLOBS) await env.BLOBS.put(key, bytes);
  else if (env.FILES) await env.FILES.put(key, bytes, { metadata: { created_at: Date.now() } });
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
      `SELECT f.user_id, f.sha256 FROM files f
       WHERE f.created_at < ? AND NOT EXISTS (
         SELECT 1 FROM profiles p WHERE p.user_id = f.user_id AND p.deleted = 0 AND instr(p.files, f.sha256) > 0)
       LIMIT 100`,
    )
      .bind(now - DAY)
      .all<{ user_id: string; sha256: string }>();
    if (orphans.results.length === 0) break;
    for (const file of orphans.results) {
      // Check again while deleting the row: the file may have been used since
      // the list was read. Only then remove the stored object.
      const gone = await env.DB.prepare(
        `DELETE FROM files WHERE user_id = ?1 AND sha256 = ?2 AND created_at < ?3 AND NOT EXISTS (
           SELECT 1 FROM profiles p WHERE p.user_id = ?1 AND p.deleted = 0 AND instr(p.files, ?2) > 0)
         RETURNING generation`,
      )
        .bind(file.user_id, file.sha256, now - DAY)
        .first<{ generation: string }>();
      if (!gone) continue;
      await blobDelete(env, objectKey(file.user_id, file.sha256, gone.generation));
      removed++;
    }
  }
  await env.DB.batch([
    env.DB.prepare("DELETE FROM codes WHERE expires_at < ?").bind(now),
    env.DB.prepare("DELETE FROM rate WHERE window_start < ?").bind(now - 2 * DAY),
    env.DB.prepare("DELETE FROM sessions WHERE last_seen < ? OR created_at < ?").bind(now - LIMITS.sessionDays * DAY, now - LIMITS.sessionDays * DAY),
    env.DB.prepare("DELETE FROM profiles WHERE deleted = 1 AND updated_at < ?").bind(now - LIMITS.tombstoneDays * DAY),
  ]);
  const prefixes = await env.DB.prepare("SELECT id AS user_id, 0 AS deleted FROM users UNION ALL SELECT user_id, 1 AS deleted FROM deleted_blob_users")
    .all<{ user_id: string; deleted: number }>();
  for (const prefix of prefixes.results) await sweepBlobs(env, prefix.user_id, prefix.deleted === 1, now);
  await env.DB.prepare("DELETE FROM deleted_blob_users WHERE deleted_at < ?").bind(now - LIMITS.tombstoneDays * DAY).run();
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
    .bind(await keyedHash(env, "rate", key), now, window)
    .first<{ count: number }>();
  if ((row?.count ?? 0) > max) {
    throw new HttpError(429, message, undefined, { "Retry-After": String(Math.ceil(window / 1000)) });
  }
}

async function readJson(request: Request): Promise<Record<string, unknown>> {
  if (request.headers.get("Content-Type")?.split(";")[0].trim().toLowerCase() !== "application/json") {
    throw new HttpError(415, "Content-Type must be application/json");
  }
  const length = Number(request.headers.get("Content-Length") ?? "0");
  if (length > LIMITS.textBytes * 6 + 64 * 1024) throw new HttpError(413, "request is too large");
  try {
    const bytes = await readBounded(request, LIMITS.textBytes * 6 + 64 * 1024);
    const value: unknown = JSON.parse(new TextDecoder().decode(bytes));
    if (typeof value !== "object" || value === null || Array.isArray(value)) throw new Error();
    return value as Record<string, unknown>;
  } catch (error) {
    if (error instanceof HttpError) throw error;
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

let developmentSecret: string | undefined;

async function keyedHash(env: Env, purpose: "code" | "rate", value: string): Promise<string> {
  const secret = (purpose === "rate" ? env.RATE_LIMIT_SECRET ?? env.AUTH_SECRET : env.AUTH_SECRET)
    ?? (env.EMAIL_PROVIDER === "log" ? developmentSecret ??= randomToken() : undefined);
  if (!secret) throw new HttpError(503, "server authentication is not configured");
  const key = await crypto.subtle.importKey("raw", new TextEncoder().encode(secret), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  const digest = await crypto.subtle.sign("HMAC", key, new TextEncoder().encode(`${purpose}:${value}`));
  return [...new Uint8Array(digest)].map(b => b.toString(16).padStart(2, "0")).join("");
}

function ipPrefix(request: Request): string {
  const ip = (request.headers.get("CF-Connecting-IP") ?? "local").toLowerCase();
  if (!ip.includes(":")) return ip;
  const dotted = ip.replace(/(\d+)\.(\d+)\.(\d+)\.(\d+)$/, (_, a, b, c, d) =>
    `${((Number(a) << 8) | Number(b)).toString(16)}:${((Number(c) << 8) | Number(d)).toString(16)}`);
  const [left, right] = dotted.split("::");
  const start = left ? left.split(":") : [];
  const end = right ? right.split(":") : [];
  const parts = right === undefined ? start : [...start, ...Array(Math.max(0, 8 - start.length - end.length)).fill("0"), ...end];
  return `${parts.slice(0, 4).map(p => Number.parseInt(p, 16).toString(16)).join(":")}::/64`;
}

async function withinRate(env: Env, key: string, max: number, window: number): Promise<boolean> {
  try {
    await rateLimit(env, key, max, window, "try again later");
    return true;
  } catch (error) {
    if (error instanceof HttpError && error.status === 429) return false;
    throw error;
  }
}

async function readBounded(request: Request, max: number): Promise<Uint8Array> {
  const reader = request.body?.getReader();
  if (!reader) return new Uint8Array();
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > max) {
        await reader.cancel();
        throw new HttpError(413, "request is too large");
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }
  const bytes = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return bytes;
}

async function sweepBlobs(env: Env, userId: string, deleted: boolean, now: number): Promise<void> {
  const prefix = `${userId}/`;
  const removeIfOrphan = async (key: string, createdAt: number) => {
    if (!deleted && createdAt >= now - DAY) return;
    const [hash, generation = ""] = key.slice(prefix.length).split("/");
    const known = deleted ? null : await env.DB.prepare("SELECT 1 AS ok FROM files WHERE user_id = ? AND sha256 = ? AND generation = ?")
      .bind(userId, hash, generation).first();
    if (!known) await blobDelete(env, key);
  };
  if (env.FILES) {
    let cursor: string | undefined;
    do {
      const page = await env.FILES.list<{ created_at?: number }>({ prefix, cursor, limit: 100 });
      for (const key of page.keys) await removeIfOrphan(key.name, key.metadata?.created_at ?? 0);
      cursor = page.list_complete ? undefined : page.cursor;
    } while (cursor);
  }
  if (env.BLOBS) {
    let cursor: string | undefined;
    do {
      const page = await env.BLOBS.list({ prefix, cursor, limit: 100 });
      for (const object of page.objects) await removeIfOrphan(object.key, object.uploaded.getTime());
      cursor = page.truncated ? page.cursor : undefined;
    } while (cursor);
  }
}
