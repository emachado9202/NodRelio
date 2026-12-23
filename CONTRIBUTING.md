# Contributing to NodRelio

Bug reports, documentation, translations and patches are welcome. Use English for issues, pull requests and source comments. Report security concerns [privately](SECURITY.md).

## Workflow

1. Check existing issues. For protocol changes, open an issue describing compatibility and how users will give consent.
2. Create a short-lived branch from the latest `main` in your fork or the repository and [set up Rust](README.md#build-from-source).
3. Make a focused change and add a regression test. Include Cargo.lock if dependencies changed.
4. Run the checks below. Open a pull request against `main` describing user-visible changes, tested systems and limitations. Use disposable addresses and synthetic data in screenshots.
5. Keep the branch up to date, resolve review conversations and wait for all required checks to pass. Every change, including maintainer and release preparation work, goes through a pull request.

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo build --release --locked
```

The default tests use local peers, temporary files and synthetic frames. They do not capture a live desktop or inject input. To explicitly test public address discovery with temporary identities, run the following command.

```sh
cargo test --locked discover_by_number -- --ignored
```

Linux CI also runs a separate opt-in capture and input test inside a disposable Xvfb display. Keep this test isolated from personal desktops.

For a manual test, use two machines you control. Decline a session, verify the default view-only behavior, then grant control and type into a scratch document. Test both directions of a file transfer, reject an offer, try a duplicate name and interrupt a transfer. Confirm that disconnecting stops screen delivery and control. Include the OS, display scaling and session type in the report.

## How CI selects checks

Every pull request must pass **CI checks**. The `changes` job lists the selected checks in its summary. A pull request touching several components runs the combined set. Renames count as both a deletion and an addition.

| Changed files | Checks |
| --- | --- |
| Desktop Rust code, root Cargo files, shared artwork or translations | Linux, Windows and both Mac architectures |
| Linux launcher, Windows icon or Mac icon | Affected platforms only |
| Server code and server Cargo files | Server formatting and tests |
| Website, Pages workflow or `docs/home.png` | Website tests and preview build. Pages builds and deploys after merge |
| `website/mark.svg` | Website and Linux |
| Release scripts | Release tooling checks without signing. Shared packaging changes also run desktop builds |
| Documentation only | Selection tests and package document checks |
| CI selection logic, build workflow or unrecognized paths | Full suite |

Version tags and manual **Build and test** runs always select the full suite. Only an eligible version tag push can publish a release. A manual run on `main` can also rehearse Mac signing without publishing. When adding a new component or shared input, update [the selection rules](scripts/ci_scope.py) and run `python3 -B scripts/test_ci_scope.py`.

## Dependency updates

Dependabot checks the desktop app, server, website and GitHub Actions separately each Monday. Each component gets at most one open version update pull request grouping all dependencies, including major upgrades. Security fixes are grouped separately per component so they can arrive while a version update is under review.

## Localization

The default catalog is [locales/en.json](locales/en.json). Create a UTF-8 JSON file using the same keys and register its language tag, native name and embedded file in LANGUAGES in [src/i18n.rs](src/i18n.rs). Settings lists registered languages and stores the chosen tag. Unknown languages and missing entries fall back to English.

Use whole messages and stable keys. Keep protocol values independent of visible labels. Test the smallest window size and check long translations. Native file dialogs follow the operating system. Diagnostic messages from the transport and OS may remain in English.

## Releases

Maintainers update the Cargo version and lockfile in a pull request. After it merges, follow the [release guide](docs/releases.md) to tag the resulting commit on `main`. The publishing job requires all builds to pass and a maintainer’s approval to sign the Mac apps. Never add signing credentials or private connection details to the repository.

Contributions are accepted under AGPL-3.0-only. Include attribution and license information for any third-party assets.
