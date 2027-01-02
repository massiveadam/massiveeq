# Changelog

## 1.3.2 — 2027-01-02

- **Linux:** the band panel no longer shifts when the pointer moves slightly while you click one of its buttons, and it moves exactly with the pointer when you drag it.
- **Linux:** a knob's tooltip stays hidden while you turn the knob and until the pointer leaves, so it no longer covers the value you just set.
- **Linux:** profile and output names containing `&` or `<` show as typed. Before, a name with a bare `&` was blank in the profile list.
- **Linux:** updated the D-Bus library for a security advisory (RUSTSEC-2026-0752). Before, a deadlock in it could stop a D-Bus service from answering.

## Android 0.3.0 — 2026-12-30

- **Android:** **Manual preamp** in Settings switches the open profile to its own preamp, like **AUTO GAIN** on Linux. The −1 dBFS limiter stays on. Profiles already set to manual now play that way.
- **Android:** if the engine stops, the EQ starts again by itself. Before, the app could stay on "Starting…" and play without EQ until you turned it off and on. If it can't start, the app says why.
- **Android:** switches and buttons are MassiveEQ green on every phone instead of following the wallpaper colors.
- **Android:** the preamp readout fits on one line on most phones, and no longer breaks "HEADROOM LIMITED" in two.

## 1.3.1 — 2026-12-29

- **Linux:** fix the graph's scale at ±6, ±12, ±20 dB or your own range from the new gear beside the graph. **AUTO** still fits the EQ.
- **Linux:** the accent color and window button settings moved from the logo to the same gear.
- **Linux:** updated the D-Bus library for two security advisories (RUSTSEC-2026-0740 and 0741). Before, another local program could cut MassiveEQ off from the desktop or use up its memory.

## 1.3.0 — 2026-12-29

- **Linux:** the graph widens past ±10 dB when a band or the EQ curve needs the room, and narrows again after.
- **Linux:** windows as narrow as 450 px fit without scrolling sideways. The profile controls get their own row there, the playback controls sit under the graph instead of over it, and the band panel is smaller and stays clear of its band and the TARGET and IR buttons.
- **Linux:** pin the band panel to keep it in one place for every band.
- **Linux:** **AUTO GAIN** beside the Output knob switches a profile to a manual preamp. The −1 dBFS limiter stays on. macOS plays these profiles the same way, and Android will from its next release; until then it uses automatic gain for them.
- **Linux:** `massiveeqctl assign` accepts `default` for the current output and profile names, for keyboard shortcuts.
- **Linux:** the preamp readout updates at once after undo and Bass or Tilt changes.
- **macOS:** `massiveeqctl set-filter` now changes the sound on every output using the profile, not only the default one.

- **Android:** in Playback capture mode, the main screen now says why sound is not being processed.

- Android reuses unchanged impulse files during edits and checks stable playback routes less often.

- Android response graphs, gain and predicted measurements now include the active impulse response.

- Mac sync checks the account and server against Keychain. Existing Mac users with an unbound credential must sign in again.
- Importing an APO file only copies impulse responses from its own folder or subfolders.
- Sync servers reject unknown email providers before creating a sign-in code.

- Simultaneous sync saves now acknowledge the exact version written by each device.
- Sync file cleanup no longer removes a replacement upload. A missing file can be uploaded again.

- The Linux and Android editors warn instead of overwriting a newer synced profile.
- Android keeps unsaved edits open after a save failure, including when changing an impulse response.
- On Android, a slow sync no longer holds up Stop or a change of headphones.

- Desktop playback reloads a synced impulse response even when its filename stays the same.
- Partial sync failures refresh profiles already received, and skipped changes are retried even if the next page failed.
- Sync checks expanded file sizes before downloading and shares repeated files to limit memory use.

- Failed profile saves, replacements and deletions keep the previous library usable.
- Impulse responses with accented or unusual filenames now travel with exports and synced profiles. Missing assets produce an error instead of an incomplete copy.

- Linux preserves mute when rebuilding or stopping a DSP volume sink.
- On Linux, turning on MassiveEQ's volume for a muted output moves the mute to MassiveEQ, so the mute key can undo it.
- Linux checks the exact output and restores volume before handing playback back to hardware.

- Linux test tones stop after five seconds without renewal even when device discovery stalls.
- Linux discards delayed volume corrections after a turn-down and only reports confirmed corrections.
- Linux responds to playback rate changes at startup and notifies status watchers when outputs change.

- Linux volume steps no longer amplify the previous step’s compensation.
- Android applies trim from the first sample and skips bands above the playback rate’s frequency limit.
- Android reports profile load failures instead of showing the wrong EQ.
- Desktop playback stays silent on processing faults instead of switching to dry audio.

### Added

- **Android:** add, replace or remove a profile's impulse response from the
  editor's **IR** button. Choose which ears a mono IR plays on; the EQ bands
  apply on top, and the IR syncs with the profile.
- **Android:** the editor's **CURVES** button loads a measurement or target
  from a file or pasted text, as squig.link, AutoEQ and REW export. The graph
  shows the measurement, the target, and the measurement with your EQ, and the
  curves sync with the profile.
- **Android:** the **TONE** button on the graph plays a sine tone through the
  profile, with a frequency slider, a 30-second sweep, a level slider (−60 to
  −12 dBFS) and L / L+R / R. The −3, −1, +1 and +3 buttons cut or boost at the
  tone, adjusting the nearest band or adding one as on the desktop; repeated
  boosts stop at +10 dB, and WIDTH sets the new band's Q. The tone needs the
  Shizuku engine and stops when you leave the app. **CURVES** moves onto the
  graph beside it.
- **Android:** double-tap a band on the graph to return it to 0 dB.
- **Android:** a Quick Settings tile turns EQ on and off. In Playback capture
  mode, or when Shizuku needs attention, it opens the app instead.

### Changed

- **Android:** the release APK is built with R8, which shrinks it from about
  35 MB to 12 MB.
- **Android:** automatic update checks are off until you turn them on in
  Settings → Updates. If you already turned them on, they stay on.
- **Android:** the app includes the licences of libsndfile and libsamplerate,
  and Settings links to them.

### Fixed

- **Android:** after you picked another band on the graph, the band's knobs
  could keep editing the band picked before, so they seemed not to move.
- **Android:** with no band selected, dragging where the band knobs sit no
  longer changes band 1.
- **Android:** turning EQ off from the app or the notification no longer
  leaves a "Starting EQ…" notification behind.

## 1.2.3 — 2026-12-11

### Added

- **Android:** APKs installed from GitHub can check for new releases. Settings has
  an **Updates** section, and the check runs at most once a day when the app
  opens. It only opens the release page; you install the APK yourself. App store
  and F-Droid installs leave updates to the store. Turn automatic checks off in
  Settings.

### Changed

- **Linux:** buttons, menus, list rows, switches, checkboxes and sliders in the
  editor respond when you point at or press them. Rows in drop-down lists and
  the profile list now visibly highlight.
- **Linux:** the update, restart and other confirmation dialogs match the
  editor's style instead of the default grey.
- **Linux:** the A/B menu uses the same layout and type as the other menus,
  with roomier profile rows.

### Fixed

- Saving a profile with a frequency that has exactly three decimals (such as
  31.623 Hz) no longer turns it into 31,623 Hz when the profile loads again.
- **Linux:** signing out, signing in or changing the sync server waits for a
  sync already in progress. A sync that finished afterwards could restore the
  previous account.
- **Linux:** a profile edit saved while sync was downloading changes is no
  longer overwritten or deleted by the incoming version. Both versions are
  kept, as with other conflicts.
- **Sync:** a profile the server refuses, for example one with a file over
  24 MiB or text over 256 KiB, no longer stops every other profile from
  syncing. It is skipped and named in the sync status.
- **Sync:** after more than 90 days offline, edits to a profile deleted on
  another device are uploaded again instead of failing silently on every sync.
  A sync that cannot settle now reports an error instead of claiming success.
- **Sync:** deleting the same profile on two devices no longer sends a second
  delete.
- **Linux:** changing a profile's target bass or treble starts a sync, like
  other profile edits.
- **Linux:** the arrow beside TONE GEN turns red with the button while the
  tone plays, and no longer shows a white block while its menu is open.
- **Linux:** the SYNC, VOICE and PLUGINS menus open toward the window, so they
  are no longer cut off when the window is at the edge of the screen.
- **Sync server:** cleanup no longer removes a stored file that a device was
  just told it could reuse.
- **Android:** if the Shizuku engine stops on an audio error, other apps' sound
  comes back right away instead of staying silent until EQ is turned off and on.
  A lost audio output now also stops the engine and reports the error, instead
  of silently dropping the sound.
- **Android:** the Shizuku engine no longer pauses while music plays when a
  player starts just as EQ turns on, or on phones that don't report whether a
  player is playing.
- **Android:** in playback-capture mode, a player that starts right as capture
  pauses no longer leaves the EQ off until the next track change.
- **Android:** profiles that need more than two input channels, such as 7.1
  HeSuVi impulse responses, now show an error instead of appearing to load while
  the previous profile keeps playing.
- **Android:** only the impulse responses a profile uses are sent to the engine,
  so leftover files in its folder no longer stop it from loading.
- **Android:** playback-capture mode also pauses about 10 seconds after nothing
  is playing and resumes when an app starts, so the phone can sleep. When it
  resumes, about a second of unprocessed audio plays before the EQ takes over.
- **Linux:** when PipeWire switches an output to a lower rate, such as 44.1 kHz
  music or a 16 kHz Bluetooth call, bands, tilt and GraphicEQ points above what
  that rate can play are left out, as on macOS. Before, the profile failed to
  build and the output stayed silent. If a profile still cannot be built for the
  new rate, audio now plays without EQ instead of going silent.
- **Linux:** an output's left and right channels can no longer swap after the
  audio buffer overflows.
- **Linux:** a sharp volume drop can no longer cause a very loud burst for a
  moment.
- Impulse responses whose rate differs from the output's now play at the same
  level as at their own rate. Resampling made them louder when the output rate
  was higher (about 13 dB from 44.1 kHz to 192 kHz) and quieter when lower.
  Loudness matching already evened out the overall level, so most profiles sound
  the same; the curve and level readouts move, and left and right impulse
  responses recorded at different rates are now balanced.
- Impulse responses a profile no longer uses are no longer synced.
  After many replacements, **Android** could refuse the profile with "too many
  impulse response assets"; it recovers the next time that profile is edited
  and synced.
- Profiles with thousands of `Preamp:` lines, or a very wide `BW Oct` band just
  below the top of the range, no longer break the graph or fail to play.

## 1.2.2 — 2026-12-10

### Changed

- **macOS:** the selected band's controls sit in a horizontal strip like the
  Linux editor's, with filter type, channel, enable and remove in one row. At
  narrow widths the band chips scroll, and the selected band scrolls into view.
- Updated dependencies.

### Fixed

- **macOS:** sync checks for changes every 45 minutes, like Linux and Android,
  and backs off after errors. It was checking every minute.
- **Android:** with Shizuku, the engine pauses about 10 seconds after nothing
  is playing and resumes when an app starts playing. It used to keep recording
  and playing silence, which stopped the phone from sleeping and drained the
  battery (Android 0.1.9).

## 1.2.1 — 2026-12-10

### Added

- **Linux:** a stable `massiveeq` AUR package that follows releases. Its
  editor checks GitHub releases for updates. `massiveeq-git` still follows
  `main`, and now only changes on the AUR when its packaging does.

### Changed

- Updated dependencies.

### Fixed

- **Android:** numbers show with a decimal point on every phone language, and
  typed values accept a comma. Editing Q on a phone set to a comma language
  turned 1,41 into 141. Reported by sedna.wav.
- Typed knob values on desktop accept a decimal comma too.
- **Linux:** the package lists every library it links, and setup notes only
  show on first install.

## 1.2.0 — 2026-12-10

A security and reliability release. Thanks to everyone who reviewed the code
and reported issues.

### Changed

- Profile import and export, impulse responses and the background service
  check their input more carefully and run with tighter limits.
- Sync enforces storage limits more reliably and handles sign-in and sessions
  more safely.
- **macOS:** sync sign-in is stored in the Keychain. The update check finds
  both desktop and macOS-only releases and offers the newest.
- **Android:** impulse responses are decoded inside the app, app data is left
  out of backups and device transfers, and Settings explains the optional
  `DUMP` permission.

### Fixed

- Custom GTK themes draw the window buttons again; macOS-style themes left an
  empty gap before the logo. Reported by sedna.wav.

## 1.1.0 — 2026-12-10

### Added

- **Android:** playback capture mode (experimental) works without Shizuku.
- **Android:** dragging a band shows its frequency, gain and Q.
- Target BASS and TREBLE controls to shelve the loaded target to taste.
- Option to always show the window buttons. Requested by sedna.wav.
- Window buttons follow KDE Plasma's titlebar layout.

### Changed

- The selected band is edited in one plugin-style strip, on desktop and mic EQ.
- Knobs are a plain cap with a coloured dot on Linux, Android and macOS.
- **macOS:** the menu bar icon is the pixel M.
- **Android:** the editor fits more bands; text editing moved to Settings.
- The Input view uses a mid grey background.

### Fixed

- The editor fits small screens and tiled windows down to about 600×420.
- USB DACs are no longer listed twice after reconnecting.
- Bluetooth call mode is labelled instead of showing as a second device.
- Long output names no longer squeeze the layout.
- Input view number fields are readable on every desktop. Reported by sedna.wav.

## 1.0.0 — 2026-11-29

First stable release. Profiles and settings from 1.0 keep loading in later
versions.

### Added

- Microphone EQ with noise reduction, gate and compressor.
- Headphone measurements and targets behind the EQ, with Fit bass to target.
- Tone generator for tuning treble by ear.
- Impulse responses, including true stereo and 7.1 virtual surround.
- Per-output volume and protection against sudden volume jumps.
- Tray quick controls, a Noctalia widget and `massiveeqctl`.
- The editor follows the output that's playing.

### Changed

- New look: black instrument display, dotted grid, coloured knobs.
- Bands are edited on the graph, with a floating panel and keyboard control.
- Filters match Equalizer APO, so presets sound the same.
- Tilt is a true slope around 1 kHz.
- Music plays at its own sample rate when PipeWire allows it.

### Fixed

- A safety limiter protects normal playback, not just the test tone.
- After an update, the service and tray restart on the new version.
- AUR helpers now see updates.
- Knob drags no longer move the window or glitch.

## 0.3.0-beta.2 — 2026-07-15

- Create, select and adjust bands directly on the graph.

## 0.3.0-beta.1 — 2026-07-15

First public beta: system-wide PipeWire EQ with parametric, per-ear, GraphicEQ,
Equalizer APO and convolution profiles, per-device assignments and
level-matched A/B comparisons.
