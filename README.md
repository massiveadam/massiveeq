# MassiveEQ

A system-wide EQ for Linux, macOS and Android, with an editor that's nice to use.

## About this project

MassiveEQ is a passion project first. I'm a designer, not an audio engineer. I
wanted one EQ that ran on all my computers and my phone, with an editor I
actually enjoyed using, so I built my own.

The main thing I wanted was to EQ live against my own measurements. I measure
my in-ears with a DIY rig and tune them toward my own DIY target, hearing each
change as I make it, and I couldn't find an app that let me do that
system-wide on every device I use. I use MassiveEQ every day across my own
devices, and I'm sharing it in case it's useful to you too.

It's built with AI coding tools alongside me. I design it, decide what it does
and test it on my own gear; AI agents write much of the code. Changes go
through tests and CI, and the EQ filters are checked against reference math,
but it hasn't had the review a team-maintained project would. Expect rough
edges, and please [report what you find](https://github.com/massiveadam/massiveeq/issues).

### Where I need help

Audio and tinkering are my hobbies, but how audio works inside Linux and
Android is still new to me. AI tools make it easy to build something that looks
finished before I fully understand it, so I test every change on my own
devices, measure the EQ where I can, and keep learning how each part works.
I'd still love more experienced eyes on it. If you know PipeWire or Android
audio, reviewing the code or pointing out something done the wrong way helps
a lot.
[Open an issue](https://github.com/massiveadam/massiveeq/issues) or see
[CONTRIBUTING.md](CONTRIBUTING.md).

Free and open source (MIT). No account needed, no ads.

[Website](https://massiveeq.org/) ·
[Setup and listening guide](https://massiveeq.org/guide.html) ·
[Screenshots](docs/screenshots.md) ·
[Changelog](CHANGELOG.md)

![MassiveEQ on Linux showing measurement and target curves, with the selected EQ band's controls beside it](docs/screenshots/editor-overview.png)

## Install

### Linux

The packaged desktop build currently targets fully updated Arch Linux on
x86-64. See [Linux compatibility](https://massiveeq.org/guide.html#linux-compatibility)
for source builds on other distributions.

```sh
yay -S massiveeq
```

`massiveeq` follows releases. To follow every change on `main`, install
`massiveeq-git` instead.

Open **MassiveEQ** from your application menu. For manual installation and
updates, see the [Linux setup guide](https://massiveeq.org/guide.html#linux).
For source builds and compatibility details, see the [Linux reference](docs/linux.md).

Package repositories for Fedora, openSUSE, Debian and Ubuntu are coming soon.
[Cloudsmith](https://cloudsmith.com) hosts them for free through its
open-source program.

[![OSS hosting by Cloudsmith](https://img.shields.io/badge/OSS%20hosting%20by-cloudsmith-blue?logo=cloudsmith&style=flat-square)](https://cloudsmith.com)

### macOS alpha

The native playback EQ and editor run on Apple Silicon with macOS 14.2 or later.
See the [download and first-launch instructions](docs/macos.md#install-the-preview).

### Android preview

The preview requires Android 13 or later and [Shizuku](https://shizuku.rikka.app/).
[Download the signed APK](https://github.com/massiveadam/massiveeq/releases/tag/android-v0.3.0),
[get it from F-Droid](https://f-droid.org/packages/io.github.massiveadam.massiveeq/),
or follow the [Android setup guide](docs/android.md).

## What you can do

- Assign different EQ profiles to headphones and speakers, and edit filters on
  the response graph.
- Import Equalizer APO presets and your own measurements or targets. Linux and
  Mac also support convolution filters.
- On Linux and Mac, tune by ear with a test tone and compare profiles at matched
  levels. Linux also has microphone EQ and noise controls.
- Use optional [profile sync](docs/sync.md) to share profiles between devices.

## How it's built and checked

Because MassiveEQ is AI-assisted, I try to make sure nothing gets in on trust.
In practice:

- **Every change goes through a pull request.** CI builds it on Arch Linux and
  runs formatting, Clippy with warnings treated as errors, and the full test
  suite before it can merge. Android changes also build the APK.
- **The EQ math is tested.** The filter engine has its own unit tests, and
  presets play the same as in Equalizer APO. Run digitally on Linux, a
  seven-filter test profile matches the reference math within 0.00001 dB.
  On Android it was measured through a real phone and earphones, within
  0.12 dB ([how it was tested](docs/android-eq-verification.md)).
- **Output is protected.** The preamp is set automatically to leave headroom,
  a −1 dBFS limiter guards playback, and sudden volume jumps can be blocked.
- **Releases are built in public.** Release builds run on GitHub Actions from
  tagged commits. Android APKs are built twice in different folders and
  compared byte for byte before signing, so F-Droid can reproduce them. The
  Arch package is built in a clean container and checked with namcap
  (`scripts/check-pkgbuild.sh`).
- **It runs on real hardware.** I use it daily on Linux, a Pixel and a Mac, a
  weekly CI job builds and checks it on other Linux distributions, and
  sedna.wav tests it across desktops.
- **Dependencies are watched.** CI checks the Rust crates and the sync
  server's packages against known-vulnerability databases, and Dependabot
  opens updates weekly.
- **Your data stays yours.** No account is needed. [Sync](docs/sync.md) is
  optional and only stores profiles; sign-in codes and tokens are stored
  hashed, and the server is open source, so you can host your own.

What it doesn't have yet: an outside security review, Apple notarization for
the Mac app, or Linux packages beyond Arch. Unsafe Rust is limited to talking
to C libraries (PipeWire, libsndfile, libsamplerate), the Android and Mac app
bridges, and handing new filters to the real-time audio thread.

To report a security problem privately, see [SECURITY.md](SECURITY.md).

## Support

MassiveEQ is free, and nothing is locked behind a donation. If you use it and
want to chip in, you can [donate on Liberapay](https://liberapay.com/massiveadam).
Donations go toward hosting the site and the sync server, and continued
development.

## Thanks

Thanks to sedna.wav for testing MassiveEQ across desktops and reporting the
bugs they found.

## Documentation

- [Contributing: how the code fits together, building and testing](CONTRIBUTING.md)
- [Desktop editor and supported profile formats](docs/desktop-editor.md)
- [Build on Linux, configure desktop integrations, and troubleshoot](docs/linux.md)
- [Release process for maintainers](docs/releasing.md)
