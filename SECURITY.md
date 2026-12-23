# Security policy

The current alpha is for testing and has not received an independent security audit. Use it only with trusted people and non-sensitive data.

## Report a vulnerability

Use [GitHub private vulnerability reporting](https://github.com/emachado9202/NodRelio/security/advisories/new). Provide the affected version, operating system, expected behavior and steps to reproduce with synthetic data. Keep addresses, verification codes, personal files and screenshots of private desktops out of public issues.

## Trust model

- The address identifies a running app. It does not establish the identity of a person. Confirm the session code over an independent channel. Decline unexpected requests.
- Every accepted session shows the main screen, including notifications. Close private apps before sharing.
- Remote input grants substantial authority. The operator can use your account, applications and file dialogs. Disabling the transfer protocol cannot prevent access to files through other applications. Prefer view only and stay present.
- File transfers require a local file or directory choice. Treat received content as untrusted. Avoid system folders and never run unexpected downloads.
- Public discovery and relay operators may observe network metadata, endpoint identifiers and timing. Peers can learn one another's network addresses. QUIC protects session traffic in transit.
- Use Disconnect or F12 with the window focused. Close NodRelio to stop listening and discard the temporary identity. Actions already taken by the other person cannot be undone by disconnecting.
