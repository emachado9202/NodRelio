# Security policy

The current alpha is for testing and has not received an independent security audit. Use it only with trusted people and non-sensitive data.

## Report a vulnerability

Use [GitHub private vulnerability reporting](https://github.com/emachado9202/NodRelio/security/advisories/new). Provide the affected version, operating system, expected behavior and steps to reproduce with synthetic data. Keep addresses, verification codes, personal files and screenshots of private desktops out of public issues.

## Trust model

- The address identifies a local NodRelio identity. It does not establish the identity of a person. Confirm the session code over an independent channel. Decline unexpected requests.
- Every accepted session shows the main screen, including notifications. Close private apps before sharing.
- Remote input grants substantial authority. The operator can use your account, applications and file dialogs. Disabling the transfer protocol cannot prevent access to files through other applications. Prefer view only and stay present.
- File transfers require a local file or directory choice. Treat received content as untrusted. Avoid system folders and never run unexpected downloads.
- Public discovery and relay operators may observe network metadata, endpoint identifiers and timing. Peers can learn one another's network addresses. QUIC protects session traffic in transit.
- Use Disconnect or F12 with the window focused. Close NodRelio to stop listening. Actions already taken by the other person cannot be undone by disconnecting.

## Device identity and recent sessions

The private key is stored as a local file protected by user account permissions. Treat it like a credential. Never share it, commit it or copy it to another device. Deleting the identity file while the app is closed creates a new address on the next launch. Other people will need to update their saved addresses.

| Platform | Identity file |
| --- | --- |
| macOS | `~/Library/Application Support/NodRelio/identity/endpoint.key` |
| Windows | `%LOCALAPPDATA%\NodRelio\identity\endpoint.key` |
| Linux | `$XDG_DATA_HOME/nodrelio/identity/endpoint.key` (defaults to `~/.local/share/nodrelio/identity/endpoint.key`) |

The local history stores peer public addresses, optional names, favorites and their order. It does not store screen previews, verification codes or session permissions. Remove a card to forget the device. This does not revoke another person's copy of your public address.

Anyone with the address and a compatible client can query whether the app is available or busy. A check establishes a short encrypted connection and can reveal network addresses and timing to the peer. Disable automatic checks in Settings to avoid contacting your saved devices in the background. A successful status check grants no desktop or file permissions.
