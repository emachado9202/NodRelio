#!/usr/bin/env bash
# Verify locally notarized ZIPs before signing the updater manifest.
set -euo pipefail
: "${NODRELIO_APPLE_TEAM_ID:?Missing Apple team identifier}"
[[ "$NODRELIO_APPLE_TEAM_ID" =~ ^[A-Z0-9]{10}$ ]]
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for arch in arm64 x86_64; do
  zip="dist/nodrelio-macos-$arch.zip"
  python3 scripts/verify-icons.py "macos-$arch"
  ditto -x -k "$zip" "$tmp/$arch"
  app="$tmp/$arch/NodRelio.app"
  test "$(lipo -archs "$app/Contents/MacOS/NodRelio")" = "$arch"
  codesign --verify --strict --deep -R="anchor apple generic and identifier \"io.github.emachado9202.nodrelio\" and certificate leaf[subject.OU] = \"$NODRELIO_APPLE_TEAM_ID\" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists" "$app"
  # Without both values macOS silently blocks the microphone in calls.
  codesign --display --entitlements - --xml "$app" | plutil -extract 'com\.apple\.security\.device\.audio-input' raw -o - - | grep -qx true
  plutil -extract NSMicrophoneUsageDescription raw -o - "$app/Contents/Info.plist" | grep -q .
  xcrun stapler validate "$app"
  spctl --assess --type execute "$app"
done
