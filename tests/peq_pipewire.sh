#!/usr/bin/env bash
# Measure the candidate daemon with a private PipeWire sink and D-Bus session.
# Generate the stimulus first with: python3 tests/peq_accuracy.py OUT --prepare-live
set -euo pipefail
if [[ ${1:-} != --session ]]; then
    daemon=$(realpath "$1")
    evidence=$(realpath "$2")
    session=$(mktemp -d /tmp/meq-peq.XXXXXX)
    trap 'rm -rf "$session"' EXIT
    export XDG_RUNTIME_DIR=$session/run XDG_CONFIG_HOME=$session/config \
        XDG_DATA_HOME=$session/data XDG_STATE_HOME=$session/state XDG_CACHE_HOME=$session/cache
    mkdir -m 700 "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME"
    unset DBUS_SESSION_BUS_ADDRESS PIPEWIRE_REMOTE PULSE_SERVER
    dbus-run-session -- bash "$0" --session "$daemon" "$evidence"
    exit
fi

[[ $XDG_RUNTIME_DIR == /tmp/meq-peq.*/run && -n ${DBUS_SESSION_BUS_ADDRESS:-} ]]
daemon=$2
evidence=$3
log=$evidence/pipewire.log
mkdir -p "$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d"
cat >"$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d/10-private.conf" <<'CONF'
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
children=()
recorder=
player=
cleanup() {
    if [[ -n $recorder ]]; then kill "$recorder" 2>/dev/null || true; fi
    if [[ -n $player ]]; then kill "$player" 2>/dev/null || true; fi
    kill "${children[@]}" 2>/dev/null || true
    wait 2>/dev/null || true
}
trap cleanup EXIT
pipewire >"$log" 2>&1 & children+=("$!")
for _ in $(seq 1 50); do [[ -S $XDG_RUNTIME_DIR/pipewire-0 ]] && break; sleep .1; done
test -S "$XDG_RUNTIME_DIR/pipewire-0"
wireplumber >>"$log" 2>&1 & children+=("$!")
sleep 1
pw-cli create-node adapter '{ factory.name=support.null-audio-sink node.name=meq-peq-sink node.description="Private PEQ Test" media.class=Audio/Sink audio.position=[FL FR] object.linger=true }' >>"$log" 2>&1
sleep .5
sink=$(pw-dump | jq -er '.[] | select(.info.props."node.name" == "meq-peq-sink") | .id')
wpctl set-default "$sink"
"$daemon" >>"$log" 2>&1 & children+=("$!")
meq() {
    busctl --user --auto-start=no --json=short call org.massiveeq.Service1 /org/massiveeq/Service1 \
        org.massiveeq.Service1 "$@" | jq -r '.data[0] // empty'
}
for _ in $(seq 1 50); do meq Ping >/dev/null 2>&1 && break; sleep .1; done
meq Ping >/dev/null
read -r _ owner < <(busctl --user call org.freedesktop.DBus /org/freedesktop/DBus \
    org.freedesktop.DBus GetConnectionUnixProcessID s org.massiveeq.Service1)
test "$owner" = "${children[2]}"
devices=$(meq ListDevices)
test "$(jq length <<<"$devices")" = 1
key=$(jq -er '.[] | select(.node_name == "meq-peq-sink") | .key | "\(.backend)|\(.stable_id)|\(.route)"' <<<"$devices")
profile=$(meq ImportProfile s "$evidence/article.txt" | jq -er .id)
meq AssignProfile ss "$key" "$profile" >/dev/null

capture() {
    local label=$1 rate=$2 target=$3
    pw-record --target 0 -P node.name=meq-peq-probe --format f32 --rate "$rate" --channels 2 \
        "$evidence/$label-$rate.wav" >>"$log" 2>&1 & recorder=$!
    sleep .5
    pw-link meq-peq-sink:monitor_FL meq-peq-probe:input_FL >>"$log" 2>&1
    pw-link meq-peq-sink:monitor_FR meq-peq-probe:input_FR >>"$log" 2>&1
    pw-play --target "$target" "$evidence/input-$rate.wav" >>"$log" 2>&1 & player=$!
    if [[ $label == wet ]]; then
        # Bracket the three periods measured by the analyzer (2.5–5.5 s into the file).
        sleep 2
        meq Status >"$evidence/status-start-$rate.json"
        sleep 4
        meq Status >"$evidence/status-stop-$rate.json"
    fi
    wait "$player"
    player=
    sleep .2
    kill -INT "$recorder"
    wait "$recorder" || true
    recorder=
}
for rate in 44100 48000 96000; do
    pw-metadata -n settings 0 clock.force-rate "$rate" >>"$log" 2>&1
    meq SetGlobalBypass b true >/dev/null
    capture dry "$rate" meq-peq-sink
    meq SetGlobalBypass b false >/dev/null
    node=
    for _ in $(seq 1 30); do
        node=$(meq Status | jq -r '.engine.active[0].node // empty')
        [[ -n $node ]] && break
        sleep .1
    done
    test -n "$node"
    capture wet "$rate" "$node"
    meq Status >"$evidence/status-$rate.json"
    meq Analyze su "$profile" "$rate" >"$evidence/analysis-$rate.json"
    printf 'Captured dry and processed PipeWire PCM at %s Hz\n' "$rate"
done
