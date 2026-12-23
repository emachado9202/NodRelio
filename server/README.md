# Self-hosting the NodRelio directory and relay

Build with stable Rust and a C compiler. The service uses SQLite in the working directory. Use an unprivileged service account with a private, persistent working directory and a restrictive umask. Protect backups like the original database.

```sh
cargo test --locked
cargo build --release --locked
export NODRELIO_SERVER=https://relay.example.org
export BIND_IP=127.0.0.1
umask 077
./target/release/nodrelio-server
```

Use the same HTTPS origin on the server and both clients. Only the reverse proxy should have access to TCP 9410 and 9411. Pick a private bind IP reachable from that proxy. The proxy must support WebSocket upgrades and preserve the negotiated subprotocol. A Caddy example follows.

```caddy
relay.example.org {
    header Cache-Control "no-store"
    @transport path /relay /ping
    handle @transport {
        reverse_proxy 127.0.0.1:9410 {
            header_up -X-Iroh-Relay-Client-Auth-V1
        }
    }
    @api path /healthz /v1/lookup
    handle @api {
        request_body {
            max_size 128
        }
        reverse_proxy 127.0.0.1:9411
    }
    handle {
        respond 404
    }
}
```

Test GET /healthz, then run the following from the desktop project root against your own service. These tests force relay routing and register temporary device keys. All screen and file data is synthetic.

```sh
NODRELIO_SERVER=https://relay.example.org cargo test --locked --release hosted_ -- --ignored
```

## Operation

- Each authenticated relay identity is assigned a unique random 12-digit number. Access to a desktop still uses the application's independent approval or password flow.
- POST /v1/lookup takes a 12-digit number or 64-character hexadecimal public key in the body and returns its counterpart. The directory has no listing route. Known identifiers are public and queries can be observed by the HTTPS operator. Avoid logging request bodies.
- The database contains only public keys and numbers. Entries persist even while devices are offline. Deleting the database breaks short addresses. Use SQLite's backup API and test restores. Run one instance per database.
- This is an open-registration alpha. The relay authenticates key ownership. It does not restrict enrollment to official builds. A modified client can use relay capacity. Budget and monitor traffic, use network-level abuse protection and restrict admission before scaling. There is no billing or monthly traffic cap.
- Per instance limits are 64 simultaneous relay connections, 1 MiB/s of relay input per client, 60 new identities and 600 lookups per minute across the service, and 100,000 stored identities. Direct peer traffic does not pass through these limits.
- A service outage can block new connections. There is no automatic failover to a third party when a server is configured.
