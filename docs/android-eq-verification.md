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
The acoustic results below cover the playback path.

## Acoustic results

A Pixel 10 Pro played the seven-filter preset through a USB-C headphone
adapter into an in-ear monitor. The IEM was sealed by a tube to a UMIK-1
measurement microphone, so placement could not change between takes. The
stimulus was periodic pink noise at 48 kHz with a one-second period. Each
take was synchronously averaged over 30 periods, and each mode was recorded
three times. Each processed take was divided by a baseline played through
the same low-latency output with the EQ off. The result was compared with the
RBJ prediction after removing the overall gain.

| Mode | 95% of 20 Hz – 16 kHz within | Median error | 100 Hz Q 8 notch (reference −5.95 dB) |
| --- | ---: | ---: | ---: |
| Shizuku | 0.12 dB | 0.01 dB | −5.85 dB |
| Playback capture | 0.20 dB | 0.05 dB | −5.77 dB |

The errors use 1/24-octave bins and exclude 60 Hz hum harmonics. The
largest errors were below 30 Hz, where the recordings are noisiest: 0.48 dB
for Shizuku and 0.58 dB for Playback capture. Above 16 kHz the stimulus has
too little energy for a reliable comparison. The site's Accuracy section
shows the Shizuku result.

Two parts of the method matter:

- Use a low-latency baseline. The MassiveEQ engine plays on Android's fast
  USB output. On the Pixel that path rolls off the treble, by about 0.8 dB at
  10 kHz and 2–3 dB at 16 kHz. The deep-buffer path that ordinary players use
  does not. A baseline recorded through an ordinary player shows that
  roll-off as EQ error. The roll-off is too small and too high in frequency
  to matter in listening.
- Power-average across takes. The phone's and microphone's clocks drift
  about 17 ppm apart, so resample each take to the measured period first.
  Averaging complex responses across takes cancels phase and produced a
  false +3.5 dB in testing. Playback capture takes occasionally drop a few
  milliseconds of samples (3.4 ms and 0.3 ms in this run). Split those
  takes at the jump and average the parts.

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

## Verify both Android playback modes

Use [the Android setup guide](android.md#playback-mode) to set up both modes.
Run the dry and filtered headphone captures with the same player, preset,
route and volume. Capture the overall gain and shape for each mode.

The Android 17 emulator ran both modes with the seven-filter profile
assigned to its speaker. The test confirmed that switching away from
Shizuku removed its route, that Playback capture left a track that opted
out unprocessed, and that Android's Active apps stop and a forced process
stop both removed the mute and capture route while the player kept
running. The route checks use Android's audio-policy and AudioFlinger
diagnostics. Headphone response, playback latency and physical route
changes require the test above.

| Scenario | What to check |
| --- | --- |
| Start with local 48 kHz PCM | Only the processed stream is audible. The narrow cuts and bass shelf match the reference within the spread of the baseline takes. |
| Start with capture blocked by the player | The player stays audible and unchanged. MassiveEQ reports the session as unprocessed. |
| Start or stop one player while another plays | No sustained double playback, silence or level jump. A second session that cannot be muted makes Playback capture fall back to the original audio. |
| Stop EQ, revoke capture, or force-stop MassiveEQ | The original audio resumes. The processed output and its effects disappear. |
| Change modes while audio is playing | EQ turns off. Start the other mode and verify that only its route is attached. |
| Move between wired and Bluetooth outputs | The output and assigned profile follow the route. Record added playback delay and changes in underrun counts on each route. |
| Reopen or reboot | The selected mode is remembered. Playback capture starts only after new Android consent. |
