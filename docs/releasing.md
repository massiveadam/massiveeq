# Releasing

Use this guide to publish a release and verify the public downloads.

| Channel | What users get | Triggered by |
|---|---|---|
| AUR `massiveeq` | Stable build of the newest `vX.Y.Z` tag | **Sync AUR** after the tag is on `main` |
| AUR `massiveeq-git` | Rolling build of `main` | **Sync AUR**, only when the packaging changes |
| Other Linux distros | Source build of a tag or `main` | Users build from source. **Linux compatibility** runs weekly and on each release. |
| GitHub release `vX.Y.Z` | Desktop release notes | Publish a release from the desktop tag |
| GitHub release `android-vX.Y.Z` | Signed APK and `SHA256SUMS` | Publish a release from the Android tag |
| F-Droid | The same signed APK, after F-Droid rebuilds and matches it | Android tag (auto-update, once included) |
| massiveeq.org | Site, guide and distro table | **Site** workflow after changes to site files or assets on `main`, or a manual run |
| sync.massiveeq.org | Sync Worker | Cloudflare deployment after **Sync server** checks pass |
| macOS | To be added by the macOS port | |

Treat pushes to `main` as release candidates for Arch. Verify the **Sync AUR**
publish step and the live package before reporting the update.

## Release train

- For changes to shared profiles or sync, check both desktop and Android against
  the deployed protocol before release. Keep existing clients working during
  the rollout.
- Keep separate desktop `vX.Y.Z` and Android `android-vX.Y.Z` tags while
  Android is a preview.
- **One changelog.** `CHANGELOG.md` keeps an `Unreleased` section. Prefix
  platform-only entries with **Android:** or **Linux:**. Shared engine and sync
  changes have no prefix.

## Before any release

1. Verify the workflows for the channels changed by the release. Run
   **Linux compatibility** for dependency or platform support changes.
2. Check the exact commit when reviewing CI results. A newer run can supersede
   a failure notification for an older commit.
3. Run `python scripts/check-release-metadata.py`. CI runs it alongside
   the `.SRCINFO` check.
4. Use the device checklists for the features that changed. [Test milestones](https://github.com/massiveadam/massiveeq/milestones)

## Desktop release

1. Bump `version` in `Cargo.toml` and `pkgver` in
   `packaging/aur/massiveeq/PKGBUILD` (reset `pkgrel=1`), run `cargo update -w`
   to refresh `Cargo.lock`, add a `<release>` to
   `packaging/org.massiveeq.MassiveEQ.metainfo.xml`, and rename the changelog's
   `Unreleased` heading to `X.Y.Z — YYYY-MM-DD`.
2. If `PKGBUILD` changed, regenerate `.SRCINFO` in the Arch distrobox:
   `makepkg --printsrcinfo > .SRCINFO`.
3. Merge to `main` with a merge commit or fast-forward (never squash a release
   branch), then tag and push together so the AUR version comes from the tag:
   `git push --atomic origin main vX.Y.Z`.
4. Publish the GitHub release `vX.Y.Z` with the changelog section.
5. Verify **Sync AUR** published `massiveeq` at the new version. If the tag
   was pushed after `main`'s CI finished, run **Sync AUR** on `main` with
   publishing enabled. For packaging changes, also check `massiveeq-git`
   used the intended commit and completed publishing. Confirm the public AUR Git revision and its `.SRCINFO`. The
   package page can lag behind the Git push. A missing `options = !lto`
   previously blocked publishing.

For Linux compatibility, use [`site/distros.json`](../site/distros.json) as the
source for the website table and the verification matrix. Run **Linux
compatibility** for the affected distro before updating its status. Describe
source-verified distros and packaged distros accurately in the guide.

[`packaging/aur/README.md`](../packaging/aur/README.md) covers the AUR
automation and its manual checks.

## Android release

For the F-Droid submission, the signed APK on GitHub is the reference build.
F-Droid builds from the tagged source and verifies the upstream signature
against its own APK.

1. Bump `versionCode` (+1) and `versionName` in
   `android/app/build.gradle.kts`.
2. Add `fastlane/metadata/android/en-US/changelogs/<versionCode>.txt`
   (plain text, at most 500 bytes). F-Droid shows it as the release notes.
3. Merge to `main`. Note the full commit hash.
4. Run **Actions → Android → Run workflow** with **release** enabled. Confirm
   the run points at the release commit. Compare the unsigned APKs with `cmp`.
   The jobs use different checkout and Cargo registry paths to catch embedded
   build paths. Keep the Rust paths canonical in `android/app/build.gradle.kts`.
   Fix any mismatch before signing. See [F-Droid reproducible builds](https://f-droid.org/docs/Reproducible_Builds/).
5. Sign one APK with the existing release key and name it
   `MassiveEQ-<versionName>.apk`. Keep the key and password out of the repo,
   workflow logs, and build artifacts. Use `apksigner verify --print-certs` and
   compare the signer SHA-256 with the previous public Android release.
6. Check signature copying onto the second unsigned APK with
   `apksigcopier compare --unsigned SIGNED.apk UNSIGNED.apk`. Match the
   alignment step in the F-Droid recipe as described below. Write
   `SHA256SUMS` after verification.
7. Tag the exact commit `android-v<versionName>` and publish the GitHub
   release with both files. Mark it pre-release while Android is a preview.
8. Update the APK links in `docs/android.md`, `site/index.html`, and
   `site/guide.html` after the release asset is available. Wait for **Site**,
   fetch the live links, and verify the downloaded APK against `SHA256SUMS`.

Keep public tags and APKs immutable so the release URL stays usable for
reproducibility checks. Keep the F-Droid recipe in sync with build inputs in
`android.yml`, `android/app/build.gradle.kts`, `android/rust-toolchain.toml`,
and `android/native/build-deps.sh`.
The recipe pins the release certificate in `AllowedAPKSigningKeys`.

### Match the APK signing layout

Android Build Tools 35 and later can rewrite ZIP padding during signing.
In 0.1.2 the unsigned GitHub and F-Droid APKs matched exactly, but copying the
signature failed until the F-Droid recipe used `reproducible-apk-tools` to
apply the signer's padding.

For the current recipe, apply the same step to the second APK before copying
the signature.

```sh
python3 path/to/zipalign.py --page-size 16 --pad-like-apksigner --replace \
  second-unsigned.apk aligned-unsigned.apk
apksigcopier compare --unsigned MassiveEQ-0.1.2.apk aligned-unsigned.apk
```

Use the `zipalign.py` version pinned in the recipe. If you switch to
`apksigner sign --alignment-preserved`, update the recipe's padding step for
the new version and verify signature copying before publishing.
[apksigcopier alignment notes](https://github.com/obfusk/apksigcopier)

### Check Android playback on hardware

- For service changes, bump `ENGINE_VERSION` so Shizuku loads the new service.
  Test an in-place upgrade from the preceding release built with the same
  signing key. Verify profile retention, Shizuku access, and notifications.
- Play audio and check both filter-toggle directions. Use **Turn off** in the
  notification and confirm that EQ stops, normal audio returns, and the
  notification clears.
- For routing or latency changes, play the same video through A2DP. Compare
  lip-sync with EQ on and with **Turn off**. Switch speaker → Bluetooth →
  speaker and test a fresh EQ start with Bluetooth already connected.
  Check that the capture queue settles after switching and watch for new
  underruns or dropouts.
- Check power with EQ on in each playback mode. With nothing playing for
  20 seconds, the engine should log that it is idle, and
  `adb shell dumpsys power | grep -E 'AudioMix|AudioIn'` should show no wake
  locks. The engine should use no CPU (`adb shell top -b -n1 | grep massiveeq`).
  Play again and confirm that EQ resumes. For a longer check, run
  `adb shell dumpsys batterystats --reset`, leave the phone unplugged overnight
  with EQ on, then read `adb shell dumpsys batterystats --charged`. UID 2000
  (the Shizuku engine) should not hold audio or wake locks for hours, and
  time awake should be well below time on battery. In 0.1.8 and earlier the
  engine kept the phone awake whenever EQ was on.
- Record the APK or commit, Android version, observed routes, and checks
  completed on hardware. `adb shell dumpsys media.audio_flinger` shows queue
  depth and underruns. Check lip-sync by listening or measuring audio against
  video. The routing patch shipped in 0.1.2 was tested in a debug APK on a
  Pixel 10 Pro. The signed 0.1.2 APK was verified separately.

## F-Droid

The recipe lives in
[fdroiddata](https://gitlab.com/fdroid/fdroiddata) as
`metadata/io.github.massiveadam.massiveeq.yml`, with
`AutoUpdateMode: Version` and `UpdateCheckMode: Tags ^android-v[0-9]+\.[0-9]+\.[0-9]+$`.
Once the app is included, auto-update picks up a matching tag with a higher
`versionCode`.

Open a merge request for initial inclusion or changes auto-update cannot infer,
such as build dependencies, toolchain pins, build steps, signing, or update
rules. For every fdroiddata merge request, follow these steps.

- Keep both abstract prompts and the full checklist from the new-app template.
  Answer both prompts, include a screenshot from Fastlane, and check only
  completed items. Explain open items in the description. The first submission
  was closed because it replaced the template.
- For initial inclusion, keep only the newest version in `Builds` and use
  the full release commit SHA in `Builds.commit`.
- Rebase the submission branch only to resolve a conflict.
- Keep one submission per app. Collect verified fixes before pushing them to
  the existing branch. Check the pipeline for the current commit before
  acting on failure emails. Rerun CI after a relevant fix or a transient
  failure. Once the submission is complete and CI is green, leave it open for
  maintainer review. If GitLab asks for a phone number or credit card to run
  CI, follow the template and ask the maintainers to trigger it.
- Use `New app: MassiveEQ` for the initial submission. Disclose optional
  hosted sync and the self-hosting option. Check the
  public development history against Quality Control item 6 in the
  [F-Droid inclusion policy](https://f-droid.org/docs/Inclusion_Policy/).

[MassiveEQ's initial submission](https://gitlab.com/fdroid/fdroiddata/-/merge_requests/61129)
includes the full template and working 0.1.2 recipe. Its current build and APK
checks passed, and its verified artifact matches the public APK byte for byte.
F-Droid publication depends on maintainer acceptance.
When F-Droid publishes the app, replace the "F-Droid in review" line in the
Android card of `site/index.html` with a link to the F-Droid listing.

## Deploy hosted sync

1. Run `npm run check` and `npm test` in `sync-server/`, or verify the **Sync
   server** job for the exact commit. It tests the local server.
2. Apply new D1 migrations when needed and deploy the Worker. Follow the
   [sync server deployment instructions](../sync-server/README.md). Keep
   production sender settings in `wrangler.jsonc` so redeploys preserve them.
   Store the Resend key as a Worker secret.
3. Verify `GET https://sync.massiveeq.org/v1` and request one code for Resend's
   simulated delivery address, `delivered@resend.dev`. Check the delivery
   event in Resend. A health response by itself does not exercise email.
4. Keep inbound mail for `privacy@massiveeq.org` on Cloudflare Email Routing.
   The separate `mail.massiveeq.org` sending subdomain is for sign-in email.
   Verify the forwarding rule and MX records after mail DNS changes. Direct
   general support to GitHub Issues.
