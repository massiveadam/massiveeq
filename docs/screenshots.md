# MassiveEQ screenshot gallery

The editor screenshots come from MassiveEQ 1.0 (December 2026 build) in a headless Arch Linux
session (sway, PipeWire, WirePlumber, GTK4/libadwaita) driving the real app.
The headphone measurement, target range, microphone, and impulse response are
synthetic fixtures, not real measurements. The accent is the default green,
since the headless session shares no desktop accent. The Noctalia and tray views were captured on
a niri desktop with Noctalia 4.7.7.

## Editor

![Editor with a measurement, target range, EQ curve, and the selected band's panel](screenshots/editor-overview.png)

The graph is the editor. Double-click to add a band, drag it for frequency and
gain, and scroll over it for Q. The selected band's strip floats beside its
node: low shelf, peak, or high shelf, then the frequency, gain, and Q knobs with
their values, the ears it applies to, an on/off switch, and delete. The footer lists every band, with
the **Bass**, **Tilt**, and **Output** knobs beside them.

## TONE GEN: the tone finder

![TONE GEN with the sweep and signal menu open](screenshots/listen-tone-finder.png)

**TONE GEN** plays a sine or band of pink noise through the current EQ, and a
marker follows it on the graph. The menu beside it holds the sweep, level,
signal, ears, and one-click corrections at the held frequency.

## A/B

![A/B menu with the starting sound and profile comparison](screenshots/ab-comparison.png)

**A/B** auditions the starting sound against the current edit and builds
level-matched comparison banks of two to nine profiles, with an optional dry
candidate.

## Preset bank

![Preset bank](screenshots/preset-bank.png)

The profile name opens the bank: rename, switch, create, import, duplicate,
export, delete, and flatten every band.

## Measurement and target curves

![TARGET menu](screenshots/curves-menu.png)

**TARGET** loads a headphone measurement and a target or target range, adds
placements, and records where each came from.

![Corrected measurement against a target range, with placements](screenshots/preference-bounds.png)

A target range is drawn as a faint band with dotted edges, and the corrected
measurement in green. Four placements of the measurement are drawn as a
spread around their median.

![Fit bass to target applied](screenshots/fit-bass.png)

**Fit bass to target** added three bands (7–9) that bring the bass onto the
middle of the range below 1 kHz and leave the treble untouched for tuning by
ear. See the [personal EQ guide](personal-eq.md).

![The measurements dialog with four takes](screenshots/measurements-dialog.png)

**Load…** under MEASUREMENT opens the measurements dialog: add takes, assign
each to an ear, choose separate left/right or merged averages, and optionally
match their levels. The original files are kept.

## Impulse responses

![IR menu with an impulse response loaded](screenshots/convolution-ir.png)

**IR** loads a convolution file; parametric filters apply on top of it, per
ear. The graph shows the impulse response smoothed to a sixth of an octave.

## Text

![Equalizer APO compatible text editor](screenshots/text-editor.png)

The page button at the bottom right (`Ctrl+E`) swaps the graph for the profile's Equalizer APO-style
text. Both edit the same draft; invalid text stays visible while the last
valid audio chain keeps playing.

## Input: microphone processing

![Input workspace with microphone EQ and voice processing](screenshots/input-workspace.png)

The **Input** view has its own profiles and power switch: microphone EQ on the
same graph editor, plus RNNoise, a noise gate, and a compressor. The header
shows the estimated latency it adds.

## Appearance

![The view menu under the gear beside the graph](screenshots/accent-menu.png)

The gear beside the graph opens the view menu: fit the graph's scale to the EQ or
fix it, match the desktop's accent, pick a preset, or choose a custom color, and choose whether window buttons always show.

## Narrow windows

![The editor at 760 pixels wide](screenshots/narrow-window.png)

In narrow windows the output picker moves into the footer, the footer stacks
into rows, and the wordmark shortens to M; undo and redo
stay in the header.

## Noctalia quick controls

![Noctalia bar widget and attached quick-controls panel](screenshots/noctalia-quick-controls.png)

The panel exposes the master engine, current output, profile assignment,
per-output Filters switch, and compact frequency, gain, and Q controls.

## Noctalia comparison controls

![Level-matched comparison controls in the Noctalia panel](screenshots/noctalia-comparison-controls.png)

An active comparison bank appears directly in quick controls for immediate,
level-matched switching without opening the editor.

## Generic tray fallback

![StatusNotifier tray menu](screenshots/statusnotifier-tray.png)

The generic StatusNotifier companion remains available for non-Noctalia bars
and can coexist with the audio daemon independently.
