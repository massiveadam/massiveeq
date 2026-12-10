#!/usr/bin/env bash
set -euo pipefail

tag="$1"
archive="$2"
version="${tag#macos-}"
version="${version#v}"
[[ "$tag" =~ ^(macos-)?v[0-9]+\.[0-9]+\.[0-9]+$ && "${archive##*/}" == "MassiveEQ-macOS-$version.zip" ]]
digest=$(shasum -a 256 "$archive" | cut -d ' ' -f 1)
[[ "$digest" =~ ^[0-9a-f]{64}$ ]]

if [[ -z "${GH_TOKEN:-}" ]]; then
  printf 'HOMEBREW_TAP_TOKEN is unset. Update the tap manually for %s (SHA-256 %s).\n' "$tag" "$digest"
  exit 0
fi

endpoint=repos/massiveadam/homebrew-massiveeq/contents/Casks/massiveeq.rb
receipt=$(gh api "$endpoint?ref=main")
# Use the blob SHA as a compare-and-swap so a concurrent release or a manual
# tap edit cannot be overwritten by a stale copy.
blob=$(jq -er .sha <<< "$receipt")
cask=$(jq -er .content <<< "$receipt" | base64 --decode)
current=$(sed -nE 's/^  version "([0-9]+\.[0-9]+\.[0-9]+)"$/\1/p' <<< "$cask")
[[ "$current" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
if [[ "$current" != "$version" && "$(printf '%s\n' "$version" "$current" | LC_ALL=C sort -V | tail -1)" == "$current" ]]; then
  printf 'The tap already has the newer version %s.\n' "$current"
  exit 0
fi

tag_prefix="${tag%"$version"}"
updated=$(sed -E \
  -e "s/^  version \".*\"$/  version \"$version\"/" \
  -e "s/^  sha256 \".*\"$/  sha256 \"$digest\"/" \
  -e "s@/releases/download/(macos-)?v#\{version\}/@/releases/download/${tag_prefix}#{version}/@" \
  <<< "$cask")
if [[ "$updated" == "$cask" ]]; then
  printf 'The tap already points to %s.\n' "$tag"
  exit 0
fi

# The same versioned asset must keep its existing checksum. A stable release
# of a preview version should not silently redirect Homebrew to a different ZIP.
if [[ "$current" == "$version" ]]; then
  printf 'The tap already ships version %s. Leaving its existing release asset pinned.\n' "$version"
  exit 0
fi

jq -n --arg message "Update MassiveEQ to $version" --arg sha "$blob" \
  --arg content "$(printf '%s\n' "$updated" | base64 | tr -d '\n')" \
  '{message: $message, sha: $sha, content: $content, branch: "main"}' |
  gh api --method PUT "$endpoint" --input - --jq '.commit.html_url'
