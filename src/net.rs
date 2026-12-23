use crate::{
    desktop::{self, Input},
    files, wire,
};
use anyhow::{Context, Result, ensure};
use eframe::egui::ColorImage;
use iroh::{
    Endpoint, EndpointId,
    endpoint::{Connection, presets},
};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, time::Duration};
use tokio::{
    sync::{mpsc, oneshot},
    time::timeout,
};

pub const ALPN: &[u8] = b"nodrelio/1";
type Ui = mpsc::Sender<Event>;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Access {
    pub control: bool,
    pub files: bool,
}

pub enum Event {
    Ready(EndpointId),
    Online,
    Verify {
        code: String,
        approve: Option<oneshot::Sender<Access>>,
        stop: oneshot::Sender<()>,
    },
    Active {
        access: Access,
        input: mpsc::Sender<Input>,
        queue: mpsc::Sender<Option<PathBuf>>,
    },
    Frame(ColorImage),
    Offer {
        name: String,
        size: u64,
        reply: oneshot::Sender<Option<PathBuf>>,
    },
    Request,
    Notice(String),
    End(String),
}

pub async fn run(ui: Ui, mut dials: mpsc::Receiver<EndpointId>) -> Result<()> {
    let ep = Endpoint::builder(presets::N0)
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await?;
    ui.send(Event::Ready(ep.id())).await?;
    let online = ep.clone();
    let status = ui.clone();
    tokio::spawn(async move {
        online.online().await;
        let _ = status.send(Event::Online).await;
    });
    loop {
        let connection = tokio::select! {
            Some(peer) = dials.recv() => {
                let connect = timeout(Duration::from_secs(25),ep.connect(peer,ALPN)).await;
                match connect {
                    Ok(Ok(c)) => (c,false),
                    _ => {
                        ui.send(Event::End("Could not reach this address. Check the number and try again.".into())).await?;
                        continue;
                    }
                }
            }
            Some(incoming) = ep.accept() => {
                let Ok(Ok(c)) = timeout(Duration::from_secs(6),async { incoming.await }).await else { continue };
                (c,true)
            }
            _ = ui.closed() => break,
        };
        let (conn, host) = connection;
        let result = tokio::select! {
            result = session(&conn,host,&ui) => result,
            _ = ui.closed() => break,
        };
        conn.close(0u32.into(), b"closed");
        let message = match result {
            Ok(()) => "Session ended".to_owned(),
            Err(e) => format!("Session ended · {e}"),
        };
        ui.send(Event::End(message)).await?;
    }
    ep.close().await;
    Ok(())
}

fn verification(conn: &Connection) -> Result<String> {
    let mut bytes = [0; 4];
    conn.export_keying_material(&mut bytes, b"EXPORTER-NodRelio-verification-v1", b"")
        .map_err(|_| anyhow::anyhow!("Could not verify connection"))?;
    let code = u32::from_be_bytes(bytes) % 100_000_000;
    Ok(format!("{:04} {:04}", code / 10000, code % 10000))
}

async fn session(conn: &Connection, host: bool, ui: &Ui) -> Result<()> {
    let (stop, cancel) = oneshot::channel();
    tokio::select! {
        result = exchange(conn,host,ui,stop) => result,
        _ = cancel => Ok(()),
        _ = conn.closed() => Ok(()),
    }
}

async fn exchange(conn: &Connection, host: bool, ui: &Ui, stop: oneshot::Sender<()>) -> Result<()> {
    let code = verification(conn)?;
    let wait = Duration::from_secs(90);
    let (mut tx, rx, access) = if host {
        let (mut tx, rx) = timeout(Duration::from_secs(6), async {
            let (tx, mut rx) = conn.accept_bi().await?;
            ensure!(
                wire::recv::<String>(&mut rx).await? == "view",
                "Invalid request"
            );
            Ok::<_, anyhow::Error>((tx, rx))
        })
        .await??;
        let (approve, answer) = oneshot::channel();
        ui.send(Event::Verify {
            code,
            approve: Some(approve),
            stop,
        })
        .await?;
        let access = timeout(wait, answer).await?.context("Declined")?;
        wire::send(&mut tx, &access).await?;
        (tx, rx, access)
    } else {
        let (mut tx, mut rx) = conn.open_bi().await?;
        wire::send(&mut tx, &"view").await?;
        ui.send(Event::Verify {
            code,
            approve: None,
            stop,
        })
        .await?;
        let access = timeout(wait, wire::recv::<Access>(&mut rx)).await??;
        (tx, rx, access)
    };
    let (input, mut commands) = mpsc::channel::<Input>(128);
    let (queue, pending) = mpsc::channel(1);
    ui.send(Event::Active {
        access,
        input,
        queue,
    })
    .await?;
    let desktop = async {
        if host {
            tokio::select! {
                result = desktop::broadcast(tx) => result,
                result = desktop::control(rx,access.control) => result,
            }
        } else {
            let send = async {
                while let Some(event) = commands.recv().await {
                    ensure!(access.control, "Control disabled");
                    wire::send(&mut tx, &event).await?;
                }
                Ok(())
            };
            tokio::select! {
                result = desktop::display(rx,ui) => result,
                result = send => result,
            }
        }
    };
    tokio::select! {
        result = desktop => result,
        result = files::transfers(conn,ui,pending), if access.files => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    type Events = mpsc::Receiver<Event>;

    async fn peers() -> Result<(Endpoint, Endpoint, Connection, Connection)> {
        let host = Endpoint::builder(presets::Minimal)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await?;
        let viewer = Endpoint::bind(presets::Minimal).await?;
        let (incoming, outgoing) = tokio::join!(
            async { host.accept().await.unwrap().await },
            viewer.connect(host.addr(), ALPN)
        );
        Ok((host, viewer, incoming?, outgoing?))
    }

    fn start(c: Connection, host: bool) -> Events {
        let (tx, rx) = mpsc::channel(8);
        tokio::spawn(async move {
            if let Err(e) = session(&c, host, &tx).await {
                eprintln!("{e:?}");
            }
            c.close(0u32.into(), b"test finished");
        });
        rx
    }

    async fn next(events: &mut Events) -> Event {
        timeout(Duration::from_secs(10), events.recv())
            .await
            .unwrap()
            .unwrap()
    }

    #[tokio::test]
    async fn reject_before_capture() -> Result<()> {
        let (_h, _v, a, b) = timeout(Duration::from_secs(12), peers()).await??;
        let mut host = start(a, true);
        let mut viewer = start(b, false);
        let Event::Verify {
            stop,
            approve: _approval,
            ..
        } = next(&mut host).await
        else {
            panic!()
        };
        let Event::Verify { stop: _hold, .. } = next(&mut viewer).await else {
            panic!()
        };
        let _ = stop.send(());
        assert!(
            timeout(Duration::from_secs(4), viewer.recv())
                .await?
                .is_none()
        );
        assert!(host.recv().await.is_none());
        Ok(())
    }

    #[tokio::test]
    async fn consent_video_and_two_way_files() -> Result<()> {
        let (_h, _v, a, b) = timeout(Duration::from_secs(12), peers()).await??;
        let mut host = start(a, true);
        let mut viewer = start(b, false);
        let Event::Verify {
            code,
            approve: Some(approve),
            stop,
        } = next(&mut host).await
        else {
            panic!()
        };
        let Event::Verify {
            code: other,
            approve: None,
            stop: _hold,
        } = next(&mut viewer).await
        else {
            panic!()
        };
        assert_eq!(code, other);
        assert!(
            timeout(Duration::from_millis(80), viewer.recv())
                .await
                .is_err()
        );
        let access = Access {
            control: false,
            files: true,
        };
        approve.send(access).unwrap();
        let Event::Active {
            queue: upload,
            input: _one,
            ..
        } = next(&mut host).await
        else {
            panic!()
        };
        let Event::Active {
            queue: download,
            access: granted,
            input: _two,
        } = next(&mut viewer).await
        else {
            panic!()
        };
        assert_eq!(granted, access);
        let Event::Frame(frame) = next(&mut viewer).await else {
            panic!()
        };
        assert_eq!(frame.size, [64, 32]);
        let src = tempfile::tempdir()?;
        let dst = tempfile::tempdir()?;
        let bytes = vec![73; 160_000];
        for (name, queue, receiver) in [
            ("up.bin", &upload, &mut viewer),
            ("down.bin", &download, &mut host),
        ] {
            let path = src.path().join(name);
            std::fs::write(&path, &bytes)?;
            queue.send(Some(path)).await?;
            loop {
                match next(receiver).await {
                    Event::Offer {
                        name: offered,
                        size,
                        reply,
                    } => {
                        assert_eq!(offered, name);
                        assert_eq!(size, bytes.len() as u64);
                        reply.send(Some(dst.path().to_path_buf())).unwrap();
                    }
                    Event::Notice(message) if message == "File saved" => break,
                    Event::Notice(message) if message == "File delivered" => continue,
                    Event::Frame(_) => continue,
                    _ => panic!("unexpected event"),
                }
            }
            assert_eq!(std::fs::read(dst.path().join(name))?, bytes);
        }
        let _ = stop.send(());
        Ok(())
    }

    #[tokio::test]
    async fn refused_and_duplicate_files_preserve_destination() -> Result<()> {
        let (_h, _v, host, viewer) = timeout(Duration::from_secs(12), peers()).await??;
        let (ui, mut events) = mpsc::channel(8);
        let (_keep, requests) = mpsc::channel(1);
        let server = tokio::spawn(async move { files::transfers(&host, &ui, requests).await });
        let src = tempfile::tempdir()?;
        let dst = tempfile::tempdir()?;
        let path = src.path().join("report.txt");
        let existing = dst.path().join("report.txt");
        std::fs::write(&path, "new data")?;
        std::fs::write(&existing, "original")?;
        for folder in [None, Some(dst.path().to_path_buf())] {
            let peer = viewer.clone();
            let file = path.clone();
            let send = tokio::spawn(async move { files::outgoing(&peer, Some(file)).await });
            let Event::Offer { reply, .. } = next(&mut events).await else {
                panic!()
            };
            reply.send(folder).unwrap();
            assert!(timeout(Duration::from_secs(5), send).await??.is_err());
            assert!(matches!(next(&mut events).await, Event::Notice(_)));
            assert_eq!(std::fs::read_to_string(&existing)?, "original");
        }
        server.abort();
        Ok(())
    }

    #[tokio::test]
    async fn view_only_rejects_input() -> Result<()> {
        let (_h, _v, host, viewer) = timeout(Duration::from_secs(12), peers()).await??;
        let mut tx = viewer.open_uni().await?;
        wire::send(&mut tx, &Input::Move(1, 1)).await?;
        let rx = host.accept_uni().await?;
        assert!(desktop::control(rx, false).await.is_err());
        Ok(())
    }
}

#[tokio::test]
#[ignore = "uses the public discovery service"]
async fn discover_by_number() -> Result<()> {
    timeout(Duration::from_secs(45), async {
        let host = Endpoint::builder(presets::N0)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await?;
        let client = Endpoint::bind(presets::N0).await?;
        tokio::join!(host.online(), client.online());
        let number = crate::address::format(host.id());
        tokio::time::sleep(Duration::from_secs(3)).await;
        let (a, b) = tokio::join!(
            async { host.accept().await.unwrap().await },
            client.connect(crate::address::parse(&number)?, ALPN)
        );
        let (a, b) = (a?, b?);
        assert_eq!(verification(&a)?, verification(&b)?);
        a.close(0u32.into(), b"test");
        tokio::join!(host.close(), client.close());
        Ok::<_, anyhow::Error>(())
    })
    .await?
}
