# Contributing

Thanks for looking. MassiveEQ is a one-person passion project built with AI
coding tools (see [How it's built and checked](README.md#how-its-built-and-checked)).
Bug reports, questions and pull requests are all welcome, including "this is
done the wrong way" feedback.

## Reporting a bug

Open an [issue](https://github.com/massiveadam/massiveeq/issues/new/choose).
The form asks for your platform, version, system and output device. Please
report security problems privately instead; see [SECURITY.md](SECURITY.md).

## How the code fits together

| Path | What it is |
| --- | --- |
| `crates/massiveeq-dsp` | The filter engine: biquads, convolution, limiter. Shared by every app. |
| `crates/massiveeq-core` | Profiles, the Equalizer APO text format, measurements, device naming. |
| `crates/massiveeqd` | Linux audio service: runs the EQ as a PipeWire filter node and talks D-Bus. |
| `crates/massiveeq` | Linux editor (GTK4 and libadwaita). |
| `crates/massiveeq-tray`, `crates/massiveeqctl` | Linux tray and command-line control. |
| `crates/massiveeq-sync` | Optional profile sync client. |
| `crates/massiveeq-android` | JNI bridge used by the Android app in `android/` (Kotlin, Compose). |
| `crates/massiveeq-macos` | C bridge used by the Mac app in `macos/` (SwiftUI). |
| `sync-server/` | The sync server, a Cloudflare Worker. |
| `packaging/` | systemd units, desktop files, AUR helpers, Noctalia widget. |
| `site/` | massiveeq.org. |

## Building and testing

**Linux** (Arch package names; other distros are in [docs/linux.md](docs/linux.md)):

```sh
sudo pacman -S --needed base-devel git clang rust gtk4 libadwaita inter-font \
  pipewire libpipewire wireplumber libsndfile libsamplerate curl
cargo build --workspace --release --locked
cargo test --workspace --release --locked
```

Before opening a pull request, run what CI runs:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --release --locked
```

**Android:** see [docs/android.md](docs/android.md#building).
**macOS:** `macos/build.sh`; see [docs/macos.md](docs/macos.md).
**Sync server:** `cd sync-server && npm ci && npm test`.
**AUR package:** `scripts/check-pkgbuild.sh` builds it in a clean container
and runs namcap.

## Pull requests

- Keep each one to one change, and say why in plain words.
- `main` is protected: a pull request needs the Linux build/test and the
  dependency audit to pass before it merges.
  The audit only blocks pull requests that change `Cargo.lock`; a daily run
  checks `main` for new advisories.
- Add a line to `CHANGELOG.md` under `Unreleased` for anything a user would
  notice. Prefix platform-only changes with **Android:**, **macOS:** or
  **Linux:**.
- If you used AI tools, that's fine; say so in the PR. You're responsible for
  understanding and testing what you submit.

## The `.agents/` folder

It holds instructions and end-to-end test scripts for the AI coding agents I
work with. See [.agents/README.md](.agents/README.md).
