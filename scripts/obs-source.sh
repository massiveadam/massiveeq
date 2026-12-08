#!/usr/bin/env bash
# Builds the Open Build Service sources for the checked-out commit:
#   massiveeq-VERSION.tar.xz  source with vendored crates, builds offline
#   massiveeq.spec            Fedora and openSUSE
#   massiveeq.dsc, debian.tar.xz   Debian and Ubuntu (OBS debtransform)
# Usage: scripts/obs-source.sh OUTDIR
# VERSION follows the AUR: 1.0.0 on a tag, 1.0.0+git115.g99173a3 after it.
set -euo pipefail
out=$(realpath -m "${1:?usage: obs-source.sh OUTDIR}")
root=$(git rev-parse --show-toplevel)
cd "$root"

described=$(git describe --long --tags --match 'v[0-9]*' HEAD)   # v1.0.0-115-g99173a3
base=${described%-*-g*}; base=${base#v}
count=${described%-g*}; count=${count##*-}
hash=${described##*-g}
if [ "$count" = 0 ]; then version=$base; else version="$base+git$count.g$hash"; fi
commit=$(git rev-parse HEAD)

mkdir -p "$out"
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
src="massiveeq-$version"
git archive --format=tar --prefix="$src/" HEAD | tar -x -C "$work"
(
  cd "$work/$src"
  mkdir -p .cargo
  cargo vendor --locked --versioned-dirs vendor >> .cargo/config.toml
)
tar -C "$work" --sort=name --owner=0 --group=0 --numeric-owner \
  --mtime="@$(git show -s --format=%ct HEAD)" -cJf "$out/$src.tar.xz" "$src"

sed "s/@VERSION@/$version/" packaging/obs/massiveeq.spec > "$out/massiveeq.spec"
printf '* %s massiveadam <massiveadam@users.noreply.github.com> - %s-0\n- Build of %s.\n' \
  "$(LC_ALL=C date -u -d "@$(git show -s --format=%ct HEAD)" '+%a %b %d %Y')" "$version" "$commit" \
  >> "$out/massiveeq.spec"

cp -R packaging/obs/debian "$work/debian"
cat > "$work/debian/changelog" <<CHANGELOG
massiveeq ($version-1) unstable; urgency=medium

  * Build of $commit.

 -- massiveadam <massiveadam@users.noreply.github.com>  $(date -R -d "@$(git show -s --format=%ct HEAD)")
CHANGELOG
tar -C "$work" --sort=name --owner=0 --group=0 --numeric-owner -cJf "$out/debian.tar.xz" debian

build_depends=$(python3 - packaging/obs/debian/control <<'PY'
import re, sys
text = open(sys.argv[1]).read().split("\n\n")[0]
m = re.search(r"^Build-Depends:(.*?)(?=^\S)", text + "\nX", re.S | re.M)
print(" ".join(m.group(1).split()))
PY
)
cat > "$out/massiveeq.dsc" <<DSC
Format: 1.0
Source: massiveeq
Binary: massiveeq
Architecture: amd64 arm64
Version: $version-1
Maintainer: massiveadam <massiveadam@users.noreply.github.com>
Homepage: https://massiveeq.org
Standards-Version: 4.7.0
Build-Depends: $build_depends
DEBTRANSFORM-TAR: $src.tar.xz
DEBTRANSFORM-FILES-TAR: debian.tar.xz
DSC

printf '%s\n' "$version" > "$out/VERSION"
ls -la "$out"
