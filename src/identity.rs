//! Keep the endpoint identity separate from the UI preferences and history.
use anyhow::{Result, ensure};
use iroh::SecretKey;
use std::{
    fs::{self, File},
    io::Write,
    path::Path,
};

pub struct Identity {
    pub key: SecretKey,
    pub directory: std::path::PathBuf,
    // Keep the lock across the endpoint's lifetime. A second process gets a temporary ID.
    _lock: File,
}

impl Identity {
    pub fn local() -> Option<Self> {
        #[cfg(windows)]
        let root =
            std::env::var_os("LOCALAPPDATA").map(|p| std::path::PathBuf::from(p).join("NodRelio"));
        #[cfg(not(windows))]
        let root = eframe::storage_dir("NodRelio");
        Self::open(&root?.join("identity")).ok()
    }

    fn open(dir: &Path) -> Result<Self> {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(true).create(dir)?;
        let meta = dir.symlink_metadata()?;
        ensure!(meta.is_dir(), "Invalid identity directory");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            ensure!(
                meta.permissions().mode() & 0o077 == 0,
                "Identity directory must be private"
            );
        }
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("lock"))?;
        lock.try_lock()?;
        let path = dir.join("endpoint.key");
        let key = if path.try_exists()? {
            let info = path.symlink_metadata()?;
            ensure!(info.is_file() && info.len() == 32, "Invalid identity");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                ensure!(
                    info.permissions().mode() & 0o077 == 0,
                    "Identity must be private"
                );
            }
            let bytes: [u8; 32] = fs::read(path)?
                .try_into()
                .map_err(|_| anyhow::anyhow!("Invalid identity"))?;
            SecretKey::from_bytes(&bytes)
        } else {
            let key = SecretKey::generate();
            let mut file = tempfile::NamedTempFile::new_in(dir)?;
            file.write_all(&key.to_bytes())?;
            file.as_file().sync_all()?;
            file.persist_noclobber(path)?;
            key
        };
        Ok(Self {
            key,
            directory: dir.to_path_buf(),
            _lock: lock,
        })
    }
}

#[test]
fn stable_address_exclusive_and_no_corruption_overwrite() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("identity");
    let first = Identity::open(&path)?;
    let id = first.key.public();
    assert!(Identity::open(&path).is_err());
    drop(first);
    assert_eq!(Identity::open(&path)?.key.public(), id);
    fs::write(path.join("endpoint.key"), b"short")?;
    assert!(Identity::open(&path).is_err());
    assert_eq!(fs::read(path.join("endpoint.key"))?, b"short");
    Ok(())
}
