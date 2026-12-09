#!/usr/bin/env bash
set -euo pipefail

destination=$1
version=2.10.1
checksum=1a856d2a9edb8e628de88121d7be04cf0e2167f8641650b78fca00b14244cf27
mkdir -p "$destination"
archive="$destination/Sparkle-$version.tar.xz"
if [[ ! -f "$archive" ]]; then
  curl -fLSs --retry 3 -o "$archive.part" \
    "https://github.com/sparkle-project/Sparkle/releases/download/$version/Sparkle-$version.tar.xz"
  mv "$archive.part" "$archive"
fi
echo "$checksum  $archive" | shasum -a 256 -c --status
tar -xJf "$archive" -C "$destination"
