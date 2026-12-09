#!/usr/bin/env bash
set -euo pipefail

app="$1"
identity=E9601E3CCC9CBC926F3EB643632C8071AE2ACFE4
requirement='identifier "org.massiveeq.MassiveEQ" and certificate leaf = H"e9601e3ccc9cbc926f3eb643632c8071ae2acfe4"'

if [[ -z "${MEQ_SIGNING_P12:-}" && "${MEQ_REQUIRE_RELEASE_SIGNATURE:-0}" != 1 ]]; then
    /usr/bin/codesign --force --deep --sign - "$app"
    /usr/bin/codesign --verify --deep --strict "$app"
    exit
fi

: "${MEQ_SIGNING_P12:?A release must use the MassiveEQ signing identity.}"
: "${MEQ_SIGNING_PASSWORD:?The signing identity password is missing.}"
work=$(mktemp -d "${TMPDIR:-/tmp}/massiveeq-keychain.XXXXXXXX")
keychain="$work/release.keychain-db"
certificate="$work/release.pem"
runner_trusted=0
cleanup() {
    if [[ "$runner_trusted" == 1 ]]; then
        sudo /usr/bin/security remove-trusted-cert -d "$certificate" >/dev/null 2>&1 || true
    fi
    /usr/bin/security delete-keychain "$keychain" >/dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT
password=$(/usr/bin/openssl rand -hex 32)
/usr/bin/security create-keychain -p "$password" "$keychain"
/usr/bin/security unlock-keychain -p "$password" "$keychain"
echo "Importing the release signing identity."
/usr/bin/security import "$MEQ_SIGNING_P12" -t cert -f pkcs12 -k "$keychain" \
    -P "$MEQ_SIGNING_PASSWORD" -T /usr/bin/codesign
if [[ "${MEQ_HOSTED_SIGNING:-0}" == 1 ]]; then
    # Older macOS signing tools only resolve trusted certificate identities.
    # Scope that trust to code signing on the disposable GitHub-hosted VM.
    /usr/bin/security find-certificate -c 'MassiveEQ Self-Signed' -p "$keychain" > "$certificate"
    fingerprint=$(/usr/bin/openssl x509 -in "$certificate" -noout -sha1 -fingerprint)
    [[ "${fingerprint#*=}" == "E9:60:1E:3C:CC:9C:BC:92:6F:3E:B6:43:63:2C:80:71:AE:2A:CF:E4" ]]
    echo "Trusting the pinned certificate for code signing on the runner."
    sudo /usr/bin/security add-trusted-cert -d -r trustRoot -p codeSign -k "$keychain" "$certificate"
    runner_trusted=1
fi
if ! /usr/bin/security find-identity -p codesigning "$keychain" | grep -Fq "$identity"; then
    echo "The temporary keychain does not contain the pinned signing identity." >&2
    exit 1
fi
echo "Authorizing codesign to use the private key."
/usr/bin/security set-key-partition-list -S apple-tool:,apple: -k "$password" "$keychain" >/dev/null
# The explicit keychain keeps the identity out of the login keychain.
# The private identity has no timestamp service.
echo "Signing MassiveEQ with the pinned identity."
/usr/bin/codesign --force --deep --timestamp=none --keychain "$keychain" --sign "$identity" "$app"
/usr/bin/codesign --verify --deep --strict -R "=$requirement" "$app"
[[ "$(/usr/bin/codesign -dr - "$app" 2>/dev/null)" == "designated => $requirement" ]]
