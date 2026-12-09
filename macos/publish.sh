#!/usr/bin/env bash
set -euo pipefail

tag=$1
sparkle=$2
work=$3
version="${tag#v}"
if [[ ! "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Use a stable shared release tag, such as v1.1.0." >&2
  exit 1
fi

: "${GH_REPO:?set the GitHub repository}"
: "${MEQ_CODESIGN_IDENTITY:?set the Developer ID Application identity}"
: "${MEQ_SPARKLE_PUBLIC_KEY:?set the Sparkle public key}"
: "${MEQ_SPARKLE_PRIVATE_KEY:?set the exported Sparkle private key}"
: "${MEQ_NOTARY_KEY:?set the path to the App Store Connect API key}"
: "${MEQ_NOTARY_KEY_ID:?set the App Store Connect API key ID}"
: "${MEQ_NOTARY_ISSUER:?set the App Store Connect issuer ID}"
: "${MEQ_BUILD_NUMBER:?set a monotonically increasing build number}"

feed_tag=macos-updates
feed_file=massiveeq-macos-appcast.xml
zip_name="MassiveEQ-macOS-$version.zip"
url="https://github.com/$GH_REPO"
app="$work/MassiveEQ.app"
archive="$work/$zip_name"
key_file=$(mktemp "$work/sparkle-key.XXXXXXXX")
trap 'rm -f "$key_file"' EXIT
printf '%s\n' "$MEQ_SPARKLE_PRIVATE_KEY" > "$key_file"
unset MEQ_SPARKLE_PRIVATE_KEY

MEQ_BUILD_DIR="$work" MEQ_VERSION="$version" MEQ_SPARKLE_DIR="$sparkle" \
  MEQ_SPARKLE_FEED="$url/releases/download/$feed_tag/$feed_file" macos/build.sh
ditto -c -k --sequesterRsrc --keepParent "$app" "$archive"
xcrun notarytool submit "$archive" --key "$MEQ_NOTARY_KEY" \
  --key-id "$MEQ_NOTARY_KEY_ID" --issuer "$MEQ_NOTARY_ISSUER" --wait
xcrun stapler staple "$app"
codesign --verify --strict --deep "$app"
spctl --assess --type execute "$app"

rm "$archive"
ditto -c -k --sequesterRsrc --keepParent "$app" "$archive"
signature=$("$sparkle/bin/sign_update" --ed-key-file "$key_file" -p "$archive")
python3 - "$work/$feed_file" "$url" "$tag" "$version" "$MEQ_BUILD_NUMBER" "$archive" "$signature" <<'PY'
import email.utils
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

feed, url, tag, version, build, archive, signature = sys.argv[1:]
archive = Path(archive)
signature = signature.strip()
if not re.fullmatch(r"[A-Za-z0-9+/]{86}==", signature):
    raise SystemExit("Sparkle returned an invalid update signature")
namespace = "http://www.andymatuschak.org/xml-namespaces/sparkle"
ET.register_namespace("sparkle", namespace)
rss = ET.Element("rss", version="2.0")
channel = ET.SubElement(rss, "channel")
ET.SubElement(channel, "title").text = "MassiveEQ for macOS"
ET.SubElement(channel, "link").text = url
item = ET.SubElement(channel, "item")
ET.SubElement(item, "title").text = f"MassiveEQ {version}"
ET.SubElement(item, "link").text = f"{url}/releases/tag/{tag}"
ET.SubElement(item, "pubDate").text = email.utils.formatdate(usegmt=True)
ET.SubElement(item, f"{{{namespace}}}version").text = build
ET.SubElement(item, f"{{{namespace}}}shortVersionString").text = version
ET.SubElement(item, f"{{{namespace}}}minimumSystemVersion").text = "14.2.0"
ET.SubElement(item, "enclosure", {
    "url": f"{url}/releases/download/{tag}/{archive.name}",
    "length": str(archive.stat().st_size),
    "type": "application/octet-stream",
    f"{{{namespace}}}edSignature": signature,
})
ET.indent(rss)
ET.ElementTree(rss).write(feed, encoding="utf-8", xml_declaration=True)
PY

gh release upload "$tag" "$archive" --clobber
if ! gh release view "$feed_tag" >/dev/null 2>&1; then
  gh release create "$feed_tag" --target "$GITHUB_SHA" --prerelease --latest=false \
    --title "MassiveEQ macOS update feed" --notes "This release hosts the in-app update feed."
fi
gh release upload "$feed_tag" "$work/$feed_file" --clobber
