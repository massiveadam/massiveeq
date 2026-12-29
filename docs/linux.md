# Linux desktop reference

## Build from source

Use the [AUR package](https://massiveeq.org/guide.html#linux) for a packaged
installation on Arch Linux x86-64. The [compatibility table and dependency
commands](https://massiveeq.org/guide.html#linux-compatibility) cover source
builds on other distributions.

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

The `massiveeq` AUR package follows releases. The rolling `massiveeq-git`
package builds the latest `main` whenever it is rebuilt; AUR helpers rebuild it
with `--devel`. Maintainer automation for safely synchronizing packaging changes
is documented in [`packaging/aur/README.md`](../packaging/aur/README.md).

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

The [Linux compatibility workflow](https://github.com/massiveadam/massiveeq/actions/workflows/distro-compat.yml)
checks each distribution in a container. It runs the Rust and microphone
tests, starts a private PipeWire and WirePlumber session, assigns a profile to
a virtual output, and opens the GTK editor on a 24-bit Xvfb display.
To add a distribution or change its published status, edit
[`site/distros.json`](../site/distros.json). Run the workflow with the distro
ID to verify one target, or leave it empty to run the full matrix.

GNOME, KDE Plasma, surround and professional multichannel interfaces, and ARM
systems have not been tested by hand yet. They are expected to work wherever
PipeWire does; please [open an issue](https://github.com/massiveadam/massiveeq/issues)
with what you find. MassiveEQ never intercepts an output that has no profile
assigned, so the original device is always one click away.

Profiles live in `~/.local/share/massiveeq/profiles/`; assignments and manual
trims live in `~/.config/massiveeq/state.json`; microphone profiles live in
`~/.config/massiveeq/input.json`. From 1.0 on, later versions keep reading
these files, migrating them where needed.

## Update behavior and recovery

For a manual AUR checkout, run `git pull` in the `massiveeq` (or
`massiveeq-git`) directory and then run `makepkg -si` again. Profiles, assignments, comparison banks, and
active routing are stored outside the package and are retained across updates.

The editor checks for a newer release (`massiveeq`) or upstream revision
(`massiveeq-git`) shortly after launch and every six hours. When one is available, an **UPDATE** button appears in the header.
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

## Desktop integration

The tray companion shows the active profile for each output, switches or
unassigns profiles, controls the per-output Filters switch and master engine,
and opens the full editor. It is a separate process, so stopping it never
changes audio routing.

### Keyboard shortcuts for profiles

Bind these commands to keys in your desktop's shortcut settings. `default` is
the output you are listening to, and a profile can be given by name.

```sh
massiveeqctl assign default "Warm"
massiveeqctl unassign default
```

`massiveeqctl status` lists the keys of other outputs and every profile's id,
which you need if two profiles share a name.

### Waybar and Omarchy quick controls

Enable the packaged companion once with
`systemctl --user enable --now massiveeq-tray.service`. It appears in Waybar's
standard tray, including Omarchy's tray drawer. Click the icon to switch
profiles, toggle Filters or the engine, and open the editor for settings.
No custom module or menu script is needed. The
[Waybar and Omarchy guide](waybar-omarchy.md) covers tray setup, keeping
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
[`Noctalia widget guide`](noctalia-widget.md), with concise adapter notes
in the [`Noctalia 5 README`](../packaging/noctalia-v5/massiveeq/README.md) and
[`Noctalia 4 README`](../packaging/noctalia-v4/massiveeq/README.md). See the
[`screenshot gallery`](screenshots.md) for the widget and full editor.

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
