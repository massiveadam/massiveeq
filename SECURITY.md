# Security

## Reporting a problem

Please report security problems privately, not in a public issue. Use
[Report a vulnerability](https://github.com/massiveadam/massiveeq/security/advisories/new)
on GitHub. I'll reply as soon as I can, fix confirmed problems, and credit you
in the release notes unless you'd rather not be named.

This is a one-person project, so there's no bounty, but reports are very
welcome.

## What's most sensitive

- **The sync server** (`sync-server/`), which stores email addresses, sign-in
  sessions and synced profiles. See [docs/sync.md](docs/sync.md).
- **Release signing.** Android APKs are signed with one release key, whose
  certificate SHA-256 is
  `ad4ae21e6446260ccce114026fa40458a79a97ba96d535d468a251f3d0f814e7`. An APK
  signed with any other key isn't from this project.
- **Audio safety**: anything that could make playback suddenly much louder
  than expected.

## Supported versions

Only the latest release of each app gets fixes.
