#!/usr/bin/env bash
# Builds the C libraries massiveeq-core and massiveeq-dsp link against
# (libsndfile for reading impulse responses, libsamplerate for resampling
# them). Android links static libraries. macOS bundles shared libraries.
#
# Usage: build-deps.sh [target...]
#        build-deps.sh --fetch-only
#   targets: aarch64-linux-android x86_64-linux-android host macos-arm64
# Output:  <prefix root>/<target>/lib, with prefix root set by MEQ_NATIVE_PREFIX.
#
# Needs cmake 3.20+ on PATH (or CMAKE=...) and ANDROID_NDK_HOME for Android targets.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
cache="${MEQ_NATIVE_CACHE:-$here/.cache}"
prefix_root="${MEQ_NATIVE_PREFIX:-$here/prefix}"
cmake_bin="${CMAKE:-cmake}"
api=31

sndfile_version=1.2.2
sndfile_sha256=3799ca9924d3125038880367bf1468e53a1b7e3686a934f098b7e1d286cdb80e
samplerate_version=0.2.2
samplerate_sha256=3258da280511d24b49d6b08615bbe824d0cacc9842b0e4caf11c52cf2b043893

fetch() {
  local name="$1" url="$2" sha="$3"
  mkdir -p "$cache"
  if [[ ! -f "$cache/$name" ]]; then
    curl -fsSL "$url" -o "$cache/$name.part"
    mv "$cache/$name.part" "$cache/$name"
  fi
  if command -v sha256sum >/dev/null; then
    echo "$sha  $cache/$name" | sha256sum -c --quiet -
  else
    echo "$sha  $cache/$name" | shasum -a 256 -c --status
  fi
  if [[ ! -d "$cache/${name%.tar.xz}" ]]; then
    tar -xJf "$cache/$name" -C "$cache"
  fi
}

fetch "libsndfile-$sndfile_version.tar.xz" \
  "https://github.com/libsndfile/libsndfile/releases/download/$sndfile_version/libsndfile-$sndfile_version.tar.xz" \
  "$sndfile_sha256"
fetch "libsamplerate-$samplerate_version.tar.xz" \
  "https://github.com/libsndfile/libsamplerate/releases/download/$samplerate_version/libsamplerate-$samplerate_version.tar.xz" \
  "$samplerate_sha256"

if [[ "${1:-}" == --fetch-only ]]; then
  exit 0
fi

build() {
  local target="$1"
  local prefix="$prefix_root/$target"
  local toolchain=()
  local shared=OFF
  case "$target" in
    aarch64-linux-android) toolchain=(-DANDROID_ABI=arm64-v8a) ;;
    x86_64-linux-android) toolchain=(-DANDROID_ABI=x86_64) ;;
    host) ;;
    macos-arm64)
      shared=ON
      toolchain=(
        -DCMAKE_OSX_ARCHITECTURES=arm64
        -DCMAKE_OSX_DEPLOYMENT_TARGET=14.2
        -DCMAKE_INSTALL_NAME_DIR=@rpath
      )
      ;;
    *) echo "unknown target $target" >&2; exit 2 ;;
  esac
  if [[ "$target" == *-android ]]; then
    : "${ANDROID_NDK_HOME:?set ANDROID_NDK_HOME to the NDK directory}"
    # CMake caches compiler paths. Do not carry a configured tree across NDK upgrades.
    local stamp="$cache/build/$target/toolchain"
    local version="$ANDROID_NDK_HOME:$(cat "$ANDROID_NDK_HOME/source.properties"):$api"
    if [[ ! -f "$stamp" || "$(cat "$stamp")" != "$version" ]]; then
      rm -rf "$cache/build/$target/sndfile" "$cache/build/$target/samplerate"
      mkdir -p "$cache/build/$target"
      printf '%s' "$version" > "$stamp"
    fi
    toolchain+=(
      "-DCMAKE_TOOLCHAIN_FILE=$ANDROID_NDK_HOME/build/cmake/android.toolchain.cmake"
      "-DANDROID_PLATFORM=android-$api"
    )
  fi
  local common=(
    -DCMAKE_BUILD_TYPE=Release
    -DCMAKE_POSITION_INDEPENDENT_CODE=ON
    "-DBUILD_SHARED_LIBS=$shared"
    -DBUILD_TESTING=OFF
    "-DCMAKE_INSTALL_PREFIX=$prefix"
    -DCMAKE_INSTALL_LIBDIR=lib
    -DCMAKE_POLICY_VERSION_MINIMUM=3.5
  )

  # WAV, AIFF, CAF and the other built-in formats. FLAC/Ogg/MP3 need external
  # codec libraries and are left out for now.
  "$cmake_bin" -S "$cache/libsndfile-$sndfile_version" -B "$cache/build/$target/sndfile" \
    "${common[@]}" "${toolchain[@]}" \
    -DENABLE_EXTERNAL_LIBS=OFF -DENABLE_MPEG=OFF -DBUILD_PROGRAMS=OFF \
    -DBUILD_EXAMPLES=OFF -DENABLE_CPACK=OFF -DINSTALL_MANPAGES=OFF >/dev/null
  "$cmake_bin" --build "$cache/build/$target/sndfile" --target install -j"$(getconf _NPROCESSORS_ONLN)" >/dev/null

  "$cmake_bin" -S "$cache/libsamplerate-$samplerate_version" -B "$cache/build/$target/samplerate" \
    "${common[@]}" "${toolchain[@]}" -DLIBSAMPLERATE_EXAMPLES=OFF -DLIBSAMPLERATE_INSTALL=ON >/dev/null
  "$cmake_bin" --build "$cache/build/$target/samplerate" --target install -j"$(getconf _NPROCESSORS_ONLN)" >/dev/null

  echo "Built libsndfile and libsamplerate for $target in $prefix/lib"
}

targets=("$@")
if [[ ${#targets[@]} -eq 0 ]]; then
  targets=(aarch64-linux-android x86_64-linux-android)
fi
for target in "${targets[@]}"; do
  build "$target"
done
