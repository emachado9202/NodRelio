# Privacy policy

This policy covers the official NodRelio downloads, the address service they use and the project website. Last updated January 1, 2027.

NodRelio has no accounts, advertising, analytics or telemetry. The app does contact other systems, some of them as soon as it starts. This page lists them.

## What the app sends

| When | Where | What |
| --- | --- | --- |
| While the app is open, including in the tray | NodRelio address service | Your device's public key, so that others can reach it. The service also sees your IP address and connection times. |
| When you connect to a 12-digit number | NodRelio address service | The number you entered |
| During a desktop session | The other computer | The selected screen, input, file data and digests, explicitly shared clipboard text, computer audio and speech that you share, and your network address |
| During a project terminal session | The other computer | The project name, agent, terminal input and output, terminal size and network address |
| On the home screen, every 45 seconds | Your saved recent devices | A short status check that can reveal your network address |
| At startup and every six hours while idle | GitHub Pages | A request for the update list. GitHub sees your IP address and the app version. |
| When you download an update or click **Star on GitHub** | GitHub | The request you chose to make |

Sessions are encrypted between the two computers. When a direct connection is not possible, the encrypted traffic passes through the address service. Its operator cannot read the content, but can see which devices communicate, when, and how much.

NodRelio does not record screens, terminal transcripts, input, files or calls. During a project session, both computers display terminal output, which may include paths, secrets or source code. The agent runs under the project owner's local account. It may save its own history and send prompts, file contents or other data to its provider and connected tools according to its configuration.

## What the address service stores

The maintainer runs the service on a rented server in the United States. It stores your device's public key and its 12-digit number, with no name, email or IP address. The record stays until the operator removes it. Daily backups are kept for about a week.

The service keeps no log of connections or lookups. The system logs of the server can contain IP addresses, for example of connections that its firewall blocked.

## What stays on your computer

The device's private key, your settings, the list of recent devices, project and executable paths and the optional password record are stored only on your computer. See the [security policy](SECURITY.md) for their locations.

Session diagnostics are shown locally. Interrupted v4 transfers may leave a hidden `.nodrelio-*.part` containing file data in the selected folder until resumed or deleted. Clipboard offers remain in session memory until replaced or dismissed. Text you choose to copy is subject to your system clipboard and its history settings.

## Your choices

- Turn off update checks in **Settings → Updates**.
- Turn off **Check recent devices automatically** in **Settings → General**.
- Choose **Quit NodRelio** to disconnect from the address service.
- [Build the app](README.md#build-from-source) for [your own server](server/README.md). A build without a configured server uses the public [iroh](https://www.iroh.computer/) test network instead of the NodRelio service.
- To have your record deleted, [open an issue](https://github.com/emachado9202/NodRelio/issues/new). Issues are public, so leave out your number and address until the maintainer replies with a private way to send them. The app registers again if you open it afterwards.

## Website

The website is hosted on GitHub Pages and sets no cookies. GitHub receives your IP address when you visit it and when you download a release. The [GitHub privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement) applies to GitHub's services.

## Changes and questions

Changes to this policy appear in the [history of this file](https://github.com/emachado9202/NodRelio/commits/main/PRIVACY.md). For questions, [open an issue](https://github.com/emachado9202/NodRelio/issues/new).
