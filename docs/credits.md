# MassiveEQ and other projects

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
syncs your own profiles between your devices (see [docs/sync.md](sync.md));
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
- The [personal EQ guide](personal-eq.md) follows the order Golden Sound
  demonstrates in [Headphones.com's EQ tutorial](https://www.youtube.com/watch?v=zZjmd0we3hE):
  bass from the measurement, treble by ear, then tilt and taste.
- Filter design follows [Equalizer APO](https://sourceforge.net/projects/equalizerapo/)
  so existing presets sound the same, and its profile text format is supported
  for compatibility.
- Imports read the text exported by [AutoEQ](https://github.com/jaakkopasanen/AutoEq),
  Squiglink, and [Room EQ Wizard](https://www.roomeqwizard.com/); multichannel
  impulse responses use [HeSuVi](https://sourceforge.net/projects/hesuvi/)'s
  channel order.

Thanks to the people who test MassiveEQ and report what they find:

- sedna.wav, for testing across desktops and many careful bug reports.

GraphWorks, GraphWorks EQ, and other product names are trademarks of their
respective owners and are mentioned only to describe compatibility and
credit.
