# NodRelio

[![Build and test](https://github.com/emachado9202/NodRelio/actions/workflows/build.yml/badge.svg)](https://github.com/emachado9202/NodRelio/actions/workflows/build.yml)
[![License AGPL-3.0-only](https://img.shields.io/badge/license-AGPL--3.0--only-blue)](LICENSE)

NodRelio is a Rust desktop app for helping someone at another computer. Share the main display, grant mouse and keyboard control, or exchange individual files. Each session starts with local approval. There is no account or built-in session time limit.

**Alpha software.** Use it on test machines with people you trust. Anyone with remote control can operate your applications, including file dialogs. Read the [security notes](SECURITY.md) before connecting.

[Download the latest alpha](https://github.com/emachado9202/NodRelio/releases) · [Contribute](CONTRIBUTING.md) · [Report a bug](https://github.com/emachado9202/NodRelio/issues/new)

![NodRelio home screen with four sample recent devices showing availability and a favorite](docs/home.png)

## Install

Download the archive for each computer from [Releases](https://github.com/emachado9202/NodRelio/releases), check its SHA-256 digest against SHA256SUMS and extract it. The archives are portable and do not install a background service.

| System | Archive | Start |
| --- | --- | --- |
| Windows x64 | nodrelio-windows-x86_64.zip | Open NodRelio.exe |
| macOS on Apple silicon | nodrelio-macos-arm64.zip | Open NodRelio.app |
| macOS on Intel | nodrelio-macos-x86_64.zip | Open NodRelio.app |
| Linux x64 | nodrelio-linux-x86_64.tar.gz | Run `./nodrelio` in an X11 session |

Windows builds are unsigned. macOS builds have an ad hoc signature and are not notarized. Your OS may block them. You can also [build from source](#build-from-source). On macOS the host needs Screen Recording permission to share and Accessibility permission to enable control. Restart after granting permissions if prompted. The Linux binary targets Ubuntu 24.04 with X11 and PipeWire libraries. Wayland hosting is experimental.

## Start a session

1. Open NodRelio on both computers and wait for **Online**.
2. On the computer sharing its screen, click **Copy address** and send the number through a trusted channel.
3. On the other computer, paste it into **Connect to a computer** and click **Connect**.
4. Compare the eight digits displayed on both computers over a trusted call. Decline if the codes differ or you did not expect a request.
5. On the sharing computer, confirm the match and click **Share screen**. The default is view only. Select **Mouse and keyboard** or **File transfers** beforehand to grant those permissions for this session.
6. Click inside the remote image to type. Use **Disconnect** or press **F12** while the NodRelio window has focus to end the session.

With file transfers enabled, either person can use **Send file** or **Request file**. The sender chooses a file and the recipient chooses a folder. Requests never enumerate remote folders. Transfers are limited to 4 GiB per file. Existing files are preserved. Choose a simple name with letters, digits, spaces, dots, underscores, hyphens or parentheses.

## Reconnect to a recent device

After the other person approves an outgoing session, the computer appears under **Recent sessions**. Select its card to send a new request. The host still needs to approve every session. The screenshot above uses sample devices.

- The star keeps favorites at the front. The menu lets you rename a device locally, copy its full address or remove it. Hover over a card to see the address. The history holds 12 devices, including up to 11 favorites.
- A green **Available** badge means NodRelio answered and can accept a request. Amber **Busy** means the app is connecting or handling another session. Red **Unreachable** means the check failed. A network problem or an older release can also cause this result. You can still try connecting.
- Checks run on the home screen every 45 seconds. Use **Refresh** for an immediate check, or turn off **Check recent devices automatically** in Settings to stop outgoing checks. The app still answers incoming status queries.
- Use alpha 2 or later on both computers. After upgrading from alpha 1, copy the new address once. Earlier sessions were never stored and cannot be imported.

## How it works

The 78-digit address encodes a public key in decimal. Spaces are optional. NodRelio stores its identity in the local user profile so the address survives restarts. If the key is unavailable or another instance holds it, the app shows a temporary address. The separate verification code is bound to the current connection.

[Obtain a source copy](https://github.com/emachado9202/NodRelio) and see [the protocol](docs/protocol.md) for details. NodRelio uses iroh's public discovery and relay services and tries to establish a direct QUIC path. Availability and performance depend on those services and your network. No separate NodRelio server is required.

This release supports one session and one display at a time. It streams JPEG frames up to 1600 × 1000 at a target of 10 fps. Basic text, navigation keys, mouse buttons, dragging and vertical scrolling are supported. Global shortcuts, clipboard sync, audio, unattended access and resumable transfers are outside this alpha.

## Build from source

Install stable Rust and the native build tools for your OS. Use Xcode Command Line Tools on macOS or Visual Studio Build Tools with Desktop development with C++ on Windows.

On Ubuntu 24.04 install the build dependencies first.

```sh
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libclang-dev libxcb1-dev libxrandr-dev libdbus-1-dev libpipewire-0.3-dev libwayland-dev libxkbcommon-dev libgl1-mesa-dev libxtst-dev libxdo-dev
```

```sh
git clone https://github.com/emachado9202/NodRelio.git
cd NodRelio
cargo run --release --locked
```

## Contributing and license

The interface and project documentation are in English. See [the contribution guide](CONTRIBUTING.md) for testing, localization and pull requests. NodRelio is licensed under the [GNU Affero General Public License version 3 only](LICENSE).
