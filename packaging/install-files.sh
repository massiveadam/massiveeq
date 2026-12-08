#!/bin/sh
# Installs the built desktop binaries and data files into a staging root.
# Used by the OBS RPM spec and Debian rules; keep in step with PKGBUILD's
# package().
#   packaging/install-files.sh DESTDIR DOCDIR LICENSEDIR
set -eu
dest=$1
docdir=${2:-/usr/share/doc/massiveeq}
licensedir=${3:-/usr/share/licenses/massiveeq}

for bin in massiveeq massiveeqd massiveeq-tray massiveeqctl; do
  install -Dm755 "target/release/$bin" "$dest/usr/bin/$bin"
done
install -Dm755 packaging/massiveeq-input "$dest/usr/bin/massiveeq-input"
for unit in massiveeq.service massiveeq-tray.service massiveeq-input.service; do
  install -Dm644 "packaging/$unit" "$dest/usr/lib/systemd/user/$unit"
done
install -Dm644 packaging/org.massiveeq.Service1.service "$dest/usr/share/dbus-1/services/org.massiveeq.Service1.service"
install -Dm644 packaging/org.massiveeq.MassiveEQ.desktop "$dest/usr/share/applications/org.massiveeq.MassiveEQ.desktop"
install -Dm644 packaging/org.massiveeq.MassiveEQ.metainfo.xml "$dest/usr/share/metainfo/org.massiveeq.MassiveEQ.metainfo.xml"
install -Dm644 packaging/org.massiveeq.MassiveEQ.svg "$dest/usr/share/icons/hicolor/scalable/apps/org.massiveeq.MassiveEQ.svg"
install -Dm644 packaging/input/input.json "$dest/usr/share/massiveeq/input/input.json"
install -Dm644 packaging/waybar/tray.jsonc "$dest/usr/share/massiveeq/waybar/tray.jsonc"
for theme in noctalia-v4 noctalia-v5; do
  install -dm755 "$dest/usr/share/massiveeq/$theme/massiveeq"
  cp -R "packaging/$theme/massiveeq/." "$dest/usr/share/massiveeq/$theme/massiveeq/"
done
for doc in microphone-plugins.md personal-eq.md waybar-omarchy.md; do
  install -Dm644 "docs/$doc" "$dest$docdir/$doc"
done
install -Dm644 LICENSE "$dest$licensedir/LICENSE"
