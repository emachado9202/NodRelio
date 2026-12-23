#!/usr/bin/env bash
# Run locally on the signing Mac. Xcode manages Apple credentials and certificate access.
set -euo pipefail
umask 077
: "${NODRELIO_APPLE_TEAM_ID:?Set the Apple team ID in the local environment}"
: "${NODRELIO_BUILD_NUMBER:?Set a numeric release build number}"
[[ "$NODRELIO_APPLE_TEAM_ID" =~ ^[A-Z0-9]{10}$ && "$NODRELIO_BUILD_NUMBER" =~ ^[0-9]+$ ]]
arch=${2:?Expected arm64 or x86_64}
case "$arch" in
  arm64) target=aarch64-apple-darwin ;;
  x86_64) target=x86_64-apple-darwin ;;
  *) exit 1 ;;
esac
work="$PWD/target/apple-$NODRELIO_BUILD_NUMBER-$arch"
archive="$work/NodRelio.xcarchive"
case "$1" in
  submit)
    git fetch origin refs/heads/main:refs/remotes/origin/main
    bash scripts/check-release-source.sh
    : "${NODRELIO_SERVER:?Set the HTTPS origin in the local environment}"
    test ! -d "$archive" || { echo "Archive already exists. Check its submission before retrying."; exit 1; }
    NODRELIO_OFFICIAL=1 cargo build --locked --release --target "$target"
    GITHUB_RUN_NUMBER="$NODRELIO_BUILD_NUMBER" NODRELIO_BINARY="target/$target/release/nodrelio" bash package.sh "macos-$arch"
    mkdir -p "$archive/Products/Applications"
    ditto -x -k "dist/nodrelio-macos-$arch.zip" "$work/raw"
    mv "$work/raw/NodRelio.app" "$archive/Products/Applications/"
    python3 - "$archive" "$arch" <<'PY'
import datetime, os, pathlib, plistlib, sys
archive = pathlib.Path(sys.argv[1])
team = os.environ['NODRELIO_APPLE_TEAM_ID']
app = 'Applications/NodRelio.app'
info = plistlib.loads((archive/'Products'/app/'Contents/Info.plist').read_bytes())
properties = {k:info[k] for k in ('CFBundleIdentifier','CFBundleShortVersionString','CFBundleVersion')}
properties.update(ApplicationPath=app, Team=team, Architectures=[sys.argv[2]], SigningIdentity='Apple Development')
metadata = dict(ArchiveVersion=2, Name='NodRelio', SchemeName='NodRelio', ApplicationProperties=properties,
                CreationDate=datetime.datetime.now(datetime.timezone.utc).replace(tzinfo=None))
(archive/'Info.plist').write_bytes(plistlib.dumps(metadata))
options = dict(method='developer-id', destination='upload', teamID=team, signingStyle='automatic',
               manageAppVersionAndBuildNumber=False, uploadSymbols=False)
(archive.parent/'upload.plist').write_bytes(plistlib.dumps(options))
PY
    xcodebuild -exportArchive -archivePath "$archive" -exportPath "$work/submission" \
      -exportOptionsPlist "$work/upload.plist" -allowProvisioningUpdates
    ;;
  collect)
    if [[ ! -d "$work/notarized/NodRelio.app" ]]; then
      xcodebuild -exportNotarizedApp -archivePath "$archive" -exportPath "$work/notarized"
    fi
    cp README.md LICENSE "$work/notarized/"
    (cd "$work/notarized" && ditto -c -k --keepParent --sequesterRsrc NodRelio.app ../release.zip && zip -q ../release.zip README.md LICENSE)
    mkdir -p dist
    cp "$work/release.zip" "dist/nodrelio-macos-$arch.zip"
    ;;
  *) exit 1 ;;
esac
