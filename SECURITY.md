# Security policy

The current alpha is for testing and has not received an independent security audit. Use it only with trusted people and non-sensitive data.

## Report a vulnerability

Use [GitHub private vulnerability reporting](https://github.com/emachado9202/NodRelio/security/advisories/new). Provide the affected version, operating system, expected behavior and steps to reproduce with synthetic data. Keep addresses, verification codes, personal files and screenshots of private desktops out of public issues.

## Trust model

- The address identifies a local NodRelio identity. It does not establish the identity of a person. Confirm the session code over an independent channel. Decline unexpected requests.
- An accepted desktop session shows the selected display, including notifications. Close private apps before sharing.
- Remote input grants substantial authority. The operator can use your account, applications and file dialogs. Disabling the transfer protocol cannot prevent access to files through other applications. Prefer view only and stay present.
- A voice call needs an action from both people. A microphone opens only when its owner calls or accepts, and closes when the call or session ends. Speech uses the same encrypted connection. NodRelio does not record it. While a call rings on the shared computer, remote mouse and keyboard input is ignored so the other person cannot answer for you. Outside that moment, someone with remote control can operate NodRelio like any other application, including its call and mute buttons. Prefer view only if this matters to you.
- Computer sound and text clipboard offers require separate session grants. Playback capture may include audio from other apps. Inspect the source before sharing. Do not paste untrusted clipboard content into shells. The remote operator can interact with the app's buttons when granted control.
- An automatic reconnect establishes a fresh session. Check the new code and permissions again. Reject requests you did not expect.
- File transfers require a local file or directory choice. Treat received content as untrusted. Avoid system folders and never run unexpected downloads. Interrupted v4 transfers can leave a hidden partial copy in the destination. Use private folders, account for shared or synced storage and remove unwanted partials.
- Directory, proxy and relay operators may observe network metadata, endpoint identifiers and timing. The directory stores the device public key and short number until the operator removes the record. An address lookup can be redirected by a compromised directory. Confirm the full address independently for sensitive pairings. Peers can learn one another's network addresses. QUIC protects session traffic in transit.
- Use Disconnect or F12 with the window focused. Choose Quit NodRelio from the tray, or close the app with tray mode disabled, to stop listening. Actions already taken by the other person cannot be undone by disconnecting.

## Device identity and recent sessions

The private key is stored as a local file protected by user account permissions. Treat it like a credential. Never share it, commit it or copy it to another device. Deleting the identity file while the app is closed creates a new address on the next launch. Other people will need to update their saved addresses.

| Platform | Identity file |
| --- | --- |
| macOS | `~/Library/Application Support/NodRelio/identity/endpoint.key` |
| Windows | `%LOCALAPPDATA%\NodRelio\identity\endpoint.key` |
| Linux | `$XDG_DATA_HOME/nodrelio/identity/endpoint.key` (defaults to `~/.local/share/nodrelio/identity/endpoint.key`) |

The local history stores peer public addresses, optional names, favorites and their order. It does not store screen previews, verification codes or session permissions. Remove a card to forget the device. This does not revoke another person's copy of your public address.

Anyone with the address and a compatible client can query whether the app is available or busy. A check establishes a short encrypted connection and can reveal network addresses and timing to the peer. Disable automatic checks in Settings to avoid contacting your saved devices in the background. A successful status check grants no desktop or file permissions.

## Password sessions and background operation

Manual approval is the default. Only enable unattended access on a computer you own and administer. Anyone with the address and correct password can see your desktop while NodRelio is available and can use every capability you selected. Keep view-only access unless control is essential. Choose a unique, long passphrase and share it through a trusted channel.

The host stores an OPAQUE setup and registration record, its device ID and grants in `access-v1.json` alongside the identity key. Protect this file and its backups. An attacker who obtains the local secret files may attempt offline guesses. On the host, switch back to Manual to remove the registration. If you lose the password, quit the app and remove that file locally. Corrupt settings or a temporary identity default to manual approval. No passwords or proofs are stored in recents.

Closing the window ends the current session. With tray mode enabled the app keeps accepting new requests. Use Quit NodRelio to go offline. Turn off automatic startup before moving or uninstalling the app. The login entry does not grant administrative privileges or bypass the lock screen.

## Project access

Project sharing starts disabled and requires a persistent identity. NodRelio saves the agent choice, executable path, project directory and optional password registration identifier in `project-v1.json` beside the identity key. Disable sharing in **Settings → Project** to remove the grant. Password access for the desktop alone does not authorize a terminal session.

Treat terminal access as access to the local user account. The selected folder sets the working directory. NodRelio does not sandbox the agent. Someone operating the agent may approve commands, read secrets, modify files outside the project, use connected tools or incur provider charges. Choose a trusted project and executable. For stronger isolation use a separate OS account or VM with access only to the files and credentials you intend to share. Disconnect stops the agent. Completed changes and separately launched processes can persist.

## Software updates

Official desktop builds check the public GitHub Pages feed over HTTPS. Requests can reveal your IP address, app version and timing to GitHub. The client sends no NodRelio address or password to the feed. You can disable automatic checks under Settings → Updates. The app waits for explicit confirmation before downloading and again before installation.

The client verifies an Ed25519 signature over the exact payload string with the public key in `update-key.hex`. The payload identifies NodRelio, the version, and each platform archive by filename, length and SHA-256 digest. The app constructs package URLs under this repository's GitHub Releases and rejects invalid signatures, mismatched archives and non-newer versions. A stale feed can delay updates. A compromised signing key or trusted release workflow could authorize a malicious update.

Only the release job receives the signing key through `NODRELIO_UPDATE_SIGNING_KEY`. Protect tag creation and workflow changes. Never share the private key or include it in binaries, source, artifacts or logs. Forks must use their own update URL, package source and Ed25519 key pair before enabling in-place updates. Losing the signing key without a transition release requires users to install a new trust anchor manually.

The update signature authenticates the archive. Official macOS releases starting with alpha 6 also require a matching Developer ID signature and a stapled Apple notarization ticket. After alpha 7, a GitHub Actions job signs and notarizes the Mac apps. It reads the certificate and the App Store Connect key from the `release` environment, which must accept only `main` and version tags and require a maintainer’s approval. The job keeps them in a temporary keychain and folder. Anyone who can approve that job on a changed workflow could sign software as NodRelio, so review the commit before approving. Revoke the certificate and key with Apple if they leak. Windows executable signing remains separate. The updater does not request elevated permissions.
