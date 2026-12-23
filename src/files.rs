use crate::{net::Event, pace::Pace, wire};
use anyhow::{Context, Result, ensure};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, time::Duration};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{mpsc, oneshot},
    time::timeout,
};

const MAX_FILE: u64 = 4 * 1024 * 1024 * 1024;
const WAIT: Duration = Duration::from_secs(120);

#[derive(Serialize, Deserialize, Debug)]
enum Offer {
    File { name: String, size: u64 },
    Request,
}

fn validate(name: &str, size: u64) -> Result<()> {
    ensure!(size <= MAX_FILE, "Files must be 4 GiB or smaller");
    ensure!(
        !name.is_empty()
            && name.len() <= 220
            && name.trim() == name
            && !name.starts_with('.')
            && !name.ends_with('.')
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || " ._-()".contains(c)),
        "Use letters, digits, spaces, dots, underscores, hyphens or parentheses"
    );
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    ensure!(
        !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            && !["COM", "LPT"].iter().any(|prefix| {
                stem.strip_prefix(prefix).is_some_and(|suffix| {
                    matches!(
                        suffix,
                        "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    )
                })
            }),
        "Reserved file name"
    );
    Ok(())
}

pub async fn outgoing(
    conn: &Connection,
    path: Option<PathBuf>,
    pace: &Pace,
) -> Result<&'static str> {
    let (mut tx, mut rx) = conn.open_bi().await?;
    let Some(path) = path else {
        wire::send(&mut tx, &Offer::Request).await?;
        tx.finish()?;
        ensure!(
            timeout(WAIT, wire::recv::<bool>(&mut rx)).await??,
            "Request declined"
        );
        return Ok("Request delivered");
    };
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .context("Invalid file name")?
        .to_owned();
    let mut file = File::open(&path).await?;
    let meta = file.metadata().await?;
    ensure!(meta.is_file(), "Choose a regular file");
    let size = meta.len();
    validate(&name, size)?;
    wire::send(&mut tx, &Offer::File { name, size }).await?;
    ensure!(
        timeout(WAIT, wire::recv::<bool>(&mut rx)).await??,
        "File declined"
    );
    let mut buf = vec![0; 64 * 1024];
    let mut remaining = size;
    while remaining > 0 {
        let len = remaining.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..len]).await?;
        pace.write(&mut tx, &buf[..len]).await?;
        remaining -= len as u64;
    }
    tx.finish()?;
    ensure!(
        timeout(WAIT, wire::recv::<bool>(&mut rx)).await??,
        "Could not save file"
    );
    Ok("File delivered")
}

async fn receive(
    mut tx: SendStream,
    mut rx: RecvStream,
    ui: &mpsc::Sender<Event>,
) -> Result<&'static str> {
    match timeout(WAIT, wire::recv::<Offer>(&mut rx)).await?? {
        Offer::Request => {
            ui.send(Event::Request).await?;
            wire::send(&mut tx, &true).await?;
            tx.finish()?;
            Ok("The other person requested a file")
        }
        Offer::File { name, size } => {
            validate(&name, size)?;
            let (reply, answer) = oneshot::channel();
            ui.send(Event::Offer {
                name: name.clone(),
                size,
                reply,
            })
            .await?;
            let Some(folder) = timeout(WAIT, answer).await?? else {
                wire::send(&mut tx, &false).await?;
                tx.finish()?;
                return Ok("File declined");
            };
            let dest = folder.join(name);
            ensure!(!dest.try_exists()?, "A file with this name already exists");
            let temp = tempfile::NamedTempFile::new_in(folder)?;
            let mut file = File::from_std(temp.reopen()?);
            wire::send(&mut tx, &true).await?;
            let mut buf = vec![0; 64 * 1024];
            let mut remaining = size;
            while remaining > 0 {
                let len = remaining.min(buf.len() as u64) as usize;
                timeout(WAIT, rx.read_exact(&mut buf[..len])).await??;
                file.write_all(&buf[..len]).await?;
                remaining -= len as u64;
            }
            ensure!(
                timeout(WAIT, rx.read(&mut buf[..1])).await??.is_none(),
                "File size mismatch"
            );
            file.flush().await?;
            drop(file);
            temp.persist_noclobber(dest)?;
            wire::send(&mut tx, &true).await?;
            tx.finish()?;
            Ok("File saved")
        }
    }
}

pub async fn transfers(
    conn: &Connection,
    ui: &mpsc::Sender<Event>,
    mut queue: mpsc::Receiver<Option<PathBuf>>,
    pace: &Pace,
) -> Result<()> {
    let send = async {
        while let Some(path) = queue.recv().await {
            let result = outgoing(conn, path, pace).await;
            ui.send(Event::Notice(report(result))).await?;
        }
        Ok(())
    };
    let accept = async {
        loop {
            let (tx, rx) = conn.accept_bi().await?;
            let result = receive(tx, rx, ui).await;
            ui.send(Event::Notice(report(result))).await?;
        }
    };
    tokio::select! { result = send => result, result = accept => result }
}

fn report(result: Result<&str>) -> String {
    match result {
        Ok(msg) => msg.to_owned(),
        Err(e) => format!("Transfer interrupted · {e}"),
    }
}

#[test]
fn safe_names_and_sizes() {
    for bad in [
        "",
        "../x",
        "/tmp/file",
        ".profile",
        "hola.",
        r"..\x",
        "x:y",
        "NUL.txt",
        "COM1",
        "LPT2.txt",
        "a\u{202e}exe",
    ] {
        assert!(validate(bad, 1).is_err());
    }
    assert!(validate("Foto 01 (vacación).jpg", MAX_FILE).is_ok());
    assert!(validate("company.txt", 1).is_ok());
    assert!(validate("foo", MAX_FILE + 1).is_err());
}
