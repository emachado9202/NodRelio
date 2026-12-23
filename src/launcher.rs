//! Install a menu entry only on request. This is independent of login autostart.
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const DESKTOP: &str = include_str!("../assets/NodRelio.desktop");
const SVG: &[u8] = include_bytes!("../website/mark.svg");

pub fn install() -> Result<()> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
        .context("No application data directory")?;
    register(&data, &std::env::current_exe()?)
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("Invalid launcher path")?;
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.persist(path)?;
    Ok(())
}

fn register(data: &Path, executable: &Path) -> Result<()> {
    let exe = executable.to_str().context("Invalid executable name")?;
    ensure!(
        executable.is_absolute() && !exe.chars().any(char::is_control),
        "Invalid executable path"
    );
    // Escape the Exec argument first, then escape backslashes in the desktop string.
    let mut escaped = String::new();
    for ch in exe.chars() {
        if matches!(ch, '"' | '$' | '\\' | '`') {
            escaped.push('\\')
        }
        if ch == '%' {
            escaped.push('%')
        }
        escaped.push(ch);
    }
    let arg = escaped.replace('\\', "\\\\");
    let entry = DESKTOP.replace("Exec=nodrelio", &format!("Exec=\"{arg}\""));
    write(&data.join("icons/hicolor/scalable/apps/NodRelio.svg"), SVG)?;
    write(
        &data.join("icons/hicolor/256x256/apps/NodRelio.png"),
        include_bytes!("../assets/icon-256.png"),
    )?;
    write(
        &data.join("applications/NodRelio.desktop"),
        entry.as_bytes(),
    )
}

#[test]
fn register_portable_path() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    register(dir, Path::new("/home/user/My apps/100%/nodrelio"))?;
    let entry = fs::read_to_string(dir.join("applications/NodRelio.desktop"))?;
    assert!(entry.contains("Exec=\"/home/user/My apps/100%%/nodrelio\""));
    assert!(entry.contains("Icon=NodRelio"));
    assert_eq!(
        fs::read(dir.join("icons/hicolor/scalable/apps/NodRelio.svg"))?,
        SVG
    );
    assert!(register(dir, Path::new("/app/one\nExec=two")).is_err());
    Ok(())
}
