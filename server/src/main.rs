//! Serve behind a TLS proxy, on private interfaces only.
use anyhow::{Result, bail, ensure};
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
        Access, AccessControl, ClientRateLimit, ClientRequest, ConnectionId, RelayConfig,
        RelayUrls, Server, ServerConfig,
    },
};
use rusqlite::{Connection, OptionalExtension};
use std::{
    env,
    net::IpAddr,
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
    relay.limits.client_rx = Some(ClientRateLimit::new(1_048_576.try_into()?));
    relay.access = Arc::new(Admission {
        directory: directory.clone(),
        connections: AtomicUsize::new(0),
    });
    config.relay = Some(relay);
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
}
