#!/usr/bin/env bash

set -euo pipefail

mode=dry-run
case "${1:-}" in
  --check)
    mode=check
    ;;
  --dry-run|'')
    mode=dry-run
    ;;
  --publish)
    mode=publish
    ;;
  *)
    printf 'usage: %s [--check|--dry-run|--publish]\n' "${0##*/}" >&2
    exit 2
    ;;
esac

# massiveeq-git (default) follows main; massiveeq is the stable release.
package=${AUR_PACKAGE:-massiveeq-git}
case "$package" in
  massiveeq-git) exporter=export.sh ;;
  massiveeq) exporter=export-stable.sh ;;
  *)
    printf 'unknown AUR package: %s\n' "$package" >&2
    exit 2
    ;;
esac

repo_root=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
fetch_url=${AUR_FETCH_URL:-https://aur.archlinux.org/$package.git}
push_url=${AUR_PUSH_URL:-ssh://aur@aur.archlinux.org/$package.git}
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT

git clone --quiet "$fetch_url" "$scratch/aur" 2>/dev/null
mkdir "$scratch/export"
status=0
"$repo_root/packaging/aur/$exporter" "$scratch/export" || status=$?
if [[ "$status" -eq 3 ]]; then
  exit 0
elif [[ "$status" -ne 0 ]]; then
  exit "$status"
fi

srcinfo_version() {
  [[ -f "$1/.SRCINFO" ]] || return 0
  local pkgver pkgrel
  pkgver=$(sed -n 's/^[[:space:]]*pkgver = //p' "$1/.SRCINFO" | head -n 1)
  pkgrel=$(sed -n 's/^[[:space:]]*pkgrel = //p' "$1/.SRCINFO" | head -n 1)
  printf '%s-%s\n' "$pkgver" "$pkgrel"
}
current_version=$(srcinfo_version "$scratch/aur")
export_version=$(srcinfo_version "$scratch/export")

# The AUR guidelines ask not to commit mere pkgver bumps for VCS packages, so
# massiveeq-git is compared without its version. AUR helpers rebuild it with
# --devel, and the stable package carries release updates.
packaging_of() {
  if [[ "$package" == massiveeq-git ]]; then
    sed -e '/^pkgver=/d' -e '/^[[:space:]]*pkgver = /d' "$1" 2>/dev/null
  else
    cat "$1" 2>/dev/null
  fi
}

if [[ -n "$current_version" ]] && (( $(vercmp "$export_version" "$current_version") < 0 )); then
  # A shallow checkout counts one commit; never publish a version that
  # sorts below what users already have.
  printf 'Refusing to publish %s below the AUR version %s.\n' \
    "$export_version" "$current_version" >&2
  exit 1
fi

unchanged=true
for file in PKGBUILD .SRCINFO massiveeq.install; do
  [[ -f "$scratch/aur/$file" ]] || unchanged=false
  cmp -s <(packaging_of "$scratch/aur/$file") <(packaging_of "$scratch/export/$file") ||
    unchanged=false
done
if [[ "$unchanged" == true ]]; then
  printf '%s packaging is already current.\n' "$package"
  exit 0
fi

printf '%s packaging changes detected:\n' "$package"
for file in PKGBUILD .SRCINFO massiveeq.install; do
  published="$scratch/aur/$file"
  [[ -f "$published" ]] || published=/dev/null
  diff -u --label "aur/$file" --label "upstream/$file" \
    "$published" "$scratch/export/$file" || true
done

if [[ "$mode" == check ]]; then
  # A distinct status lets automation distinguish an update from a real error.
  exit 10
fi

if [[ "$mode" == dry-run ]]; then
  printf 'Dry run only; the AUR repository was not changed.\n'
  exit 0
fi

cp "$scratch/export/PKGBUILD" "$scratch/aur/PKGBUILD"
cp "$scratch/export/.SRCINFO" "$scratch/aur/.SRCINFO"
cp "$scratch/export/massiveeq.install" "$scratch/aur/massiveeq.install"

git -C "$scratch/aur" add PKGBUILD .SRCINFO massiveeq.install
git -C "$scratch/aur" diff --cached --check

if git -C "$scratch/aur" diff --cached --quiet; then
  printf 'AUR package metadata is already current.\n'
  exit 0
fi

git -C "$scratch/aur" config user.name "${AUR_GIT_NAME:-massiveadam}"
git -C "$scratch/aur" config user.email \
  "${AUR_GIT_EMAIL:-massiveadam@users.noreply.github.com}"
git -C "$scratch/aur" commit --quiet -m \
  "${AUR_COMMIT_MESSAGE:-Update to $export_version}"
git -C "$scratch/aur" remote set-url origin "$push_url"
git -C "$scratch/aur" push origin HEAD:master
