#!/usr/bin/env bash
# Build the AUR package from scratch and lint it.
#
# Runs makepkg in a fresh archlinux:base-devel container, so only the
# dependencies the PKGBUILD declares get installed. A missing dependency fails
# the build here instead of on someone else's machine. Then namcap checks the
# PKGBUILD and the built package.
#
# Usage: scripts/check-pkgbuild.sh [commit]   (default: HEAD, must be committed)
# Needs podman or docker. Nothing is installed on the host.
set -euo pipefail

repo=$(git -C "$(dirname "$0")/.." rev-parse --show-toplevel)
commit=$(git -C "$repo" rev-parse "${1:-HEAD}")
engine=$(command -v podman || command -v docker)

"$engine" run --rm -v "$repo:/src:ro" -e COMMIT="$commit" \
  docker.io/archlinux/archlinux:base-devel bash -euo pipefail -c '
    pacman -Syu --noconfirm --needed namcap >/dev/null
    useradd -m builder
    echo "builder ALL=(ALL) NOPASSWD: /usr/bin/pacman" > /etc/sudoers.d/builder
    install -d -o builder /build
    cp /src/PKGBUILD /src/massiveeq.install /build/
    # Build the given commit of this checkout instead of GitHub main.
    sed -i "s|git+https://github.com/massiveadam/massiveeq.git|git+file:///src#commit=$COMMIT|" /build/PKGBUILD
    chown builder /build/*
    cd /build
    # /src belongs to another user; let git read it. (git itself comes from makedepends.)
    printf "[safe]\n\tdirectory = *\n" > /home/builder/.gitconfig
    echo "== makepkg (installs only declared dependencies, runs check())"
    runuser -u builder -- makepkg --syncdeps --noconfirm --cleanbuild
    echo "== namcap PKGBUILD"
    namcap PKGBUILD
    echo "== namcap package"
    namcap -i massiveeq-git-*.pkg.tar.zst
    echo "== OK: built $(ls massiveeq-git-*.pkg.tar.zst)"
  '
