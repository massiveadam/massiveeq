# MassiveEQ

MassiveEQ is a system-wide equalizer for Linux desktops running PipeWire. It
pairs a GTK4/libadwaita editor with a small user service that puts native DSP
filters in front of your playback devices and, optionally, behind your
microphone. Every app you play audio from goes through the profile assigned to
the output it is playing on, with no per-app setup.

**Install:** `yay -S massiveeq-git` ·
[AUR package](https://aur.archlinux.org/packages/massiveeq-git) ·
[Changelog](CHANGELOG.md)

**Android (in development):** a playback-only system-wide EQ for Android that
runs the same profiles and DSP as the desktop. It needs
[Shizuku](https://shizuku.rikka.app/) and has no release yet: build it from
source or download the debug APK from the Android CI run. See
[docs/android.md](docs/android.md). Optional account sync keeps your profiles
in step between devices: [docs/sync.md](docs/sync.md).

<p align="center">
  <a href="docs/screenshots/editor-overview.png">
    <img src="docs/screenshots/editor-overview.png" alt="MassiveEQ editor: a headphone measurement, target range, and EQ curve on the graph, with the selected band's panel floating beside its node" width="100%">
  </a>
  <br>
  <em>The graph is the editor: drag bands, edit the selected one beside its node, and see the corrected measurement against a target.</em>
</p>

## Contents

- [Features](#features)
- [Screenshots](#screenshots)
- [Install](#install)
- [Supported systems](#supported-systems)
- [MassiveEQ and other projects](#massiveeq-and-other-projects)
- Guides: [personal EQ in four steps](docs/personal-eq.md) ·
  [editing bands](#editing-bands) ·
  [tone finder](#tuning-by-ear-the-tone-finder) ·
  [measurements and targets](#measurement-and-target-curves) ·
  [comparing profiles](#comparing-profiles) ·
  [text and Equalizer APO compatibility](#text-compatibility) ·
  [volume](#volume) · [appearance](#appearance) ·
  [microphone](#microphone-processing) ·
  [tray, Waybar, and Noctalia](#desktop-integration) ·
  [diagnostics](#diagnostics)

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
  [personal EQ guide](docs/personal-eq.md) walks through the whole process.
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
  one you pick from the MASSIVE/EQ menu.
- Tray controls for Waybar, Omarchy, KDE Plasma, and other StatusNotifier bars,
  native Noctalia 4 and 5 panels, and a `massiveeqctl` command for scripts.
- The header shows the graph sample rate, whether playing audio is resampled
  (and how to avoid it), and the rough latency MassiveEQ adds.
- Native 32-bit floating-point DSP in Rust: no allocation or locking on the
  audio thread, 8 ms click-free crossfades on every change, and automatic
  rebuilds when the output's sample rate changes.
- In-app update notice, and services that restart themselves after an
  upgrade.

## Screenshots

<table>
  <tr>
    <td width="50%">
      <a href="docs/screenshots/listen-tone-finder.png">
        <img src="docs/screenshots/listen-tone-finder.png" alt="TONE GEN tone finder with its sweep and signal menu open and a tone marker on the graph" width="100%">
      </a>
    </td>
    <td width="50%">
      <a href="docs/screenshots/preference-bounds.png">
        <img src="docs/screenshots/preference-bounds.png" alt="Corrected measurement against a target range, with four placements drawn as a spread" width="100%">
      </a>
    </td>
  </tr>
  <tr>
    <td align="center"><em>TONE GEN: tune by ear with a sweep or tone</em></td>
    <td align="center"><em>Target range and placements</em></td>
  </tr>
  <tr>
    <td width="50%">
      <a href="docs/screenshots/ab-comparison.png">
        <img src="docs/screenshots/ab-comparison.png" alt="A/B menu with the starting-sound audition and level-matched profile comparison" width="100%">
      </a>
    </td>
    <td width="50%">
      <a href="docs/screenshots/input-workspace.png">
        <img src="docs/screenshots/input-workspace.png" alt="Input workspace with a microphone EQ curve and voice processing controls" width="100%">
      </a>
    </td>
  </tr>
  <tr>
    <td align="center"><em>A/B: starting sound and level-matched banks</em></td>
    <td align="center"><em>Input: microphone EQ and voice processing</em></td>
  </tr>
  <tr>
    <td width="50%">
      <a href="docs/screenshots/convolution-ir.png">
        <img src="docs/screenshots/convolution-ir.png" alt="IR menu with a loaded impulse response, its smoothed response on the graph" width="100%">
      </a>
    </td>
    <td width="50%">
      <a href="docs/screenshots/preset-bank.png">
        <img src="docs/screenshots/preset-bank.png" alt="Preset bank listing saved profiles and which output each plays on" width="100%">
      </a>
    </td>
  </tr>
  <tr>
    <td align="center"><em>IR: convolution with EQ on top</em></td>
    <td align="center"><em>The preset bank</em></td>
  </tr>
</table>

More views, including the bass fit, the text editor, the curves and accent
menus, narrow windows, and the Noctalia panel, are in the
[screenshot gallery](docs/screenshots.md).

## Install

MassiveEQ targets fully updated Arch Linux x86_64 systems. Partial upgrades are
not supported.

### AUR with yay (recommended)

The default installation path is the rolling `massiveeq-git` AUR package:

```sh
yay -S massiveeq-git
```

The package resolves the required Arch libraries, builds the current upstream
revision with Rust 1.92 or newer, runs the test suite, and installs the editor,
audio service, tray companion, command-line helper, desktop entry, and both
Noctalia adapters.

After installation, launch **MassiveEQ** from the application menu once, or
enable the audio service and generic tray companion directly:

```sh
systemctl --user enable --now massiveeq.service massiveeq-tray.service
```

### AUR without yay

An AUR helper is optional. Install the standard Arch build tools, review the
published `PKGBUILD`, and build the exact same package with `makepkg`:

```sh
sudo pacman -S --needed base-devel git
git clone https://aur.archlinux.org/massiveeq-git.git
cd massiveeq-git
makepkg -si
```

### Updating

Every change merged upstream is published to the AUR with a new version, so
system update tools list MassiveEQ like any other package: cachy-update and
arch-update, `yay -Syu`, `paru -Syu`, and the rest. To update it on its own:

```sh
yay -S massiveeq-git
```

For a manual AUR checkout, run `git pull` in the `massiveeq-git` directory and
then run `makepkg -si` again. Profiles, assignments, comparison banks, and
active routing are stored outside the package and are retained across updates.

The editor checks for a newer upstream revision shortly after launch and every
six hours. When one is available, an **UPDATE** button appears in the header.
**Update now** opens a terminal that runs your AUR helper (`paru`, `yay`, or
`pikaur`, whichever is installed first) so you can review the build and enter
your password there; **Copy command** copies it instead. The app never asks for
administrator privileges itself.

However an update is installed, the audio service and tray notice and restart
on the new version by themselves (the service waits for a playing tone to stop),
and the editor's header button becomes **RESTART**, which saves and reopens it.

If an update installs but the old interface still opens, an earlier manual
install is probably shadowing the package. `which -a massiveeq massiveeqd`
should list only `/usr/bin`; move aside any copies in `~/.local/bin` and any
`massiveeq*.service` files in `~/.config/systemd/user`, then run
`systemctl --user daemon-reload` and `systemctl --user restart massiveeq`.

## Build from source

Direct source builds are intended for development. For a normal system
installation, use either AUR method above so all desktop and service files are
installed together.

```sh
sudo pacman -S --needed base-devel git clang rust gtk4 libadwaita inter-font \
  pipewire libpipewire wireplumber libsndfile libsamplerate curl
git clone https://github.com/massiveadam/massiveeq.git
cd massiveeq
cargo build --workspace --release --locked
cargo test --workspace --release --locked
```

Run `target/release/massiveeqd` first, followed by
`target/release/massiveeq`, when testing directly from the source tree.

The rolling `massiveeq-git` AUR package follows new upstream commits whenever
it is rebuilt. Maintainer automation for safely synchronizing packaging changes
is documented in [`packaging/aur/README.md`](packaging/aur/README.md).

## Supported systems

MassiveEQ targets fully updated **Arch Linux x86_64** with PipeWire 1.4 or
newer and WirePlumber 0.5 or newer. Partial upgrades and Arch Linux ARM are not
supported. Version 1.0 has been tested on:

- Arch Linux x86_64 with the niri Wayland compositor, and Omarchy 4.5
- PipeWire 1.6.8, WirePlumber 0.5.15, GTK 4.22.4, and libadwaita 1.9.2
- Apple AirPods over Bluetooth A2DP and built-in analog stereo output
- Noctalia 4.7 and Quickshell StatusNotifier tray registration, and the
  Omarchy Quickshell bar
- Hotplug and reconnect, several outputs at once, service restart, live
  filter edits, bypass, and assignment restoration
- Automated DSP reference tests at 44.1, 48, 96, and 192 kHz, including a
  match with Equalizer APO's filter design within 0.0002 dB

GNOME, KDE Plasma, surround and professional multichannel interfaces, and ARM
systems have not been tested by hand yet. They are expected to work wherever
PipeWire does; please [open an issue](https://github.com/massiveadam/massiveeq/issues)
with what you find. MassiveEQ never intercepts an output that has no profile
assigned, so the original device is always one click away.

Profiles live in `~/.local/share/massiveeq/profiles/`; assignments and manual
trims live in `~/.config/massiveeq/state.json`; microphone profiles live in
`~/.config/massiveeq/input.json`. From 1.0 on, later versions keep reading
these files, migrating them where needed.

## MassiveEQ and other projects

MassiveEQ is an independent, personal open-source project. It is **not
affiliated with, endorsed by, or derived from** Headphones.com, GraphWorks, or
GraphWorks EQ, and it is not a port or clone of any of them. If you are
looking for Headphones.com's own equalizer for Windows or macOS, that is
[GraphWorks EQ](https://graph.headphones.com/eq), which is a separate product.

What sets MassiveEQ apart is where it lives: it is a Linux system service that
sits in the PipeWire graph in front of each output device (and behind your
microphone), so it equalizes everything the desktop plays. It has no
measurement database, and it does not download, scrape, or import anything
from GraphWorks or any other online database. An account is optional and only
syncs your own profiles between your devices (see [docs/sync.md](docs/sync.md));
without one nothing leaves your computer.

MassiveEQ contains no code, data, or artwork from Headphones.com or
GraphWorks, and bundles no third-party measurements, targets, or ranges. You
load curves and profiles from your own files: your own
measurements, AutoEQ results, or data you otherwise have the rights to use.
Please respect each source's terms; for example, GraphWorks' terms do not
allow its measurement data to be copied into other graphing tools.

Credit where it is due:

- Treating targets as ranges rather than single lines was informed by
  [Headphones.com's published re-analysis of listener preference research](https://headphones.com/blogs/features/what-headphone-sound-profiles-do-people-like),
  which found that listeners rated several quite different responses nearly
  as highly as the Harman target.
- The [personal EQ guide](docs/personal-eq.md) follows the order Golden Sound
  demonstrates in [Headphones.com's EQ tutorial](https://www.youtube.com/watch?v=zZjmd0we3hE):
  bass from the measurement, treble by ear, then tilt and taste.
- Filter design follows [Equalizer APO](https://sourceforge.net/projects/equalizerapo/)
  so existing presets sound the same, and its profile text format is supported
  for compatibility.
- Imports read the text exported by [AutoEQ](https://github.com/jaakkopasanen/AutoEq),
  Squiglink, and [Room EQ Wizard](https://www.roomeqwizard.com/); multichannel
  impulse responses use [HeSuVi](https://sourceforge.net/projects/hesuvi/)'s
  channel order.

GraphWorks, GraphWorks EQ, and other product names are trademarks of their
respective owners and are mentioned only to describe compatibility and
credit.

## Editing bands

The graph is the editor, as in plugin EQs. Double-click empty space to add a
band and drag a band's node to set its frequency and gain; scroll over it to
change Q. A single click on empty space closes the band panel. The selected band opens a panel beside its node: the filter type,
drawn as its curve shape (low shelf, peak, or high shelf),
left/both/right ears, frequency, gain, and Q knobs, an on/off switch, and
delete. Knobs follow the mouse vertically (Shift is finer), take the mouse
wheel, and reset on double-click; the panel holds still while you work in it.
Escape closes the panel.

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

The header holds the **MASSIVE/EQ** appearance menu, the **Output** and
**Input** tabs, the profile bank (◀ ▾ ▶), undo and redo, **A/B**, the status
strip, the output picker with its assign action, and the engine switch. The
footer holds **FILTERS**, **TONE GEN**, **VOLUME**, the bands, the **Bass**,
**Tilt**, and **Output** knobs, and **TEXT**, **IR**, and **CURVES**. Narrow
windows stack the footer, then shorten the wordmark to **M/EQ**. While **FILTERS** or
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
notes](docs/listening-workflow.md) describe the controls and credit the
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
[Headphones.com's published re-analysis of listener preference research](https://headphones.com/blogs/features/what-headphone-sound-profiles-do-people-like);
see [MassiveEQ and other projects](#massiveeq-and-other-projects).

**Fit bass to target** adds up to four bands (a low shelf and peaks) that
bring the measurement, with the current EQ, to the target below 1 kHz, or to
the middle of a range. Bass is consistent between heads once a headphone
seals, so the measurement is a reliable guide there; above 1 kHz the fit
changes nothing, and the treble is better tuned by ear with **TONE GEN**. The
bands are ordinary bands, and **Undo** removes them in one step. The
**Show** switch at the top of the menu hides the measurement and target, so
they don't sway your ears while you tune. See the [personal EQ guide](docs/personal-eq.md) for the full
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

The accent color marks what is on or selected. Click the **MASSIVE/EQ**
wordmark to choose it. **Match desktop** (the default) uses the accent your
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
See the [microphone setup guide](docs/microphone-plugins.md).

## Desktop integration

The tray companion shows the active profile for each output, switches or
unassigns profiles, controls the per-output Filters switch and master engine,
and opens the full editor. It is a separate process, so stopping it never
changes audio routing.

### Waybar and Omarchy quick controls

Enable the packaged companion once with
`systemctl --user enable --now massiveeq-tray.service`. It appears in Waybar's
standard tray, including Omarchy's tray drawer. Click the icon to switch
profiles, toggle Filters or the engine, and open the editor for settings.
No custom module or menu script is needed. The
[Waybar and Omarchy guide](docs/waybar-omarchy.md) covers tray setup, keeping
the icon visible, and troubleshooting. A tray configuration example is
installed at `/usr/share/massiveeq/waybar/tray.jsonc`.

### Noctalia quick controls

Noctalia 4.7.x and Noctalia 5 can use an optional native MassiveEQ widget
instead of the generic tray icon. It opens a themed, bar-anchored panel with the
master Engine switch, the currently routed output, profile assignment,
per-output Filters, active comparison candidates, and compact frequency, gain,
and Q controls for the active parametric profile. Advanced profile editing
remains in the full application.

The two Noctalia generations have different plugin systems. After installing
the Arch package, use the matching adapter.

For Noctalia 5:

```sh
mkdir -p ~/.local/share/noctalia/plugins/massiveeq
cp -a /usr/share/massiveeq/noctalia-v5/massiveeq/. ~/.local/share/noctalia/plugins/massiveeq/
noctalia msg plugins enable massiveeq/massiveeq
```

Add **MassiveEQ** to the bar in Noctalia settings. The v5 panel uses native
host placement, scaling, click-away dismissal, Escape handling, and monitor/bar
orientation behavior. It displays one connected playback output at a time; if
several are connected, the selector defaults to WirePlumber's current playback
sink and keeps the others available without rendering duplicate cards.

For Noctalia 4.7.x:

```sh
mkdir -p ~/.config/noctalia/plugins/massiveeq
cp -a /usr/share/massiveeq/noctalia-v4/massiveeq/. ~/.config/noctalia/plugins/massiveeq/
```

Restart Noctalia, enable **MassiveEQ** under **Settings → Plugins**, and add its
widget to the bar. Once it is working, avoid duplicate icons by disabling only
the generic tray companion:

```sh
systemctl --user disable --now massiveeq-tray.service
```

The audio engine remains in `massiveeq.service` and is not stopped by this
command. Installation, version selection, complete control behavior, updates,
and troubleshooting are covered in the
[`Noctalia widget guide`](docs/noctalia-widget.md), with concise adapter notes
in the [`Noctalia 5 README`](packaging/noctalia-v5/massiveeq/README.md) and
[`Noctalia 4 README`](packaging/noctalia-v4/massiveeq/README.md). See the
[`screenshot gallery`](docs/screenshots.md) for the widget and full editor.

The desktop-neutral `massiveeqctl` helper used by the widget is also available
for scripts and other bars. Run `massiveeqctl status` for a versioned JSON
snapshot or `massiveeqctl status --watch` for line-delimited live updates.

## Diagnostics

The status strip in the header shows the PipeWire graph rate (`RATE 48.0
kHz`) and the latency MassiveEQ adds (`DSP ~0 ms`). When playing audio
arrives at another rate and is converted, it adds `SOURCE 44.1 kHz
RESAMPLED`; what plays on which output is in its tooltip. Its tooltip explains the cause; most often
PipeWire is allowed only one rate, which `default.clock.allowed-rates` fixes.
With several rates allowed, the output switches to each track's rate and
MassiveEQ rebuilds its chain for that rate, so EQ, impulse responses and the
test tone stay exact and nothing is resampled.

`massiveeqd --self-test-node NODE_NAME` creates a temporary bypass filter for a
specific PipeWire sink and reports buffer and processing statistics. The D-Bus
`Status` method reports active rates, latency, CPU deadline use, buffer health,
and any candidate activation error.
