#!/usr/bin/env bash
# Runs inside a disposable distro container. Source arrives as a git archive.
set -euo pipefail

mkdir -p /work
cd /work
tar -xf -

read -r -a packages <<< "${BUILD_PACKAGES:?} ${TEST_PACKAGES:?}"
case "${DISTRO_FAMILY:?}" in
  arch) pacman -Syu --noconfirm --needed "${packages[@]}" ;;
  deb)
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq
    apt-get install -y --no-install-recommends "${packages[@]}"
    ;;
  fedora) dnf install -y "${packages[@]}" ;;
  suse)
    zypper --non-interactive refresh
    zypper --non-interactive install -y "${packages[@]}"
    ;;
  *) printf 'Unknown distro family: %s\n' "$DISTRO_FAMILY" >&2; exit 2 ;;
esac

(
  cd /tmp
  curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs -o rustup-init.sh
  sh rustup-init.sh -y --profile minimal --default-toolchain stable
)
export PATH="$HOME/.cargo/bin:$PATH"

cargo build --workspace --release --locked
cargo test --workspace --release --locked
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests -p test_microphone.py -v

# Build first so the timeout below covers only the test, not compilation.
cargo test -p massiveeq --release --locked --no-run
dbus-run-session -- xvfb-run -a -s '-screen 0 1280x800x24' \
  env GSK_RENDERER=cairo GDK_DEBUG=no-portals GIO_USE_VFS=local \
  timeout 45s cargo test -p massiveeq --release --locked \
  switching_input_profile_preserves -- --ignored

session=$(mktemp -d)
trap 'rm -rf -- "$session"' EXIT
export XDG_RUNTIME_DIR="$session/run"
export XDG_CONFIG_HOME="$session/config"
export XDG_DATA_HOME="$session/data"
export XDG_STATE_HOME="$session/state"
export XDG_CACHE_HOME="$session/cache"
mkdir -p "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d" \
  "$XDG_DATA_HOME/massiveeq/profiles" "$XDG_STATE_HOME" "$XDG_CACHE_HOME"
chmod 700 "$XDG_RUNTIME_DIR"

cat > "$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d/10-private.conf" <<'CONF'
wireplumber.profiles = {
  main = {
    monitor.alsa = disabled
    monitor.alsa-midi = disabled
    monitor.bluez = disabled
    monitor.bluez-midi = disabled
    monitor.v4l2 = disabled
    monitor.libcamera = disabled
  }
}
CONF

cat > "$XDG_DATA_HOME/massiveeq/profiles/distro-smoke.txt" <<'PROFILE'
Preamp: -2.0 dB
Filter 1: ON PK Fc 1000 Hz Gain 2.0 dB Q 1.0
PROFILE

dbus-run-session -- bash -euo pipefail -c '
  children=()
  cleanup() {
    kill "${children[@]}" 2>/dev/null || true
    wait 2>/dev/null || true
  }
  trap cleanup EXIT

  pipewire & children+=("$!")
  for _ in $(seq 1 50); do
    [[ -S "$XDG_RUNTIME_DIR/pipewire-0" ]] && break
    sleep 0.1
  done
  test -S "$XDG_RUNTIME_DIR/pipewire-0"

  wireplumber & children+=("$!")
  pw-cli create-node adapter "{ factory.name=support.null-audio-sink node.name=meq-test-sink node.description=\"Distro Test Output\" media.class=Audio/Sink audio.position=[FL FR] object.linger=true }"

  sink=""
  for _ in $(seq 1 50); do
    sink=$(pw-dump | jq -r "first(.[] | select(.info.props.\"node.name\" == \"meq-test-sink\") | .id) // empty")
    if [[ -n "$sink" ]] && wpctl set-default "$sink"; then break; fi
    sleep 0.1
  done
  test -n "$sink"
  wpctl set-default "$sink"

  target/release/massiveeqd & children+=("$!")
  for _ in $(seq 1 50); do
    if target/release/massiveeqctl status 2>/dev/null | jq -e ".online == true" >/dev/null; then break; fi
    sleep 0.15
  done

  status=$(target/release/massiveeqctl status)
  device=$(jq -er ".outputs[] | select(.node_name == \"meq-test-sink\").key" <<< "$status")
  profile=$(jq -er ".profiles[0].id" <<< "$status")
  target/release/massiveeqctl assign "$device" "$profile"
  for _ in $(seq 1 50); do
    if target/release/massiveeqctl status | jq -e ".state == \"active\"" >/dev/null; then break; fi
    sleep 0.1
  done

  target/release/massiveeqctl status | jq -e ".state == \"active\"" >/dev/null
  pw-dump | jq -e "any(.[]; (.info.props.\"node.name\" // \"\") | startswith(\"massiveeq.\"))" >/dev/null

  result=0
  xvfb-run -a -s "-screen 0 1280x800x24" env GSK_RENDERER=cairo GDK_DEBUG=no-portals GIO_USE_VFS=local \
    timeout 5s target/release/massiveeq > "$XDG_RUNTIME_DIR/editor.log" 2>&1 || result=$?
  cat "$XDG_RUNTIME_DIR/editor.log"
  test "$result" -eq 124
  if grep -qiE "CRITICAL|panic|SIGSEGV|SIGABRT" "$XDG_RUNTIME_DIR/editor.log"; then exit 1; fi

  target/release/massiveeqctl unassign "$device"
  printf "%s\n" "Live PipeWire routing and GTK editor checks passed."
'
