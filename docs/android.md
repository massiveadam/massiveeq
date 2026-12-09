# MassiveEQ for Android

MassiveEQ for Android is available as a preview build for Android 13 and later.
It provides playback EQ. The microphone EQ and voice controls are on Linux.

Download and install the [signed preview APK](https://github.com/massiveadam/massiveeq/releases/tag/android-v0.1.3).
Start [Shizuku](https://shizuku.rikka.app/) and grant MassiveEQ access when
prompted. Allow notifications to see the EQ status and toggle filters from
the notification. Install updates from the same channel. To switch from a
CI debug build, export your profiles, uninstall the debug app, then install
the signed APK and import your profiles. Debug and release APKs use different
signing keys. Updates from the signed 0.1.2 release install in place.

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
4. **Listening tools.** Tone generator, A/B comparison banks, convolution IRs.
5. **Daily use.** Notification and Quick Settings controls, reconnect after
   Shizuku restarts, guided Shizuku setup after reboot.
6. **Sync.** Done: optional email-code account in Settings; profiles and
   their assets sync, per-device assignments and volume do not. Conflicting
   offline edits keep both versions. See [sync.md](sync.md).
7. **Verification.** Acoustic measurement of the finished app against offline
   renders and PrecisEQ, using the rig and scripts from the comparison above.

## Building

Requires JDK 21, Android SDK 37.2, NDK `30.0.16248370`, CMake 3.20 or later,
Rust with the `aarch64-linux-android` and `x86_64-linux-android` targets, and
`cargo-ndk` 4.1.2.

```sh
cd android
./gradlew assembleDebug
```

Run `./gradlew assembleRelease` to build an unsigned release APK. Sign it
with `apksigner` using the MassiveEQ release key, and verify the resulting
APK with `apksigner verify`. The Android release tags use `android-v` so they
remain distinct from the desktop release tags.
