# MassiveEQ

MassiveEQ is a free, open-source system-wide equalizer. On Linux, it uses
PipeWire for playback and microphone EQ. The Android preview uses Shizuku for
playback EQ and shares the desktop filter engine and profile format.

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
yay -S massiveeq-git
```

Open **MassiveEQ** from your application menu. For manual installation and
updates, see the [Linux setup guide](https://massiveeq.org/guide.html#linux).
For source builds and compatibility details, see the [Linux reference](docs/linux.md).

Package repositories for Fedora, openSUSE, Debian and Ubuntu are coming soon.
[Cloudsmith](https://cloudsmith.com) hosts them for free through its
open-source program.

[![OSS hosting by Cloudsmith](https://img.shields.io/badge/OSS%20hosting%20by-cloudsmith-blue?logo=cloudsmith&style=flat-square)](https://cloudsmith.com)

### macOS preview

The native playback EQ and editor run on Apple Silicon with macOS 14.2 or later.
See the [download and first-launch instructions](docs/macos.md#install-the-preview).

### Android preview

The preview requires Android 13 or later and [Shizuku](https://shizuku.rikka.app/).
[Download the signed APK](https://github.com/massiveadam/massiveeq/releases/tag/android-v0.1.4)
or follow the [Android setup guide](docs/android.md).

## What you can do

- Assign different EQ profiles to headphones and speakers, and edit filters on
  the response graph.
- Import Equalizer APO presets and your own measurements or targets. Linux and
  Mac also support convolution filters.
- On Linux and Mac, tune by ear with a test tone and compare profiles at matched
  levels. Linux also has microphone EQ and noise controls.
- Use optional [profile sync](docs/sync.md) to share profiles between devices.

## Thanks

Thanks to sedna.wav for testing MassiveEQ across desktops and reporting the
bugs they found. More credits are in [MassiveEQ and other projects](docs/credits.md).

## Documentation

- [Tune headphones in four steps](docs/personal-eq.md)
- [Desktop editor and supported profile formats](docs/desktop-editor.md)
- [Build on Linux, configure desktop integrations, and troubleshoot](docs/linux.md)
- [MassiveEQ and other projects](docs/credits.md)
- [Release process for maintainers](docs/releasing.md)
