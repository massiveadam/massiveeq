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

With `EMAIL_PROVIDER` set to `log`, sign-in codes are printed to the server log
instead of being emailed.

## Deploy your own

```sh
npx wrangler d1 create massiveeq-sync          # put the id in wrangler.jsonc
npx wrangler kv namespace create FILES         # put the id in wrangler.jsonc
npm run migrate:remote
npm run deploy
```

Then choose how codes are emailed, in `wrangler.jsonc` `vars`:

- `cloudflare`: Cloudflare Email Sending through the `EMAIL` binding. Onboard
  the sender domain first (`npx wrangler email sending enable example.com`).
  Sending to arbitrary addresses needs the Workers Paid plan.
- `resend`: [Resend](https://resend.com); set the key with
  `npx wrangler secret put RESEND_API_KEY`.

Set `EMAIL_FROM` to an address on that domain.
