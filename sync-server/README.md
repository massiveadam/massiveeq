# MassiveEQ sync server

The optional account server behind profile sync ([../docs/sync.md](../docs/sync.md)):
a Cloudflare Worker with D1 (accounts, profiles) and KV (profile files by
SHA-256). Anyone can run their own and point MassiveEQ at it (editor: SYNC →
Change…; Android: Settings → Account → Server).

## Run locally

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
`vars`: `DAILY_CODE_LIMIT` (sign-in emails a day for the whole service),
`NEW_ACCOUNTS_PER_DAY`, `ACCOUNT_MB` and `TOTAL_MB`. To pause new sign-ups,
set `SIGNUPS` to `"invite"`: existing accounts keep working, and new addresses
need a row in the `invites` table (see `migrations/0002_invites.sql`).

A cron trigger runs daily housekeeping: files no profile uses any more (after a
day), expired codes, old rate-limit counters, and sessions unused for a year.

If you run a public instance, publish a privacy notice like
[../site/privacy.html](../site/privacy.html).
