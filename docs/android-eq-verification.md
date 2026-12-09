# Android EQ verification

MassiveEQ's Android and Linux engines use the same parametric EQ implementation.
This test uses the seven-filter preset from [Insert Deeper Audio's Android comparison](https://insertdeeperaudio.blogspot.com/2026/07/eq-implementation-accuracy-test_01862390493.html).
It includes a narrow 100 Hz cut, a high-Q 50 Hz shelf, and an 8 kHz cut. The
[APO preset](../crates/massiveeq-android/tests/fixtures/insert-deeper-audio.txt)
can be imported into MassiveEQ.

## Digital results

| Path | Sample rates | Largest magnitude error for the seven-filter preset |
| --- | --- | ---: |
| Signed MassiveEQ 0.1.3 native library on Pixel 10 Pro | 44.1 and 48 kHz | 0.000003 dB |
| Android and shared DSP engines on Linux | 32, 44.1, 48, 96 and 192 kHz | 0.000003 dB |
| Linux daemon through a private PipeWire sink | 44.1, 48 and 96 kHz | 0.000003 dB |

The table rounds the errors up. The reference evaluates the [RBJ cookbook](https://www.w3.org/TR/audio-eq-cookbook/)
transfer functions independently of MassiveEQ. The comparison accounts for
the app's gain policy. With the published preset at 48 kHz, loudness matching
adds 2.09 dB and headroom protection subtracts 4.95 dB, for a net −2.87 dB.

The wider test covers 90 combinations of preset, rate and block size. It
includes per-ear filters and preamps, disabled filters, pass and notch
filters, and 64 active filters per channel. The largest deviation was
0.00878 dB on the extreme-frequency stereo preset at 32 kHz. Both host
engines returned identical PCM in every run. The analysis covers 20 Hz to
20 kHz or 49% of the sample rate, whichever is lower, and excludes reference
bins below −65 dB.

PipeWire captures had zero new underruns during the analysis windows. The
48 and 96 kHz runs logged 2,048 and 6,144 underflow samples respectively
outside those windows. The Pixel result measures the APK's ARM64 library
through JNI. The released Android app runs its playback engine at 48 kHz.
Headphone response and playback routing need a separate capture.

## Run the digital checks

The first command runs the regression included in the Rust test suite.
The matrix uses Python with NumPy, and the PipeWire analysis also uses SciPy.

```sh
cargo test --locked --release -p massiveeq-android --test peq_accuracy
cargo build --locked --release -p massiveeq-android --example peq_probe
python3 tests/peq_accuracy.py target/peq-evidence --probe target/release/examples/peq_probe
```

To measure the Linux daemon, install PipeWire, WirePlumber, `busctl` and
`jq` before running these commands. The script starts a private PipeWire
server with a null sink.

```sh
cargo build --locked --release -p massiveeqd
python3 tests/peq_accuracy.py target/peq-evidence --prepare-live
bash tests/peq_pipewire.sh target/release/massiveeqd target/peq-evidence
python3 tests/peq_accuracy.py target/peq-evidence --analyze-live
```

## Measure the playback path with headphones

Use a wired headphone and in-ear measurement microphones for the first
pass. Record the phone model, Android version, app and build, player, USB
DAC, headphone, playback volume, recording input and gain. Keep headphone
position, microphone placement and levels fixed across the run. Start at a
low comfortable volume and check for clipping. Disable automatic gain and
other EQ or audio effects.

1. Generate a WAV measurement sweep with an acoustic timing reference in
   REW. Put that file on the phone with ADB and play it through the same
   player for every take. On the recording computer, load the same sweep
   into REW and choose the explicit measurement input.
   [REW file playback measurements](https://www.roomeqwizard.com/help/help_en-GB/html/makingmeasurements.html)
2. Record at least two baseline takes with the EQ off. Enable the
   seven-filter preset and record at least three takes per mode. Record
   another baseline before moving the headphones or microphones.
3. Divide each processed response by the corresponding baseline in REW
   to isolate the EQ response. Compare the result with the preset
   prediction at the engine's sample rate. Report the overall gain change
   and the shape error separately. Include the spread between baseline
   takes, particularly near 50 and 100 Hz, and keep any smoothing settings
   fixed across all traces.
4. Save the sweep, raw WAVs, REW project and plotted traces. Record the
   output route and which apps reached the engine. Repeat the comparison
   on Bluetooth as its own run. Report latency and dropouts separately
   from frequency-response error.

## Android playback modes

The current Shizuku service redirects media through an Android audio
policy and processes it with MassiveEQ's Rust DSP. Android returns playback
to the regular output when that policy is removed.

A second mode could use Android's `MediaProjection` and
`AudioPlaybackCapture` APIs and feed the same Rust engine. Playback capture
copies audio, so the mode would also need to mute the captured source
sessions and exclude its own output from capture. Rootless JamesDSP uses
per-session effects for muting and offers Shizuku or ADB for session
discovery setup. A MassiveEQ mode with one-time ADB setup could run
without a Shizuku service. It would still require projection consent,
and apps that opt out of capture would play without EQ.
[Android playback capture](https://developer.android.com/media/platform/av-capture) ·
[Rootless JamesDSP source](https://github.com/timschneeb/RootlessJamesDSP/tree/adf8180cbb62b7dc9c84387f425b07c98ec1d3a0)

The first prototype should use one known capturable player. Verify a
single audible stream, unchanged playback in excluded apps, and immediate
return to normal audio when capture stops or the muting effect loses
control. Then measure the USB and Bluetooth paths. An app-only setup
would still need a reliable way to identify and mute other players'
sessions. [Android anonymizes session IDs in public playback configurations](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/media/java/android/media/AudioPlaybackConfiguration.java).
