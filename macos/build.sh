#!/usr/bin/env bash
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo"
if [[ "$(uname -s)" != Darwin || "$(uname -m)" != arm64 ]]; then
  echo "Build this app on an Apple Silicon Mac." >&2
  exit 1
fi

work="${MEQ_BUILD_DIR:-$repo/macos/.build}"
mkdir -p "$work"
work="$(cd "$work" && pwd)"
app="$work/MassiveEQ.app"
contents="$app/Contents"
frameworks="$contents/Frameworks"
native_cache="$work/native/cache"
native_prefix="$work/native/prefix"
native_lib="$native_prefix/macos-arm64/lib"
plist="$contents/Info.plist"
version="${MEQ_VERSION:-$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' macos/Info.plist)}"
state="$HOME/Library/Application Support/MassiveEQ Development"
agent="$state/massiveeq-dev-updates"
dev_update=0
if [[ "${MEQ_DEV_UPDATE:-1}" == 1 && -x "$agent" ]]; then
  dev_update=1
fi
build_number="${MEQ_BUILD_NUMBER:-}"
if [[ -z "$build_number" && "$dev_update" == 1 ]]; then
  build_number=$("$agent" "$state" next-build-number)
fi
build_number="${build_number:-1}"
export MACOSX_DEPLOYMENT_TARGET=14.2

CMAKE="$repo/macos/cmake-static.sh" MEQ_NATIVE_CACHE="$native_cache" MEQ_NATIVE_PREFIX="$native_prefix" \
  bash android/native/build-deps.sh macos-arm64
# Remove shared outputs left by an earlier build in this build directory.
rm -f "$native_lib"/lib{sndfile,samplerate}*.dylib

cargo build --release --locked -p massiveeq-macos --target-dir "$work/rust"

# Recreate only the bundle this script owns.
if [[ -d "$app" ]]; then
  rm -r "$app"
fi
mkdir -p "$contents/MacOS" "$frameworks" "$contents/Resources/licenses"
cp macos/Info.plist "$plist"
cp crates/massiveeq/assets/wordmark.svg "$contents/Resources/wordmark.svg"

# Rasterize the shared SVG at Retina size before making the macOS icon set.
icon="$(mktemp -d "$work/icon.XXXXXXXX")"
trap 'rm -rf "$icon"' EXIT
mkdir "$icon/MassiveEQ.iconset"
sed '1s/width="128" height="128"/width="1024" height="1024"/' \
  packaging/org.massiveeq.MassiveEQ.svg > "$icon/icon.svg"
sips -s format png "$icon/icon.svg" --out "$icon/source.png" >/dev/null
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$icon/source.png" \
    --out "$icon/MassiveEQ.iconset/icon_${size}x${size}.png" >/dev/null
  sips -z "$((size * 2))" "$((size * 2))" "$icon/source.png" \
    --out "$icon/MassiveEQ.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$icon/MassiveEQ.iconset" -o "$contents/Resources/MassiveEQ.icns"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $version" "$plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $build_number" "$plist"
cp LICENSE "$contents/Resources/licenses/MassiveEQ.txt"
cp "$native_cache/libsndfile-1.2.2/COPYING" "$contents/Resources/licenses/libsndfile.txt"
cp "$native_cache/libsamplerate-0.2.2/COPYING" "$contents/Resources/licenses/libsamplerate.txt"

xcrun clang -mmacosx-version-min=14.2 -O2 -std=c11 -fblocks -Wall -Wextra -Werror \
  -c macos/Bridge/Render.c -o "$work/render.o"
xcrun swiftc -swift-version 5 -target arm64-apple-macos14.2 -O \
  -import-objc-header macos/Bridge/MassiveEQ.h \
  -L "$native_lib" "$native_lib/libsndfile.a" "$native_lib/libsamplerate.a" \
  -framework CoreAudio -framework AudioToolbox -framework Security -framework LocalAuthentication \
  macos/Sources/*.swift "$work/render.o" "$work/rust/release/libmassiveeq_macos.a" \
  -o "$contents/MacOS/MassiveEQ"
ln -s MassiveEQ "$contents/MacOS/massiveeqctl"

macos/sign.sh "$app"
"$contents/MacOS/MassiveEQ" --self-test
echo "$app"

if [[ "$dev_update" == 1 ]]; then
  "$agent" "$state" stage-if-enabled "$app"
fi
