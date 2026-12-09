# Profile sync

Sign in with the same email address in MassiveEQ on Linux, Android, and Mac
to share profiles. Without an account, profiles stay on the device.

## What syncs

A profile: its name, output trim, Equalizer APO text, and every file in its
profile folder (`assets/` impulse responses, `curves/` targets and
measurements). Which output plays which profile, bypass state, comparison
banks and volume settings stay on each device: a phone's outputs are not a
PC's.

## Pieces

- `sync-server/`: the server, a Cloudflare Worker with D1 (accounts,
  profiles) and KV (profile files, stored by SHA-256). MIT, like the rest; anyone
  can deploy their own and point the apps at it.
- `crates/massiveeq-sync`: the client shared by Linux, Android, and Mac. It talks HTTPS (rustls) and works on the desktop storage
  layout through `massiveeq-core`.
- Linux: `massiveeqd` runs sync and exposes it on D-Bus; the editor's account
  dialog drives it. Android runs it on the library thread. Mac account settings
  run network requests on a background queue and reload the editor after a pull.

## Sign-in

1. `POST /v1/auth/start {email}`: the server emails a six-digit code. It keeps
   only a hash, for 10 minutes, and allows 5 tries.
2. `POST /v1/auth/verify {email, code, device}` returns a random token. The
   server stores its SHA-256 as one session per device.
3. Requests carry `Authorization: Bearer <token>`. `POST /v1/auth/logout` ends
   the session; `DELETE /v1/account` erases the account and everything in it.

## Data model

Each account has a counter. Every profile write takes the next value as the
profile's `revision`, so `GET /v1/changes?since=N` returns everything newer
than `N` and the highest revision is the next cursor. Deletes are tombstones.

```json
{
  "id": "uuid",
  "revision": 42,
  "deleted": false,
  "name": "HD 600",
  "trim_db": 0.0,
  "text": "Preamp: -6 dB\nFilter 1: ON PK Fc 100 Hz Gain 3 dB Q 1\n",
  "files": { "assets/ir.wav": { "sha256": "…", "size": 123456 } },
  "updated_at": 1765000000000,
  "device": "Pixel 10 Pro"
}
```

`PUT /v1/profiles/{id}` takes the same body with `base_revision`: the revision
the client last saw (0 for a new profile). The write succeeds only if that is
still current; otherwise the server answers `409` with the current profile.
Files go up first: `POST /v1/files/missing {sha256: [...]}` lists the ones the
server lacks, `PUT /v1/files/{sha256}` uploads one (checked against its hash),
`GET /v1/files/{sha256}` downloads one.

## Client algorithm

The client keeps `sync.json` next to `state.json`: server, token, cursor, and
for each profile the revision and content hash it last agreed with the server.
A profile whose current content hash differs from the recorded one has local
changes. No hooks into the editors are needed.

1. **Pull** changes since the cursor. A remote change to a profile without
   local changes is applied. A profile changed on both sides keeps both: the
   local version keeps its id (so this device's assignments are untouched) and
   the remote version is saved as a copy, "Name (other device)".
2. **Push** each profile with local changes, with its recorded revision as the
   base. On `409`, pull again and retry.
3. **Deletes**: a profile deleted here is pushed as a tombstone. A remote
   tombstone deletes the local profile unless it has local changes, in which
   case the local version is pushed back. A device's last profile is never
   deleted.

## When devices sync

A few seconds after an edit; when the app or editor opens, if the last sync is
more than five minutes old; on Sync now; and otherwise about every 45 minutes,
give or take 20% so devices don't all check in at once. After a failure the
wait doubles from five minutes up to six hours.

## Limits

The hosted service is public and free, within fair-use limits set in
`sync-server/wrangler.jsonc`:

- Per account: 500 profiles, 256 KiB of text per profile, 32 files per
  profile, 24 MiB per file, 100 MiB of files in total.
- For the whole service: 80 sign-in emails a day, 40 new addresses a day
  (existing accounts are never held back by it), and 900 MiB of files.
- Sign-in codes: 5 per email per hour, 30 per IP per hour.

When a limit is reached the apps show the server's message ("sync is full for
new accounts today", "account storage is full") and keep working locally.
A daily job removes files no profile uses any more, expired codes, and devices
unused for a year. What the service stores is listed on the
[privacy page](https://massiveeq.org/privacy).
