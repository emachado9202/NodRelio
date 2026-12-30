//! An opt-in local password record. OPAQUE proves knowledge of the password
//! without transmitting it. Its context binds each proof to one QUIC connection.
use crate::{net::Access, terminal::Project, wire};
use anyhow::{Context, Result, ensure};
use iroh::{
    EndpointId,
    endpoint::{Connection, RecvStream, SendStream},
};
use opaque_ke::{
    CipherSuite, ClientLogin, ClientLoginFinishParameters, ClientRegistration,
    CredentialFinalization, CredentialRequest, CredentialResponse, ServerLogin,
    ServerLoginParameters, ServerRegistration, ServerSetup,
};
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

pub type Secret = Zeroizing<String>;

struct Suite;
impl CipherSuite for Suite {
    type OprfCs = opaque_ke::Ristretto255;
    type KeyExchange = opaque_ke::TripleDh<opaque_ke::Ristretto255, sha2::Sha512>;
    type Ksf = opaque_ke::argon2::Argon2<'static>;
}

#[derive(Serialize, Deserialize)]
struct Record {
    id: EndpointId,
    setup: ServerSetup<Suite>,
    registration: ServerRegistration<Suite>,
    access: Access,
}

#[derive(Serialize, Deserialize)]
struct ProjectGrant {
    id: EndpointId,
    project: Project,
    // A replacement password must never inherit unattended terminal access.
    registration: Option<[u8; 32]>,
}

fn registration_id(record: &Record) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(record.registration.serialize()).into()
}

#[derive(Default)]
struct State {
    project: Option<ProjectGrant>,
    path: Option<PathBuf>,
    id: Option<EndpointId>,
    record: Option<Arc<Record>>,
    failures: u32,
    retry: Option<Instant>,
}

#[derive(Clone, Default)]
pub struct Gate(Arc<Mutex<State>>);

fn read_private<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> Result<T> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.len() < 16 * 1024,
        "Invalid access settings"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            meta.permissions().mode() & 0o077 == 0,
            "Access settings must be private"
        );
    }
    Ok(serde_json::from_slice(&Zeroizing::new(fs::read(path)?))?)
}

fn save_private(path: &std::path::Path, value: &impl Serialize) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    file.write_all(&Zeroizing::new(serde_json::to_vec(value)?))?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

impl Gate {
    pub fn project(&self) -> Option<(Project, bool)> {
        let state = self.0.lock().unwrap();
        let grant = state.project.as_ref()?;
        let automatic = grant.registration.is_some()
            && grant.registration == state.record.as_deref().map(registration_id);
        Some((grant.project.clone(), automatic))
    }

    pub fn set_project(&self, project: Option<Project>, automatic: bool) -> Result<()> {
        let mut state = self.0.lock().unwrap();
        let id = state
            .id
            .context("A persistent device identity is required")?;
        let path = state
            .path
            .as_ref()
            .unwrap()
            .with_file_name("project-v1.json");
        if let Some(project) = project {
            project.validate()?;
            let registration = if automatic {
                Some(registration_id(
                    state.record.as_deref().context("Set a password first")?,
                ))
            } else {
                None
            };
            let grant = ProjectGrant {
                id,
                project,
                registration,
            };
            save_private(&path, &grant)?;
            state.project = Some(grant);
        } else {
            if path.try_exists()? {
                fs::remove_file(path)?;
            }
            state.project = None;
        }
        Ok(())
    }

    pub fn load(&self, dir: &std::path::Path, id: EndpointId) -> Result<()> {
        let path = dir.join("access-v1.json");
        let mut state = self.0.lock().unwrap();
        state.path = Some(path.clone());
        state.id = Some(id);
        let project_path = dir.join("project-v1.json");
        if project_path.try_exists()? {
            let grant: ProjectGrant = read_private(&project_path)?;
            ensure!(grant.id == id, "Project belongs to a different identity");
            state.project = Some(grant);
        }
        if path.try_exists()? {
            let record: Record = read_private(&path)?;
            ensure!(
                record.id == id,
                "Access record belongs to a different identity"
            );
            state.record = Some(Arc::new(record));
        }
        Ok(())
    }

    pub fn permissions(&self) -> Option<Access> {
        self.0.lock().unwrap().record.as_ref().map(|r| r.access)
    }

    pub fn manual(&self) -> Result<()> {
        let mut state = self.0.lock().unwrap();
        if let Some(path) = &state.path
            && path.try_exists()?
        {
            fs::remove_file(path)?;
        }
        state.record = None;
        Ok(())
    }

    pub fn configure(&self, password: &str, access: Access) -> Result<()> {
        ensure!(
            (15..=128).contains(&password.chars().count()) && !password.trim().is_empty(),
            "Use 15 to 128 characters"
        );
        let id = self
            .0
            .lock()
            .unwrap()
            .id
            .context("A persistent device identity is required")?;
        let setup = ServerSetup::<Suite>::new(&mut OsRng);
        let client = ClientRegistration::<Suite>::start(&mut OsRng, password.as_bytes())?;
        let server = ServerRegistration::start(&setup, client.message, id.as_bytes())?;
        let upload = client.state.finish(
            &mut OsRng,
            password.as_bytes(),
            server.message,
            Default::default(),
        )?;
        let record = Record {
            id,
            setup,
            registration: ServerRegistration::finish(upload.message),
            access,
        };
        let mut state = self.0.lock().unwrap();
        let path = state.path.as_ref().context("No access settings location")?;
        save_private(path, &record)?;
        state.record = Some(Arc::new(record));
        state.retry = None;
        state.failures = 0;
        Ok(())
    }

    fn attempt(&self) -> Result<Arc<Record>> {
        let mut state = self.0.lock().unwrap();
        let record = state
            .record
            .clone()
            .context("Password access is disabled")?;
        let now = Instant::now();
        ensure!(
            state.retry.is_none_or(|until| now >= until),
            "Please wait before retrying"
        );
        // Charge before sending a response, including attempts abandoned by the client.
        state.failures = state.failures.saturating_add(1);
        let delay = if state.failures < 5 { 1 } else { 60 };
        state.retry = Some(now + Duration::from_secs(delay));
        Ok(record)
    }

    pub async fn verify(
        &self,
        c: &Connection,
        tx: &mut SendStream,
        rx: &mut RecvStream,
    ) -> Result<Access> {
        let context = binding(c)?;
        let request = CredentialRequest::deserialize(&wire::read(rx, 1024).await?)?;
        let record = self.attempt()?;
        let params = || ServerLoginParameters {
            context: Some(context.as_slice()),
            ..Default::default()
        };
        let server = ServerLogin::<Suite>::start(
            &mut OsRng,
            &record.setup,
            Some(record.registration.clone()),
            request,
            record.id.as_bytes(),
            params(),
        )?;
        wire::write(tx, &server.message.serialize()).await?;
        let proof = CredentialFinalization::deserialize(&wire::read(rx, 1024).await?)?;
        server.state.finish(proof, params())?;
        let mut state = self.0.lock().unwrap();
        ensure!(
            state
                .record
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(r, &record)),
            "Authorization changed"
        );
        state.retry = None;
        state.failures = 0;
        Ok(record.access)
    }
}

fn binding(c: &Connection) -> Result<[u8; 32]> {
    let mut bytes = [0; 32];
    c.export_keying_material(&mut bytes, b"EXPORTER-NodRelio-OPAQUE-v1", b"")
        .map_err(|_| anyhow::anyhow!("Missing channel binding"))?;
    Ok(bytes)
}

pub async fn prove(
    c: &Connection,
    tx: &mut SendStream,
    rx: &mut RecvStream,
    password: Secret,
) -> Result<()> {
    let context = binding(c)?;
    let client = ClientLogin::<Suite>::start(&mut OsRng, password.as_bytes())?;
    wire::write(tx, &client.message.serialize()).await?;
    let response = CredentialResponse::deserialize(&wire::read(rx, 1024).await?)?;
    let proof = tokio::task::spawn_blocking(move || {
        let params = ClientLoginFinishParameters {
            context: Some(context.as_slice()),
            ..Default::default()
        };
        client
            .state
            .finish(&mut OsRng, password.as_bytes(), response, params)
            .map(|r| r.message.serialize())
    })
    .await??;
    wire::write(tx, &proof).await
}

#[test]
fn limit_attempts_and_reject_other_identities() -> Result<()> {
    let root = tempfile::tempdir()?;
    let id = iroh::SecretKey::generate().public();
    let gate = Gate::default();
    gate.load(root.path(), id)?;
    gate.configure("example credential for a unit test", Access::default())?;
    for _ in 0..5 {
        gate.0.lock().unwrap().retry = None;
        gate.attempt()?;
        assert!(gate.attempt().is_err());
    }
    assert!(gate.0.lock().unwrap().retry.unwrap() > Instant::now() + Duration::from_secs(55));
    let other = Gate::default();
    assert!(
        other
            .load(root.path(), iroh::SecretKey::generate().public())
            .is_err()
    );
    assert_eq!(other.permissions(), None);
    Ok(())
}
