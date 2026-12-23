# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

NodRelio is an alpha, consent-based remote desktop and file transfer app (Rust, egui/eframe, iroh QUIC). The repository holds three independent components: the desktop app (root crate), the directory and relay service (`server/`), and the static website (`website/`).

## Commands

Desktop app, from the root:

```sh
cargo run --release --locked
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings   # required by CONTRIBUTING.md, not run in CI
cargo test --locked
cargo test --locked view_only_rejects_input          # single test by name substring
cargo build --release --locked
```

CMake is required to build the bundled Opus codec. Linux also needs the system packages listed in README.md under "Build from source".

`server/` is a separate crate with its own lockfile, not a workspace member. Run cargo from inside it:

```sh
cd server && cargo fmt --check && cargo test --locked
```

Website (Node 24), from `website/`:

```sh
npm ci && npm test && npm run build    # output in website/dist
```

CI selection rules: `python3 -B scripts/test_ci_scope.py`

### Opt-in tests

Default tests use local peers, temporary files and synthetic frames. The `#[ignore]` tests have preconditions, so do not run `-- --ignored` without a filter:

| Filter | Requires |
| --- | --- |
| `discover_by_number`, `presence_by_number` | Public iroh discovery network |
| `hosted_` | `NODRELIO_SERVER` pointing at your own service. Registers temporary keys |
| `virtual_display` | Linux, inside `xvfb-run`, with `NODRELIO_TEST_XVFB=1`. Captures the screen and injects input, so never run it on a real desktop |
| `update::tests::staged_release` | A release build packaged with `bash package.sh <platform>` into `dist/` |
| `update::tests::published_feed` | Checkout matching the latest release, with its files in `NODRELIO_RELEASE_DIR` |

## Desktop architecture

**Two halves joined by channels.** `main.rs` enters a tokio runtime and runs eframe inside it. `ui::App::new` spawns `net::run`, which owns the iroh endpoint. They communicate through:

- `net::Event` (mpsc, network to UI), drained in `App::poll`. A forwarding task calls `request_repaint` so events wake a hidden window. Events that need a decision carry `oneshot` senders (`approve`, `choose`, `stop`, `reply`). Dropping an unanswered `approve` declines the session, and dropping `stop` ends it.
- `App::logic` runs even when the window is hidden, minimized or covered, while `App::ui` does not. Event polling, tray actions, close handling and presence updates belong in `logic`. Input and drawing belong in `ui`.
- `dial` (mpsc, capacity 1), carrying a `directory::Target` for outgoing connections.
- `presence::Monitor`/`Worker` (watch channels), for the saved devices to probe and their status.
- `access::Gate`, a shared `Arc<Mutex<_>>` with the unattended password record and attempt limits.

**Connection flow in `net.rs`.** `serve` allows one desktop session at a time, while handshakes and presence replies stay responsive in separate bounded `JoinSet`s. `exchange` handles both the host and viewer sides: negotiate, approve or authenticate, then run `desktop` streaming alongside `files::transfers`. Session-wide cancellation comes from the `select!` in `session`.

**Protocol.** Viewers try ALPN `nodrelio/3` (adds voice calls), then `nodrelio/2` (adds OPAQUE password access), then `nodrelio/1` (manual approval only). Availability checks use a separate `nodrelio/presence/1` connection. `wire.rs` implements the length-prefixed framing. The 8-digit verification code and the OPAQUE context are both derived from the connection's TLS exporter. The full specification is in `docs/protocol.md`. Update it with any protocol change, and bump the ALPN version for incompatible ones.

**Voice calls** run inside a `nodrelio/3` session. `call.rs` holds the signaling state machine and owns the audio line, so ending the call or the session drops it and releases the microphone. `voice.rs` is the audio thread: echo cancellation, Opus and the adaptive playback buffer. `audio.rs` wraps the devices. `pace.rs` limits video and file traffic during a call, so new bulk traffic in a session must go through `Pace`.

**Addressing.** A device's identity is its public key, shown as a 78-digit decimal (`address.rs`). The 12-digit number is only a directory alias (`directory.rs`), never a credential. Recent devices store the key, not the number.

**Persistence.** UI preferences and history use eframe storage. The secret key and `access-v1.json` live in a private `identity` directory (`identity.rs`) guarded by a file lock. A second running instance therefore gets a temporary identity.

**Platform code** is split with `cfg` in `permissions.rs`, `tray.rs`, `update.rs` and `background.rs`. `launcher.rs` is Linux only. Changes there need checking against all CI platforms, since a local build compiles only one.

### Invariants to preserve

- Manual approval is the default, and corrupt access settings fall back to it. Nothing is captured before approval.
- The host enforces permissions itself: it rejects input when control is off, regardless of what the viewer sends.
- A microphone opens only after its owner calls or accepts, and remote input is ignored while a call rings on the host.
- Presence connections never prompt, enter the desktop handshake or create a recent entry.
- Received files never replace an existing path, and remote folders are never enumerated.
- `desktop::capture` is replaced by a synthetic frame under `cfg(test)`. Keep default tests away from the real display and input. `audio.rs` does the same for sound devices.

## Build-time configuration

- `NODRELIO_SERVER`: HTTPS origin of the directory and relay. Read at runtime first, then from the value compiled in. When unset, the app uses the public iroh test network and full addresses only. The server process requires the same variable.
- `NODRELIO_OFFICIAL`: compile-time flag set for release builds. Source builds default to manual update checks and link to releases instead of replacing themselves.

## Server

`server/src/main.rs` runs an iroh relay (port 9410) and an HTTP lookup API (port 9411) behind a TLS proxy, and refuses public bind addresses. Only an authenticated relay handshake can allocate a number. `/v1/lookup` is read-only. State is `directory.sqlite3` in the working directory. Deployment is described in `server/README.md`.

## Cross-component couplings

- Archive names from `package.sh` are also used in `website/build.mjs`, `src/update.rs` and the release scripts.
- `website/mark.svg` is the source for all icons and is embedded in the Linux launcher. Generated icons are committed. Regeneration steps are in `docs/releases.md`.
- `update-key.hex` is embedded in the app as the update trust anchor. The signed `updates.json` feed is served by the website.
- `scripts/ci_scope.py` maps changed paths to CI jobs, and unknown paths run the full suite. When adding a component or shared input, update it and its tests.

## Conventions

- Use English for source comments, issues, pull requests and documentation.
- Every change goes through a pull request to `main`, including release preparation. Release tags must point to a commit in the first-parent history of `main`. Follow `docs/releases.md`.
- Interface strings belong in `locales/en.json` and are read with `Language::text(key)`. New languages are registered in `LANGUAGES` in `src/i18n.rs`. Diagnostics from the network layer remain in English.
- Include `Cargo.lock` when dependencies change. Keep `sha2` on the `digest` version that `opaque-ke` uses (currently 0.10), since `access.rs` passes `sha2::Sha512` to it.
