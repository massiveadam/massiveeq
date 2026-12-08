#!/usr/bin/env bash
# Builds and installs the OBS packages inside a clean distro container, the
# way OBS will, then checks the installed files. Run inside the container
# with the scripts/obs-source.sh output mounted at /obs. The built package
# is copied to /obs/dist for publishing.
#   scripts/obs-test-build.sh rpm|deb
set -euxo pipefail
kind=$1
cd /obs
version=$(cat VERSION)

case "$kind" in
rpm)
  if command -v zypper >/dev/null; then
    zypper -n --gpg-auto-import-keys in rpm-build
    # shellcheck disable=SC2046
    zypper -n in $(rpmspec -q --buildrequires massiveeq.spec | sed 's/ //g')
  else
    dnf -y install rpm-build 'dnf-command(builddep)'
    dnf -y builddep massiveeq.spec
  fi
  rpmbuild -bb --define "_sourcedir /obs" --define "_topdir /tmp/rpm" massiveeq.spec
  rpm_file=$(ls /tmp/rpm/RPMS/*/massiveeq-*.rpm)
  mkdir -p /obs/dist && cp "$rpm_file" /obs/dist/
  if command -v zypper >/dev/null; then
    zypper -n --no-gpg-checks in "$rpm_file"
  else
    dnf -y install "$rpm_file"
  fi
  ;;
deb)
  export DEBIAN_FRONTEND=noninteractive
  apt-get update
  apt-get install -y --no-install-recommends dpkg-dev devscripts equivs xz-utils
  mkdir -p /tmp/deb && cd /tmp/deb
  tar -xJf "/obs/massiveeq-$version.tar.xz"
  cd "massiveeq-$version"
  tar -xJf /obs/debian.tar.xz
  mk-build-deps --install --remove --tool 'apt-get -y --no-install-recommends' debian/control
  dpkg-buildpackage -b -us -uc
  deb_file="/tmp/deb/massiveeq_${version}-1_$(dpkg --print-architecture).deb"
  apt-get install -y "$deb_file"
  mkdir -p /obs/dist && cp "$deb_file" /obs/dist/
  ;;
*) echo "unknown kind $kind" >&2; exit 2 ;;
esac

# The installed package carries every file the AUR package does.
for path in /usr/bin/massiveeq /usr/bin/massiveeqd /usr/bin/massiveeq-tray /usr/bin/massiveeqctl \
  /usr/bin/massiveeq-input /usr/lib/systemd/user/massiveeq.service \
  /usr/share/dbus-1/services/org.massiveeq.Service1.service \
  /usr/share/applications/org.massiveeq.MassiveEQ.desktop \
  /usr/share/metainfo/org.massiveeq.MassiveEQ.metainfo.xml \
  /usr/share/icons/hicolor/scalable/apps/org.massiveeq.MassiveEQ.svg \
  /usr/share/massiveeq/input/input.json; do
  test -e "$path"
done
massiveeqctl status >/dev/null
echo "Package $kind $version installed and checked."
