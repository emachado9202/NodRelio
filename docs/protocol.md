# NodRelio desktop, terminal and presence protocols

NodRelio uses an iroh endpoint with a locally persisted secret key when available and desktop ALPN `nodrelio/3`, `nodrelio/2` or `nodrelio/1`. Source builds with no service configuration use the N0 preset for discovery and relay connectivity. The address is the 32-byte public key interpreted as an unsigned big-endian integer, left-padded to 78 decimal digits. The UI groups digits in sixes.

## Addressing in alpha 4

With a configured HTTPS origin, the client uses the Minimal preset, one custom relay, and relay protocol v3. It does not publish its relay address to the public discovery service. The authenticated relay handshake identifies the public key before the directory allocates a random 12-digit alias. A lookup maps the alias to the key. The client supplies that key and the configured relay to iroh for presence, desktop and terminal sessions. Direct IP transports remain enabled. The client asks the relay host for its own public address with iroh QUIC address discovery on UDP port 7842. Both sides exchange their addresses over the relayed connection and move the session to a direct path when their routers allow it. Otherwise it stays on the relay. A full address skips the directory lookup. Recent sessions retain the authenticated key.

The directory is trusted for initial alias resolution. A full address obtained independently can pin the intended key. Always compare the verification code during manual approval. See the [server documentation](../server/README.md) for lookup and retention behavior.

## Session negotiation

Desktop clients try ALPN `nodrelio/3`, then `nodrelio/2` and `nodrelio/1`. Version 1 remains manual only. Version 3 uses the version 2 negotiation and adds [voice calls](#voice-calls). After the initial view request on versions 2 and 3, the host sends a boolean indicating whether the password option is available. When false, the normal approval flow follows. When true, the viewer has 90 seconds to select Request or Password. A request uses the same manual flow as version 1. An authentication failure closes the connection.

Password sessions use the opaque-ke library with Ristretto255, TripleDH, SHA-512 and Argon2. Registration occurs locally on the host. The credential identifier is the device public key. The OPAQUE context is a 32-byte TLS exporter value for this connection with label `EXPORTER-NodRelio-OPAQUE-v1` and empty context. Three binary length-prefixed messages carry the credential request, response and finalization. Each message is capped at 1024 bytes. The exchange times out after 20 seconds. The host checks that the active registration still matches before granting its saved permissions.

The host limits attempts globally across peers. Each challenge counts even if the viewer disconnects. The first four attempts impose a one-second minimum interval, then 60 seconds between attempts until successful authentication, password replacement or app restart. Manual approval remains available during cooldown.

## Manual session lifecycle

The viewer opens a bidirectional QUIC stream and sends the JSON string `"view"`. Messages have a four-byte big-endian length followed by the payload. JSON payloads are limited to 8192 bytes.

Both endpoints use the connection's TLS exporter with label `EXPORTER-NodRelio-verification-v1`, empty context and four output bytes. The UI displays the unsigned big-endian value modulo 100000000, zero-padded to eight digits. Participants compare the codes out of band.

The host has 90 seconds to approve sharing and choose control and file permissions. It replies with an Access object containing the booleans `control` and `files`. Declining or closing the session closes the connection. A session has no application duration cap.

## Data streams

- Host to viewer on the original stream carries length-prefixed JPEG frames. Unchanged frames are suppressed for up to two seconds. The host captures the next frame only after the connection has taken the previous one, so frames do not queue on a slow path. Outside calls it lowers the size and quality of frames that take over 200 ms to send, raises them again below 60 ms, and sends a sharper copy once the screen is still. Frames have priority over files. Compressed frames are capped at 4 MiB. Decoding enforces dimension and allocation limits.
- Viewer to host on the original stream carries JSON input events. Coordinates are normalized to the range 0–65535. Either side may skip a pointer position that is directly followed by a newer one. The host rejects input when control is disabled.
- Each file offer or request opens a new bidirectional stream if enabled. A request asks the person at the other end to select a file. An offer contains a single file name and byte count. The recipient replies with a boolean after choosing a destination. On acceptance the sender streams the specified bytes and finishes its sending side. The receiver verifies the length and end of stream, publishes a temporary file without replacing an existing path and acknowledges completion.

## Project terminal v1

A terminal connection uses ALPN `nodrelio/terminal/1` exclusively. It occupies the same single session slot as a desktop connection. There is no desktop fallback. The viewer opens one bidirectional stream and sends the JSON string `"terminal"`. The host returns JSON `null` and closes if project access is off. Otherwise it returns a boolean for password availability. The method selection, code verification, OPAQUE exchange and attempt limits follow desktop version 2. Password access requires an explicit local grant for the current registration. The host checks its project setting again after authorization.

The host starts the locally selected agent on a pseudoterminal in the authorized folder. On success it sends a JSON object such as `{"name":"Demo","agent":"Codex"}`. The agent is `Codex` or `Claude`. Startup failure sends JSON `null`. The viewer cannot send a launch command, arguments or a directory. No desktop, voice or file streams run in this mode.

The initial grid is 28 rows by 96 columns. All frames retain the four-byte big-endian length prefix. After startup the stream carries binary payloads.

- Host to viewer sends 1 through 32768 bytes of PTY output per frame. The receiver interprets VT sequences locally.
- Viewer to host sends byte 0 followed by 1 through 16384 bytes of terminal input, or byte 1 followed by two big-endian unsigned 16-bit integers for rows (6–120) and columns (30–300). Invalid frames end the session.

Either endpoint may close the session. The host stops the CLI process on disconnect. Output and key events use bounded queues. The host mirrors the terminal locally for observation.

## Voice calls

Calls exist only inside an approved `nodrelio/3` session. Each side opens one unidirectional stream for call signals after access is granted. Signals are length-prefixed JSON values, `{"Ring":id}`, `{"Accept":id}` and `{"End":id}`, where the caller picks a random 32-bit id. `End` declines, cancels or finishes a call. Signals for another id are ignored, except that a side without that call answers `Ring` or `Accept` with `End` when it cannot take it. If both sides ring at once they are connected with the larger id. Ringing stops after 45 seconds. A new ring within five seconds of a decline is refused.

Speech travels in QUIC datagrams with a four-byte big-endian call id, a four-byte big-endian sequence number and one Opus packet of up to 400 bytes. Every packet holds 40 ms of mono audio at 48 kHz with in-band error correction. The sequence also advances for silent frames, which are not sent. Datagrams are discarded unless the receiver is in that call. The playback buffer starts at 80 ms, grows when packets arrive late and holds at most one second.

Every 500 ms during a call, each side compares the round-trip time and packet loss with recent values. It lowers or raises a shared limit for screen frames and files between 12 kB/s and 4 MB/s, and sets the speech bitrate to 12, 16 or 24 kbps. Lower limits also reduce the size and quality of screen frames. The limit only rises while traffic uses it. There is no rate limit outside calls. Endpoints use BBR congestion control so that frames already sent do not queue ahead of speech.

The protocol is experimental. Use the same version on both computers. Coordinate incompatible changes by bumping the ALPN version.

## Presence protocol v1

Availability uses a separate QUIC connection with ALPN `nodrelio/presence/1`. The responder opens one unidirectional stream, writes one byte and finishes the stream. Value 0 means available and 1 means busy, including pending session approval. The requester limits the reply to one byte and the entire check to seven seconds. Unknown replies, failed connections and timeouts are treated as unreachable. The badge is an observation at the time of the check and does not reserve the device.

The home screen checks saved outgoing devices every 45 seconds, with at most four concurrent checks. Manual refresh restarts the cycle. Leaving the home screen or disabling checks cancels pending probes. A presence connection never enters the desktop handshake and cannot create a recent entry. Older clients that only support `nodrelio/1` cannot answer presence queries.
