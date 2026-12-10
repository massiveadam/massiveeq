#!/usr/bin/env bash
# Run after macos/build.sh, from a logged-in Mac session.
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo"
build="${MEQ_BUILD_DIR:-$repo/macos/.build}"
native="$build/native/prefix/macos-arm64/lib"
work=$(mktemp -d /tmp/meq-platform.XXXXXXXX)
trap 'rm -rf "$work"' EXIT
app="$work/PlatformCheck.app"
mkdir -p "$app/Contents/MacOS"
xcrun swiftc -swift-version 5 -target arm64-apple-macos14.2 -parse-as-library \
  -import-objc-header macos/Bridge/MassiveEQ.h \
  macos/Sources/SyncCredentials.swift macos/Sources/ControlSocket.swift \
  macos/Tests/PlatformChecks.swift "$build/rust/release/libmassiveeq_macos.a" \
  -L "$native" "$native/libsndfile.a" "$native/libsamplerate.a" \
  -framework Security -framework LocalAuthentication -o "$app/Contents/MacOS/PlatformCheck"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>org.massiveeq.platformcheck</string>
<key>CFBundleExecutable</key><string>PlatformCheck</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
<key>LSMinimumSystemVersion</key><string>14.2</string>
<key>LSUIElement</key><true/>
</dict></plist>
PLIST
codesign --force --options runtime --sign - "$app"
open -n -W --stdout "$work/output.log" --stderr "$work/error.log" \
  "$app" --args "$work/data" "$work/passed"
cat "$work/output.log" "$work/error.log"
test -f "$work/passed"
