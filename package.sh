#!/usr/bin/env bash
set -euo pipefail
platform=$1
mkdir -p dist
# Builds up to alpha 7 used a separate counter that reached 107. Stay above it.
build=$((1000 + ${GITHUB_RUN_NUMBER:-0}))
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -1)
: "${version:?Missing package version}"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
cp README.md LICENSE VIDEO-NOTICES.md "$stage/"
out="$PWD/dist/nodrelio-$platform"
case "$platform" in
  linux-*)
    cp target/release/nodrelio "$stage/"
    cp website/mark.svg "$stage/NodRelio.svg"
    cp assets/NodRelio.desktop "$stage/"
    tar czf "$out.tar.gz" -C "$stage" .
    ;;
  windows-*)
    cp target/release/nodrelio.exe "$stage/NodRelio.exe"
    (cd "$stage" && 7z a -tzip nodrelio.zip NodRelio.exe LICENSE README.md VIDEO-NOTICES.md)
    mv "$stage/nodrelio.zip" "$out.zip"
    ;;
  macos-*)
    app="$stage/NodRelio.app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
    cp assets/NodRelio.icns "$app/Contents/Resources/"
    cp target/release/nodrelio "$app/Contents/MacOS/NodRelio"
    cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>NodRelio</string>
<key>CFBundleIdentifier</key><string>io.github.emachado9202.nodrelio</string>
<key>CFBundleName</key><string>NodRelio</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleIconFile</key><string>NodRelio.icns</string>
<key>CFBundleShortVersionString</key><string>${version%%-*}</string>
<key>CFBundleVersion</key><string>$build</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSAudioCaptureUsageDescription</key><string>Share computer sound only when you allow system audio for a session.</string>
<key>NSMicrophoneUsageDescription</key><string>NodRelio uses the microphone when you call or accept a call during a session.</string>
</dict></plist>
PLIST
    codesign --force --options runtime --entitlements assets/NodRelio.entitlements --sign - "$app"
    codesign --verify --strict "$app"
    (cd "$stage" && zip -qr "$stage/bundle.zip" NodRelio.app README.md LICENSE VIDEO-NOTICES.md)
    mv "$stage/bundle.zip" "$out.zip"
    ;;
  *) exit 1 ;;
esac
