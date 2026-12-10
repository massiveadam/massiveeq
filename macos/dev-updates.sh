#!/usr/bin/env bash
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
state="$HOME/Library/Application Support/MassiveEQ Development"
agent="$state/massiveeq-dev-updates"
label=org.massiveeq.dev-updates
plist="$HOME/Library/LaunchAgents/$label.plist"
domain="gui/$(id -u)"

if [[ "$(uname -s)" != Darwin ]]; then
  echo "Run development updates on the Mac that runs MassiveEQ." >&2
  exit 1
fi

case "${1:-}" in
  enable)
    if [[ $# -ne 2 ]]; then echo "Usage: $0 enable /path/to/MassiveEQ.app" >&2; exit 2; fi
    launchctl print "$domain" >/dev/null
    mkdir -p "$HOME/Library/LaunchAgents"
    mkdir -p -m 700 "$state"
    temporary=$(mktemp -d "$state/setup.XXXXXXXX")
    trap 'rm -rf "$temporary"' EXIT
    xcrun swiftc -swift-version 5 -O "$repo/macos/DevUpdates.swift" -framework Security \
      -o "$temporary/massiveeq-dev-updates"
    "$temporary/massiveeq-dev-updates" "$state" enable "$2"
    install -m 700 "$temporary/massiveeq-dev-updates" "$agent.new"
    mv -f "$agent.new" "$agent"
    python3 - "$temporary/agent.plist" "$label" "$agent" "$state" <<'PY'
import pathlib
import plistlib
import sys

destination, label, executable, state = sys.argv[1:]
log = str(pathlib.Path(state) / "updates.log")
with open(destination, "wb") as output:
    plistlib.dump({
        "Label": label,
        "ProgramArguments": [executable, state, "agent"],
        "RunAtLoad": True,
        "KeepAlive": True,
        "StandardOutPath": log,
        "StandardErrorPath": log,
    }, output)
PY
    plutil -lint "$temporary/agent.plist"
    install -m 600 "$temporary/agent.plist" "$plist"
    if launchctl print "$domain/$label" >/dev/null 2>&1; then
      launchctl bootout "$domain/$label"
    fi
    launchctl bootstrap "$domain" "$plist"
    "$agent" "$state" status
    ;;
  disable)
    if [[ -x "$agent" ]]; then "$agent" "$state" disable; fi
    if launchctl print "$domain/$label" >/dev/null 2>&1; then
      launchctl bootout "$domain/$label"
    fi
    if [[ -f "$plist" ]]; then rm "$plist"; fi
    ;;
  status)
    if [[ -x "$agent" ]]; then "$agent" "$state" status
    else echo "MassiveEQ development updates are disabled."; fi
    ;;
  stage)
    if [[ $# -ne 2 ]]; then echo "Usage: $0 stage /path/to/MassiveEQ.app" >&2; exit 2; fi
    if [[ ! -x "$agent" ]]; then echo "Enable development updates first." >&2; exit 1; fi
    "$agent" "$state" stage "$2"
    ;;
  *)
    echo "Usage: $0 {enable /path/to/MassiveEQ.app|status|stage /path/to/MassiveEQ.app|disable}" >&2
    exit 2
    ;;
esac
