//! A dedicated v4 stream, established before files, carries explicit clipboard offers and
//! optional host playback audio. Neither direction writes the clipboard automatically.
use crate::{
    audio::{Input, Output, TICK},
    net::{Access, Event},
    wire,
};
use anyhow::{Result, ensure};
use iroh::endpoint::Connection;
use opus::{Application, Bitrate, Channels, Decoder, Encoder};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};
use tokio::sync::{mpsc, watch};

pub const TEXT_LIMIT: usize = 64 * 1024;
const SAMPLES: usize = 2 * TICK;

#[derive(Clone)]
pub struct Panel {
    pub send: mpsc::Sender<String>,
    pub received: watch::Receiver<Option<String>>,
    pub audible: Arc<AtomicBool>,
}

pub struct Lane {
    outgoing: mpsc::Receiver<String>,
    incoming: watch::Sender<Option<String>>,
    audible: Arc<AtomicBool>,
}

pub fn channel() -> (Panel, Lane) {
    let (send, outgoing) = mpsc::channel(1);
    let (incoming, received) = watch::channel(None);
    let audible = Arc::new(AtomicBool::new(true));
    (
        Panel {
            send,
            received,
            audible: audible.clone(),
        },
        Lane {
            outgoing,
            incoming,
            audible,
        },
    )
}

fn capture(tx: mpsc::Sender<Vec<u8>>, enabled: &AtomicBool, paused: &AtomicBool) -> Result<()> {
    let mut source = Input::loopback()?;
    let mut enc = Encoder::new(48000, Channels::Mono, Application::Audio)?;
    enc.set_bitrate(Bitrate::Bits(48000))?;
    let mut buf = [0.; SAMPLES];
    let mut second = false;
    while !tx.is_closed() {
        ensure!(!source.failed(), "System output unavailable");
        let mut tick = [0.; TICK];
        if !source.read(&mut tick) {
            std::thread::sleep(Duration::from_millis(4));
            continue;
        }
        if paused.load(Relaxed) || !enabled.load(Relaxed) {
            second = false;
            continue;
        }
        let offset = if second { TICK } else { 0 };
        buf[offset..offset + TICK].copy_from_slice(&tick);
        if second {
            let mut packet = vec![1; 401];
            let n = enc.encode_float(&buf, &mut packet[1..])?;
            packet.truncate(n + 1);
            let _ = tx.try_send(packet);
        }
        second = !second;
    }
    Ok(())
}

fn play(mut rx: mpsc::Receiver<Vec<u8>>, enabled: &AtomicBool) -> Result<()> {
    let mut sink = Output::open(None)?;
    let mut dec = Decoder::new(48000, Channels::Mono)?;
    let mut buf = [0.; SAMPLES];
    while let Some(packet) = rx.blocking_recv() {
        if !enabled.load(Relaxed) {
            continue;
        }
        ensure!(
            dec.decode_float(&packet, &mut buf, false)? == SAMPLES,
            "Invalid audio duration"
        );
        for tick in buf.as_chunks::<TICK>().0 {
            while !sink.ready() {
                if rx.is_closed() {
                    return Ok(());
                }
                ensure!(!sink.failed(), "Output unavailable");
                std::thread::sleep(Duration::from_millis(3));
            }
            sink.write(tick);
        }
    }
    Ok(())
}

impl Lane {
    pub async fn run(
        mut self,
        conn: &Connection,
        host: bool,
        access: Access,
        ui: &mpsc::Sender<Event>,
        paused: Arc<AtomicBool>,
        mut stream: (iroh::endpoint::SendStream, iroh::endpoint::RecvStream),
    ) -> Result<()> {
        let (sound, mut audio) = mpsc::channel(4);
        let (playback, packets) = mpsc::channel(5);
        if access.sound {
            let enabled = self.audible.clone();
            let ui = ui.clone();
            tokio::task::spawn_blocking(move || {
                let result = if host {
                    capture(sound, &enabled, &paused)
                } else {
                    play(packets, &enabled)
                };
                if result.is_err() {
                    enabled.store(false, Relaxed);
                    let _ = ui.try_send(Event::Notice(
                        "System audio unavailable. Check output and permissions.".into(),
                    ));
                }
            });
        }
        let send = async {
            loop {
                let data = tokio::select! {
                    Some(text)=self.outgoing.recv()=>{
                        ensure!(access.clipboard && !text.is_empty() && text.len()<=TEXT_LIMIT,"Clipboard denied");
                        let mut data=vec![0];data.extend(text.as_bytes());data
                    }
                    Some(data)=audio.recv()=>data,
                    else=>return std::future::pending::<Result<()>>().await
                };
                wire::write(&mut stream.0, &data).await?;
            }
        };
        let read = async {
            let mut last = None;
            loop {
                let data = wire::read(&mut stream.1, TEXT_LIMIT + 1).await?;
                match data.as_slice() {
                    [0, text @ ..] if access.clipboard && !text.is_empty() => {
                        if last.is_none_or(|t: std::time::Instant| {
                            t.elapsed() >= Duration::from_millis(500)
                        }) {
                            self.incoming
                                .send_replace(Some(std::str::from_utf8(text)?.to_owned()));
                            last = Some(std::time::Instant::now());
                        }
                    }
                    [1, packet @ ..]
                        if !host && access.sound && (1..=400).contains(&packet.len()) =>
                    {
                        let _ = playback.try_send(packet.to_vec());
                    }
                    _ => anyhow::bail!("Unexpected media message"),
                }
            }
        };
        tokio::select! {r=send=>r,r=read=>r,_=conn.closed()=>Ok(())}
    }
}
