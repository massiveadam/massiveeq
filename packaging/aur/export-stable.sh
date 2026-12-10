#!/usr/bin/env bash
# Render the stable `massiveeq` AUR package for the newest release tag in this
# checkout's history.
#
# The tag must be reachable from HEAD, so only releases merged into the
# checked-out branch are published. The GitHub tarball's checksum goes into
# the PKGBUILD only after its contents match `git archive` of the same tag.

set -euo pipefail

if [[ $# -ne 1 ]]; then
  printf 'usage: %s DESTINATION\n' "${0##*/}" >&2
  exit 2
fi

repo_root=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
destination=$1
template="$repo_root/packaging/aur/massiveeq/PKGBUILD"

if [[ ! -d "$destination" ]]; then
  printf 'destination does not exist: %s\n' "$destination" >&2
  exit 2
fi

tag=$(git -C "$repo_root" describe --tags --abbrev=0 --match 'v[0-9]*' HEAD)
version=${tag#v}
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  printf 'latest release tag is not vX.Y.Z: %s\n' "$tag" >&2
  exit 1
fi

# Releases before the editor learned the release update channel would offer
# to install massiveeq-git from a massiveeq install.
if ! git -C "$repo_root" show "$tag:crates/massiveeq/build.rs" | grep -q MASSIVEEQ_UPDATE_CHANNEL; then
  printf '%s predates the stable package; nothing to publish.\n' "$tag" >&2
  exit 3
fi

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT

url="https://github.com/massiveadam/massiveeq/archive/refs/tags/$tag.tar.gz"
curl --fail --silent --show-error --location --proto '=https' --retry 3 \
  --output "$scratch/source.tar.gz" "$url"

mkdir "$scratch/github" "$scratch/git"
tar -xzf "$scratch/source.tar.gz" -C "$scratch/github"
git -C "$repo_root" archive --format=tar --prefix="massiveeq-$version/" "$tag" |
  tar -x -C "$scratch/git"
if ! diff -r "$scratch/github" "$scratch/git" > "$scratch/diff"; then
  head -n 20 "$scratch/diff" >&2
  printf 'GitHub tarball for %s does not match the tag in this checkout.\n' "$tag" >&2
  exit 1
fi

sha256=$(sha256sum "$scratch/source.tar.gz" | cut -d' ' -f1)
committed=$(sed -n 's/^pkgver=//p' "$template")
pkgrel=1
if [[ "$committed" == "$version" ]]; then
  pkgrel=$(sed -n 's/^pkgrel=//p' "$template")
fi

sed -e "s/^pkgver=.*/pkgver=$version/" \
  -e "s/^pkgrel=.*/pkgrel=$pkgrel/" \
  -e "s/^sha256sums=.*/sha256sums=('$sha256')/" \
  "$template" > "$destination/PKGBUILD"
cp "$repo_root/massiveeq.install" "$destination/massiveeq.install"

(
  cd "$destination"
  makepkg --printsrcinfo > .SRCINFO
)
