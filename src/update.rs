//! Verify signed release metadata before choosing a package. The feed never supplies URLs.
use anyhow::{Context, Result, ensure};
use ring::signature;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

const FEED: &str = "https://emachado9202.github.io/NodRelio/updates.json";
const RELEASES: &str = "https://github.com/emachado9202/NodRelio/releases";
const PUBLIC_KEY: &str = include_str!("../update-key.hex");
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
pub const OFFICIAL: bool = option_env!("NODRELIO_OFFICIAL").is_some();
pub static RESTART: OnceLock<PathBuf> = OnceLock::new();

#[derive(Deserialize)]
struct Envelope {
    payload: String,
    signature: String,
}
#[derive(Deserialize)]
struct Manifest {
    app: String,
    version: String,
    packages: HashMap<String, Package>,
}
#[derive(Deserialize, Clone, Debug)]
struct Package {
    size: u64,
    sha256: String,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: Version,
    name: &'static str,
    package: Package,
}
impl Release {
    pub fn notes(&self) -> String {
        format!("{RELEASES}/tag/v{}", self.version)
    }
    pub fn size(&self) -> u64 {
        self.package.size
    }
    fn verify(&self, bytes: &[u8]) -> Result<()> {
        ensure!(
            bytes.len() as u64 == self.package.size
                && hex::encode(Sha256::digest(bytes)) == self.package.sha256,
            "Invalid package"
        );
        Ok(())
    }
}

fn package() -> Result<&'static str> {
    use std::env::consts::{ARCH, OS};
    Ok(match (OS, ARCH) {
        ("macos", "aarch64") => "nodrelio-macos-arm64.zip",
        ("macos", "x86_64") => "nodrelio-macos-x86_64.zip",
        ("windows", "x86_64") => "nodrelio-windows-x86_64.zip",
        ("linux", "x86_64") => "nodrelio-linux-x86_64.tar.gz",
        _ => anyhow::bail!("Unsupported platform"),
    })
}

fn parse(data: &[u8], key: &[u8], current: &Version) -> Result<Option<Release>> {
    let envelope: Envelope = serde_json::from_slice(data)?;
    signature::UnparsedPublicKey::new(&signature::ED25519, key)
        .verify(
            envelope.payload.as_bytes(),
            &hex::decode(envelope.signature)?,
        )
        .map_err(|_| anyhow::anyhow!("Invalid release signature"))?;
    let mut manifest: Manifest = serde_json::from_str(&envelope.payload)?;
    let version = Version::parse(&manifest.version)?;
    ensure!(
        manifest.app == "NodRelio" && version.build.is_empty(),
        "Wrong application or version"
    );
    if version.cmp_precedence(current).is_le()
        || (current.pre.is_empty() && !version.pre.is_empty())
    {
        return Ok(None);
    }
    let name = package()?;
    let package = manifest.packages.remove(name).context("Missing platform")?;
    ensure!(
        (1..=128 * 1024 * 1024).contains(&package.size)
            && hex::decode(&package.sha256)?.len() == 32,
        "Invalid metadata"
    );
    Ok(Some(Release {
        version,
        name,
        package,
    }))
}

fn client() -> Result<reqwest::Client> {
    let _ = iroh_relay::tls::default_provider()
        .as_ref()
        .clone()
        .install_default();
    Ok(reqwest::Client::builder()
        .https_only(true)
        .user_agent(concat!("NodRelio/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::limited(4))
        .build()?)
}

pub async fn check() -> Result<Option<Release>> {
    let mut response = client()?
        .get(FEED)
        .timeout(Duration::from_secs(20))
        .send()
        .await?
        .error_for_status()?;
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(data.len() + chunk.len() <= 16384, "Oversized feed");
        data.extend_from_slice(&chunk);
    }
    parse(
        &data,
        &hex::decode(PUBLIC_KEY.trim())?,
        &Version::parse(CURRENT)?,
    )
}

pub async fn download(release: &Release, progress: impl Fn(u64)) -> Result<Vec<u8>> {
    let url = format!("{RELEASES}/download/v{}/{}", release.version, release.name);
    let mut response = client()?
        .get(url)
        .timeout(Duration::from_secs(300))
        .send()
        .await?
        .error_for_status()?;
    let mut data = Vec::with_capacity(release.size() as usize);
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            data.len() + chunk.len() <= release.size() as usize,
            "Oversized download"
        );
        data.extend_from_slice(&chunk);
        progress(data.len() as u64);
    }
    release.verify(&data)?;
    Ok(data)
}

pub struct Staged {
    _temp: tempfile::TempDir,
    source: PathBuf,
    destination: PathBuf,
    executable: PathBuf,
}
impl Staged {
    pub fn prepare(release: &Release, bytes: &[u8]) -> Result<Self> {
        release.verify(bytes)?;
        let executable = std::env::current_exe()?.canonicalize()?;
        Self::stage(&executable, bytes)
    }

    fn stage(executable: &Path, bytes: &[u8]) -> Result<Self> {
        #[cfg(target_os = "macos")]
        let destination = {
            ensure!(
                executable.ends_with("Contents/MacOS/NodRelio")
                    && !executable.to_string_lossy().contains("/AppTranslocation/"),
                "Install the application first"
            );
            let bundle = executable.ancestors().nth(3).context("No app bundle")?;
            ensure!(
                bundle.extension().is_some_and(|e| e == "app"),
                "Invalid app bundle"
            );
            bundle.to_owned()
        };
        #[cfg(not(target_os = "macos"))]
        let destination = executable.to_owned();
        let dir = destination.parent().context("No install folder")?;
        let temp = tempfile::Builder::new()
            .prefix(".nodrelio-update-")
            .tempdir_in(dir)?;
        let source = unpack(temp.path(), bytes)?;
        Ok(Self {
            _temp: temp,
            source,
            destination,
            executable: executable.to_owned(),
        })
    }

    pub fn install(self) -> Result<PathBuf> {
        #[cfg(target_os = "macos")]
        {
            use std::{ffi::CString, os::unix::ffi::OsStrExt};
            let from = CString::new(self.source.as_os_str().as_bytes())?;
            let to = CString::new(self.destination.as_os_str().as_bytes())?;
            // SAFETY: both paths remain NUL terminated for the duration of the atomic swap.
            if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_SWAP) } != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
        }
        #[cfg(target_os = "linux")]
        fs::rename(&self.source, &self.destination)?;
        #[cfg(windows)]
        {
            // Preserve a fallback if Windows moves the running executable but rejects the copy.
            let backup = self._temp.path().join("original.exe");
            fs::copy(&self.destination, &backup)?;
            if let Err(error) = self_replace::self_replace(&self.source) {
                if !self.destination.exists() && fs::rename(&backup, &self.destination).is_err() {
                    let _ = self._temp.keep();
                }
                return Err(error.into());
            }
        }
        Ok(self.executable)
    }
}

#[cfg(target_os = "macos")]
fn unpack(dir: &Path, bytes: &[u8]) -> Result<PathBuf> {
    use std::process::Command;
    let file = dir.join("package.zip");
    fs::write(&file, bytes)?;
    let app = dir.join("NodRelio.app");
    ensure!(
        Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(&file)
            .arg(dir)
            .status()?
            .success(),
        "Invalid archive"
    );
    ensure!(
        app.join("Contents/MacOS/NodRelio").is_file()
            && Command::new("/usr/bin/codesign")
                .args(["--verify", "--strict"])
                .arg(&app)
                .status()?
                .success(),
        "Invalid bundle"
    );
    Ok(app)
}

#[cfg(any(windows, target_os = "linux"))]
fn unpack(dir: &Path, bytes: &[u8]) -> Result<PathBuf> {
    use std::io::{Cursor, Read};
    fn extract(reader: impl Read, dir: &Path) -> Result<PathBuf> {
        let path = dir.join("new-executable");
        let mut out = fs::File::create_new(&path)?;
        const LIMIT: u64 = 256 * 1024 * 1024;
        let size = std::io::copy(&mut reader.take(LIMIT + 1), &mut out)?;
        ensure!((1..=LIMIT).contains(&size), "Invalid binary size");
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::PermissionsExt;
            out.set_permissions(fs::Permissions::from_mode(0o755))?;
        }
        out.sync_all()?;
        Ok(path)
    }
    #[cfg(windows)]
    {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
        extract(archive.by_name("NodRelio.exe")?, dir)
    }
    #[cfg(target_os = "linux")]
    {
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(Cursor::new(bytes)));
        for entry in archive.entries()? {
            let entry = entry?;
            if entry.header().entry_type().is_file()
                && matches!(entry.path()?.to_str(), Some("nodrelio" | "./nodrelio"))
            {
                return extract(entry, dir);
            }
        }
        anyhow::bail!("Missing executable")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use serde_json::json;

    #[test]
    fn signature_platform_version_and_integrity() -> Result<()> {
        let doc = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
        let signer = Ed25519KeyPair::from_pkcs8(doc.as_ref()).unwrap();
        let key = signer.public_key().as_ref();
        let bytes = b"update fixture";
        let manifest = json!({"app":"NodRelio","version":"0.1.0-alpha.10","packages":{
            (package()? ):{"size":bytes.len(),"sha256":hex::encode(Sha256::digest(bytes))}
        }});
        let signed = |data: serde_json::Value| {
            let payload = data.to_string();
            let sig = hex::encode(signer.sign(payload.as_bytes()).as_ref());
            json!({"signature":sig,"payload":payload}).to_string()
        };
        let feed = signed(manifest.clone());
        let current = Version::parse("0.1.0-alpha.9")?;
        let release = parse(feed.as_bytes(), key, &current)?.unwrap();
        assert_eq!(release.version.to_string(), "0.1.0-alpha.10");
        release.verify(bytes)?;
        assert!(release.verify(b"update fixturE").is_err());
        assert!(release.verify(&bytes[1..]).is_err());
        assert!(parse(feed.as_bytes(), key, &release.version)?.is_none());
        assert!(parse(feed.as_bytes(), key, &Version::parse("0.1.0-alpha.11")?)?.is_none());
        assert!(parse(feed.as_bytes(), key, &Version::parse("0.0.9")?)?.is_none());
        assert!(parse(feed.as_bytes(), &[0; 32], &current).is_err());
        assert!(
            parse(
                feed.replace("alpha.10", "alpha.99").as_bytes(),
                key,
                &current
            )
            .is_err()
        );
        for (field, value) in [
            ("app", json!("different")),
            ("version", json!("../../bad")),
            ("packages", json!({})),
        ] {
            let mut bad = manifest.clone();
            bad[field] = value;
            assert!(parse(signed(bad).as_bytes(), key, &current).is_err());
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires an archive produced by package.sh"]
    fn staged_release() -> Result<()> {
        let data = fs::read(Path::new("dist").join(package()?))?;
        let sandbox = tempfile::tempdir()?;
        #[cfg(target_os = "macos")]
        let file = sandbox.path().join("NodRelio.app/Contents/MacOS/NodRelio");
        #[cfg(not(target_os = "macos"))]
        let file = sandbox.path().join("NodRelio");
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(&file, b"old")?;
        assert!(Staged::stage(&file, b"not a valid package").is_err());
        assert_eq!(fs::read(&file)?, b"old");
        let staged = Staged::stage(&file, &data)?;
        #[cfg(not(windows))]
        {
            let path = staged.install()?;
            assert_eq!(path, file);
            assert!(fs::metadata(&file)?.len() > 100_000);
        }
        #[cfg(windows)]
        {
            assert_eq!(
                fs::read(staged.source)?,
                fs::read("target/release/nodrelio.exe")?
            );
        }
        Ok(())
    }

    #[tokio::test]
    #[ignore = "checks the deployed signed feed and package"]
    async fn published_feed() -> Result<()> {
        let data = client()?
            .get(FEED)
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        let release = parse(
            &data,
            &hex::decode(PUBLIC_KEY.trim())?,
            &Version::parse("0.1.0-alpha.5")?,
        )?
        .context("Missing published update")?;
        assert_eq!(release.version.to_string(), CURRENT);
        let bytes = download(&release, |_| {}).await?;
        let folder = std::env::var_os("NODRELIO_RELEASE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("dist"));
        assert_eq!(bytes, fs::read(folder.join(package()?))?);
        assert!(check().await?.is_none());
        Ok(())
    }
}
