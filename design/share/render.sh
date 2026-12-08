#!/usr/bin/env bash
# Renders the share card and the icon PNGs with headless Chrome.
set -euo pipefail
cd "$(dirname "$0")/../.."
tmp=design/share/.tmp; mkdir -p "$tmp"; trap 'rm -r "$tmp"' EXIT
shot() { # page width height out
  google-chrome --headless=new --disable-gpu --hide-scrollbars --allow-file-access-from-files \
    --default-background-color=00000000 --force-device-scale-factor=1 \
    --window-size="$2,$3" --screenshot="$PWD/$4" "file://$PWD/$1" 2>/dev/null
}
icon() { # svg size out
  printf '<html><body style="margin:0"><img src="%s" width="%s" height="%s" style="display:block"></body></html>' \
    "file://$PWD/$1" "$2" "$2" > "$tmp/icon.html"
  shot "$tmp/icon.html" "$2" "$2" "$3"
}
shot design/share/card.html 1200 630 site/og.png
icon design/share/icon-square.svg 180 site/apple-touch-icon.png
icon design/share/icon-square.svg 192 site/icon-192.png
icon design/share/icon-square.svg 512 site/icon-512.png
icon packaging/org.massiveeq.MassiveEQ.svg 512 fastlane/metadata/android/en-US/images/icon.png
