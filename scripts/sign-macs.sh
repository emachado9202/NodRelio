#!/usr/bin/env bash
# Sign and notarize dist/nodrelio-macos-*.zip in CI. The credentials exist only in this job,
# in a temporary keychain and folder that are removed on exit.
set -euo pipefail
: "${GITHUB_ACTIONS:?Run this in the signing job. It changes the keychain search list}"
for name in NODRELIO_APPLE_{TEAM_ID,CERTIFICATE,CERTIFICATE_PASSWORD,API_KEY,API_KEY_ID,API_ISSUER}; do
  [[ -n "${!name:-}" ]] || { echo "Add $name to the release environment" >&2; exit 1; }
done
[[ "$NODRELIO_APPLE_TEAM_ID" =~ ^[A-Z0-9]{10}$ ]]

# Only this user can open the folder. A stricter umask would also reach the packaged app
# and keep other accounts on the same Mac from opening it.
work=$(mktemp -d)
keychain="$work/signing.keychain-db"
cleanup() {
  security delete-keychain "$keychain" 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT

base64 --decode <<<"$NODRELIO_APPLE_CERTIFICATE" >"$work/certificate.p12"
printf '%s\n' "$NODRELIO_APPLE_API_KEY" >"$work/api.p8"
password=$(openssl rand -hex 24)
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -lut 7200 "$keychain"
security unlock-keychain -p "$password" "$keychain"
security import "$work/certificate.p12" -k "$keychain" -f pkcs12 -P "$NODRELIO_APPLE_CERTIFICATE_PASSWORD" -T /usr/bin/codesign >/dev/null
rm "$work/certificate.p12"
security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null
security list-keychains -d user -s "$keychain" login.keychain-db

identity=$(security find-identity -v -p codesigning "$keychain" |
  sed -n "s/^ *[0-9]*) \([0-9A-F]\{40\}\) \"Developer ID Application: .*($NODRELIO_APPLE_TEAM_ID)\"$/\1/p")
[[ "$identity" =~ ^[0-9A-F]{40}$ ]] || {
  echo "Expected one valid Developer ID Application certificate for the configured team" >&2
  exit 1
}

credentials=(--key "$work/api.p8" --key-id "$NODRELIO_APPLE_API_KEY_ID" --issuer "$NODRELIO_APPLE_API_ISSUER")
for arch in arm64 x86_64; do
  zip="$PWD/dist/nodrelio-macos-$arch.zip"
  ditto -x -k "$zip" "$work/$arch"
  app="$work/$arch/NodRelio.app"
  codesign --force --options runtime --timestamp --entitlements assets/NodRelio.entitlements \
    --keychain "$keychain" --sign "$identity" "$app"
  codesign --verify --strict "$app"
  ditto -c -k --keepParent "$app" "$work/$arch-upload.zip"
  # notarytool can exit successfully when Apple rejects the app, so read the status.
  xcrun notarytool submit "$work/$arch-upload.zip" "${credentials[@]}" \
    --wait --timeout 40m --output-format json >"$work/$arch.json" || true
  status=$(jq -r '.status // empty' "$work/$arch.json" || true)
  if [[ "$status" != Accepted ]]; then
    echo "Notarization of $arch ended with: ${status:-no result}" >&2
    id=$(jq -r '.id // empty' "$work/$arch.json" || true)
    [[ -z "$id" ]] || xcrun notarytool log "$id" "${credentials[@]}" >&2 || true
    exit 1
  fi
  xcrun stapler staple "$app"
  rm "$zip"
  (cd "$work/$arch" && ditto -c -k --keepParent --sequesterRsrc NodRelio.app "$zip" && zip -q "$zip" README.md LICENSE VIDEO-NOTICES.md)
done
