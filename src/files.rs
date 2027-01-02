use crate::{net::Event, pace::Pace, wire};
use anyhow::{Context, Result, ensure};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{mpsc, oneshot, watch},
    time::timeout,
};

const MAX_FILE: u64 = 4 * 1024 * 1024 * 1024;
const WAIT: Duration = Duration::from_secs(120);

#[derive(Serialize, Deserialize, Debug)]
enum Offer {
    File {
        name: String,
        size: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        digest: Option<Hash>,
    },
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

const BLOCK: usize = 64 * 1024;
type Hash = [u8; 32];

#[derive(Clone, Default)]
pub struct Progress {
    pub send: Meter,
    pub receive: Meter,
}
#[derive(Clone, Default)]
pub struct Meter(Arc<Mutex<Option<Status>>>);
#[derive(Clone)]
pub struct Status {
    pub phase: &'static str,
    pub done: u64,
    pub size: u64,
    pub cancel: watch::Sender<bool>,
    start: std::time::Instant,
    offset: u64,
}
impl Status {
    pub fn speed(&self) -> Option<u64> {
        let elapsed = self.start.elapsed().as_secs_f64();
        (elapsed > 0.25 && matches!(self.phase, "sending" | "receiving"))
            .then(|| (self.done.saturating_sub(self.offset) as f64 / elapsed) as u64)
    }
}
impl Meter {
    pub fn status(&self) -> Option<Status> {
        self.0.lock().unwrap().clone()
    }
    fn update(&self, phase: &'static str, done: u64, size: u64) {
        if let Some(s) = self.0.lock().unwrap().as_mut() {
            if phase != s.phase {
                s.start = std::time::Instant::now();
                s.offset = done;
            }
            s.phase = phase;
            s.done = done;
            s.size = size;
        }
    }
    async fn track(
        &self,
        task: impl Future<Output = Result<&'static str>>,
    ) -> Result<&'static str> {
        let (cancel, mut signal) = watch::channel(false);
        *self.0.lock().unwrap() = Some(Status {
            phase: "preparing",
            done: 0,
            size: 0,
            cancel,
            start: std::time::Instant::now(),
            offset: 0,
        });
        let result = tokio::select! {r=task=>r,_=signal.changed()=>Ok("Transfer cancelled")};
        self.0.lock().unwrap().take();
        result
    }
}

async fn fingerprint(file: &mut File, size: u64, meter: &Meter) -> Result<Hash> {
    use tokio::io::AsyncSeekExt;
    let mut hash = Sha256::new();
    let mut buf = vec![0; BLOCK];
    let mut pos = 0;
    while pos < size {
        let n = (size - pos).min(BLOCK as u64) as usize;
        file.read_exact(&mut buf[..n]).await?;
        hash.update(&buf[..n]);
        pos += n as u64;
        meter.update("hashing", pos, size);
    }
    file.rewind().await?;
    Ok(hash.finalize().into())
}

pub async fn outgoing(
    conn: &Connection,
    path: Option<PathBuf>,
    pace: &Pace,
    meter: &Meter,
) -> Result<&'static str> {
    let modern = conn.alpn() == crate::net::DESKTOP_V4;
    let Some(path) = path else {
        let (mut tx, mut rx) = conn.open_bi().await?;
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
    let digest = if modern {
        Some(fingerprint(&mut file, size, meter).await?)
    } else {
        None
    };
    let (mut tx, mut rx) = conn.open_bi().await?;
    tx.set_priority(-1)?;
    wire::send(&mut tx, &Offer::File { name, size, digest }).await?;
    meter.update("waiting_file", 0, size);
    ensure!(
        timeout(WAIT, wire::recv::<bool>(&mut rx)).await??,
        "File declined"
    );
    let mut pos = 0;
    if modern {
        use tokio::io::AsyncSeekExt;
        pos = timeout(WAIT, wire::recv::<u64>(&mut rx)).await??;
        ensure!(
            pos <= size && (pos == size || pos.is_multiple_of(BLOCK as u64)),
            "Invalid resume offset"
        );
        if pos > 0 {
            // Prove the prefix in the sending direction. Never disclose contents
            // of a local file to a peer by sending its digest back to them.
            let prefix = fingerprint(&mut file, pos, meter).await?;
            tx.write_all(&prefix).await?;
            if !timeout(WAIT, wire::recv::<bool>(&mut rx)).await?? {
                pos = 0;
            }
            file.seek(std::io::SeekFrom::Start(pos)).await?;
        }
    }
    meter.update("sending", pos, size);
    let mut buf = vec![0; BLOCK];
    while pos < size {
        let n = (size - pos).min(BLOCK as u64) as usize;
        file.read_exact(&mut buf[..n]).await?;
        if modern {
            pace.write(&mut tx, &Sha256::digest(&buf[..n])).await?;
        }
        pace.write(&mut tx, &buf[..n]).await?;
        pos += n as u64;
        meter.update("sending", pos, size);
    }
    tx.finish()?;
    meter.update("confirming", size, size);
    ensure!(
        timeout(WAIT, wire::recv::<bool>(&mut rx))
            .await
            .context("Delivery unconfirmed")?
            .context("Delivery unconfirmed")?,
        "Could not save file"
    );
    Ok("File delivered")
}

// Only retain complete, verified blocks. Never reopen a path supplied by the peer
// for writing. A new offer must be accepted and the same folder selected again.
struct Partial {
    file: Option<tempfile::NamedTempFile>,
    checkpoint: Option<PathBuf>,
    verified: u64,
}
impl Drop for Partial {
    fn drop(&mut self) {
        if self.verified > 0
            && let (Some(path), Some(file)) = (&self.checkpoint, self.file.take())
        {
            // No-clobber preserves unrelated files even when a destination changes mid-transfer.
            if file.as_file().set_len(self.verified).is_ok() {
                let _ = file.persist_noclobber(path);
            }
        }
    }
}

fn checkpoint(dest: &std::path::Path, peer: iroh::EndpointId, digest: Hash) -> PathBuf {
    let mut hash = Sha256::new();
    hash.update(peer.as_bytes());
    hash.update(digest);
    hash.update(dest.file_name().unwrap().as_encoded_bytes());
    dest.with_file_name(format!(".nodrelio-{}.part", hex::encode(hash.finalize())))
}

async fn receive(
    tx: SendStream,
    rx: RecvStream,
    ui: &mpsc::Sender<Event>,
    conn: &Connection,
    meter: &Meter,
) -> Result<&'static str> {
    let (mut tx, mut rx) = (tx, rx);
    let offer = timeout(WAIT, wire::recv::<Offer>(&mut rx)).await??;
    let Offer::File { name, size, digest } = offer else {
        ui.send(Event::Request).await?;
        wire::send(&mut tx, &true).await?;
        tx.finish()?;
        return Ok("The other person requested a file");
    };
    ensure!(
        digest.is_some() == (conn.alpn() == crate::net::DESKTOP_V4),
        "Invalid file version"
    );
    validate(&name, size)?;
    let (reply, answer) = oneshot::channel();
    ui.send(Event::Offer {
        name: name.clone(),
        size,
        reply,
    })
    .await?;
    meter.update("waiting_file", 0, size);
    let answer = tokio::select! {
        answer=timeout(WAIT,answer)=>answer??,
        _=tx.stopped()=>return Ok("Transfer cancelled")
    };
    let Some(folder) = answer else {
        wire::send(&mut tx, &false).await?;
        tx.finish()?;
        return Ok("File declined");
    };
    let dest = folder.join(name);
    ensure!(!dest.try_exists()?, "A file with this name already exists");
    let temp = tempfile::NamedTempFile::new_in(folder)?;
    let mut file = File::from_std(temp.reopen()?);
    let mut partial = Partial {
        file: Some(temp),
        checkpoint: digest.map(|d| checkpoint(&dest, conn.remote_id(), d)),
        verified: 0,
    };
    let mut buf = vec![0; BLOCK];
    let mut hash = Sha256::new();
    wire::send(&mut tx, &true).await?;
    if let Some(path) = partial.checkpoint.clone() {
        if let Ok(meta) = path.symlink_metadata() {
            ensure!(
                meta.is_file()
                    && meta.len() <= size
                    && (meta.len() == size || meta.len().is_multiple_of(BLOCK as u64)),
                "Invalid partial file"
            );
            let mut previous = File::open(&path).await?;
            while partial.verified < meta.len() {
                let n = (meta.len() - partial.verified).min(BLOCK as u64) as usize;
                previous.read_exact(&mut buf[..n]).await?;
                file.write_all(&buf[..n]).await?;
                hash.update(&buf[..n]);
                partial.verified += n as u64;
                meter.update("resuming", partial.verified, size);
            }
            file.flush().await?;
            drop(previous);
        }
        wire::send(&mut tx, &partial.verified).await?;
        if partial.verified > 0 {
            let mut prefix = [0u8; 32];
            timeout(WAIT, rx.read_exact(&mut prefix)).await??;
            let valid = hash.clone().finalize()[..] == prefix;
            if valid {
                tokio::fs::remove_file(&path).await?;
            } else {
                use tokio::io::AsyncSeekExt;
                // Leave an unrelated or damaged checkpoint untouched.
                partial.checkpoint = None;
                partial.verified = 0;
                file.set_len(0).await?;
                file.rewind().await?;
                hash = Sha256::new();
            }
            wire::send(&mut tx, &valid).await?;
        }
    }
    meter.update("receiving", partial.verified, size);
    while partial.verified < size {
        let n = (size - partial.verified).min(BLOCK as u64) as usize;
        let mut expected = [0u8; 32];
        if digest.is_some() {
            timeout(WAIT, rx.read_exact(&mut expected)).await??;
        }
        timeout(WAIT, rx.read_exact(&mut buf[..n])).await??;
        if digest.is_some() {
            ensure!(
                Sha256::digest(&buf[..n])[..] == expected,
                "Block checksum mismatch"
            );
            hash.update(&buf[..n]);
        }
        file.write_all(&buf[..n]).await?;
        file.flush().await?;
        partial.verified += n as u64;
        meter.update("receiving", partial.verified, size);
    }
    ensure!(
        timeout(WAIT, rx.read(&mut buf[..1])).await??.is_none(),
        "File size mismatch"
    );
    meter.update("verifying_file", size, size);
    if let Some(expected) = digest {
        partial.checkpoint = None;
        ensure!(hash.finalize()[..] == expected, "File checksum mismatch");
    }
    drop(file);
    partial.file.take().unwrap().persist_noclobber(dest)?;
    wire::send(&mut tx, &true).await?;
    tx.finish()?;
    Ok("File saved")
}

pub async fn transfers(
    conn: &Connection,
    ui: &mpsc::Sender<Event>,
    mut queue: mpsc::Receiver<Option<PathBuf>>,
    pace: &Pace,
    progress: Progress,
) -> Result<()> {
    let send = async {
        while let Some(path) = queue.recv().await {
            let result = progress
                .send
                .track(outgoing(conn, path, pace, &progress.send))
                .await;
            ui.send(Event::Notice(report(result))).await?;
        }
        Ok(())
    };
    let accept = async {
        loop {
            let (tx, rx) = conn.accept_bi().await?;
            let result = progress
                .receive
                .track(receive(tx, rx, ui, conn, &progress.receive))
                .await;
            ui.send(Event::Notice(report(result))).await?;
        }
    };
    tokio::select! {result=send=>result,result=accept=>result}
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

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::{Endpoint, endpoint::presets};

    #[tokio::test]
    async fn interrupted_file_resumes_only_after_acceptance_and_prefix_check() -> Result<()> {
        let alpn = crate::net::DESKTOP_V4;
        let a = Endpoint::builder(presets::Minimal)
            .alpns(vec![alpn.to_vec()])
            .bind()
            .await?;
        let b = Endpoint::bind(presets::Minimal).await?;
        let (host, client) = tokio::join!(
            async { a.accept().await.unwrap().await },
            b.connect(a.addr(), alpn)
        );
        let (host, client) = (host?, client?);
        let dir = tempfile::tempdir()?;
        let bytes = vec![73; BLOCK + 31];
        let digest: Hash = Sha256::digest(&bytes).into();
        let name = "data.bin".to_owned();
        let dest = dir.path().join(&name);
        let part = checkpoint(&dest, b.id(), digest);
        for (attempt, offset) in [(0, 0), (1, BLOCK as u64)] {
            let (events, mut notices) = mpsc::channel(1);
            let receiver = async {
                let (tx, rx) = host.accept_bi().await?;
                receive(tx, rx, &events, &host, &Meter::default()).await
            };
            let sender = async {
                let (mut tx, mut rx) = client.open_bi().await?;
                wire::send(
                    &mut tx,
                    &Offer::File {
                        name: name.clone(),
                        size: bytes.len() as u64,
                        digest: Some(digest),
                    },
                )
                .await?;
                let Event::Offer { reply, .. } = notices.recv().await.unwrap() else {
                    panic!()
                };
                assert!(!dest.exists());
                reply.send(Some(dir.path().into())).unwrap();
                assert!(wire::recv::<bool>(&mut rx).await?);
                assert_eq!(wire::recv::<u64>(&mut rx).await?, offset);
                let data = if attempt == 0 {
                    &bytes[..BLOCK]
                } else {
                    tx.write_all(&Sha256::digest(&bytes[..BLOCK])).await?;
                    assert!(wire::recv::<bool>(&mut rx).await?);
                    &bytes[BLOCK..]
                };
                tx.write_all(&Sha256::digest(data)).await?;
                tx.write_all(data).await?;
                tx.finish()?;
                if attempt == 1 {
                    assert!(wire::recv::<bool>(&mut rx).await?);
                }
                Ok::<_, anyhow::Error>(())
            };
            let (received, sent) = timeout(Duration::from_secs(8), async {
                tokio::join!(receiver, sender)
            })
            .await?;
            sent?;
            if attempt == 0 {
                assert!(received.is_err());
                assert_eq!(std::fs::read(&part)?, bytes[..BLOCK]);
            } else {
                assert_eq!(received?, "File saved");
                assert!(!part.exists());
                assert_eq!(std::fs::read(&dest)?, bytes);
            }
        }
        Ok(())
    }
}

#[tokio::test]
async fn cancellation_is_local_to_one_transfer() {
    let progress = Progress::default();
    let task = async {
        let result = progress.send.track(std::future::pending()).await;
        assert_eq!(result.unwrap(), "Transfer cancelled");
        assert!(progress.send.status().is_none());
    };
    let cancel = async {
        tokio::task::yield_now().await;
        let status = progress.send.status().unwrap();
        status.cancel.send_replace(true);
        assert!(progress.receive.status().is_none());
    };
    tokio::join!(task, cancel);
    assert_eq!(
        progress
            .send
            .track(async { Ok("File delivered") })
            .await
            .unwrap(),
        "File delivered"
    );
}
