# NodRelio protocol v1

NodRelio uses an ephemeral iroh endpoint and ALPN `nodrelio/1`. The N0 preset provides discovery and relay connectivity. The address is the 32-byte public key interpreted as an unsigned big-endian integer, left-padded to 78 decimal digits. The UI groups digits in sixes.

## Session lifecycle

The viewer opens a bidirectional QUIC stream and sends the JSON string `"view"`. Messages have a four-byte big-endian length followed by the payload. JSON payloads are limited to 8192 bytes.

Both endpoints use the connection's TLS exporter with label `EXPORTER-NodRelio-verification-v1`, empty context and four output bytes. The UI displays the unsigned big-endian value modulo 100000000, zero-padded to eight digits. Participants compare the codes out of band.

The host has 90 seconds to approve sharing and choose control and file permissions. It replies with an Access object containing the booleans `control` and `files`. Declining or closing the session closes the connection. A session has no application duration cap.

## Data streams

- Host to viewer on the original stream carries length-prefixed JPEG frames. Unchanged frames are suppressed for up to two seconds. Compressed frames are capped at 4 MiB. Decoding enforces dimension and allocation limits.
- Viewer to host on the original stream carries JSON input events. Coordinates are normalized to the range 0–65535. The host rejects input when control is disabled.
- Each file offer or request opens a new bidirectional stream if enabled. A request asks the person at the other end to select a file. An offer contains a single file name and byte count. The recipient replies with a boolean after choosing a destination. On acceptance the sender streams the specified bytes and finishes its sending side. The receiver verifies the length and end of stream, publishes a temporary file without replacing an existing path and acknowledges completion.

The protocol is experimental. Use the same version on both computers. Coordinate incompatible changes by bumping the ALPN version.
