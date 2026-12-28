//! The short number is an alias, never an authentication credential.
use anyhow::{Context, Result, ensure};
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayConfig, RelayMode, RelayProtocolVersion, RelayUrl,
    endpoint::{Builder, presets},
};
use iroh_relay::RelayQuicConfig;
use reqwest::{Client, Url};
use std::time::Duration;

#[derive(Clone, Default)]
pub struct Network(Option<Service>);

#[derive(Clone)]
struct Service {
    relay: RelayUrl,
    lookup: Url,
    http: Client,
}

#[derive(Clone, Copy)]
pub enum Target {
    Key(EndpointId),
    Number([u8; 12]),
}

impl Target {
    pub fn parse(input: &str) -> Result<Self> {
        let digits: String = input.chars().filter(|c| !c.is_whitespace()).collect();
        if digits.len() == 12 && digits.bytes().all(|c| c.is_ascii_digit()) {
            return Ok(Self::Number(digits.as_bytes().try_into()?));
        }
        Ok(Self::Key(crate::address::parse(&digits)?))
    }
}

impl Network {
    pub fn configured() -> Result<Self> {
        let value = std::env::var("NODRELIO_SERVER")
            .ok()
            .or_else(|| option_env!("NODRELIO_SERVER").map(str::to_owned));
        match value.as_deref().map(str::trim) {
            None | Some("") => Ok(Self::default()),
            Some(value) => Self::hosted(value),
        }
    }
    fn hosted(value: &str) -> Result<Self> {
        let origin = Url::parse(value)?;
        ensure!(
            origin.scheme() == "https"
                && origin.host_str().is_some()
                && origin.username().is_empty()
                && origin.password().is_none()
                && origin.path() == "/"
                && origin.query().is_none()
                && origin.fragment().is_none(),
            "Expected an HTTPS origin"
        );
        let _ = iroh_relay::tls::default_provider()
            .as_ref()
            .clone()
            .install_default();
        let http = Client::builder()
            .https_only(true)
            .timeout(Duration::from_secs(7))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self(Some(Service {
            relay: origin.as_str().parse()?,
            lookup: origin.join("v1/lookup")?,
            http,
        })))
    }
    pub fn builder(&self) -> Builder {
        if let Some(service) = &self.0 {
            // The relay host also tells each computer its public address over UDP. Without that a
            // session between two home networks could never leave the relay.
            let discovery = Some(RelayQuicConfig::default());
            let config = RelayConfig::new(service.relay.clone(), discovery);
            Endpoint::builder(presets::Minimal)
                .relay_mode(RelayMode::Custom(config.into()))
                .min_relay_protocol_version(RelayProtocolVersion::V3)
        } else {
            Endpoint::builder(presets::N0)
        }
    }
    pub fn route(&self, id: EndpointId) -> EndpointAddr {
        let addr = EndpointAddr::new(id);
        match &self.0 {
            Some(s) => addr.with_relay_url(s.relay.clone()),
            None => addr,
        }
    }
    async fn lookup(&self, body: String) -> Result<String> {
        let s = self.0.as_ref().context("No directory configured")?;
        let mut response = s
            .http
            .post(s.lookup.clone())
            .body(body)
            .send()
            .await?
            .error_for_status()?;
        let mut out = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(out.len() + chunk.len() <= 64, "Invalid directory reply");
            out.extend_from_slice(&chunk);
        }
        Ok(String::from_utf8(out)?)
    }
    pub fn has_directory(&self) -> bool {
        self.0.is_some()
    }
    pub async fn number(&self, id: EndpointId) -> Result<String> {
        let n = self.lookup(id.to_string()).await?;
        ensure!(
            n.len() == 12 && n.bytes().all(|v| v.is_ascii_digit()),
            "Invalid short address"
        );
        Ok(format!("{} {} {} {}", &n[..3], &n[3..6], &n[6..9], &n[9..]))
    }
    pub async fn resolve(&self, target: Target) -> Result<EndpointId> {
        match target {
            Target::Key(id) => Ok(id),
            Target::Number(bytes) => {
                let key = self.lookup(String::from_utf8(bytes.to_vec())?).await?;
                ensure!(
                    key.len() == 64 && key.bytes().all(|v| v.is_ascii_hexdigit()),
                    "Invalid key"
                );
                Ok(key.parse()?)
            }
        }
    }
}

#[test]
fn formats_and_origins() {
    assert!(matches!(
        Target::parse("123 456 789 012"),
        Ok(Target::Number(_))
    ));
    assert!(Target::parse("12345678901a").is_err());
    let key = iroh::SecretKey::generate().public();
    assert!(
        matches!(Target::parse(&crate::address::format(key)),Ok(Target::Key(other)) if key==other)
    );
    for bad in [
        "http://localhost",
        "https://user:password@example.org",
        "https://example.org/path",
        "https://example.org/?x=1",
    ] {
        assert!(Network::hosted(bad).is_err());
    }
}

#[tokio::test]
#[ignore = "connects to a configured relay and registers temporary keys"]
async fn hosted_relay() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(50), async {
        let net = Network::configured()?;
        ensure!(net.has_directory(), "Set NODRELIO_SERVER");
        let bind = || {
            net.builder()
                .clear_ip_transports()
                .alpns(vec![crate::presence::ALPN.to_vec()])
        };
        let secret = iroh::SecretKey::generate();
        let host = bind().secret_key(secret.clone()).bind().await?;
        let client = bind().bind().await?;
        tokio::join!(host.online(), client.online());
        let number = net.number(host.id()).await?;
        let peer = net.resolve(Target::parse(&number)?).await?;
        assert_eq!(peer, host.id());
        let (status, reply) =
            tokio::join!(crate::presence::check(&client, net.route(peer)), async {
                let c = host.accept().await.context("no request")?.await?;
                crate::presence::reply(c, false).await
            });
        reply?;
        assert_eq!(status?, crate::presence::Status::Available);
        host.close().await;
        let host = bind().secret_key(secret).bind().await?;
        host.online().await;
        assert_eq!(net.number(host.id()).await?, number);
        tokio::join!(client.close(), host.close());
        Ok::<_, anyhow::Error>(())
    })
    .await?
}
