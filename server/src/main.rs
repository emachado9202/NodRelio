//! Serve behind a TLS proxy, on private interfaces only.
use anyhow::{Context, Result, bail, ensure};
use axum::{
    Router,
    extract::{DefaultBodyLimit, State},
    http::StatusCode,
    routing::{get, post},
};
use iroh_base::EndpointId;
use iroh_relay::{
    http::ProtocolVersion,
    server::{
        Access, AccessControl, ClientRateLimit, ClientRequest, ConnectionId, QuicConfig,
        RelayConfig, RelayUrls, Server, ServerConfig,
    },
    tls::default_provider,
};
use rusqlite::{Connection, OptionalExtension};
use rustls::{
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    server::{ClientHello, ResolvesServerCert},
    sign::CertifiedKey,
};
use std::{
    env,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Debug)]
struct Window {
    start: Instant,
    remaining: usize,
    capacity: usize,
}
impl Window {
    fn new(capacity: usize) -> Self {
        Self {
            start: Instant::now(),
            remaining: capacity,
            capacity,
        }
    }
    fn take(&mut self) -> bool {
        if self.start.elapsed() >= Duration::from_secs(60) {
            *self = Self::new(self.capacity);
        }
        if self.remaining == 0 {
            return false;
        }
        self.remaining -= 1;
        true
    }
}

#[derive(Debug)]
struct Directory {
    db: Connection,
    allocations: Window,
    queries: Window,
}
impl Directory {
    fn open(db: Connection) -> Result<Self> {
        db.execute_batch(
            "PRAGMA synchronous=FULL;
            CREATE TABLE IF NOT EXISTS devices (
                id TEXT PRIMARY KEY NOT NULL,
                number TEXT NOT NULL UNIQUE CHECK(length(number)=12)
            );",
        )?;
        Ok(Self {
            db,
            allocations: Window::new(60),
            queries: Window::new(600),
        })
    }
    fn lookup(&self, value: &str) -> Result<Option<String>> {
        let sql = match value.len() {
            12 if value.bytes().all(|c| c.is_ascii_digit()) => {
                "SELECT id FROM devices WHERE number=?1"
            }
            64 if value.bytes().all(|c| c.is_ascii_hexdigit()) => {
                "SELECT number FROM devices WHERE id=?1"
            }
            _ => return Ok(None),
        };
        Ok(self
            .db
            .query_row(sql, [value], |row| row.get(0))
            .optional()?)
    }
    // Only the relay's authenticated handshake can allocate an address.
    fn register(&mut self, id: &str) -> Result<()> {
        if self.lookup(id)?.is_some() {
            return Ok(());
        }
        ensure!(self.allocations.take(), "Registration capacity reached");
        ensure!(
            self.db
                .query_row("SELECT COUNT(*) FROM devices", [], |r| r.get::<_, i64>(0))?
                < 100_000,
            "Directory full"
        );
        for _ in 0..8 {
            let number = rand::random_range(100_000_000_000u64..1_000_000_000_000).to_string();
            if self.db.execute(
                "INSERT INTO devices(id,number) VALUES(?1,?2) ON CONFLICT(number) DO NOTHING",
                [id, &number],
            )? == 1
            {
                return Ok(());
            }
        }
        bail!("Allocation failed")
    }
}

type Shared = Arc<Mutex<Directory>>;

#[derive(Debug)]
struct Admission {
    directory: Shared,
    connections: AtomicUsize,
}
impl AccessControl for Admission {
    async fn on_connect(&self, request: &ClientRequest) -> Access {
        let deny = Access::Deny { reason: None };
        if self.connections.load(Ordering::Relaxed) >= 64 {
            return deny;
        }
        let id = request.endpoint_id().to_string();
        let db = self.directory.clone();
        let result = tokio::task::spawn_blocking(move || db.lock().unwrap().register(&id)).await;
        if !matches!(result, Ok(Ok(()))) {
            return deny;
        }
        if self
            .connections
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < 64).then_some(n + 1)
            })
            .is_err()
        {
            return deny;
        }
        Access::Allow
    }
    fn on_disconnect(&self, _: EndpointId, _: ConnectionId) {
        self.connections.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn lookup(State(db): State<Shared>, body: String) -> Result<String, StatusCode> {
    let error = StatusCode::SERVICE_UNAVAILABLE;
    tokio::task::spawn_blocking(move || {
        let mut dir = db.lock().map_err(|_| error)?;
        if !dir.queries.take() {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        dir.lookup(&body)
            .map_err(|_| error)?
            .ok_or(StatusCode::NOT_FOUND)
    })
    .await
    .map_err(|_| error)?
}

/// Reads the certificate again from time to time, because the proxy that owns it renews it while
/// this service runs.
#[derive(Debug)]
struct Certificate {
    cert: PathBuf,
    key: PathBuf,
    current: Mutex<(Instant, Arc<CertifiedKey>)>,
}

impl Certificate {
    const REFRESH: Duration = Duration::from_secs(3600);

    fn open(cert: PathBuf, key: PathBuf) -> Result<Self> {
        let current = Mutex::new((Instant::now(), Arc::new(Self::read(&cert, &key)?)));
        Ok(Self { cert, key, current })
    }

    fn read(cert: &Path, key: &Path) -> Result<CertifiedKey> {
        let chain = CertificateDer::pem_file_iter(cert)
            .and_then(Iterator::collect)
            .with_context(|| format!("Could not read {}", cert.display()))?;
        let secret = PrivateKeyDer::from_pem_file(key)
            .with_context(|| format!("Could not read {}", key.display()))?;
        Ok(CertifiedKey::from_der(chain, secret, &default_provider())?)
    }

    fn get(&self, refresh: Duration) -> Option<Arc<CertifiedKey>> {
        let mut current = self.current.lock().ok()?;
        if current.0.elapsed() >= refresh {
            current.0 = Instant::now();
            match Self::read(&self.cert, &self.key) {
                Ok(new) => current.1 = Arc::new(new),
                Err(e) => eprintln!("Keeping the previous certificate: {e:#}"),
            }
        }
        Some(current.1.clone())
    }
}

impl ResolvesServerCert for Certificate {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        self.get(Self::REFRESH)
    }
}

/// Tells computers which public address they have, so that a session can leave the relay. It
/// answers over UDP and needs the certificate of the public hostname.
fn discovery(bind: SocketAddr, cert: PathBuf, key: PathBuf) -> Result<QuicConfig> {
    let tls = rustls::ServerConfig::builder_with_provider(default_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(Certificate::open(cert, key)?));
    let mut config = QuicConfig::new(bind);
    config.server_config = Some(tls);
    Ok(config)
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    let ip: IpAddr = env::var("BIND_IP")
        .unwrap_or_else(|_| "127.0.0.1".into())
        .parse()?;
    ensure!(
        ip.is_loopback() || matches!(ip,IpAddr::V4(addr) if addr.is_private()),
        "Use a private bind address"
    );
    let url = env::var("NODRELIO_SERVER")?;
    ensure!(url.starts_with("https://"), "Set the public HTTPS origin");
    let db = Directory::open(Connection::open("directory.sqlite3")?)?;
    let directory = Arc::new(Mutex::new(db));
    let mut config = ServerConfig::default();
    let mut relay = RelayConfig::new((ip, 9410));
    relay.min_protocol_version = ProtocolVersion::V3;
    relay.relay_urls = Some(RelayUrls::new([url.parse()?])?);
    relay.limits.client_rx = Some(ClientRateLimit::new(2_097_152.try_into()?));
    relay.access = Arc::new(Admission {
        directory: directory.clone(),
        connections: AtomicUsize::new(0),
    });
    config.relay = Some(relay);
    if let Ok(bind) = env::var("DISCOVERY_BIND") {
        let path = |name| env::var(name).with_context(|| format!("Set {name}"));
        let (cert, key) = (path("DISCOVERY_CERT")?, path("DISCOVERY_KEY")?);
        config.quic = Some(discovery(bind.parse()?, cert.into(), key.into())?);
    }
    let mut server = Server::spawn(config).await?;
    let app = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/v1/lookup", post(lookup))
        .layer(DefaultBodyLimit::max(64))
        .with_state(directory);
    let listener = tokio::net::TcpListener::bind((ip, 9411)).await?;
    tokio::select! {
        result = server.join() => result??,
        result = axum::serve(listener,app) => result?,
    }
    bail!("Unexpected service exit")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_unique_and_rate_limited() -> Result<()> {
        let mut d = Directory::open(Connection::open_in_memory()?)?;
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        d.register(&a)?;
        let n = d.lookup(&a)?.unwrap();
        assert_eq!(n.len(), 12);
        assert!((100_000_000_000..1_000_000_000_000).contains(&n.parse::<u64>()?));
        assert_eq!(d.lookup(&n)?, Some(a.clone()));
        d.register(&b)?;
        assert_ne!(d.lookup(&b)?, Some(n.clone()));
        d.allocations.remaining = 0;
        d.register(&a)?;
        assert_eq!(d.lookup(&a)?, Some(n));
        assert!(d.register(&"c".repeat(64)).is_err());
        assert_eq!(d.lookup("not a number")?, None);
        Ok(())
    }

    #[tokio::test]
    async fn computers_learn_their_address() -> Result<()> {
        use iroh::{
            Endpoint, RelayConfig as Relay, RelayMode, endpoint::presets, tls::CaTlsConfig,
        };
        let dir = tempfile::tempdir()?;
        let (cert, key) = (dir.path().join("cert.pem"), dir.path().join("key.pem"));
        let made = rcgen::generate_simple_self_signed(["localhost".into()])?;
        std::fs::write(&cert, made.cert.pem())?;
        std::fs::write(&key, made.signing_key.serialize_pem())?;
        let local: SocketAddr = "127.0.0.1:0".parse()?;
        let mut config = ServerConfig::default();
        config.relay = Some(RelayConfig::new(local));
        config.quic = Some(discovery(local, cert.clone(), key.clone())?);
        let server = Server::spawn(config).await?;
        let url = format!("http://localhost:{}", server.http_addr().unwrap().port());
        for enabled in [true, false] {
            let port = server.quic_addr().unwrap().port();
            let quic = enabled.then(|| iroh_relay::RelayQuicConfig::new(port));
            let ep = Endpoint::builder(presets::Minimal)
                .relay_mode(RelayMode::Custom(Relay::new(url.parse()?, quic).into()))
                .ca_tls_config(CaTlsConfig::custom_roots([made.cert.der().clone()]))
                .bind()
                .await?;
            // Seen from this server, the endpoint has a loopback address. It never lists one itself.
            let found =
                tokio::time::timeout(Duration::from_secs(if enabled { 10 } else { 2 }), async {
                    while !ep.addr().ip_addrs().any(|addr| addr.ip().is_loopback()) {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                })
                .await
                .is_ok();
            assert_eq!(found, enabled);
            ep.close().await;
        }

        let served = Certificate::open(cert.clone(), key.clone())?;
        let first = served.get(Duration::ZERO).unwrap().cert.clone();
        std::fs::write(&cert, "renewal in progress")?;
        assert_eq!(served.get(Duration::ZERO).unwrap().cert, first);
        let renewed = rcgen::generate_simple_self_signed(["localhost".into()])?;
        std::fs::write(&cert, renewed.cert.pem())?;
        assert_eq!(served.get(Duration::ZERO).unwrap().cert, first);
        std::fs::write(&key, renewed.signing_key.serialize_pem())?;
        assert_eq!(
            served.get(Duration::ZERO).unwrap().cert[0],
            *renewed.cert.der()
        );
        Ok(())
    }
}
