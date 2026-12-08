# Releasing

MassiveEQ is in beta and ships often on several channels. This page is the
order of operations for every release, so the channels stay in step and
F-Droid keeps accepting our builds.

| Channel | What users get | Triggered by |
|---|---|---|
| AUR `massiveeq-git` | Every commit on `main` | CI passing on `main`, then **Sync AUR** |
| Other Linux distros | Source build of a tag or `main` | Users; verified by **Linux compatibility** weekly and on each release |
| GitHub release `vX.Y.Z` | Desktop release notes | Desktop tag |
| GitHub release `android-vX.Y.Z` | Signed APK + `SHA256SUMS` | Android tag |
| F-Droid | The same signed APK, after F-Droid rebuilds and matches it | Android tag (auto-update, once included) |
| massiveeq.org | Site, guide and distro table | Push to `main` touching `site/` |
| sync.massiveeq.org | Sync Worker | Push to `main` touching `sync-server/` |
| macOS | To be added by the macOS port | |

Anything merged to `main` reaches Arch users within minutes. Treat `main` as
released.

## Release train

- **One release day for all platforms.** When a change affects more than one
  platform, tag the desktop and Android releases from the same `main` commit on
  the same day, so a profile or sync change never exists on one side only.
- **Version numbers stay per platform** while Android is a preview: desktop
  `vX.Y.Z` (1.x), Android `android-vX.Y.Z` (0.x). Revisit when Android leaves
  preview.
- **One changelog.** `CHANGELOG.md` keeps an `Unreleased` section. Prefix
  platform-only entries with **Android:** or **Linux:**. Shared engine and sync
  changes have no prefix.
- **Beta cadence:** release whenever `Unreleased` has a user-visible fix,
  at most about once a week for Android, since each Android release is
  rebuilt by F-Droid and needs the reproducibility check below.

## Before any release

1. `main` is green: **CI**, **Android**, and the last **Linux compatibility** run.
2. The last **Sync AUR** run on `main` succeeded (not skipped or failed), and
   `massiveeq-git` on the AUR shows the current `main` commit.
3. `python scripts/check-release-metadata.py` passes. CI runs it on every PR,
   together with a check that `.SRCINFO` matches `PKGBUILD`.
4. The device checklists in the current
   [test milestone](https://github.com/massiveadam/massiveeq/milestones) have
   been run for anything the release changes.

## Desktop release

1. Bump `version` in `Cargo.toml`, run `cargo update -w` to refresh
   `Cargo.lock`, add a `<release>` to
   `packaging/org.massiveeq.MassiveEQ.metainfo.xml`, and rename the changelog's
   `Unreleased` heading to `X.Y.Z — YYYY-MM-DD`.
2. If `PKGBUILD` changed, regenerate `.SRCINFO` in the Arch distrobox:
   `makepkg --printsrcinfo > .SRCINFO`. Never edit `.SRCINFO` by hand.
3. Merge to `main` with a merge commit or fast-forward (never squash a release
   branch), then tag and push together so the AUR version comes from the tag:
   `git push --atomic origin main vX.Y.Z`.
4. Publish the GitHub release `vX.Y.Z` with the changelog section.

[`packaging/aur/README.md`](../packaging/aur/README.md) covers the AUR
automation and its manual checks.

## Android release

The signed APK on GitHub is the one F-Droid serves. F-Droid rebuilds the
tagged commit with its own recipe and publishes our APK only if the rebuild
matches byte-for-byte apart from the signature. Anything that changes the
build output outside the source tree breaks that.

1. Bump `versionCode` (+1) and `versionName` in
   `android/app/build.gradle.kts`.
2. Add `fastlane/metadata/android/en-US/changelogs/<versionCode>.txt`
   (plain text, at most 500 bytes). F-Droid shows it as the release notes.
3. Merge to `main`. Note the full commit hash.
4. Run **Actions → Android → Run workflow** on that commit with **release**
   enabled. It builds the unsigned APK twice from different paths with the
   pinned toolchain. The two APKs must be identical; if not, stop and fix the
   build first.
5. Sign that unsigned APK with the MassiveEQ release key, run
   `apksigner verify`, name it `MassiveEQ-<versionName>.apk`, and write
   `SHA256SUMS`.
6. Tag the exact commit `android-v<versionName>` and publish the GitHub
   release with both files. Mark it pre-release while Android is a preview.
7. Update the APK link in `docs/android.md` and on the site.

Never:

- re-upload or replace an APK after its tag is published, or move a tag;
  F-Droid compares against the APK at the release URL;
- change the pinned toolchain (Rust `1.100.1`, NDK `30.0.16248370`,
  `cargo-ndk` `4.1.2`, SDK platform 37.2, build-tools 37.0.0) or
  `android/native/build-deps.sh` without also updating the F-Droid recipe
  (see below) in the same release;
- sign with any key other than the release key; F-Droid's metadata pins its
  fingerprint (`AllowedAPKSigningKeys`).

## F-Droid

The recipe lives in
[fdroiddata](https://gitlab.com/fdroid/fdroiddata) as
`metadata/io.github.massiveadam.massiveeq.yml`, with
`AutoUpdateMode: Version` and `UpdateCheckMode: Tags ^android-v[0-9]+\.[0-9]+\.[0-9]+$`.
Once the app is included, a new `android-v*` tag is picked up automatically;
no merge request is needed for a normal release.

Open a merge request on fdroiddata only when the recipe itself changes: a new
toolchain pin, a new build dependency, a changed build command, or the first
submission. For every fdroiddata merge request:

- **Keep F-Droid's merge request template exactly as it is.** Tick the boxes
  and add notes under the relevant items. Replacing the template with a custom
  description gets the merge request closed (this happened to the first
  submission).
- Keep only the newest version in `Builds`; use the full commit hash, never a
  tag or branch.
- Don't rebase the branch unless there is a conflict.
- Let the fdroiddata CI pipeline finish on your fork before asking for review;
  fix its failures in the same branch.
- One app per merge request; title `New app: MassiveEQ` for the first one.

The working copy of the recipe and the template text are kept outside the repo
under `~/.local/state/massiveeq/fdroid-submission/`.
