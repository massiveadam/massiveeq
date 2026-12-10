# Changelog

## Unreleased

### Added

- **Android:** Playback capture mode (experimental) equalizes without Shizuku,
  using Android's screen-sharing consent each time EQ turns on. Choose it
  under Settings › Playback mode.
- **Android:** dragging a band shows guides and its frequency, gain and Q
  above your finger.
- Target BASS and TREBLE (CURVES menu): shelve the loaded target to taste,
  with marks for where the middle 90% of listeners set each in Harman's
  published 2015 study. Saved per profile; Fit bass to target follows it.
- WINDOW BUTTONS › Always show (MASSIVE menu): show minimize, maximize and
  close even where the desktop hides them. Off follows the desktop, as
  before. Requested by sedna.wav.
- On KDE Plasma the window buttons follow KWin's titlebar layout, also
  when Plasma's GTK settings bridge does not pass it on.

### Changed

- **macOS:** the menu bar item is the pixel M from the wordmark.
- **Android:** the editor fits more bands. The L / L+R / R selector sits in
  the band header, undo and redo are small icons, + BAND stays at the right,
  and band dots sit on the response curve.
- **Android:** text editing is off by default; turn it on in Settings › Editor.
- **Android:** Outputs has one all-filters switch in its header, buttons are
  rounded throughout, and Settings text is larger and split into sections.
- The selected band's panel is one plugin-style strip: filter type, three
  knobs with their value beside them, then ear, power and delete. It covers
  less of the curve and wraps on narrow graphs. The mic EQ uses it too.
- Every knob is now a plain cap with a coloured dot, on Linux, Android and
  macOS.

### Fixed

- **Android:** long output names ("USB-Audio - …") no longer squeeze the
  banner, footer and rows, and rows stack at large system font sizes.
- Small screens and tiles: the editor fits down to about 600×420. The graph
  shrinks, the output picker moves into the playback dock below 1010 px, and
  anything that still can't fit scrolls instead of being cut off. Below
  820 px Apply/Unassign joins the picker in the dock, the dock wraps onto a
  second row, short windows keep the footer on one row, and below 680 px
  undo and redo leave the header (Ctrl+Z and Ctrl+Shift+Z still work).
- Typing an exact knob value no longer widens the band panel.
- Outputs: a USB DAC or adapter is no longer listed twice after it comes back
  as a different ALSA card number. Cards are recognised by serial or bus
  position, and profiles assigned under the old IDs move across, including
  entries remembered under earlier card numbers.
- Outputs: Bluetooth call mode is labelled "(call mode)" rather than appearing
  as a second copy of the headphones, and PipeWire's Dummy Output is hidden.
- Output picker: names use the card's own name ("USB-C to 3.5mm Headphone Jack
  Adapter") without the "Analog Stereo" suffix, the list widens to fit them,
  and very long names are shortened in the middle.
- Input view: values in number fields (gate, compressor) are dark on the
  light background again, where some desktops drew them light grey.
  Reported by sedna.wav.

### Changed

- The Input view is printed on mid grey instead of off-white, so switching
  from Output is less abrupt. Its signal and secondary text colours are
  deepened to keep their contrast.

## 1.0.0 — 2026-11-29

First stable release. Profiles, assignments, and microphone settings stored by
1.0 will keep loading in later versions. Tested on Arch Linux x86_64 with niri
and Omarchy, PipeWire 1.6.8, and WirePlumber 0.5.15; see the README's
Supported systems for details.

MassiveEQ is an independent project and is not affiliated with Headphones.com,
GraphWorks, or GraphWorks EQ. The README's "MassiveEQ and other projects"
section explains what it does and does not use.

### Added

- Input workspace for microphones, independent of playback: its own
  profiles and power switch, EQ on the same graph editor (peak, shelves, high
  and low pass, up to 16 bands), RNNoise noise reduction, a noise gate, and a
  compressor, published as a **MassiveEQ Microphone** source. An optional
  native VST3 or LV2 rack can replace the built-in chain.
- Fit bass to target (CURVES menu): add up to four bands that bring the measurement
  to the target, or the middle of a range, below 1 kHz, leaving the treble for
  tuning by ear. One undo step removes them.
- A Show switch in the CURVES menu hides the measurement and target while
  tuning by ear.
- A personal EQ guide (`docs/personal-eq.md`): bass from the measurement,
  treble by ear with TONE GEN, overall balance with Tilt, then taste.
- Accent color: follow the desktop's accent (GNOME, KDE Plasma, and others
  through the settings portal), or pick a preset or custom color from the
  MASSIVE/EQ wordmark. Falls back to the display green.
- Show the rough latency MassiveEQ adds, separately for Output and Input.
- Tone panel corrections: the band's width follows the frequency (about Q 1.4
  below 300 Hz, Q 2 at 1–3 kHz, Q 4.3 from 6 kHz) and is stored as a digital
  bandwidth so it holds at every sample rate; the panel shows it. A press
  adjusts the nearest band in reach. Boosts stop at +3 dB, counting the peak
  bands already there, and full-range noise no longer places corrections.
- Double-click a knob's readout to type an exact value.
- The tray icon opens quick controls on click; a Waybar tray example is
  packaged.
- Volume in MassiveEQ (footer → VOLUME, per output): the volume keys set
  MassiveEQ's volume on an even decibel scale, 0.5 dB per 1%, while the
  device keeps its own volume as the ceiling. The level survives restarts, and
  the device is turned down in its place whenever MassiveEQ's sink goes away,
  so stopping, upgrading or turning the option off is never louder.
- Block volume jumps (same menu): undo any raise of more than 10% at once,
  such as an app or Bluetooth headphones pushing the volume to 100%. Volume
  keys still work, and the menu shows the last jump it blocked.
- Import several left/right measurement files in CURVES → Measurement → Load…,
  average takes per ear, or merge both ears with equal weight. Preview and
  revise ear assignments, remove takes, and optionally match levels before
  applying. Original takes remain stored for later changes.
- Add placements: more measurements of the same headphone after putting it on
  again, drawn as a median with 50% and 90% bands; the median is corrected.
- Choose the measurement fixture from a list (B&K 5128, GRAS KB50xx, B&K 4128,
  IEC 711) and recognise fixtures however they were typed; a measurement
  from another fixture than its target or bounds is named in the note.
- Drag the line above the footer to make it taller and see more rows of
  band chips; drag it back down to return the room to the graph.
- Add `massiveeqctl` for versioned JSON status, live D-Bus change streaming,
  and fast engine, profile, comparison, and per-output Filters controls.
- Add an optional native Noctalia 4 bar widget with an anchored quick-controls
  panel, without changing the generic StatusNotifier tray behavior.
- Show the currently routed output in the Noctalia panel and provide compact,
  live frequency, gain, and Q controls for its active parametric profile.
- Add matching Noctalia 4 and 5 widget states, single-output selection with a
  connected-output picker, complete installation and troubleshooting
  documentation, and a feature screenshot gallery.
- Make the `yay -S massiveeq-git` AUR path prominent and document an equivalent
  no-helper `makepkg -si` installation and update workflow.
- Open the editor on the system's current output with its playing profile in
  focus, and follow newly connected outputs (or a new system default) to
  their assigned profile.
- Wait to follow a newly connected output until the editor has been idle for
  a few seconds and no menu is open; a Bluetooth headset switching between
  call and music routes no longer counts as a new output.
- Sort the profile bank by name everywhere, and keep it sorted (and titled)
  when the open profile is renamed.
- Name the profile playing on the system output in the tray title, list the
  system output first, and mark each output's playing profile in the menu.
- Optionally support true-stereo (4-channel) and 7.1 virtual-surround
  (14-channel HeSuVi) impulse responses. Stereo profiles are unchanged. A 7.1
  profile exposes a selectable "MassiveEQ 7.1" sink
  that takes over as the system output for its device; Filters off keeps the
  sink and plays a standard downmix. The IR menu shows the detected layout.
- Apply parametric filters and GraphicEQ on top of an impulse response in the
  same profile, per ear.
- Add a tone finder: a sine or band of pink noise through the current EQ,
  with one-click cut and boost at the tone's frequency.
- Show a headphone measurement and a target or target range behind the EQ,
  with the measurement as corrected by the current filters.
- Show whether playing audio is resampled, with the reason and the PipeWire
  setting that avoids it.
- Edit bands on the graph, as in plugin EQs: the selected band opens a
  floating panel beside its node with low shelf, peak, and high shelf drawn as symbols, ears, and frequency, gain, and Q knobs; scroll over a node for Q, Escape to close.
  Band chips in the footer replace the fader bank. The header becomes a
  preset bar (profile bank, undo/redo, A/B, output) and the footer holds
  Filters, TONE GEN, the bands, Bass/Tilt/Output knobs, and Text, IR, Curves.

### Changed

- A new look: an instrument display in black with hairline rules, a dotted
  graph grid, Inter type with thin display numerals, outlined controls, and
  four signal colours with fixed meanings (blue left ear and frequency, green
  the corrected curve and gain, red right ear, Q and the test tone, white the
  EQ). Knobs are drawn as coloured encoders.
- Target ranges are drawn as a reference band with dotted edges; the shading
  and list of stretches outside the range are gone, since tuning outside a
  range is a valid choice.
- The header's status strip shows only the rate and added latency; what plays
  where moved to its tooltip, as the preset bar and output menu show it.
- Leave beta: drop the beta label from the package, desktop metadata, and
  README, which is reorganized around a feature overview, refreshed
  screenshots, and supported systems.
- Remove the GraphWorks link and wording from the curves menu and curve
  details; keep the credit to the published listener preference research.
- Filters read the way Equalizer APO reads them, so a preset sounds the same.
  `BW Oct` is a digital bandwidth, designed at each sample rate (it was turned
  into one Q, which made bands above about 5 kHz up to 1.6 dB narrower).
  `LS`/`HS` with a Q or a slope (`LS 6dB`, `HS 12dB`) take Fc as the corner
  rather than the centre, a shelf with neither has APO's slope of 0.9, a
  slope after the type (`LSC 12dB`) sets it, and shelves ignore `BW`. A notch
  without a Q has APO's Q of 30 (it was 0.71, a 32 dB difference at Fc).
  Room EQ Wizard's `Modal` filters load as peaking filters, and `Fc 1.500 Hz`
  is 1500 Hz, as REW writes it. Measured through the service, a nine-band
  preset now matches APO within 0.0002 dB at 44.1, 48 and 96 kHz.
- The graph, headroom and level match hold a GraphicEQ's end gains outside
  its points, as the audio and Equalizer APO do; they used 0 dB there.
- Profile text keeps every value to six decimals instead of rounding gains
  and frequencies to 0.01 and Q to 0.0001, so saving never changes the sound.
- Tone generator: pink noise no longer clips. It used to hit the −12 dBFS
  limit on about one sample in six at full level; noise now stops at
  −22 dBFS, where its peaks reach the same limit cleanly, and the level
  slider follows when Pink noise is picked.
- Tone generator: the Octave and ⅓ octave noise bands are now that wide.
  They were about 0.65 and 0.21 octaves.
- Tone generator: the service runs the sweep itself, so it glides at an even
  rate instead of stepping every 25 ms and stalling while the editor is
  busy. Moving the frequency by hand also glides instead of jumping.
- Tone generator: while the level is held for the tone, a −1 dBFS safety
  limiter guards the output, so music or a notification playing alongside
  cannot clip. The tone itself always stays below it and is never touched.
- Tone generator: the tone has its own connection in the editor and its own
  lock in the service, so moving it never waits behind a profile preview
  and starting it never holds up other requests.
- The selected band's panel moves to whichever side of its node hides the
  least of the curves near that band, using the empty top or bottom of the
  graph when the space beside the node is busy, so it no longer covers the
  region being tuned. It holds its place while the node is dragged.
- Tilt is now a real tilt: a constant slope in dB per octave (±1.5) that
  pivots at 1 kHz and turns the whole 20 Hz–20 kHz response, instead of a
  step between two shelves at 1 kHz. It is one setting on the profile, not
  extra bands, and saves as five ordinary shelf filters so exported profiles
  play the same in Equalizer APO. Profiles with the old 1 kHz shelf pair keep
  it as two normal bands.
- Align curves at 630 Hz ± one octave, a common normalisation window,
  instead of across 300 Hz–3 kHz.
- Rename LISTEN to TONE GEN. While the tone plays, the output level holds
  where it was when the tone started, for the edit and the A/B starting
  sound alike, so a band change sounds like exactly that change instead of
  also re-matching the whole output's loudness. Clipping protection still
  applies to the tone, and matching resumes when it stops.
- Delete a band by double-clicking its node, right-clicking its node or
  chip, or pressing Delete or Backspace; Ctrl+Z restores it.
- Band chips wrap onto a second row, then scroll, instead of running off the
  footer; ＋ follows the last chip.
- Band numbers on the graph and chips take their ear's colour.
- Arrow keys on the selected band: Up/Down change gain by 0.1 dB, Shift+Up/Down
  by 1 dB, Left/Right move frequency, and Shift+Left/Right change Q. Held keys
  speed up. Clicking a band chip or a panel knob keeps these keys on the band.
- Double-click empty graph space to add a band; a single click there now
  closes the band panel instead of adding a stray band.
- Dim the graph while an output's Filters or the engine is off.
- Draw impulse responses on the graph smoothed to a sixth of an octave, so a
  room or binaural IR no longer buries the EQ curve. Headroom and level
  matching still use the exact response.
- Open the preset menu on the profile list rather than the selected name,
  so a stray keypress cannot rename the profile.
- Show the curve-context note only when measurement and target contexts
  conflict.
- Outputs whose channels are listed as `FL,FR`, such as the Easy Effects
  Sink, are read as stereo. MassiveEQ counted one channel and put a mono
  filter in front of them, so a profile could not sit before EasyEffects.
- `Alt+1`…`Alt+9` pick comparison candidates on any keyboard layout,
  including AZERTY, whose digit row types symbols, and while a slider or
  field has focus.
- Music plays at its own sample rate again when PipeWire is allowed to
  switch (`default.clock.allowed-rates`). MassiveEQ pinned the output to the
  default rate, so 44.1 kHz music was resampled to 48 kHz, and 96 kHz music,
  which PipeWire did switch to, came out silent. MassiveEQ now follows the
  output's rate and rebuilds the chain for it. Parametric EQ switches with
  no audible gap; with an impulse response, about the first 100 ms of the
  track stays silent while it is resampled. The header and status show the
  rate the output really runs at, and the test tone joins at that rate.

### Fixed

- Protect normal EQ and BRIR playback with the linked −1 dBFS output limiter,
  which previously ran only during tone testing. Automatic preamp includes
  convolution gain but cannot predict every transient peak. Quieter audio
  keeps its original response, and plain engine bypass stays unmodified.
- Closed editors stop their preview timers and workers. Reopening the app
  reuses its window, and competing editor connections cannot overwrite an
  active preview, save over its profile, or end its session.
- Offer MassiveEQ updates in cachy-update, arch-update, and AUR helpers
  without devel checks: the AUR package now carries each new upstream
  version. It had been published from a shallow clone as `r1`, below every
  installed build, so no update tool ever saw one.
- After an upgrade, the audio service and tray restart on the new version by
  themselves instead of running the old binaries until the next login, and
  the editor's header button becomes RESTART.
- The UPDATE button's **Update now** runs the installed AUR helper in a
  terminal; the editor also re-checks for updates every six hours.
- Dragging the Bass, Tilt, or Output knob no longer moves the window: the
  footer is a window handle, and knob drags now claim the pointer. Knob value
  labels keep a fixed width, so the footer does not shift as values change.
- Dragging a band knob quickly no longer glitches: the panel moved with its
  node under the pointer and fed that movement back into the knob. The panel
  now holds still while the pointer is on it or a knob is dragged, and knob
  travel is measured in window coordinates.
- Keep band numbers stable when a band is set to one ear: profile text now
  keeps bands in order and switches `Channel:` as needed, so the graph, band
  chips, and text no longer disagree and the band panel opens on the right
  node.
- Name the filter-type and ear buttons for screen readers.
- Apply the narrow layout. It never took effect because the
  wider route breakpoint, added later, always won; narrow windows were
  clipped on the right instead of reflowing.
- Play 4-channel impulse responses as true stereo. They previously played only
  their L→L and L→R channels, as the left and right ears.

## 0.3.0-beta.2 — 2026-07-15

Second public beta release focused on precise, responsive filter editing.

### Highlights

- Click empty graph space to create a parametric band at that frequency and gain.
- Select and adjust graph bands with fine and coarse keyboard controls for
  frequency, gain, and Q.
- Keep output and individual-band switches visually responsive while audio
  changes are committed safely in the background.
- Focus the graph from filter cards and expose complete editing instructions to
  assistive technology.
- Protect convolution profiles and per-channel filter limits during direct graph
  editing.

### Validated environment

- Arch Linux x86_64 and niri Wayland.
- PipeWire 1.6.8 and WirePlumber 0.5.15.
- Bluetooth A2DP and built-in analog stereo playback.

### Beta limitations

- Playback only; capture and surround outputs are bypassed.
- GNOME, KDE Plasma, professional multichannel interfaces, and ARM systems have
  not yet received manual hardware validation.
- Profile storage and the D-Bus interface may change before the stable release.

## 0.3.0-beta.1 — 2026-07-15

First public beta release.

### Highlights

- Native allocation-free PipeWire DSP for mono and stereo playback outputs.
- Parametric, per-ear, GraphicEQ, Equalizer APO text, and convolution profiles.
- Stable Bluetooth and ALSA device assignments with reconnect restoration.
- Two-to-nine-way profile comparisons using BS.1770 K-weighted level matching.
- Persistent audio endpoints with click-suppressed live filter changes.
- Synchronized visual and text editors with invalid-draft protection.
- Optional StatusNotifier controls for compatible desktop panels.

### Validated environment

- Arch Linux x86_64 and niri Wayland.
- PipeWire 1.6.8 and WirePlumber 0.5.15.
- Bluetooth A2DP and built-in analog stereo playback.

### Beta limitations

- Playback only; capture and surround outputs are bypassed.
- GNOME, KDE Plasma, professional multichannel interfaces, and ARM systems have
  not yet received manual hardware validation.
- Profile storage and the D-Bus interface may change before the stable release.
