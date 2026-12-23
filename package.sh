#!/usr/bin/env bash
set -euo pipefail
platform=$1
mkdir -p dist
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
cp README.md LICENSE "$stage/"
out="$PWD/dist/nodrelio-$platform"
case "$platform" in
  linux-*)
    cp target/release/nodrelio "$stage/"
    tar czf "$out.tar.gz" -C "$stage" .
    ;;
  windows-*)
    cp target/release/nodrelio.exe "$stage/NodRelio.exe"
    (cd "$stage" && 7z a -tzip nodrelio.zip NodRelio.exe LICENSE README.md)
    mv "$stage/nodrelio.zip" "$out.zip"
    ;;
  macos-*)
    app="$stage/NodRelio.app"
    mkdir -p "$app/Contents/MacOS"
    cp target/release/nodrelio "$app/Contents/MacOS/NodRelio"
    cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>NodRelio</string>
<key>CFBundleIdentifier</key><string>io.github.emachado9202.nodrelio</string>
<key>CFBundleName</key><string>NodRelio</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>${GITHUB_RUN_NUMBER:-1}</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
    codesign --force --sign - "$app"
    (cd "$stage" && zip -qr "$out.zip" .)
    ;;
  *) exit 1 ;;
esac
