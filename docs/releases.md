# Releasing NodRelio

GitHub Actions builds every package from a version tag, then signs and notarizes the Mac apps. Windows and Linux packages are unsigned. Contributor builds and pull requests need no Apple account. Protect tag creation, the workflows and the `release` environment.

## Preparing the release

Create a branch from the latest `main` and submit all changes, including the Cargo version and lockfile, in a pull request. Wait for required checks, resolve discussions and merge the pull request. Only then create the draft and tag. Use the resulting commit on `main`, even if the pull request was squashed or rebased.

Start with a clean checkout. Keep the same commit checked out through publication.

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

## Setting up Mac signing

Do this once, and again when the certificate expires or a credential is replaced.

1. In the repository settings, create an environment named `release`. Allow only the `main` branch and `v*` tags, and add a required reviewer. Leave **Prevent self-review** off if there is only one maintainer.
2. In Xcode, open **Settings → Accounts → Manage Certificates** and add a **Developer ID Application** certificate. Only the account holder can create it. A cloud-managed certificate has no private key to export.
3. In Keychain Access, export that certificate with its private key as a `.p12` file with a strong password.
4. In App Store Connect, open **Users and Access → Integrations** and create a team key with the Developer role. Download the `.p8` file and note the key ID and issuer ID.
5. Store the values as secrets of the `release` environment, not of the repository. Commands without a file ask for the value.

```sh
base64 -i certificate.p12 | gh secret set NODRELIO_APPLE_CERTIFICATE --env release
gh secret set NODRELIO_APPLE_CERTIFICATE_PASSWORD --env release
gh secret set NODRELIO_APPLE_API_KEY --env release < AuthKey.p8
gh secret set NODRELIO_APPLE_API_KEY_ID --env release
gh secret set NODRELIO_APPLE_API_ISSUER --env release
```

Keep one offline copy of both files in a password manager and delete the others.

The workflow also needs these repository secrets: `NODRELIO_APPLE_TEAM_ID` to select and verify the certificate, `NODRELIO_SERVER` for the HTTPS origin in official packages, and `NODRELIO_UPDATE_SIGNING_KEY` for update metadata. The team ID, certificate holder and origin are visible in the published apps.

Rehearse the signing without publishing anything. Approve the job when GitHub asks.

```sh
gh workflow run build.yml --ref main -f sign=true
```

`assets/NodRelio.entitlements` allows microphone access under the hardened runtime. `verify-macs.sh` fails if a signed app lost it.

## Publishing

Prepare English release notes and set `tag` to the Cargo version prefixed with v. Only the release maintainer can create version tags. Create a draft before pushing the matching annotated tag. For a stable release omit the prerelease flag.

```sh
git fetch origin main
bash scripts/check-release-source.sh
gh release create "$tag" --target "$(git rev-parse HEAD)" --draft --prerelease \
  --notes-file target/release-notes.md
git tag -a "$tag" -m "NodRelio $tag"
git push origin "refs/tags/$tag"
```

Only a new version tag push triggers publication. The workflow verifies that the tagged commit is in the first-parent history of `main` before building official packages and again before signing. This excludes intermediate commits on merged branches. The signing job then waits for approval. Check that the tag and commit are the expected ones before approving. The workflow signs and notarizes both Mac apps, verifies their architectures, signatures, team and tickets, signs the update manifest, attaches all packages to the draft and compares their digests before publishing. If checks fail, leave the release in draft while investigating. Confirm the published checksums, Gatekeeper results and Pages update feed before announcing the release.

From a checkout matching the latest published version, download the published files to a fresh directory and test the feed against the downloaded archive on your current platform.

```sh
export NODRELIO_RELEASE_DIR="$PWD/target/published-$tag"
gh release download "$tag" --dir "$NODRELIO_RELEASE_DIR"
cargo test --locked --release update::tests::published_feed -- --ignored
```
