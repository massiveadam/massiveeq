# Desktop editor reference

## Features

### Output: playback EQ

- **Edit on the graph**, like a plugin EQ. Double-click to add a band, drag it
  for frequency and gain, scroll for Q. The selected band's controls float
  beside its node and move out of the way of the curves you are tuning.
- **Low shelf, peak, and high shelf bands**, each per ear (left, both, right)
  with its own on/off switch. Double-click any readout to type an exact value.
  Full undo and redo.
- **Bass, Tilt, and Output knobs.** Bass is a 105 Hz shelf, Tilt is a
  whole-range slope in dB per octave around 1 kHz, and Output is a trim.
- **Text view** (`TEXT`, `Ctrl+E`): the same profile as Equalizer APO text,
  validated as you type.
- **Profiles per output.** Unlimited saved profiles, assigned automatically
  to Bluetooth and ALSA devices by stable identifiers, with several outputs
  running at once.
- **Safe levels.** Automatic headroom, loudness matching between edits, and a
  −1 dBFS output limiter keep every profile from clipping.

### Listening and comparing

- **TONE GEN**: sweep a sine or band of pink noise through the current EQ and
  cut or boost what jumps out, by ear. The output level holds while it plays,
  so each change sounds like exactly that change.
- **A/B**: hear the starting sound against your edit, or build level-matched
  comparison banks of 2–9 profiles plus dry playback, switched with
  `Alt+1`…`Alt+9`.
- **FILTERS** bypass per output, and an engine switch for true dry audio. The
  graph dims whenever what you hear is unprocessed.

### Measurements and targets

- Load a headphone **measurement** and a **target** line or target range
  behind the EQ, and see the measurement as corrected by your filters.
- **Fit bass to target** adds a few bands that correct the measurement below
  1 kHz, where it holds from head to head, and leaves the treble for tuning
  by ear. The **Show** switch hides the curves while you listen. The
  [personal EQ guide](personal-eq.md) walks through the whole process.
- **Import several measurement takes** at once, average them per ear or merge
  both ears, and add **placements** (re-seated measurements) drawn as a spread
  around their median.
- Record each curve's source and measurement fixture; mismatched fixtures are
  flagged instead of compared silently.

### Profiles, imports, and convolution

- Imports AutoEQ, Squiglink, REW, and Equalizer APO profiles: parametric EQ,
  GraphicEQ, preamp, `Include`, and `Convolution`. Filters are designed the way
  Equalizer APO designs them, so a preset sounds the same.
- **Impulse responses** (`IR`) with EQ on top, including opt-in true-stereo
  (4-channel) and HeSuVi 7.1 virtual surround (14-channel) files for speaker
  and room simulation on headphones.

### Input: microphone processing

- A separate **Input** workspace with its own profiles and power switch.
- Microphone EQ on the same graph editor (peak, shelves, high and low pass),
  plus **RNNoise** noise reduction, a **noise gate**, and a **compressor**.
- Publishes a **MassiveEQ Microphone** source that calling and recording apps
  can select. Advanced users can load a custom native VST3 or LV2 rack.

### Volume, desktop, and engine

- **Volume in MassiveEQ**: volume keys on an even decibel scale, with the
  device's volume as a fixed ceiling. **Block volume jumps** stops apps or
  Bluetooth headphones from suddenly raising the volume.
- Follows your desktop's accent color (GNOME, KDE Plasma, and others), or
  one you pick from the gear beside the graph.
- Tray controls for Waybar, Omarchy, KDE Plasma, and other StatusNotifier bars,
  native Noctalia 4 and 5 panels, and a `massiveeqctl` command for scripts.
- The header shows the graph sample rate, whether playing audio is resampled
  (and how to avoid it), and the rough latency MassiveEQ adds.
- Native 32-bit floating-point DSP in Rust: no allocation or locking on the
  audio thread, 8 ms click-free crossfades on every change, and automatic
  rebuilds when the output's sample rate changes.
- In-app update notice, and services that restart themselves after an
  upgrade.

## Editing bands

The graph is the editor, as in plugin EQs. Double-click empty space to add a
band and drag a band's node to set its frequency and gain; scroll over it to
change Q. A single click on empty space closes the band panel. The selected band opens a panel beside its node: the filter type,
drawn as its curve shape (low shelf, peak, or high shelf),
left/both/right ears, frequency, gain, and Q knobs, an on/off switch, and
delete. Knobs follow the mouse vertically (Shift is finer), take the mouse
wheel, and reset on double-click; the panel holds still while you work in it.
Drag the panel to move it, and press its pin to keep it there for every band.
Escape closes the panel.

The graph shows ±10 dB, or ±20 dB with measurement curves, and widens when a
band or the EQ curve reaches its edge. It holds still while you drag a band.
The gear over the dB axis can fix the scale instead, at ±6, ±12, ±20 or a range
you type (±3 to ±60 dB). Bands past a fixed range sit at its edge and keep their
gain. The choice is kept for both the Output and Microphone graphs.

To delete a band, double-click its node, right-click its node or chip, or
press **Delete** or **Backspace** with it selected; the panel's **×** works
too. **Ctrl+Z** brings it back.

With a band selected, **Up**/**Down** change its gain by 0.1 dB and
**Shift+Up**/**Down** by 1 dB; **Left**/**Right** move its frequency and
**Shift+Left**/**Right** change its Q. Hold a key to go faster. The
chips along the footer list every band, numbered in its ear's colour (blue for
left, red for right) as on the graph, and select it; **＋** adds one. Past one
row the chips wrap onto a second, then scroll.
Profiles with other filter types (high-pass, notch, and so on) still load and
play; their bands show their type and can be switched to one of the three.

The header holds the **Output** and
**Input** tabs, the profile bank (◀ ▾ ▶), undo and redo, **A/B**, the status
strip, the output picker with its assign action, and the engine switch. The
footer holds **FILTERS**, **TONE GEN**, **VOLUME**, the bands, the **Bass**,
**Tilt**, and **Output** knobs, and **TEXT**, **IR**, and **CURVES**. Narrow
windows stack the footer, then shorten the wordmark to **M/EQ** and move the
playback controls from the graph to a row under it, and
the narrowest put the profile controls on a second header row. While **FILTERS** or
the engine is off, the graph dims: it shows the EQ you would hear, not what
is playing.

## Tuning by ear: the tone finder

**TONE GEN** in the footer plays a test signal through the
selected output's current EQ: a sine, or pink noise across the full range,
one octave, or a third of an octave around the chosen frequency, to the left
ear, right ear, or both; the menu beside it chooses which, and holds the
sweep. Sweep the frequency (a marker follows on the graph)
and listen for spots that jump out or vanish. **−3**, **−1**, **+1**, or
**+3 dB** adds a peak filter there, or adjusts the nearest one already within a
twelfth of an octave, keeping its width. The panel shows the width the next
press will use: about Q 1.4 below 300 Hz, Q 2 from 1 to 3 kHz, and Q 4.3 from
6 kHz up, since bass and midrange errors are broad and treble peaks and
notches are narrow; with an octave of noise it is an octave. These are
starting points; scroll over the band to change them. Boosts stop at +3 dB,
counting the peak filters already there, because peaks are easier to hear
than dips and filling narrow notches tends to sound harsh. Full-range noise
cannot locate a problem, so the buttons wait for a sine or a noise band.
Every signal plays at the same RMS level: a sine stops at −12 dBFS, and pink
noise at −22 dBFS, where its peaks reach the same limit. Start quiet.

While the tone plays, the output level holds where it was when the tone
started. Normally MassiveEQ re-matches loudness after every change, so music
stays equally loud and never clips: boost one band and everything else turns
down. That is right for music but confusing for tones, because the tone you
are comparing against moves too. With the level held, a +3 dB band sounds 3 dB
louder at its frequency and nothing else changes; **A/B** against the starting
sound plays both at the same held level, so the difference is exactly the
difference between the two curves. The readout says **LEVEL HELD FOR TONE
GEN**. Clipping protection steps in only if a boost would clip the tone itself
(it has 11 dB of room below full scale), so pause music while you tune. When
the tone stops, matching resumes. The tone stops when you
turn TONE GEN off, open the text editor, close the window, or within five
seconds if the editor goes away. [Listening workflow and implementation
notes](listening-workflow.md) describe the controls and credit the
research that informed them.

## Measurement and target curves

**CURVES** in the footer shows a headphone measurement and a target
behind the EQ for the open profile. Files are plain text or CSV with one
`frequency, dB` pair per line, as exported by AutoEQ, Squiglink, and REW;
headers and comments are skipped. A target with exactly three numbers per
line (`frequency, low, high`) is drawn as a target range. Curves are aligned
to 0 dB over 630 Hz ± one octave, a common normalisation window, so curves
line up the way they were published. The measurement is drawn twice:
as measured, and with the profile's current EQ applied (per ear when the ears
differ).

A range is drawn as a faint band with dotted edges. It is a reference, not a
pass/fail test: listeners prefer quite different responses, and tuning
outside a range is a perfectly good choice. Treating targets as ranges was
informed by
[Headphones.com's published re-analysis of listener preference research](https://headphones.com/blogs/features/what-headphone-sound-profiles-do-people-like).

**BASS** and **TREBLE** under TARGET tilt the target to taste with the two
shelves listeners adjusted in Harman's published preference studies
(105 Hz and 2.5 kHz; the slopes are fitted to the 2013 paper's figure). The
outer marks on each slider show where the middle 90% of the 2015 study's
249 listeners set it, relative to the average listener, whom a
Harman-style target already matches. Around any other target they show how
much tastes differ, not where the best setting is. The setting is saved with
the profile and kept when you load another target, and **Fit bass to
target** uses the adjusted target.

**Fit bass to target** adds up to four bands (a low shelf and peaks) that
bring the measurement, with the current EQ, to the target below 1 kHz, or to
the middle of a range. Bass is consistent between heads once a headphone
seals, so the measurement is a reliable guide there; above 1 kHz the fit
changes nothing, and the treble is better tuned by ear with **TONE GEN**. The
bands are ordinary bands, and **Undo** removes them in one step. The
**Show** switch at the top of the menu hides the measurement and target, so
they don't sway your ears while you tune. See the [personal EQ guide](personal-eq.md) for the full
workflow.

**Placement +** adds more measurements of the same headphone, taken after
putting it on again. The graph then shows the median with bands holding the
middle half and 90% of placements, and corrects the median. A feature that
moves a lot between placements is not worth EQ'ing precisely. Loading a new
measurement clears its placements.

Curve details record where each curve came from. The fixture is chosen from a
list (B&K 5128, GRAS 43AG/45CA with the KB50xx pinna, B&K 4128, the IEC 711
coupler) or typed in, and fixtures are recognised however they were written.
Targets and ranges are made for one fixture's ears, so a measurement from
another fixture, say a 711 coupler against a 5128 range, is flagged rather than
quietly compared. MassiveEQ does not bundle third-party targets, ranges, or
measurements; import the ones you have rights to use.

Curves are saved with the profile in its `curves/` folder; they are not part
of exported profile text.

## Comparing profiles

Open **A/B** in the header, choose between two and nine
candidates, and select **Start Comparison**. The panel then becomes a set of
listening buttons; selecting one immediately switches to that candidate. `Off`
can be included as a dry candidate. Banks are remembered independently for
each output and do not replace its normal assigned profile. The same menu
auditions the profile's starting sound against the current edit.

Level matching predicts the expected [ITU-R BS.1770-5](https://www.itu.int/rec/R-REC-BS.1770-5-202311-I/en)
K-weighted mean-square energy of stationary pink noise after the complete
left/right transfer response. Every candidate is then attenuation-only matched
to the quietest clipping-safe result in the bank. This gives a deterministic,
content-independent comparison without gain pumping; the manual trim remains
available for listener-specific correction. Exact perceived equality cannot be
guaranteed without the listener's playback SPL and headphone transfer, which
more detailed stationary-loudness models such as
[ISO 532-2](https://www.iso.org/standard/63078.html) require.

While the app is focused, `Alt+1` through `Alt+9` (digit row or keypad, on any
layout) select candidates in bank order. `Ctrl+B` toggles the selected
output's **Filters** switch. Turning
Filters off removes the filters while retaining the active profile's
clipping-safe perceived level and existing PipeWire endpoint. The header **Engine**
switch is deliberately different: Engine Off is true 0 dB dry audio with no
EQ, perceptual correction, safety attenuation, or user trim. Comparison
candidates switch through the live 8 ms crossfade without replacing the
PipeWire endpoint. Processed profiles with incompatible convolution latency
cannot be placed in the same bank.

**TEXT** in the footer swaps the graph for the canonical Equalizer APO-style
profile text. Both edit the same draft and autosave after 300 ms. Invalid
text remains visible for correction while the last valid audio chain
continues playing. `Ctrl+E` toggles the two views.

## Text compatibility

MassiveEQ accepts `Preamp`, the common `Filter` variants (`PK`, `LS`, `HS`,
`LP`, `HP`, `BP`, `NO`, and `AP`), `GraphicEQ`, `Channel`, `Include`, and
`Convolution`. Unsupported commands are reported with their source line and
will not be activated silently. Included files are flattened on import and IR
assets are copied into the profile library.

Filters are designed exactly as Equalizer APO designs them, so a preset made
for APO sounds the same: `BW Oct` is APO's digital bandwidth, `LS`/`HS` with a
Q or slope (`LS 6dB`, `HS 12dB`) take Fc as the corner frequency, a shelf
without either has APO's slope of 0.9, `LSC 12dB`-style slopes are read, a
notch without a Q has Q 30, and REW's `Modal` filters are peaking filters.
Measured through the audio service, a nine-band preset matches APO within
0.0002 dB at 44.1, 48 and 96 kHz. MassiveEQ's level differs on purpose: on top
of the file's `Preamp` it adds the loudness match and clipping safety shown
above the graph.

To set the level yourself, press **AUTO GAIN** beside the **Output** knob. It
changes to **MANUAL**, starting at the level already playing, and only the
file's `Preamp` and the **Output** knob set the level. A limiter still stops
peaks above −1 dBFS, and the readout says when a boost could reach it. The
choice is saved with the profile.

The audio host maintains a persistent native PipeWire smart-filter pair for
each assigned output. MassiveEQ's Rust DSP engine uses stable biquad cascades,
minimum-phase GraphicEQ FIR design, and a two-stage partitioned convolver.
Convolution assets are decoded with libsndfile and resampled offline with
libsamplerate's highest-quality sinc converter. The real-time callback performs
no allocation, locking, file access, logging, process control, or D-Bus work.

### Advanced: multichannel impulse responses

MassiveEQ is a stereo equalizer first. EQ profiles and ordinary 1- or
2-channel impulse responses never change an output's channel layout. Multichannel
convolution is opt-in: it applies only when a profile loads a 4- or
14-channel file. The layout of a convolution file follows from its channel
count:

| Channels | Layout | Input | How it is applied |
| --- | --- | --- | --- |
| 1 | Mono | Output's own | The same IR on every output channel |
| 2 | Per ear | Output's own | Channel 1 on the left ear, channel 2 on the right |
| 4 | True stereo | Stereo | L→L, L→R, R→L, R→R, summed per ear |
| 14 | HeSuVi 7.1 | 7.1 | Each speaker reaches both ears through its own pair |

Fourteen-channel files use [HeSuVi](https://sourceforge.net/projects/hesuvi/)'s
channel order (`FL-L FL-R SL-L SL-R RL-L RL-R FC-L FR-R FR-L SR-R SR-L RR-R
RR-L FC-R`), the same mapping as PipeWire's `sink-virtual-surround-7.1-hesuvi`.
LFE is heard through the center pair. Multichannel files always feed both ears,
must be the profile's only convolution, and need a stereo output.

A 7.1 profile turns its output's MassiveEQ sink into a visible 7.1 device,
**MassiveEQ 7.1 — *output name***, because games and players only send
surround audio to an output that advertises it. While the physical output is
the system output, the 7.1 sink becomes the system output in its place; when
the profile is unassigned, the physical output is restored. Stereo programme
is upmixed by PipeWire as for any 7.1 sink. Turning **Filters** off keeps the
7.1 sink and plays a standard downmix (center and surrounds at −3 dB, LFE
dropped). Level matching and headroom for these files use the paths stereo
programme takes; full-scale content on every surround channel at once can
still exceed them. Matrix routes use uniformly partitioned convolution sized
to the PipeWire quantum, which keeps per-callback cost steady.

On the graph, an impulse response's contribution is power-averaged over a
sixth of an octave, as measurement tools show room responses; EQ bands are
drawn exactly. Headroom and level matching use the unsmoothed response.

A profile can combine an impulse response with parametric filters and
GraphicEQ: the EQ applies on top, per ear (for a multichannel IR, after its
speakers are folded into the two ears), so a room or speaker IR and headphone
correction live in one profile. Equalizer APO applies commands in file order;
MassiveEQ always applies EQ after the IR, which gives the same result for 1-
and 2-channel files. A profile that references a missing IR, exceeds the
device Nyquist rate, or fails headroom analysis remains an editable draft while
the last valid audio chain continues playing.

## Volume

The **VOLUME** menu in the footer sets how the selected output's volume works.
Both options are off by default and are kept per output.

**Volume in MassiveEQ** makes MassiveEQ's sink the system output, so the volume
keys and desktop sliders set MassiveEQ's volume instead of the device's. The
scale is even in decibels: each 1% is 0.5 dB, a 5% key press is always 2.5 dB,
1% is −49.5 dB and 0% mutes. Desktop volume normally follows a cubic curve, which
takes big steps at low volume and small ones near the top. The device keeps its
own volume as a fixed ceiling; turning the option on starts at 100%, so nothing
changes in loudness, and the device's volume can then be set once in the
system's sound settings. The footer button shows the level, for example
`VOL −20.0 dB`. The level is kept across restarts. Whenever MassiveEQ's sink goes
away (the option turned off, the profile unassigned, the service stopped or
upgraded), the device is turned down by MassiveEQ's level first, so audio that
keeps playing is no louder; after a restart the device goes back to its ceiling.
If the service crashes, audio plays at the device's own volume.

**Block volume jumps** undoes any raise of more than 10% of the volume scale in
one change, such as an app or Bluetooth headphones pushing the volume to 100%.
Volume-key presses still go through. It watches the volume that is in charge:
the device's, and MassiveEQ's sink when Volume in MassiveEQ is on. The menu shows
the last jump it blocked. Dragging a slider moves in small steps and passes;
clicking a slider far above the current volume counts as a jump.

## Appearance

MassiveEQ looks like an instrument display: black, with hairline rules, a
dotted grid, and type set in Inter. Four signal colors keep one meaning
each: **blue** for the left ear and frequency, **green** for what you hear
(the corrected measurement) and gain, **red** for the right ear, Q, and the
test tone, and **white** for the EQ itself.

The accent color marks what is on or selected. Choose it from
the gear beside the graph. **Match desktop** (the default) uses the accent your
desktop shares through the settings portal, as GNOME and KDE Plasma do, and
falls back to the display green when it shares none. Pick a preset (including
the amber and cyan of a fluorescent hi-fi display, and the original orange)
or **Custom…** to choose your own. The choice is stored in `~/.config/massiveeq/appearance.json`.

## Microphone processing

Use the **Input** view for microphone EQ, RNNoise, gate, and compressor controls.
It has its own profiles and power switch, independent of **Output** processing.
Changes apply to a **MassiveEQ Microphone** source that calling and recording
apps can select. Normal setup stays inside MassiveEQ; **Advanced plugins**
accepts a custom native Linux VST3 or LV2 rack when needed.

The Input page guides installation of the optional Carla host and effects.
See the [microphone setup guide](microphone-plugins.md).
