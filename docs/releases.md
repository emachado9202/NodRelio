# Releasing NodRelio

Release maintainers use Xcode on a trusted Mac to sign and notarize both archives. Contributor builds and pull requests need no Apple account. Keep the release machine, keychain, tag creation permissions and GitHub Actions workflows protected. Never distribute the Xcode archives or logs.

## Preparing the release

Create a branch from the latest `main` and submit all changes, including the Cargo version and lockfile, in a pull request. Wait for required checks, resolve discussions and merge the pull request. Only then prepare signed artifacts. Use the resulting commit on `main`, even if the pull request was squashed or rebased.

Start with a clean checkout on the signing Mac. Keep the same commit checked out through publication.

```sh
git switch main
git pull --ff-only origin main
bash scripts/check-release-source.sh
```

## Icons

The source is `website/mark.svg`. Commit the generated assets so contributors can build without installing design tools. To regenerate them on macOS with Node.js and iconutil, run the following from the repository root.

```sh
npm install --prefix target/icons --no-save @resvg/resvg-js@2.6.2
NODE_PATH="$PWD/target/icons/node_modules" node scripts/icons.cjs
```

## Signing outside GitHub

Sign in to Xcode with Developer ID distribution privileges and install CMake and the Rust targets `aarch64-apple-darwin` and `x86_64-apple-darwin`. Supply these variables to the local process through a private environment. Keep credentials in Xcode and the login keychain.

- `NODRELIO_APPLE_TEAM_ID` selects the signing team. The team's public ID and certificate holder are visible in distributed signatures.
- `NODRELIO_SERVER` sets the HTTPS origin. Recipients can inspect it in the app.
- `NODRELIO_BUILD_NUMBER` is a unique increasing numeric build number.

Configure the GitHub Actions secrets `NODRELIO_APPLE_TEAM_ID` for signature verification, `NODRELIO_SERVER` for Linux and Windows packages, and `NODRELIO_UPDATE_SIGNING_KEY` for update metadata. No Apple private key, Apple password or App Store Connect token belongs in CI.

Build from the exact release commit. `assets/NodRelio.entitlements` allows microphone access under the hardened runtime. `verify-macs.sh` fails if the exported app lost it. Xcode may provision a managed certificate and uploads each app to Apple's notarization service.

```sh
bash scripts/apple-release.sh submit arm64
bash scripts/apple-release.sh submit x86_64
```

After notarization, collect each completed archive. If Apple is still processing it, retry only the collect step.

```sh
bash scripts/apple-release.sh collect arm64
bash scripts/apple-release.sh collect x86_64
bash scripts/verify-macs.sh
```

## Publishing

Prepare English release notes and set `tag` to the Cargo version prefixed with v. Only the release maintainer can create version tags. Create a draft before pushing the matching annotated tag. For a stable release omit the prerelease flag.

```sh
git fetch origin main
bash scripts/check-release-source.sh
gh release create "$tag" --target "$(git rev-parse HEAD)" --draft --prerelease \
  --notes-file target/release-notes.md dist/nodrelio-macos-{arm64,x86_64}.zip
git tag -a "$tag" -m "NodRelio $tag"
git push origin "refs/tags/$tag"
```

Only a new version tag push triggers publication. The workflow verifies that the tagged commit is in the first-parent history of `main` before building official packages and again before signing. This excludes intermediate commits on merged branches. The workflow tests the packaged icons, retrieves the two Mac archives from the draft, verifies their architectures, signatures, team and notarization, signs the update manifest, and compares release asset digests before publishing. If checks fail, leave the release in draft while investigating. Confirm the published checksums, Gatekeeper results and Pages update feed before announcing the release.

From a checkout matching the latest published version, download the published files to a fresh directory and test the feed against the downloaded archive on your current platform.

```sh
export NODRELIO_RELEASE_DIR="$PWD/target/published-$tag"
gh release download "$tag" --dir "$NODRELIO_RELEASE_DIR"
cargo test --locked --release update::tests::published_feed -- --ignored
```
