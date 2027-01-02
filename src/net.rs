use crate::{
    access::{self, Gate, Secret},
    call,
    desktop::{self, Input},
    directory::{Network, Target},
    files,
    pace::Pace,
    presence, terminal, wire,
};
use anyhow::{Context, Result, ensure};
use eframe::egui::ColorImage;
use iroh::{
    Endpoint, EndpointId, Watcher,
    endpoint::{Connection, QuicTransportConfig},
};
use noq_proto::congestion::Bbr3Config;
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::timeout,
};

#[cfg(test)]
use iroh::endpoint::presets;

pub const DESKTOP_V4: &[u8] = b"nodrelio/4";
const CALL_ALPN: &[u8] = b"nodrelio/3";
const AUTH_ALPN: &[u8] = b"nodrelio/2";
pub const ALPN: &[u8] = b"nodrelio/1";
type Ui = mpsc::Sender<Event>;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Access {
    pub control: bool,
    pub files: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clipboard: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sound: bool,
    #[serde(skip)]
    pub monitor: Option<u32>,
}

/// How the session currently reaches the other computer.
#[derive(Clone, Copy)]
pub struct Link {
    pub relay: bool,
    pub rtt: Duration,
    pub fps: u64,
    pub bytes_per_second: u64,
    pub loss: f32,
    pub switches: u32,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Desktop,
    Terminal,
}

pub enum Event {
    Terminal {
        remote: EndpointId,
        info: terminal::Info,
        input: Option<mpsc::Sender<terminal::Input>>,
    },
    TerminalOutput(Vec<u8>),
    TerminalSize(u16, u16),
    Ready(EndpointId, bool),
    Online(bool),
    Number(String),
    Choose {
        code: String,
        choose: oneshot::Sender<Option<Secret>>,
        stop: oneshot::Sender<()>,
    },
    Direct {
        stop: oneshot::Sender<()>,
    },
    Interrupted(EndpointId),
    Verify {
        v4: bool,
        project: Option<terminal::Project>,
        code: String,
        approve: Option<oneshot::Sender<Access>>,
        stop: oneshot::Sender<()>,
    },
    Active {
        remote: EndpointId,
        access: Access,
        input: mpsc::Sender<Input>,
        queue: mpsc::Sender<Option<PathBuf>>,
        voice: Option<call::Voice>,
        link: watch::Receiver<Option<Link>>,
        stats: Arc<desktop::Stats>,
        media: Option<crate::media::Panel>,
        progress: files::Progress,
    },
    Call(call::Status),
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

// The default controller fills every queue on the way before it slows down. A frame sent just
// before a call then delays speech by many seconds on a slow link. BBR keeps queues short.
fn transport() -> QuicTransportConfig {
    QuicTransportConfig::builder()
        .congestion_controller_factory(Arc::new(Bbr3Config::default()))
        .build()
}

pub async fn run(
    ui: Ui,
    dials: mpsc::Receiver<(Target, Mode)>,
    worker: presence::Worker,
    gate: Gate,
) -> Result<()> {
    let identity = crate::identity::Identity::local();
    let network = Network::configured().context("Invalid NodRelio server configuration")?;
    let mut builder = network.builder().transport_config(transport()).alpns(vec![
        terminal::ALPN.to_vec(),
        DESKTOP_V4.to_vec(),
        CALL_ALPN.to_vec(),
        AUTH_ALPN.to_vec(),
        ALPN.to_vec(),
        presence::ALPN.to_vec(),
    ]);
    if let Some(id) = &identity {
        if gate.load(&id.directory, id.key.public()).is_err() {
            ui.send(Event::Notice(
                "Access settings could not be loaded. Manual approval is required.".into(),
            ))
            .await?;
        }
        builder = builder.secret_key(id.key.clone());
    }
    let ep = builder.bind().await?;
    ui.send(Event::Ready(ep.id(), identity.is_some())).await?;
    let result = tokio::select! {
        result = serve(&ep, &ui, dials,&gate,&network) => result,
        _ = worker.run(&ep,&network) => Ok(()),
        result = watch_network(&ep,&ui,&network) => result,
    };
    ep.close().await;
    result
}

async fn watch_network(ep: &Endpoint, ui: &Ui, network: &Network) -> Result<()> {
    let mut watcher = ep.home_relay_status();
    let mut status = watcher.get();
    let mut needs_number = network.has_directory();
    loop {
        let online = status.iter().any(|s| s.is_connected());
        ui.send(Event::Online(online)).await?;
        if needs_number && online {
            match network.number(ep.id()).await {
                Ok(number) => {
                    ui.send(Event::Number(number)).await?;
                    needs_number = false;
                }
                Err(_) => {
                    tokio::select! {
                        next=watcher.updated()=> status=next?,
                        _=tokio::time::sleep(Duration::from_secs(15))=> {}
                    }
                    continue;
                }
            }
        }
        status = watcher.updated().await?;
    }
}

async fn serve(
    ep: &Endpoint,
    ui: &Ui,
    mut dials: mpsc::Receiver<(Target, Mode)>,
    gate: &Gate,
    network: &Network,
) -> Result<()> {
    // Handshakes and presence replies must stay responsive during the single interactive session.
    const MAX_PENDING: usize = 16;
    let mut accepts = tokio::task::JoinSet::new();
    let mut replies = tokio::task::JoinSet::new();
    let mut active = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            _ = ui.closed() => return Ok(()),
            Some((target,mode)) = dials.recv(), if active.is_empty() => {
                let ep = ep.clone();
                let ui = ui.clone();
                let policy=gate.clone();
                let routes=network.clone();
                active.spawn(async move {
                    if matches!(target,Target::Number(_)) && !routes.has_directory() {
                        return "This build needs a full address or a configured directory.".into()
                    }
                    let Ok(peer)=routes.resolve(target).await else {
                        return "Could not find this number. Check the address and try again.".into()
                    };
                    if peer==ep.id() {return "Use the address of a different computer.".into()}
                    let peer=routes.route(peer);
                    let attempt = timeout(Duration::from_secs(25), async {
                        if mode == Mode::Terminal {
                            return ep.connect(peer, terminal::ALPN).await;
                        }
                        for alpn in [DESKTOP_V4,CALL_ALPN, AUTH_ALPN] {
                            if let Ok(c) = ep.connect(peer.clone(), alpn).await {
                                return Ok(c);
                            }
                        }
                        ep.connect(peer, ALPN).await
                    }).await;
                    let Ok(Ok(c)) = attempt else {
                        if mode == Mode::Terminal {
                            return "Could not reach Project terminal. Check the address and update NodRelio on both computers.".into();
                        }
                        return "Could not reach this address. Check the number and try again.".into();
                    };
                    connected(c, false, ui,policy).await
                });
            }
            Some(incoming) = ep.accept() => {
                if accepts.len() >= MAX_PENDING {
                    incoming.refuse();
                } else {
                    accepts.spawn(async move {
                        timeout(Duration::from_secs(6), async { incoming.await }).await
                    });
                }
            }
            Some(result) = accepts.join_next() => {
                let Ok(Ok(Ok(c))) = result else { continue };
                let busy = !active.is_empty();
                match c.alpn() {
                    presence::ALPN if replies.len() < MAX_PENDING => {
                        replies.spawn(timeout(Duration::from_secs(4), presence::reply(c, busy)));
                    }
                    ALPN | AUTH_ALPN | CALL_ALPN | DESKTOP_V4 | terminal::ALPN if !busy => {
                        active.spawn(connected(c, true, ui.clone(), gate.clone()));
                    }
                    _ => c.close(1u32.into(), b"busy"),
                }
            }
            Some(_) = replies.join_next() => {}
            Some(result) = active.join_next() => {
                ui.send(Event::End(result?)).await?;
            }
        }
    }
}

fn retryable(host: bool, alpn: &[u8], reason: Option<iroh::endpoint::ConnectionError>) -> bool {
    use iroh::endpoint::ConnectionError;
    !host
        && alpn == DESKTOP_V4
        && matches!(
            reason,
            Some(ConnectionError::TimedOut | ConnectionError::Reset)
        )
}

#[test]
fn only_lost_outgoing_desktops_are_retried() {
    use iroh::endpoint::ConnectionError::*;
    assert!(retryable(false, DESKTOP_V4, Some(TimedOut)));
    assert!(retryable(false, DESKTOP_V4, Some(Reset)));
    assert!(!retryable(true, DESKTOP_V4, Some(TimedOut)));
    assert!(!retryable(false, terminal::ALPN, Some(TimedOut)));
    assert!(!retryable(false, DESKTOP_V4, Some(LocallyClosed)));
    assert!(!retryable(false, DESKTOP_V4, None));
}

async fn connected(conn: Connection, host: bool, ui: Ui, gate: Gate) -> String {
    let result = session(&conn, host, &ui, &gate).await;
    if retryable(host, conn.alpn(), conn.close_reason()) {
        let _ = ui.send(Event::Interrupted(conn.remote_id())).await;
    }
    conn.close(0u32.into(), b"closed");
    match result {
        Ok(()) => "Session ended".to_owned(),
        Err(e) => format!("Session ended · {e}"),
    }
}

fn verification(conn: &Connection) -> Result<String> {
    let mut bytes = [0; 4];
    conn.export_keying_material(&mut bytes, b"EXPORTER-NodRelio-verification-v1", b"")
        .map_err(|_| anyhow::anyhow!("Could not verify connection"))?;
    let code = u32::from_be_bytes(bytes) % 100_000_000;
    Ok(format!("{:04} {:04}", code / 10000, code % 10000))
}

async fn session(conn: &Connection, host: bool, ui: &Ui, gate: &Gate) -> Result<()> {
    let (stop, cancel) = oneshot::channel();
    tokio::select! {
        result = exchange(conn, host, ui, stop, gate) => result,
        _ = cancel => Ok(()),
        _ = conn.closed() => Ok(()),
    }
}

#[derive(Serialize, Deserialize)]
enum Method {
    Request,
    Password,
}

async fn exchange(
    conn: &Connection,
    host: bool,
    ui: &Ui,
    stop: oneshot::Sender<()>,
    gate: &Gate,
) -> Result<()> {
    let v4 = conn.alpn() == DESKTOP_V4;
    let code = verification(conn)?;
    let wait = Duration::from_secs(90);
    let modern = conn.alpn() != ALPN;
    let terminal = conn.alpn() == terminal::ALPN;
    let request = if terminal { "terminal" } else { "view" };
    let (mut tx, rx, access) = if host {
        let (mut tx, mut rx) = timeout(Duration::from_secs(6), async {
            let (tx, mut rx) = conn.accept_bi().await?;
            ensure!(
                wire::recv::<String>(&mut rx).await? == request,
                "Invalid request"
            );
            Ok::<_, anyhow::Error>((tx, rx))
        })
        .await??;
        let project = if terminal {
            let Some(grant) = gate.project() else {
                terminal::unavailable(&mut tx).await?;
                return Ok(());
            };
            Some(grant)
        } else {
            None
        };
        let offer = match &project {
            Some((_, automatic)) => *automatic,
            None => modern && gate.permissions().is_some(),
        };
        if modern {
            wire::send(&mut tx, &offer).await?;
        }
        let method = if offer {
            timeout(wait, wire::recv::<Method>(&mut rx)).await??
        } else {
            Method::Request
        };
        let access = match method {
            Method::Request => {
                let (approve, answer) = oneshot::channel();
                ui.send(Event::Verify {
                    v4,
                    project: project.as_ref().map(|(p, _)| p.clone()),
                    code,
                    approve: Some(approve),
                    stop,
                })
                .await?;
                timeout(wait, answer).await?.context("Declined")?
            }
            Method::Password => {
                let grant =
                    timeout(Duration::from_secs(20), gate.verify(conn, &mut tx, &mut rx)).await??;
                ensure!(
                    !grant.sound && !grant.clipboard,
                    "Session-only permissions require manual approval"
                );
                ui.send(Event::Direct { stop }).await?;
                grant
            }
        };
        if let Some(grant) = project {
            ensure!(
                gate.project().as_ref() == Some(&grant),
                "Project authorization changed"
            );
            return terminal::host(grant.0, tx, rx, ui, conn.remote_id()).await;
        }
        wire::send(&mut tx, &access).await?;
        (tx, rx, access)
    } else {
        let (mut tx, mut rx) = conn.open_bi().await?;
        wire::send(&mut tx, &request).await?;
        let offer = if terminal {
            timeout(Duration::from_secs(8), wire::recv::<Option<bool>>(&mut rx))
                .await??
                .context("Project terminal is off. Set it up in Settings → Project on the other computer.")?
        } else {
            modern && timeout(Duration::from_secs(8), wire::recv::<bool>(&mut rx)).await??
        };
        if offer {
            let (choose, answer) = oneshot::channel();
            ui.send(Event::Choose { code, choose, stop }).await?;
            match timeout(wait, answer).await?? {
                Some(password) => {
                    wire::send(&mut tx, &Method::Password).await?;
                    timeout(
                        Duration::from_secs(20),
                        access::prove(conn, &mut tx, &mut rx, password),
                    )
                    .await?
                    .context("Password access failed. Check the password or try again later.")?;
                }
                None => wire::send(&mut tx, &Method::Request).await?,
            }
        } else {
            ui.send(Event::Verify {
                v4,
                project: None,
                code,
                approve: None,
                stop,
            })
            .await?;
        }
        if terminal {
            return terminal::viewer(tx, rx, ui, conn.remote_id()).await;
        }
        let access = timeout(wait, wire::recv::<Access>(&mut rx)).await??;
        (tx, rx, access)
    };
    ensure!(
        v4 || (!access.sound && !access.clipboard),
        "Wrong session version"
    );
    let stats = Arc::new(desktop::Stats::default());
    *stats.monitor.lock().unwrap() = access.monitor;
    let progress = files::Progress::default();
    let (panel, lane) = crate::media::channel();
    let stream = if v4 && (access.sound || access.clipboard) {
        // Only the host opens this stream. Finish setup before either side starts files.
        Some(
            timeout(Duration::from_secs(10), async {
                if host {
                    let (mut s, r) = conn.open_bi().await?;
                    s.write_all(b"M").await?;
                    Ok::<_, anyhow::Error>((s, r))
                } else {
                    let (s, mut r) = conn.accept_bi().await?;
                    let mut tag = [0];
                    r.read_exact(&mut tag).await?;
                    ensure!(tag == *b"M", "Expected media stream");
                    Ok((s, r))
                }
            })
            .await??,
        )
    } else {
        None
    };
    let (input, mut commands) = mpsc::channel::<Input>(1024);
    let (queue, pending) = mpsc::channel(1);
    let (report, link) = watch::channel(None);
    let pace = Pace::default();
    let ringing = AtomicBool::new(false);
    let (voice, calls) = if v4 || conn.alpn() == CALL_ALPN {
        let (commands, requests) = mpsc::channel(4);
        let shared = Arc::new(crate::voice::Shared::default());
        let voice = call::Voice {
            commands,
            shared: shared.clone(),
        };
        (Some(voice), Some((requests, shared)))
    } else {
        (None, None)
    };
    ui.send(Event::Active {
        remote: conn.remote_id(),
        access,
        input: input.clone(),
        queue,
        voice,
        link,
        stats: stats.clone(),
        progress: progress.clone(),
        media: v4.then_some(panel),
    })
    .await?;
    let desktop = async {
        if host {
            tokio::select! {
                result = desktop::broadcast(tx, conn, &pace,stats.clone()) => result,
                result = desktop::control(rx, access.control, &ringing,stats.clone(),v4) => result,
            }
        } else {
            let send = async {
                while let Some(event) = commands.recv().await {
                    for event in desktop::latest(event, &mut commands).into_iter().flatten() {
                        ensure!(
                            access.control || (v4 && matches!(event, Input::JpegFallback)),
                            "Control disabled"
                        );
                        wire::send(&mut tx, &event).await?;
                    }
                }
                Ok(())
            };
            tokio::select! {
                result = desktop::display(rx,ui,v4,&stats,&input) => result,
                result = send => result,
            }
        }
    };
    let links = async {
        let mut prev = conn.stats();
        let mut before = 0;
        let mut previous_route = None;
        let mut switches = 0;
        let mut start = std::time::Instant::now();
        loop {
            let now = conn.stats();
            let frames = stats.frames.load(std::sync::atomic::Ordering::Relaxed);
            let elapsed = start.elapsed().as_secs_f64().max(1.);
            let bytes = if host {
                now.udp_tx.bytes.saturating_sub(prev.udp_tx.bytes)
            } else {
                now.udp_rx.bytes.saturating_sub(prev.udp_rx.bytes)
            };
            let loss = 100. * now.lost_packets.saturating_sub(prev.lost_packets) as f32
                / now.sent_packets.saturating_sub(prev.sent_packets).max(1) as f32;
            let link = conn.paths().iter().find(|p| p.is_selected()).map(|p| Link {
                relay: p.is_relay(),
                rtt: p.rtt(),
                fps: ((frames - before) as f64 / elapsed).round() as u64,
                bytes_per_second: (bytes as f64 / elapsed) as u64,
                loss: loss.min(100.),
                switches: {
                    if previous_route
                        .replace(p.is_relay())
                        .is_some_and(|old| old != p.is_relay())
                    {
                        switches += 1
                    }
                    switches
                },
            });
            start = std::time::Instant::now();
            prev = now;
            before = frames;
            report.send_replace(link);
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    };
    let paused = Arc::new(AtomicBool::new(false));
    let media = async {
        if let Some(stream) = stream {
            lane.run(conn, host, access, ui, paused.clone(), stream)
                .await
        } else {
            std::future::pending::<Result<()>>().await
        }
    };
    let calls = async {
        match calls {
            Some((requests, shared)) => {
                call::run(conn, ui, requests, shared, &pace, &ringing, &paused).await
            }
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        result = desktop => result,
        result = media => result,
        result = files::transfers(conn, ui, pending, &pace,progress), if access.files => result,
        result = calls => result,
        () = links => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    type Events = mpsc::Receiver<Event>;

    async fn peers() -> Result<(Endpoint, Endpoint, Connection, Connection)> {
        peers_with(ALPN).await
    }

    async fn peers_with(alpn: &[u8]) -> Result<(Endpoint, Endpoint, Connection, Connection)> {
        let host = Endpoint::builder(presets::Minimal)
            .alpns(vec![alpn.to_vec()])
            .transport_config(transport())
            .bind()
            .await?;
        let viewer = Endpoint::builder(presets::Minimal)
            .transport_config(transport())
            .bind()
            .await?;
        let (incoming, outgoing) = tokio::join!(
            async { host.accept().await.unwrap().await },
            viewer.connect(host.addr(), alpn)
        );
        Ok((host, viewer, incoming?, outgoing?))
    }

    fn start(c: Connection, host: bool) -> Events {
        let (tx, rx) = mpsc::channel(8);
        tokio::spawn(async move {
            if let Err(e) = session(&c, host, &tx, &Gate::default()).await {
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

    // Run only with a disposable, signed-out CLI profile. No prompt is submitted.
    #[tokio::test]
    #[ignore = "requires an isolated Codex or Claude Code installation"]
    async fn interactive_cli_over_local_peers() -> Result<()> {
        let exe = PathBuf::from(std::env::var_os("NODRELIO_TEST_CLI").context("Missing test CLI")?);
        let agent = if exe.file_stem().is_some_and(|name| name == "claude") {
            terminal::Agent::Claude
        } else {
            terminal::Agent::Codex
        };
        let dir = tempfile::tempdir()?;
        let project = terminal::Project {
            agent,
            executable: exe,
            folder: dir.path().canonicalize()?,
        };
        project.validate()?;
        let (_a, _b, host, viewer) = peers_with(terminal::ALPN).await?;
        let (mut tx, rx) = viewer.open_bi().await?;
        tx.write_all(b"T").await?;
        let (out, mut inc) = host.accept_bi().await?;
        inc.read_exact(&mut [0]).await?;
        let (host_ui, mut preview) = mpsc::channel(8);
        let (client_ui, mut events) = mpsc::channel(8);
        let server = terminal::host(project, out, inc, &host_ui, host.remote_id());
        let client = terminal::viewer(tx, rx, &client_ui, viewer.remote_id());
        let check = async {
            let Event::Terminal {
                info,
                input: Some(input),
                ..
            } = next(&mut events).await
            else {
                panic!()
            };
            use eframe::egui::{self, Context, RawInput};
            let mut view = crate::terminal_ui::View::new(info, Some(input));
            let ctx = Context::default();
            let frame = |view: &mut crate::terminal_ui::View, events| {
                ctx.run_ui(
                    RawInput {
                        events,
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(900., 768.),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| view.toolbar(ui, Default::default()));
                            view.show(ui, Default::default());
                        });
                    },
                )
                .drop_without_applying_deltas();
            };
            frame(&mut view, vec![]);
            let start = std::time::Instant::now();
            loop {
                let Event::TerminalOutput(data) = next(&mut events).await else {
                    panic!()
                };
                view.output(&data);
                let text = view.copy_text();
                if text.contains(agent.name()) && text.contains("Welcome") {
                    eprintln!(
                        "{} welcome screen rendered in {:?}",
                        agent.name(),
                        start.elapsed()
                    );
                    break;
                }
            }
            // Wait for the initial menu to settle, then navigate without accepting anything.
            while let Ok(Some(Event::TerminalOutput(data))) =
                timeout(Duration::from_millis(500), events.recv()).await
            {
                view.output(&data);
            }
            let before = view.copy_text();
            frame(
                &mut view,
                vec![egui::Event::Key {
                    key: egui::Key::ArrowDown,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            loop {
                let Event::TerminalOutput(data) = next(&mut events).await else {
                    panic!()
                };
                view.output(&data);
                if view.copy_text() != before {
                    frame(&mut view, vec![]);
                    return Ok(());
                }
            }
        };
        tokio::select! {
            result = server => anyhow::bail!("Host ended early: {result:?}"),
            result = client => anyhow::bail!("Viewer ended early: {result:?}"),
            _ = async {while preview.recv().await.is_some() {}} => anyhow::bail!("Preview closed"),
            result = timeout(Duration::from_secs(15),check) => result?,
        }
    }

    #[tokio::test]
    async fn disabled_terminal_never_prompts_or_falls_back() -> Result<()> {
        let (_a, _b, host, viewer) = peers_with(terminal::ALPN).await?;
        let mut events = start(host, true);
        let (ui, mut incoming) = mpsc::channel(8);
        let error = timeout(
            Duration::from_secs(5),
            session(&viewer, false, &ui, &Gate::default()),
        )
        .await?
        .unwrap_err();
        assert!(
            error.to_string().contains("Project terminal is off"),
            "{error}"
        );
        assert!(incoming.try_recv().is_err());
        assert!(events.recv().await.is_none());
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn terminal_manual_password_and_revocation() -> Result<()> {
        use terminal::Input;
        for (automatic, revoke) in [(false, false), (false, true), (true, false)] {
            let (a, _b, host, viewer) = peers_with(terminal::ALPN).await?;
            let dir = tempfile::tempdir()?;
            let project = terminal::test_project(dir.path())?;
            let pid = project.folder.join("agent.pid");
            let password = "local terminal test only";
            let gate = Gate::default();
            gate.load(dir.path(), a.id())?;
            gate.configure(password, Access::default())?;
            gate.set_project(Some(project.clone()), automatic)?;
            let gate = Gate::default();
            gate.load(dir.path(), a.id())?;
            assert_eq!(gate.project(), Some((project.clone(), automatic)));
            let (tx, mut events) = mpsc::channel(16);
            let policy = gate.clone();
            let running = tokio::spawn(async move { connected(host, true, tx, policy).await });
            let mut client = start(viewer, false);
            let (_hold, stop) = if automatic {
                let Event::Choose {
                    choose, stop: hold, ..
                } = next(&mut client).await
                else {
                    panic!()
                };
                assert!(!pid.exists());
                choose.send(Some(Secret::new(password.into()))).unwrap();
                let Event::Direct { stop } = next(&mut events).await else {
                    panic!()
                };
                (hold, stop)
            } else {
                let Event::Verify {
                    v4: _,
                    code,
                    project: Some(p),
                    approve: Some(approve),
                    stop,
                } = next(&mut events).await
                else {
                    panic!()
                };
                let Event::Verify {
                    v4: _,
                    code: other,
                    project: None,
                    approve: None,
                    stop: hold,
                } = next(&mut client).await
                else {
                    panic!()
                };
                assert_eq!(p, project);
                assert_eq!(code, other);
                assert!(!pid.exists());
                if revoke {
                    gate.set_project(None, false)?;
                }
                approve.send(Access::default()).unwrap();
                if revoke {
                    assert!(running.await?.contains("authorization changed"));
                    assert!(!pid.exists());
                    continue;
                }
                (hold, stop)
            };
            assert!(matches!(
                next(&mut events).await,
                Event::Terminal { input: None, .. }
            ));
            let Event::Terminal {
                input: Some(input),
                info,
                ..
            } = next(&mut client).await
            else {
                panic!()
            };
            assert_eq!(info.name, "Demo project");
            assert_eq!(info.agent, terminal::Agent::Codex);
            input.send(Input::Resize(31, 97)).await?;
            input
                .send(Input::Keys("hola ñ\r".as_bytes().to_vec()))
                .await?;
            let mut bytes = Vec::new();
            timeout(Duration::from_secs(5), async {
                while !String::from_utf8_lossy(&bytes).contains("answer=hola ñ size=31 97") {
                    let Event::TerminalOutput(data) = next(&mut client).await else {
                        panic!()
                    };
                    bytes.extend(data);
                }
            })
            .await?;
            assert!(
                String::from_utf8_lossy(&bytes)
                    .contains(&format!("ready {}", project.folder.display()))
            );
            let process: i32 = std::fs::read_to_string(&pid)?.trim().parse()?;
            stop.send(()).unwrap();
            timeout(Duration::from_secs(5), running).await??;
            assert!(
                !std::process::Command::new("kill")
                    .args(["-0", &process.to_string()])
                    .output()?
                    .status
                    .success()
            );
            if automatic {
                gate.configure("some other test password", Access::default())?;
                assert_eq!(gate.project(), Some((project, false)));
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn password_or_manual_and_revocation() -> Result<()> {
        password_session(AUTH_ALPN).await?;
        password_session(CALL_ALPN).await?;
        password_session(DESKTOP_V4).await
    }

    async fn password_session(alpn: &[u8]) -> Result<()> {
        let host = Endpoint::builder(presets::Minimal)
            .alpns(vec![alpn.to_vec()])
            .bind()
            .await?;
        let viewer = Endpoint::bind(presets::Minimal).await?;
        let dir = tempfile::tempdir()?;
        let password = "a mock passphrase for tests";
        let grant = Access {
            control: false,
            files: true,
            ..Default::default()
        };
        let gate = Gate::default();
        gate.load(dir.path(), host.id())?;
        assert_eq!(gate.permissions(), None);
        assert!(gate.configure("short", grant).is_err());
        gate.configure(password, grant)?;
        let gate = Gate::default();
        gate.load(dir.path(), host.id())?;
        assert_eq!(gate.permissions(), Some(grant));
        let addr = host.addr();
        let (tx, mut events) = mpsc::channel(8);
        let (_dial, rx) = mpsc::channel(1);
        let policy = gate.clone();
        let server =
            tokio::spawn(async move { serve(&host, &tx, rx, &policy, &Network::default()).await });
        let connect = || viewer.connect(addr.clone(), alpn);
        let mut client = start(timeout(Duration::from_secs(8), connect()).await??, false);
        let Event::Choose {
            choose,
            stop: _hold,
            ..
        } = next(&mut client).await
        else {
            panic!()
        };
        assert!(events.try_recv().is_err());
        choose.send(Some(Secret::new(password.into()))).unwrap();
        let Event::Direct { stop } = next(&mut events).await else {
            panic!()
        };
        let Event::Active {
            input: _hi,
            queue: _hq,
            access,
            ..
        } = next(&mut events).await
        else {
            panic!()
        };
        assert_eq!(access, grant);
        let Event::Active {
            input: _vi,
            queue: _vq,
            access,
            ..
        } = next(&mut client).await
        else {
            panic!()
        };
        assert_eq!(access, grant);
        assert!(matches!(next(&mut client).await, Event::Frame(_)));
        stop.send(()).unwrap();
        assert!(matches!(next(&mut events).await, Event::End(_)));

        let mut client = start(connect().await?, false);
        let Event::Choose {
            choose,
            stop: _hold,
            ..
        } = next(&mut client).await
        else {
            panic!()
        };
        choose
            .send(Some(Secret::new("wrong password for test".into())))
            .unwrap();
        assert!(matches!(next(&mut events).await, Event::End(_)));
        assert!(client.recv().await.is_none());

        let mut client = start(connect().await?, false);
        let Event::Choose {
            choose,
            stop: _hold,
            ..
        } = next(&mut client).await
        else {
            panic!()
        };
        choose.send(None).unwrap();
        let Event::Verify {
            v4: _,
            stop,
            approve: Some(_answer),
            ..
        } = next(&mut events).await
        else {
            panic!()
        };
        stop.send(()).unwrap();
        assert!(matches!(next(&mut events).await, Event::End(_)));
        gate.manual()?;
        assert!(!dir.path().join("access-v1.json").exists());
        let mut client = start(connect().await?, false);
        let Event::Verify {
            v4: _,
            stop: _hold,
            approve: None,
            ..
        } = next(&mut client).await
        else {
            panic!()
        };
        let Event::Verify {
            v4: _,
            stop,
            approve: Some(_answer),
            ..
        } = next(&mut events).await
        else {
            panic!()
        };
        stop.send(()).unwrap();
        assert!(matches!(next(&mut events).await, Event::End(_)));
        server.abort();
        Ok(())
    }

    #[tokio::test]
    async fn presence_does_not_prompt_or_disrupt_sessions() -> Result<()> {
        use presence::Status;
        let host = Endpoint::builder(presets::Minimal)
            .alpns(vec![
                ALPN.to_vec(),
                AUTH_ALPN.to_vec(),
                presence::ALPN.to_vec(),
            ])
            .bind()
            .await?;
        let viewer = Endpoint::bind(presets::Minimal).await?;
        let probe = Endpoint::bind(presets::Minimal).await?;
        let addr = host.addr();
        let (tx, mut events) = mpsc::channel(8);
        let (_dial, rx) = mpsc::channel(1);
        let server = tokio::spawn(async move {
            serve(&host, &tx, rx, &Gate::default(), &Network::default()).await
        });
        assert_eq!(
            presence::check(&viewer, addr.clone()).await?,
            Status::Available
        );
        assert!(events.try_recv().is_err());
        let conn = timeout(Duration::from_secs(8), viewer.connect(addr.clone(), ALPN)).await??;
        let mut client = start(conn, false);
        let Event::Verify {
            v4: _,
            stop,
            approve: Some(approve),
            ..
        } = next(&mut events).await
        else {
            panic!()
        };
        let Event::Verify { stop: _hold, .. } = next(&mut client).await else {
            panic!()
        };
        assert_eq!(presence::check(&probe, addr.clone()).await?, Status::Busy);
        approve.send(Access::default()).unwrap();
        let Event::Active {
            remote,
            input: _in,
            queue: _q,
            ..
        } = next(&mut events).await
        else {
            panic!()
        };
        assert_eq!(remote, viewer.id());
        let Event::Active {
            input: _i,
            queue: _out,
            ..
        } = next(&mut client).await
        else {
            panic!()
        };
        assert_eq!(presence::check(&probe, addr.clone()).await?, Status::Busy);
        assert!(matches!(next(&mut client).await, Event::Frame(_)));
        assert!(events.try_recv().is_err());
        let _ = stop.send(());
        assert!(matches!(next(&mut events).await, Event::End(_)));
        assert_eq!(presence::check(&probe, addr).await?, Status::Available);
        assert!(events.try_recv().is_err());
        server.abort();
        Ok(())
    }

    #[tokio::test]
    async fn reject_before_capture() -> Result<()> {
        let (_h, _v, a, b) = timeout(Duration::from_secs(12), peers()).await??;
        let mut host = start(a, true);
        let mut viewer = start(b, false);
        let Event::Verify {
            v4: _,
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
        check_session(start(a, true), start(b, false)).await
    }

    #[tokio::test]
    #[ignore = "uses a configured relay with temporary keys, test frames and files"]
    async fn hosted_session() -> Result<()> {
        timeout(Duration::from_secs(60), async {
            let network = Network::configured()?;
            ensure!(network.has_directory(), "Set NODRELIO_SERVER");
            let bind = || {
                network
                    .builder()
                    .clear_ip_transports()
                    .alpns(vec![AUTH_ALPN.to_vec()])
            };
            let host = bind().bind().await?;
            let viewer = bind().bind().await?;
            let (tx, mut status) = mpsc::channel(8);
            let (h, v) = (host.clone(), viewer.clone());
            let n = network.clone();
            let monitor = tokio::spawn(async move { watch_network(&h, &tx, &n).await });
            let number = loop {
                if let Some(Event::Number(number)) = status.recv().await {
                    break number;
                }
                ensure!(!status.is_closed(), "Network monitor exited");
            };
            monitor.abort();
            viewer.online().await;
            let (htx, hrx) = mpsc::channel(8);
            let (vtx, vrx) = mpsc::channel(8);
            let (_keep, hd) = mpsc::channel(1);
            let (dial, vd) = mpsc::channel(1);
            let n = network.clone();
            let a = tokio::spawn(async move { serve(&host, &htx, hd, &Gate::default(), &n).await });
            let b =
                tokio::spawn(async move { serve(&v, &vtx, vd, &Gate::default(), &network).await });
            dial.send((Target::parse(&number)?, Mode::Desktop)).await?;
            let result = check_session(hrx, vrx).await;
            a.abort();
            b.abort();
            result
        })
        .await?
    }

    #[tokio::test]
    async fn v4_video_and_verified_transfers_both_ways() -> Result<()> {
        let (_h, _v, a, b) = peers_with(DESKTOP_V4).await?;
        check_session(start(a, true), start(b, false)).await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn v4_clipboard_sound_and_fallback_keep_voice_available() -> Result<()> {
        let (_h, _v, a, b) = peers_with(DESKTOP_V4).await?;
        let (mut host, mut viewer) = (start(a, true), start(b, false));
        let Event::Verify {
            approve: Some(approve),
            stop,
            v4: true,
            ..
        } = next(&mut host).await
        else {
            panic!()
        };
        let _waiting = next(&mut viewer).await;
        approve
            .send(Access {
                clipboard: true,
                sound: true,
                ..Default::default()
            })
            .unwrap();
        let h = next(&mut host).await;
        let v = next(&mut viewer).await;
        let Event::Active {
            media: Some(sender),
            stats,
            ..
        } = &h
        else {
            panic!()
        };
        let Event::Active {
            media: Some(receiver),
            voice: Some(phone),
            stats: remote,
            ..
        } = &v
        else {
            panic!()
        };
        assert!(matches!(next(&mut viewer).await, Event::Frame(_)));
        assert_ne!(stats.codec.load(std::sync::atomic::Ordering::Relaxed), 0);
        sender.send.send("hola ñ".into()).await?;
        receiver.send.send("back".into()).await?;
        until(|| receiver.received.borrow().as_deref() == Some("hola ñ")).await;
        until(|| sender.received.borrow().as_deref() == Some("back")).await;
        stats.jpeg.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(matches!(next(&mut viewer).await, Event::Frame(_)));
        assert_eq!(remote.codec.load(std::sync::atomic::Ordering::Relaxed), 0);
        phone.commands.send(call::Command::Call).await?;
        assert_eq!(status(&mut host).await, call::Status::Incoming);
        let _ = stop.send(());
        Ok(())
    }
    async fn check_session(mut host: Events, mut viewer: Events) -> Result<()> {
        let Event::Verify {
            v4: _,
            project: None,
            code,
            approve: Some(approve),
            stop,
        } = next(&mut host).await
        else {
            panic!()
        };
        let Event::Verify {
            v4: _,
            project: None,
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
            ..Default::default()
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
            ..
        } = next(&mut viewer).await
        else {
            panic!()
        };
        assert_eq!(granted, access);
        let Event::Frame(frame) = next(&mut viewer).await else {
            panic!()
        };
        assert_eq!(frame.resolution(), [64, 32]);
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

    // Approves a view-only session and returns the call controls of both sides.
    async fn talkers(
        host: &mut Events,
        viewer: &mut Events,
    ) -> (oneshot::Sender<()>, call::Voice, call::Voice, Vec<Event>) {
        let Event::Verify {
            v4: _,
            approve: Some(approve),
            stop,
            ..
        } = next(host).await
        else {
            panic!()
        };
        let waiting = next(viewer).await;
        approve.send(Access::default()).unwrap();
        let (a, b) = (next(host).await, next(viewer).await);
        let voices = [&a, &b].map(|event| match event {
            Event::Active { voice, .. } => voice.clone().unwrap(),
            _ => panic!(),
        });
        let [ours, theirs] = voices;
        // Dropping these events would disconnect the session.
        (stop, ours, theirs, vec![waiting, a, b])
    }

    async fn status(events: &mut Events) -> call::Status {
        loop {
            match next(events).await {
                Event::Call(status) => return status,
                Event::Frame(_) | Event::Notice(_) => {}
                _ => panic!("unexpected event"),
            }
        }
    }

    async fn until(mut done: impl FnMut() -> bool) {
        timeout(Duration::from_secs(8), async {
            while !done() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn call_needs_both_people_and_releases_the_microphone() -> Result<()> {
        use crate::voice::Mic;
        use call::{Command, Status};
        let (_h, _v, a, b) = timeout(Duration::from_secs(12), peers_with(CALL_ALPN)).await??;
        let (raw, signals) = (b.clone(), b.clone());
        let (mut host, mut viewer) = (start(a, true), start(b, false));
        let (stop, ours, theirs, _keep) = talkers(&mut host, &mut viewer).await;

        // Audio that nobody accepted is ignored and never opens a device.
        raw.send_datagram(vec![0; 60].into())?;
        theirs.commands.send(Command::Call).await?;
        assert_eq!(status(&mut viewer).await, Status::Outgoing);
        assert_eq!(status(&mut host).await, Status::Incoming);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(ours.shared.mic(), Mic::Closed);
        assert_eq!(theirs.shared.mic(), Mic::Closed);
        ours.commands.send(Command::HangUp).await?;
        assert_eq!(status(&mut host).await, Status::Idle);
        assert_eq!(status(&mut viewer).await, Status::Idle);
        assert_eq!(ours.shared.mic(), Mic::Closed);

        ours.commands.send(Command::Call).await?;
        assert_eq!(status(&mut host).await, Status::Outgoing);
        assert_eq!(status(&mut viewer).await, Status::Incoming);
        theirs.commands.send(Command::Accept).await?;
        assert_eq!(status(&mut viewer).await, Status::Talking);
        assert_eq!(status(&mut host).await, Status::Talking);
        let drain = tokio::spawn(async move { while viewer.recv().await.is_some() {} });
        for voice in [&ours, &theirs] {
            until(|| voice.shared.levels()[1] > 0.02).await;
            assert_eq!(voice.shared.mic(), Mic::Open);
        }
        // Disconnecting the session also ends the call and turns both microphones off.
        stop.send(()).unwrap();
        for voice in [&ours, &theirs] {
            until(|| voice.shared.mic() == Mic::Closed).await;
        }
        signals.closed().await;
        drain.await?;
        Ok(())
    }

    #[tokio::test]
    async fn older_versions_have_no_calls() -> Result<()> {
        let (_h, _v, a, b) = timeout(Duration::from_secs(12), peers_with(AUTH_ALPN)).await??;
        let (mut host, mut viewer) = (start(a, true), start(b, false));
        let Event::Verify {
            v4: _,
            approve: Some(approve),
            stop: _one,
            ..
        } = next(&mut host).await
        else {
            panic!()
        };
        let Event::Verify { stop: _two, .. } = next(&mut viewer).await else {
            panic!()
        };
        approve.send(Access::default()).unwrap();
        for events in [&mut host, &mut viewer] {
            assert!(matches!(
                next(events).await,
                Event::Active { voice: None, .. }
            ));
        }
        Ok(())
    }

    #[tokio::test]
    async fn refused_and_duplicate_files_preserve_destination() -> Result<()> {
        let (_h, _v, host, viewer) = timeout(Duration::from_secs(12), peers()).await??;
        let (ui, mut events) = mpsc::channel(8);
        let (_keep, requests) = mpsc::channel(1);
        let server = tokio::spawn(async move {
            files::transfers(&host, &ui, requests, &Pace::default(), Default::default()).await
        });
        let src = tempfile::tempdir()?;
        let dst = tempfile::tempdir()?;
        let path = src.path().join("report.txt");
        let existing = dst.path().join("report.txt");
        std::fs::write(&path, "new data")?;
        std::fs::write(&existing, "original")?;
        for folder in [None, Some(dst.path().to_path_buf())] {
            let peer = viewer.clone();
            let file = path.clone();
            let send = tokio::spawn(async move {
                files::outgoing(&peer, Some(file), &Pace::default(), &Default::default()).await
            });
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
        assert!(
            desktop::control(rx, false, &AtomicBool::new(false), Arc::default(), false)
                .await
                .is_err()
        );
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

#[tokio::test]
#[ignore = "uses the public discovery service"]
async fn presence_by_number() -> Result<()> {
    timeout(Duration::from_secs(45), async {
        let host = Endpoint::builder(presets::N0)
            .alpns(vec![
                ALPN.to_vec(),
                AUTH_ALPN.to_vec(),
                presence::ALPN.to_vec(),
            ])
            .bind()
            .await?;
        let client = Endpoint::bind(presets::N0).await?;
        tokio::join!(host.online(), client.online());
        let remote = crate::address::parse(&crate::address::format(host.id()))?;
        let (ui, mut events) = mpsc::channel(4);
        let (_dial, dials) = mpsc::channel(1);
        let server = tokio::spawn(async move {
            serve(&host, &ui, dials, &Gate::default(), &Network::default()).await
        });
        let (mut monitor, worker) = presence::channel();
        tokio::time::sleep(Duration::from_secs(3)).await;
        monitor.update(vec![remote], false);
        let network = tokio::spawn(async move { worker.run(&client, &Network::default()).await });
        let result = monitor
            .results
            .wait_for(|r| r.contains_key(&remote))
            .await?[&remote];
        assert_eq!(result, presence::Status::Available);
        assert!(events.try_recv().is_err());
        drop(monitor);
        network.await?;
        server.abort();
        Ok::<_, anyhow::Error>(())
    })
    .await?
}

#[test]
fn old_access_json_and_local_monitor_selection() {
    let raw = r#"{"control":true,"files":false}"#;
    let mut access: Access = serde_json::from_str(raw).unwrap();
    assert!(access.control && !access.clipboard && !access.sound);
    access.monitor = Some(7);
    assert_eq!(serde_json::to_string(&access).unwrap(), raw);
}
