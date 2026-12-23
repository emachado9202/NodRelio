# NodRelio desktop and presence protocols

NodRelio uses an iroh endpoint with a locally persisted secret key when available and ALPN `nodrelio/2` or `nodrelio/1`. Source builds with no service configuration use the N0 preset for discovery and relay connectivity. The address is the 32-byte public key interpreted as an unsigned big-endian integer, left-padded to 78 decimal digits. The UI groups digits in sixes.

## Addressing in alpha 4

With a configured HTTPS origin, the client uses the Minimal preset, one custom relay, and relay protocol v3. It does not publish its relay address to the public discovery service. The authenticated relay handshake identifies the public key before the directory allocates a random 12-digit alias. A lookup maps the alias to the key. The client supplies that key and the configured relay to iroh for both presence and desktop sessions. Direct IP transports remain enabled. A full address skips the directory lookup. Recent sessions retain the authenticated key.

The directory is trusted for initial alias resolution. A full address obtained independently can pin the intended key. Always compare the verification code during manual approval. See the [server documentation](../server/README.md) for lookup and retention behavior.

## Session negotiation

New clients try ALPN `nodrelio/2` first. Version 1 remains manual only. After the initial view request on version 2, the host sends a boolean indicating whether the password option is available. When false, the normal approval flow follows. When true, the viewer has 90 seconds to select Request or Password. A request uses the same manual flow as version 1. An authentication failure closes the connection.

Password sessions use the opaque-ke library with Ristretto255, TripleDH, SHA-512 and Argon2. Registration occurs locally on the host. The credential identifier is the device public key. The OPAQUE context is a 32-byte TLS exporter value for this connection with label `EXPORTER-NodRelio-OPAQUE-v1` and empty context. Three binary length-prefixed messages carry the credential request, response and finalization. Each message is capped at 1024 bytes. The exchange times out after 20 seconds. The host checks that the active registration still matches before granting its saved permissions.

The host limits attempts globally across peers. Each challenge counts even if the viewer disconnects. The first four attempts impose a one-second minimum interval, then 60 seconds between attempts until successful authentication, password replacement or app restart. Manual approval remains available during cooldown.

## Manual session lifecycle

The viewer opens a bidirectional QUIC stream and sends the JSON string `"view"`. Messages have a four-byte big-endian length followed by the payload. JSON payloads are limited to 8192 bytes.

Both endpoints use the connection's TLS exporter with label `EXPORTER-NodRelio-verification-v1`, empty context and four output bytes. The UI displays the unsigned big-endian value modulo 100000000, zero-padded to eight digits. Participants compare the codes out of band.

The host has 90 seconds to approve sharing and choose control and file permissions. It replies with an Access object containing the booleans `control` and `files`. Declining or closing the session closes the connection. A session has no application duration cap.

## Data streams

- Host to viewer on the original stream carries length-prefixed JPEG frames. Unchanged frames are suppressed for up to two seconds. Compressed frames are capped at 4 MiB. Decoding enforces dimension and allocation limits.
- Viewer to host on the original stream carries JSON input events. Coordinates are normalized to the range 0–65535. The host rejects input when control is disabled.
- Each file offer or request opens a new bidirectional stream if enabled. A request asks the person at the other end to select a file. An offer contains a single file name and byte count. The recipient replies with a boolean after choosing a destination. On acceptance the sender streams the specified bytes and finishes its sending side. The receiver verifies the length and end of stream, publishes a temporary file without replacing an existing path and acknowledges completion.

The protocol is experimental. Use the same version on both computers. Coordinate incompatible changes by bumping the ALPN version.

## Presence protocol v1

Availability uses a separate QUIC connection with ALPN `nodrelio/presence/1`. The responder opens one unidirectional stream, writes one byte and finishes the stream. Value 0 means available and 1 means busy, including pending session approval. The requester limits the reply to one byte and the entire check to seven seconds. Unknown replies, failed connections and timeouts are treated as unreachable. The badge is an observation at the time of the check and does not reserve the device.

The home screen checks saved outgoing devices every 45 seconds, with at most four concurrent checks. Manual refresh restarts the cycle. Leaving the home screen or disabling checks cancels pending probes. A presence connection never enters the desktop handshake and cannot create a recent entry. Older clients that only support `nodrelio/1` cannot answer presence queries.
