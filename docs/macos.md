# MassiveEQ for macOS

The Mac preview applies a stereo playback profile to each assigned Core Audio
output. The editor follows
the system output by default. Open the output menu to inspect or assign another
connected device. The menu bar controls playback bypass and profile selection.

## Install the preview

MassiveEQ requires an Apple Silicon Mac with macOS 14.2 or later. Download
`MassiveEQ-macOS-<version>.zip` from the
[GitHub releases](https://github.com/massiveadam/massiveeq/releases),
unzip it, and move **MassiveEQ.app** to **Applications**.

GitHub Actions builds MassiveEQ from the public source. Starting with 1.0.3,
Mac releases use the same self-signed code-signing certificate. It gives
macOS a stable identity to recognize when deciding whether to keep System
Audio Recording permission across updates. Apple does not notarize these
builds, so use **Open Anyway** on first launch.

Certificate fingerprints for **MassiveEQ Self-Signed**

- SHA-1 `E9601E3CCC9CBC926F3EB643632C8071AE2ACFE4`
- SHA-256 `BBBE1BC6DFFEABF75621A42E621694185EB100D14E8792BB83D8B2A29807B83F`

- **macOS 15 and later.** Open MassiveEQ once and dismiss the warning. Go to
  **System Settings → Privacy & Security → Open Anyway** and confirm.
- **macOS 14.** Control-click **MassiveEQ** in Applications, choose **Open**,
  then confirm.

If you trust your copy from GitHub and the Finder option is unavailable, you can
remove the quarantine flag from that copy in Terminal before opening it again.

```sh
xattr -dr com.apple.quarantine /Applications/MassiveEQ.app
```

MassiveEQ checks for Mac preview releases on launch and once a day while open.
When **Update** appears in the header, click it to download and verify the new
app. Click **Restart** when the installation finishes. If MassiveEQ cannot
write to its installation folder, **Update** opens the release page so you can
download the ZIP and replace the app manually.

If you installed the 1.0.0 or 1.0.1 ZIP, replace it manually with 1.0.3 or later.
Approve System Audio Recording once for the new signing identity. Use
**Update** for subsequent releases.

### Homebrew

```sh
brew tap massiveadam/massiveeq
brew trust --cask massiveadam/massiveeq/massiveeq
brew install --cask massiveadam/massiveeq/massiveeq
```

The cask checks the release ZIP's SHA-256 and removes the quarantine flag from
the installed app. This lets you open it without the first-launch warning.
Apple does not notarize the app.

On a Homebrew installation, **Update** opens Terminal and runs
`brew upgrade --cask massiveadam/massiveeq/massiveeq`. Click **Restart**
after Homebrew finishes. Use
`brew uninstall --cask massiveadam/massiveeq/massiveeq` to remove the app.
Add `--zap` only if you also want to delete your local profiles and settings.

## Build the app

Install the Xcode Command Line Tools, CMake, and the stable Rust toolchain. From
the repository root, run:

```sh
macos/build.sh
open macos/.build/MassiveEQ.app
```

The build tests profile import, editing, and assignment in a temporary
library. It also passes a sample buffer through the Core Audio callback and
checks the processed output. It bundles the audio libraries, so the app can run without Homebrew.
Pull request builds produce ad hoc signed ZIPs for testing.

After building, run `macos/check-platform.sh` from a logged-in Mac session to
check Keychain operations, token migration, and the control socket with a
temporary app and data directory. It leaves the installed app and its data alone.

The executable links libsndfile and libsamplerate statically and enables the
hardened runtime. It needs no library-validation exception. Core Audio process
taps use `NSAudioCaptureUsageDescription` and System Audio Recording permission;
they do not require an additional entitlement. See Apple's
[Core Audio tap guide](https://developer.apple.com/documentation/coreaudio/capturing-system-audio-with-core-audio-taps).

Choose a profile in the header and click **Apply**. When macOS requests System Audio
Recording access, allow MassiveEQ. **Bypass EQ** stops the tap and returns
playback to the system. Use **Filters** to hear the current output dry at the
profile's matched level. An assigned output waits for an app to start sending
audio before MassiveEQ opens its audio stream. The tone generator can also
start the stream. To restore a permission you denied, open
**System Settings > Privacy & Security > Screen & System Audio Recording**,
enable MassiveEQ, and relaunch the app.

## Fit headphones to a target

1. Select the EQ profile you want to edit. Use **Apply** to assign it
   to your current output.
2. Open **Target** above the graph. Import a headphone measurement and a target
   file. The graph shows the measurement, the target line or range, and the
   predicted corrected response.
3. To average several measurements, open **Measurement takes**, add the files,
   and assign each to an ear. Choose separate or merged plots and select
   **Use measurements**. For repeat placements, use **Placements** to add a
   new seating of the same headphones.
4. Use **Target bass** and **Target treble** to move the target, then select
   **Fit bass to target** to add up to four filter bands below 1 kHz. Listen with the
   filters active and use **Undo fit** to remove that fit if needed. Select
   **Save** or press **Cmd+S** to keep the changes. The profile menu has
   **Revert to Saved**.

## Add an impulse response

Open **IR** above the graph and choose an impulse response up to 10 seconds long.
Mac playback supports mono, stereo, and four-channel true stereo impulse
responses. Select an ear for a per-channel impulse response. True stereo uses
both ears. Use **Clear** to keep the parametric filters and drop the impulse
response.

The graph and bass fitting include the impulse response. The Mac preview
supports stereo playback and processes one or two output channels. HeSuVi 7.1
and the virtual microphone workspace are available on Linux.

## Compare and tune by ear

Open **A/B** to choose a bank of two to nine candidates for the selected output.
Include **Dry** to compare against level-matched unfiltered playback. Comparison
banks keep the assigned profile and can be ended from the same menu. When editing
the assigned profile, use **Hear Starting Sound** to compare with the version
from when you opened it.

Select **Tone Gen** to play or stop the test tone. Drag on the graph to set its
frequency while **Tone cursor** is on. Use the arrow beside **Tone Gen** for
sweep, pink noise, level, and by-ear corrections. The generator holds the
playback EQ gain while you adjust bands. Start at a low level. The tone stops
when you close the editor or switch to the text view.

**Volume** sets the selected hardware output's volume when Core Audio exposes
that control. The optional jump guard rolls back large external increases.
The Linux virtual volume endpoint and its even-decibel system volume keys are
specific to Linux.

## Sync profiles

Open **Sync** in the editor header or **MassiveEQ > Settings**. Enter the email
you use on Linux or Android and choose **Send Sign-In Code**. Enter the emailed
code, then choose **Sign In**.
The app syncs after sign-in and periodically while it is open. Save or discard
pending edits to resume sync. Profiles include measurement and target
curves and impulse-response files. Output assignments, bypass state, and A/B
banks stay on each device.

The Mac stores the sign-in token in Keychain. On first use after an update,
it moves an existing token out of `sync.json` after Keychain accepts it.
If Keychain is unavailable, sync reports an error and preserves the old token
so migration can be retried. Signing out removes the Keychain credential.

## Control the app from a terminal

Run the command bundled with the app while MassiveEQ is open:

```sh
macos/.build/MassiveEQ.app/Contents/MacOS/massiveeqctl status
macos/.build/MassiveEQ.app/Contents/MacOS/massiveeqctl engine off
```

Use the device key and profile ID from `status` with `assign`. The Mac command
also accepts `unassign`, `filters`, `compare`, and `set-filter` with the same arguments as
the Linux command. Use `status --watch` to print changes as they happen.

## Check Core Audio on a Mac

Quit the editor before running the non-muting audio probe. Play audio from
another app, then run:

```sh
open -n -W macos/.build/MassiveEQ.app --args --audio-probe /tmp/massiveeq-audio-probe.txt
cat /tmp/massiveeq-audio-probe.txt
```

The probe uses the same Core Audio callback and Rust DSP as the app. It leaves
the original playback active and discards its own processed output. It reports
the device, sample rate, and number of processed audio buffers.

For a listening check, open the editor and assign a profile with an audible cut.
Switch bypass on and off. Change the default output with Sound settings and
confirm playback follows it. Check that dry playback resumes when you quit or
force quit the app and that the assigned profile returns after relaunch. Repeat
on speakers and Bluetooth headphones, including a sleep and wake cycle.

## Update a local development copy

On the Mac where you use and build MassiveEQ, select the app copy to update:

```sh
macos/dev-updates.sh enable /Applications/MassiveEQ.app
```

Pass the path to the copy you normally open. The status command flags a running
copy outside that path. From then on, a local
`macos/build.sh` assigns a new build number and queues the bundle after its
code-signature and DSP smoke tests pass. The Mac installs the newest queued build after that copy quits.
Open MassiveEQ from the same location again. The updater replaces the app
bundle and keeps your profile library in Application Support.

Use `macos/dev-updates.sh status` to see the installed and staged builds. The
updater keeps a copy called `Previous.app` in
`~/Library/Application Support/MassiveEQ Development`. Use
`macos/dev-updates.sh disable` to stop development updates or
`MEQ_DEV_UPDATE=0 macos/build.sh` to build without staging. macOS can ask for
System Audio Recording permission again after an ad hoc signed build changes.

Development updates pin the selected app's designated signing requirement.
Re-enable existing development update configurations once to record it.
New builds must use the same signing identity and requirement. An ad hoc
signature pins the exact build, so use a stable certificate for automatic
development updates across builds.

## Publish a release

The macOS workflow builds, tests, and packages the app on an Apple Silicon
GitHub Actions runner. It attaches `MassiveEQ-macOS-X.Y.Z.zip` to published
stable `vX.Y.Z` releases and `macos-vX.Y.Z` prereleases. The app's update check considers both and offers the highest version. Pull requests produce
a ZIP as a workflow artifact for testing.

Set the `MACOS_SIGNING_P12` and `MACOS_SIGNING_PASSWORD` repository secrets
before publishing a Mac release. From the Mac that holds the .p12 and its
password file, run the commands below with GitHub CLI signed in as a
repository administrator. Substitute the private directory that holds the files.

```sh
signing_dir="/path/to/MassiveEQ Release Signing"
base64 -i "$signing_dir/MassiveEQ.p12" | tr -d '\n' |
  gh secret set MACOS_SIGNING_P12 --repo massiveadam/massiveeq
gh secret set MACOS_SIGNING_PASSWORD --repo massiveadam/massiveeq < "$signing_dir/p12-password"
```

### Maintain the signing identity

The release identity is a self-signed, 3072-bit RSA certificate named
`MassiveEQ Self-Signed`, issued December 9, 2026 at 19:46:29 UTC. It expires
**December 4, 2046 at 19:46:29 UTC**. These dates were checked against the
public certificate embedded in the `macos-v1.0.5` release. The repository
does not contain its original certificate-generation command or private key.
The `.p12` is imported into a temporary keychain by `macos/sign.sh`.
Passwords reach `security` through stdin rather than process arguments.

Both `macos/sign.sh` and `MacUpdateSignature` in `macos/Sources/Updates.swift`
pin the certificate's SHA-1 fingerprint and bundle identifier. Release signing
uses `--timestamp=none`. The updater validates code against that requirement
without `kSecCSConsiderExpiration` or a Developer ID trust requirement.
Apple documents that ordinary signatures can remain valid after certificate
expiry in [macOS Code Signing In Depth](https://developer.apple.com/library/archive/technotes/tn2206/).
Expiry alone therefore does not invalidate this updater's certificate pin.
Verify that behavior on supported macOS versions before the expiry date;
future signing or OS policy may require renewal. A renewed certificate has a
different fingerprint even if it uses the same private key, and existing apps
reject it until their updater explicitly supports that identity.

Rotate the identity with an overlap release:

1. Generate a replacement code-signing identity offline and record its public
   fingerprints and validity dates. Keep private material out of the repository.
2. While the old identity is available, publish a bridge release signed with it.
   Its updater must accept both exact certificate requirements and the new
   designated requirement. Update the current equality check as part of that
   change, then test upgrading from the previous release to the bridge.
3. After users can install the bridge, switch release signing and CI secrets to
   the new identity. Test bridge-to-new updates, post-install verification and
   rollback, Keychain access, and System Audio Recording permission.
4. Remove the old pin in a later release. Users who missed the bridge need a
   manual installation and may need to approve permissions or sign in again.

If the old identity is unavailable before the bridge ships, distribute a manual
replacement and explain the required permission and sign-in steps.

After publishing the ZIP, the workflow updates the
[Homebrew cask](https://github.com/massiveadam/homebrew-massiveeq/blob/main/Casks/massiveeq.rb)
when `HOMEBREW_TAP_TOKEN` is configured.

1. In GitHub, open **Settings → Developer settings → Personal access tokens →
   Fine-grained tokens**. Create a token for the resource owner `massiveadam`.
2. Select **Only select repositories** and choose `homebrew-massiveeq` only.
   Under **Repository permissions**, set **Contents** to **Read and write**.
3. In the `massiveadam/massiveeq` repository, open **Settings → Secrets and
   variables → Actions**. Add the value as a repository secret named
   `HOMEBREW_TAP_TOKEN`.

Until the secret is configured, download the published ZIP and run
`shasum -a 256 MassiveEQ-macOS-X.Y.Z.zip`. Update the cask's `version`,
`sha256`, and release tag in its download URL. Verify the result with
`brew livecheck --cask massiveadam/massiveeq/massiveeq`.
