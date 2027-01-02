# NodRelio

[![Build and test](https://github.com/emachado9202/NodRelio/actions/workflows/build.yml/badge.svg)](https://github.com/emachado9202/NodRelio/actions/workflows/build.yml)
[![License AGPL-3.0-only](https://img.shields.io/badge/license-AGPL--3.0--only-blue)](LICENSE)

NodRelio is a Rust desktop app for helping someone at another computer. Choose a display to share, grant mouse and keyboard control, talk over a voice call, exchange individual files or work in a remote project terminal. Manual approval is the default. Device owners can also enable password access. There is no account or built-in session time limit.

**Alpha software.** Use it on test machines with people you trust. Anyone with remote control can operate your applications, including file dialogs. Read the [security notes](SECURITY.md) before connecting.

[Website](https://emachado9202.github.io/NodRelio/) · [Download the latest alpha](https://emachado9202.github.io/NodRelio/#downloads) · [Contribute](CONTRIBUTING.md) · [Report a bug](https://github.com/emachado9202/NodRelio/issues/new)

![NodRelio home screen with four sample recent devices showing availability and a favorite](docs/home.png)

## Install

Download the archive for each computer from [Releases](https://github.com/emachado9202/NodRelio/releases), check its SHA-256 digest against SHA256SUMS and extract it. The archives are portable. Background operation and login registration are opt-in.

| System | Archive | Start |
| --- | --- | --- |
| Windows x64 | nodrelio-windows-x86_64.zip | Open NodRelio.exe |
| macOS on Apple silicon | nodrelio-macos-arm64.zip | Open NodRelio.app |
| macOS on Intel | nodrelio-macos-x86_64.zip | Open NodRelio.app |
| Linux x64 | nodrelio-linux-x86_64.tar.gz | Run `./nodrelio` in an X11 session |

Official macOS archives starting with alpha 6 are signed with Developer ID and notarized by Apple. Move NodRelio.app to Applications before opening it. Windows builds are unsigned and may trigger a SmartScreen prompt. You can also [build from source](#build-from-source). On macOS the host needs Screen Recording permission to share and Accessibility permission to enable control. Restart after granting permissions if prompted. The Linux binary targets Ubuntu 24.04 with X11 and PipeWire libraries. Wayland hosting is experimental.

### Desktop icons

On Windows, extract the ZIP before opening NodRelio.exe. The app icon is embedded in the executable. On Linux, place the binary in a permanent location, open **Settings → General** and select **Add to applications menu**. This saves the launcher and icons under your user data directory without administrator privileges. Repeat after moving the executable. An extracted Linux executable may still show a generic file icon. Use the launcher for the branded icon.

## Updates

If you have alpha 4 or earlier, install the latest version manually. Official builds starting with alpha 5 check for updates at startup and every six hours while idle. Go to **Settings → Updates** to change this preference or check now. Source builds default to manual checks and link to releases instead of replacing your build.

When an update appears on the home screen, review **Release notes**, choose **Later** or select **Download update**. When verification finishes, choose **Install & restart** while disconnected. Closing the app before installing discards the staged package. In tray mode, open the window to see the notice. If the app folder is read-only, use the manual download link. Settings, device identity and history are stored separately from the application.

Alpha builds can receive newer prereleases and stable versions. Stable builds ignore prereleases. The updater verifies a signed release manifest and the archive digest. See the [update trust model](SECURITY.md#software-updates).

## Start a session

1. Use the same official release on both computers. Open NodRelio and wait for **Online** and the 12-digit number.
2. On the computer sharing its screen, click **Copy address** and send the number through a trusted channel.
3. On the other computer, paste it into **Connect to a computer** and click **Connect**.
4. Compare the eight digits displayed on both computers over a trusted call. Decline if the codes differ or you did not expect a request.
5. On the sharing computer, confirm the match and click **Share screen**. The default is view only. Select a display and grant only the permissions needed. **Mouse and keyboard**, **File transfers**, clipboard offers and computer sound are separate choices. Older clients offer fewer choices.
6. Click inside the remote image to type. Use **Disconnect** or press **F12** while the NodRelio window has focus to end the session.

With file transfers enabled, either person can use **Send file** or **Request file**. The sender chooses a file and the recipient chooses a folder. Requests never enumerate remote folders. Transfers are limited to 4 GiB per file. Each direction has its own progress and cancel button. Wait for delivery confirmation. When both computers support version 4, interrupted transfers keep a hidden `.nodrelio-*.part` in the selected folder. To resume, send the same file from the same device and accept it into the same folder. Delete unwanted partials after disconnecting. Resuming may temporarily use space for both the partial and the completed file. Existing files are preserved. Choose a simple name with letters, digits, spaces, dots, underscores, hyphens or parentheses.

## Project terminal

Project terminal requires alpha 9 or later on both computers. The agent runs on the computer that owns the project. Your other computer only needs NodRelio.

1. On the project computer, install and sign in to Codex CLI or Claude Code. Click **Set up project terminal** on the home screen or open **Settings → Project**.
2. Select the agent, check the detected executable and click **Choose project folder**. Use **Locate CLI** if needed. Select `codex` or `claude` on macOS and Linux, or the native `codex.exe` or `claude.exe` on Windows. Click **Enable project terminal**.
3. On the other computer, choose **Project terminal** under **Connect to a computer**. Enter the address and click **Connect**, or select a recent device. For a normal screen session choose **Remote desktop**.
4. Compare the verification codes. The project computer shows the agent and folder before you click **Start agent**. The remote window accepts keyboard input, paste and scroll. The project computer shows a read-only preview. **Disconnect** or **F12** ends the session and stops the agent. Each connection starts a new CLI process.

Starting with Alpha 11, the agent's interactive terminal fills the session window. Drag over text and choose **Copy selection**, or click **Copy screen** to copy the visible text. Use **Paste** to send clipboard text. When the agent requests mouse input, clicks and the scroll wheel go to its interface. Hold Shift while scrolling to browse local history where available. Resize the window or use **−** and **+** to adjust the grid.

If you see **Starting** for more than a few seconds, check that the CLI runs and is signed in on the project computer. NodRelio skips Codex's startup update check for the remote process to avoid a blank screen. Update the CLI locally as usual. No Codex configuration file is changed.

Only share with someone you trust with your account. The folder sets the starting directory. The agent can run commands and access other files with your local permissions. See [Project access](SECURITY.md#project-access).

For unattended use, configure a password in **Settings → Access** first. That password already permits desktop viewing. Under **Project**, explicitly allow the password for the selected agent and save. Replacing the password requires enabling this option again. Use **Disable** to remove project access.

## Voice calls

During a desktop session, either person can press **Call**. The other computer plays a ringtone, brings NodRelio to the front and shows **Accept** and **Decline**. An unanswered call stops after 45 seconds. During the call you can mute your microphone, choose a different microphone or speaker under **Sound**, and hang up without ending the session. Set your usual devices in **Settings → Sound**.

Your microphone turns on only after you accept a call, or after the other person answers yours. Calls end with the session. They need alpha 7 or later on both computers. With an older version the session works as before and the button is hidden.

Speech uses about 25 to 45 kbps in each direction while someone talks and almost nothing during silence. On a slow connection, NodRelio lowers the screen quality and slows file transfers during a call to keep speech clear. Echo and noise reduction are always on. Headphones still give the best result. macOS asks for microphone permission on the first call.

## Settings

### General

Enable **Keep NodRelio in the system tray** to stay available after closing the window. Closing ends a pending or active session. New manual requests bring the approval window forward. Use **Show NodRelio** or **Quit NodRelio** from the system tray or macOS menu bar.

**Start in the tray when I sign in** registers an optional login service for the current user. Turn it off to remove the registration. Move the app to a permanent location before enabling it. The service runs in a signed-in desktop session through a macOS LaunchAgent, Windows user startup entry or Linux XDG autostart. Linux needs a StatusNotifierItem-compatible tray. If the tray cannot be created, the window stays accessible. Login before the desktop starts and unlocking the OS are outside the app's scope.

After three sessions of at least a minute, and no sooner than three days after the first start, the home screen may ask for a GitHub star. Nothing is sent unless you click **Star on GitHub**. The button uses GitHub CLI if it is signed in on that computer, and opens the project page otherwise. **Later** waits at least two weeks and for more sessions. **Don’t ask again** is permanent.

### Access

**Manual** is the default. To allow password sessions on a device you own, choose **Set up unattended access**, enter a unique passphrase of 15–128 characters twice, select the permissions and save. Screen viewing is included. Mouse and keyboard control and file transfers are optional. Password sessions display a visible connection indicator and Disconnect button.

On a second device running the same version, connect to the host and choose **Request access** for manual approval or **Connect with password**. A valid password starts a session with the saved permissions. The password is never remembered by the viewer. Use **Switch to Manual and remove password** on the host to revoke future password access. The app must be running. Legacy peers can request manual approval only.

### Permissions

Check screen sharing and input permissions on the host. macOS exposes permission requests and links to the corresponding System Settings panels. Approve changes there and restart NodRelio if necessary. Windows reports access to the interactive desktop. Linux checks X11 and XTEST. These checks cannot guarantee access to every window or override OS restrictions.

## Reconnect to a recent device

After a successful outgoing session, the computer appears under **Recent sessions**. Select its card to connect again. Each new connection requires manual approval or a valid password if the host has enabled unattended access. The screenshot above uses sample devices.

- The star keeps favorites at the front. The menu lets you rename a device locally, copy its full address or remove it. Hover over a card to see the address. The history holds 12 devices, including up to 11 favorites.
- A green **Available** badge means NodRelio answered and can accept a request. Amber **Busy** means the app is connecting or handling another session. Red **Unreachable** means the check failed. A network problem or an older release can also cause this result. You can still try connecting.
- Checks run on the home screen every 45 seconds. Use **Refresh** for an immediate check, or turn off **Check recent devices automatically** in Settings to stop outgoing checks. The app still answers incoming status queries.
- Upgrade both computers to alpha 4 or later and use the same service. Cards remember full device identities so the short number does not need to be resolved again.

## How it works

Official builds since alpha 4 use a dedicated directory and relay. The directory assigns a 12-digit number to each authenticated device key. **Copy full address** copies the original 78-digit public key in decimal. Either format works on the same service. Spaces are optional. The verification code is separate and changes for each connection.

Keep the device identity file private. If it is unavailable or another instance holds it, the app shows a temporary address. If the directory is slow or unavailable, the full address remains available.

NodRelio uses iroh to establish encrypted QUIC sessions. It can route through a relay and upgrade to a direct connection when possible. Direct connections between different networks need alpha 8 or later on both computers. The session bar shows **Direct** or **Relayed** and the response time. Availability and performance depend on the relay, the network and the devices. See the [protocol](docs/protocol.md) and [server setup](server/README.md).

### Desktop controls

One computer can share one display at a time. The host can change displays and pause control without ending the session. Switching displays pauses remote control until the host resumes it. Disconnecting the selected monitor ends capture.

On two version 4 desktops, open **Diagnostics** for the encoder, frame rate, traffic, packet loss, route changes and local processing times. Video targets up to 1920 × 1080 and 30 fps with H.264. An idle screen produces fewer frames. The host tries VideoToolbox on macOS or Media Foundation on Windows and can fall back to OpenH264 software encoding. Linux uses software encoding. Choose **Use JPEG** for compatibility. Older desktops keep JPEG at up to 1600 × 1000 and 10 fps.

- **Shortcuts** sends common key combinations while control is granted. Local keyboard shortcuts may be intercepted by your OS. Paste on the remote desktop uses its own clipboard.
- **Send clipboard text** offers up to 64 KiB of text. The other person can copy it locally or dismiss it. This never pastes or executes the received text.
- **Computer sound** shares the host's playback, including notifications. It pauses during voice calls. macOS needs system audio recording permission and an output-only device. Windows uses WASAPI loopback. Linux requires `parec` from `pulseaudio-utils` with a PulseAudio or compatible PipeWire playback monitor.
- After an established v4 desktop connection times out or resets, the viewer schedules one retry to the same peer key. Cancel during the countdown or press F12. A new connection requires fresh approval or password entry. Calls, file offers and terminals never restart automatically.

## Build from source

Install stable Rust, CMake and the native build tools for your OS. Use Xcode Command Line Tools and `brew install cmake` on macOS, or Visual Studio Build Tools with Desktop development with C++ on Windows. CMake builds the bundled Opus audio codec. A C++ compiler builds OpenH264. Review [video dependency notices](VIDEO-NOTICES.md) before distributing builds.

On Ubuntu 24.04 install the build dependencies first.

```sh
sudo apt-get update
sudo apt-get install -y build-essential pkg-config cmake libasound2-dev libclang-dev libxcb1-dev libxrandr-dev libdbus-1-dev libpipewire-0.3-dev libwayland-dev libxkbcommon-dev libgl1-mesa-dev libxtst-dev libxdo-dev
```

```sh
git clone https://github.com/emachado9202/NodRelio.git
cd NodRelio
cargo run --release --locked
```

### Network configuration

For development without configuration, the app uses the public iroh test network with full addresses only. To use your own server, set `NODRELIO_SERVER` to its HTTPS origin on both devices at launch or build time. The runtime value takes precedence. Builds using different networks may not reach each other. Official release builds receive the origin from a GitHub Actions secret during packaging. The destination is visible to users of those binaries. Never embed credentials in this value.

## Code signing policy

Mac packages are signed with Developer ID and notarized. Windows packages are not signed yet. The [code signing policy](docs/code-signing.md) lists who approves releases and what gets signed.

## Privacy

NodRelio has no accounts, analytics or telemetry. It contacts the NodRelio address service while it is open, checks saved devices, and looks for updates on GitHub. The [privacy policy](PRIVACY.md) explains what each one can see and how to turn them off.

## Contributing and license

The interface and project documentation are in English. See [the contribution guide](CONTRIBUTING.md) for testing, localization and pull requests. NodRelio is licensed under the [GNU Affero General Public License version 3 only](LICENSE).

Maintainers can find icon regeneration, macOS signing and publication instructions in [Releasing NodRelio](docs/releases.md).
