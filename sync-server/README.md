# MassiveEQ sync server

The optional account server behind profile sync ([../docs/sync.md](../docs/sync.md)):
a Cloudflare Worker with D1 (accounts, profiles) and KV (profile files by
SHA-256). Anyone can run their own and point MassiveEQ at it (editor: SYNC →
Change…; Android: Settings → Account → Server).

## Run locally

Use Node.js 22.13 or newer for the local D1 test fixtures.

```sh
npm install
npm run migrate:local
npm run dev            # http://127.0.0.1:8787, codes printed to the log
npm test               # end-to-end checks against a fresh local server
```

The dev and test scripts set `EMAIL_PROVIDER` to `log`. Local sign-in codes
are printed to the server log.

## Deploy your own

```sh
npx wrangler d1 create massiveeq-sync          # put the id in wrangler.jsonc
npx wrangler kv namespace create FILES         # put the id in wrangler.jsonc
npm run migrate:remote
npm run deploy
```

For files, R2 is preferred over KV (strongly consistent, 10 GB free, but it
needs billing set up on the account): `npx wrangler r2 bucket create
massiveeq-sync-files` and uncomment `r2_buckets` in `wrangler.jsonc`. Without
it, files go to KV (1 GB and 1,000 writes a day free).

Set `AUTH_SECRET` with `npx wrangler secret put AUTH_SECRET` before running a
public instance. Use a random secret of at least 32 bytes. It protects pending
codes and salts rate-limit keys. `RATE_LIMIT_SECRET` can optionally supply a
separate secret for rate limits. Rotating these secrets invalidates pending
codes or resets rate windows; existing sessions keep working. Local development
with `EMAIL_PROVIDER=log` uses a random in-memory fallback and needs no secret.

Then choose how codes are emailed, in `wrangler.jsonc` `vars`:

- `cloudflare`: Cloudflare Email Sending through the `EMAIL` binding. Onboard
  the sender domain first (`npx wrangler email sending enable example.com`).
  Sending to arbitrary addresses needs the Workers Paid plan.
- `resend`: [Resend](https://resend.com); set the key with
  `npx wrangler secret put RESEND_API_KEY`.

Set `EMAIL_FROM` to an address on that domain. Deployed, the server refuses to
start a sign-in while `EMAIL_PROVIDER` is `log`, so codes never end up only in a
log.

The public deployment sends via Resend from `signin@mail.massiveeq.org`.
Its sending-only API key is stored as a Cloudflare Worker secret.

## Limits

Sign-up is public (`SIGNUPS: "open"`), held to the free tiers by limits in
`vars`: `DAILY_CODE_LIMIT` (code emails for new accounts per day),
`NEW_ACCOUNTS_PER_DAY`, `ACCOUNT_MB` and `TOTAL_MB`. To pause new sign-ups,
set `SIGNUPS` to `"invite"`: existing accounts keep working, and new addresses
need a row in the `invites` table (see `migrations/0002_invites.sql`).

Apply `migrations/0003_storage.sql` before running this version. It accounts for
existing profile text and a minimum 64 KiB allocation per file, then maintains
account and service totals as rows change. Production storage bindings do not
need to change. R2 remains preferred; enabling the existing optional `BLOBS`
binding also removes the daily KV upload budget.

See [protocol limits](../docs/sync.md#limits) for file counts, daily upload
budgets, request limits, and retention. A daily cron removes unreferenced files,
expired codes and sessions, old rate counters, and tombstones older than 90 days.
Session management endpoints are available; app UI remains future work.

If you run a public instance, publish a privacy notice like
[../site/privacy.html](../site/privacy.html).
