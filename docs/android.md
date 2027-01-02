# MassiveEQ for Android

MassiveEQ for Android is available as a preview build for Android 13 and later.
It provides playback EQ. The microphone EQ and voice controls are on Linux.

Download and install the [signed preview APK](https://github.com/massiveadam/massiveeq/releases/tag/android-v0.3.0),
or get MassiveEQ from [F-Droid](https://f-droid.org/packages/io.github.massiveadam.massiveeq/).
New versions can take a few days to reach F-Droid.
Start [Shizuku](https://shizuku.rikka.app/) and grant MassiveEQ access when
prompted. Allow notifications to see the EQ status and toggle filters from
the notification. Add the **MassiveEQ** Quick Settings tile to turn EQ on
and off without opening the app. See the [Android update guide](https://massiveeq.org/guide.html#android-updates)
for in-app checks and Obtainium. To switch from a
CI debug build, export your profiles, uninstall the debug app, then install
the signed APK and import your profiles. Debug and release APKs use different
signing keys. Signed releases update in place.

Release APKs are signed with one key. Its certificate SHA-256 is:

```
ad4ae21e6446260ccce114026fa40458a79a97ba96d535d468a251f3d0f814e7
```

Check a download with `apksigner verify --print-certs MassiveEQ-*.apk`. An APK
signed with any other key isn't from this project.

## Playback mode

Select a mode in **Settings → Playback mode**, then turn EQ on. Changing
the mode stops EQ so the two audio paths cannot run together.

- **Shizuku** is the default. It redirects supported playback through a
  Shizuku user service. MassiveEQ can reconnect after Shizuku restarts.
- **Playback capture** is experimental. It uses Android's playback capture
  API and the same MassiveEQ DSP. It runs without a Shizuku service after
  one-time ADB setup. Android asks for capture consent each time you start
  it. Only apps that allow playback capture can use this mode.

To enable session discovery for Playback capture, connect the phone to a
computer with ADB and run:

```sh
adb shell pm grant io.github.massiveadam.massiveeq android.permission.DUMP
```

Return to MassiveEQ. Turn EQ on, grant the audio permission, then approve
Android's capture prompt. The prompt describes screen sharing because Android
uses the same consent screen for audio. MassiveEQ opens a playback recorder
and processes its samples in memory. It doesn't open a screen capture or
record from the microphone. If the source audio cannot be captured and
muted, it plays unprocessed. Other session effects can prevent muting.
An app's own volume fades and ducking may differ in the copied stream.

`android.permission.DUMP` is a broad Android diagnostic permission: granting it
allows the app to read diagnostic dumps from Android system services, not only
audio routing. MassiveEQ only reads `media.audio_policy` to identify the exact
sessions copied to its recorder. To remove the grant, turn EQ off and run:

```sh
adb shell pm revoke io.github.massiveadam.massiveeq android.permission.DUMP
```

[Android playback capture](https://developer.android.com/media/platform/av-capture) ·
[Rootless JamesDSP source](https://github.com/timschneeb/RootlessJamesDSP/tree/adf8180cbb62b7dc9c84387f425b07c98ec1d3a0)

## Known limitations

Tested in Shizuku mode on a Pixel 10 Pro (Android 17, MassiveEQ 0.1.12 and
0.1.13, December 2026).

| Playback path | Result |
|---|---|
| YouTube video on screen | Works with EQ. Android plays it through a normal deep-buffer track, not a tunneled one, so it is captured. |
| Long playback with the screen off | Works with EQ. YouTube background playback stayed on the captured path with the screen off and on the charging screensaver; Android didn't move it to offload. |
| Apps that block capture | Play without EQ (expected; no blocking app was on the test phone). Android won't hand their audio to MassiveEQ. **Settings → Playing now** lists each playing app and why it isn't equalized. |
| Spatial audio and head tracking | Doesn't apply while EQ is on. MassiveEQ plays a stereo mix, which Android doesn't spatialize; multichannel sources reach it already mixed to stereo. Turn EQ off to use spatial audio. |
| Low-latency (AAudio/MMAP) apps | Not tested. Game audio is processed only when **Settings → Games** is on, at the cost of some latency. |
| Bluetooth connect and disconnect | Works. The profile follows the output within seconds, mid-song, without restarting EQ. |
| Added latency | Not measured yet; the design estimate is 100–600 ms. |

In the profile editor, open **Impulse response** and choose a local WAV,
AIFF or CAF file. Android supports mono, stereo and four-channel true stereo
impulse responses. You can also sync them from another device.

## Why this route

Measured on a Pixel 10 Pro (Android 17) over USB audio with an in-ear mic,
one filter: peaking, 1 kHz, −9 dB, Q 8.

| App | Measured cut at 1 kHz |
|---|---:|
| PrecisEQ, Shizuku mode | −9.0 / −9.2 dB |
| Poweramp Equalizer (DynamicsProcessing) | −5.5 to −6.5 dB |
| EQ.Hangout, Global Audio Mix (DynamicsProcessing) | no cut; applied a flat ~−10 dB above 200 Hz for a treble-cut curve |

The tested `DynamicsProcessing` configurations missed the intended cut on
this output. MassiveEQ runs its own DSP on the samples, as PrecisEQ does
in Shizuku mode. See [the digital results and headphone test procedure](android-eq-verification.md)
for MassiveEQ's response to the seven-filter preset.

## Architecture

```
 other apps ──► AudioPolicy loopback mix (USAGE_MEDIA/GAME/UNKNOWN, excludes uid 2000)
                     │ remote submix, 16-bit PCM
                     ▼
   Shizuku user service (uid 2000, holds MODIFY_AUDIO_ROUTING)
     AudioRecord ─► massiveeq-dsp engine (JNI) ─► AudioTrack (float) ─► real output
                     ▲
   App UI (Compose) ─┘ binder: profile edits, assignments, bypass
```

- The engine process is a Shizuku user service. It registers the policy, owns
  the record/track pair, and runs the same `massiveeq-dsp` compiler, runtime,
  crossfading engine and limiter as the Linux daemon.
- Audio objects in that process must be attributed to `com.android.shell`;
  audioserver rejects the app package for uid 2000.
- Fail-open: if the engine dies, AudioService drops the policy and playback
  returns to the normal output immediately (verified by force-killing it).
- Profiles use the desktop storage layout (`massiveeq-core::Storage`), so a
  profile directory with its assets moves between devices unchanged. This is
  the basis for sync.

## Plan

1. **Shared engine.** Move `AudioEngine`, `LatestProcessor` and `DspVolume`
   from `massiveeqd` into `massiveeq-dsp` so both platforms share them. Add
   `crates/massiveeq-android` (JNI) and run the compiled profile chain in the
   Shizuku service.
2. **Library and outputs.** Profile library on `Storage`; APO/AutoEQ/
   Squiglink import and export; per-output assignment keyed on Android output
   type and product; recompile on route and rate changes.
3. **Editor.** Compose graph editor matching the desktop: drag bands, band
   panel (type, frequency, gain, Q, ear, on/off), preamp, Bass, Tilt, Output,
   undo/redo, APO text view with validation, measurement and target curves,
   bypass.
4. **Listening tools.** Done in 0.2.0: convolution IRs (**IR**), a sine tone
   and sweep with one-press cuts and boosts (**TONE**), and measurement and
   target curves (**CURVES**). A/B comparison banks are still to come.
5. **Daily use.** Notification and Quick Settings controls, reconnect after
   Shizuku restarts, guided Shizuku setup after reboot.
6. **Sync.** Done: optional email-code account in Settings; profiles and
   their assets sync, per-device assignments and volume do not. Conflicting
   offline edits keep both versions. See [sync.md](sync.md).
7. **Verification.** Acoustic measurement of the finished app against offline
   renders and PrecisEQ, using the rig and scripts from the comparison above.

## Building

Requires JDK 21, Android SDK 37.2, NDK `30.0.16248370`, CMake 3.20 or later,
rustup, and `cargo-ndk` 4.1.2. `android/rust-toolchain.toml` pins the Rust
version and its Android targets.

```sh
cd android
./gradlew assembleDebug
```

Run `./gradlew assembleRelease` to build an unsigned release APK. Sign it
with `apksigner` using the MassiveEQ release key, and verify the resulting
APK with `apksigner verify`. The Android release tags use `android-v` so they
remain distinct from the desktop release tags.

## Third-party libraries

The APK statically links [libsndfile](https://github.com/libsndfile/libsndfile)
1.2.2 (LGPL-2.1-or-later) and [libsamplerate](https://github.com/libsndfile/libsamplerate)
0.2.2 (BSD-2-Clause), built from source by `android/native/build-deps.sh`.
Their licence texts ship in the app under
[`assets/licenses`](../android/app/src/main/assets/licenses). To use a modified
libsndfile, change the source that script builds and rebuild the APK.
