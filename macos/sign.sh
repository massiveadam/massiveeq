#!/usr/bin/env bash
set -euo pipefail

app="$1"
signing_tools="$(cd "$(dirname "$0")" && pwd)"
identity=E9601E3CCC9CBC926F3EB643632C8071AE2ACFE4
requirement='identifier "org.massiveeq.MassiveEQ" and certificate leaf = H"e9601e3ccc9cbc926f3eb643632c8071ae2acfe4"'

if [[ -z "${MEQ_SIGNING_P12:-}" && "${MEQ_REQUIRE_RELEASE_SIGNATURE:-0}" != 1 ]]; then
    /usr/bin/codesign --force --deep --options runtime --sign - "$app"
    /usr/bin/codesign --verify --deep --strict "$app"
    exit
fi

: "${MEQ_SIGNING_P12:?A release must use the MassiveEQ signing identity.}"
: "${MEQ_SIGNING_PASSWORD:?The signing identity password is missing.}"
work=$(mktemp -d "${TMPDIR:-/tmp}/massiveeq-keychain.XXXXXXXX")
keychain="$work/release.keychain-db"
search_list_changed=0
cleanup() {
    if [[ "$search_list_changed" == 1 ]]; then
        /usr/bin/security list-keychains -d user -s "${prior_keychains[@]}"
    fi
    /usr/bin/security delete-keychain "$keychain" >/dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT
password=$(/usr/bin/openssl rand -hex 32)
export MEQ_TEMP_KEYCHAIN_PASSWORD="$password"
python3 "$signing_tools/sign-keychain.py" create "$keychain"
/usr/bin/security set-keychain-settings "$keychain"
python3 "$signing_tools/sign-keychain.py" unlock "$keychain"
if [[ "${GITHUB_ACTIONS:-}" == true ]]; then
    # codesign can need the user search list even with an explicit keychain.
    prior_keychains=()
    search_list=$(/usr/bin/security list-keychains -d user)
    while IFS= read -r path; do
        if [[ -n "$path" ]]; then prior_keychains+=("$path"); fi
    done < <(sed -n 's/^[[:space:]]*"\(.*\)"$/\1/p' <<< "$search_list")
    /usr/bin/security list-keychains -d user -s "$keychain" ${prior_keychains[@]+"${prior_keychains[@]}"}
    search_list_changed=1
fi
echo "Importing the release signing identity."
python3 "$signing_tools/sign-keychain.py" import "$keychain"
if ! /usr/bin/security find-identity -p codesigning "$keychain" | grep -Fq "$identity"; then
    echo "The temporary keychain does not contain the pinned signing identity." >&2
    exit 1
fi
echo "Authorizing codesign to use the private key."
python3 "$signing_tools/sign-keychain.py" authorize "$keychain"
unset password MEQ_TEMP_KEYCHAIN_PASSWORD MEQ_SIGNING_PASSWORD
# The explicit keychain keeps the identity out of the login keychain.
# The private identity has no timestamp service.
echo "Signing MassiveEQ with the pinned identity."
/usr/bin/codesign --force --deep --options runtime --timestamp=none --keychain "$keychain" --sign "$identity" "$app"
/usr/bin/codesign --verify --deep --strict -R "=$requirement" "$app"
[[ "$(/usr/bin/codesign -dr - "$app" 2>/dev/null)" == "designated => $requirement" ]]
