# Code signing policy

## Status

| Platform | Signature |
| --- | --- |
| macOS | Signed with the maintainer's Developer ID and notarized by Apple, starting with alpha 6 |
| Windows | Not signed yet. The project plans to apply to [SignPath Foundation](https://signpath.org/), which signs open-source software free of charge. This page will change if the application is accepted. |
| Linux | Not signed |

`SHA256SUMS` in each release lists the digest of every package. The app also checks a [separate signature](../SECURITY.md#software-updates) before it installs an update.

## Roles

| Role | Member |
| --- | --- |
| Committer and reviewer | [emachado9202](https://github.com/emachado9202) |
| Signing approver | [emachado9202](https://github.com/emachado9202) |

Changes from other contributors need a review by the maintainer. Everyone with one of these roles must use multi-factor authentication on GitHub and on the signing service.

## What gets signed

- Only NodRelio's own programs, built from this repository. Programs from other projects are not signed with its certificates.
- Only packages built by [GitHub Actions](../.github/workflows/build.yml) on GitHub-hosted runners, from a version tag in the history of `main`.
- Each release needs manual approval by the signing approver. See [Releasing NodRelio](releases.md).

## Privacy

The app connects to other systems as described in the [privacy policy](../PRIVACY.md).

## Report a problem

Report a signed file that looks altered or malicious through [private vulnerability reporting](https://github.com/emachado9202/NodRelio/security/advisories/new).
