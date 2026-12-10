#!/usr/bin/env bash
set -euo pipefail

app="$1"
destination="$(cd "$2" && pwd)"
version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$app/Contents/Info.plist")
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Invalid MassiveEQ version: $version" >&2
  exit 1
fi
archive="$destination/MassiveEQ-macOS-$version.zip"
codesign --verify --deep --strict "$app"
ditto -c -k --sequesterRsrc --keepParent "$app" "$archive"

# Exercise the distributed copy, including its shared libraries and signature.
check="$(mktemp -d "$destination/massiveeq-package.XXXXXXXX")"
trap 'rm -rf "$check"' EXIT
ditto -x -k "$archive" "$check"
codesign --verify --deep --strict "$check/MassiveEQ.app"
"$check/MassiveEQ.app/Contents/MacOS/MassiveEQ" --self-test >&2
printf '%s\n' "$archive"
