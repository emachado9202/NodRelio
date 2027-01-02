use crate::{
    pace::{Ladder, Pace, Quality},
    wire,
};
use anyhow::{Context, Result, ensure};
#[cfg(not(windows))]
use enigo::Coordinate;
use enigo::{Axis, Button, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use image::{ImageReader, RgbaImage, codecs::jpeg::JpegEncoder};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use serde::{Deserialize, Serialize};
use std::{
    io::Cursor,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};
use tokio::{
    sync::mpsc,
    time::{Instant, sleep, timeout},
};
#[cfg(any(not(test), target_os = "linux"))]
use xcap::Monitor;

const MAX_FRAME: usize = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize, Debug)]
pub enum Input {
    JpegFallback,
    Move(u16, u16),
    Button {
        right: bool,
        down: bool,
    },
    Scroll(i8),
    Text(String),
    Special(Special),
    Shortcut {
        key: char,
        primary: bool,
        alt: bool,
        shift: bool,
    },
}

#[derive(Serialize, Deserialize, Debug)]
pub enum Special {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Tab,
    Backspace,
    Delete,
    Escape,
    Home,
    End,
    PageUp,
    PageDown,
}

#[derive(Clone, Copy, Default)]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Default)]
pub struct Stats {
    pub frames: AtomicU64,
    pub codec: AtomicU8,
    pub work_ms: AtomicU64,
    pub send_ms: AtomicU64,
    pub paused: AtomicBool,
    pub jpeg: AtomicBool,
    pub fallback: AtomicBool,
    pub monitor: Mutex<Option<u32>>,
    region: Mutex<Region>,
}
impl Stats {
    fn record(&self, codec: u8, ms: u64) {
        self.codec.store(codec, Relaxed);
        self.work_ms.store(ms, Relaxed);
        self.frames.fetch_add(1, Relaxed);
    }
}

pub fn monitors() -> Vec<(u32, String)> {
    #[cfg(not(test))]
    if let Ok(monitors) = Monitor::all() {
        return monitors
            .iter()
            .enumerate()
            .filter_map(|(i, m)| {
                Some((
                    m.id().ok()?,
                    format!(
                        "{} · {} ({}×{})",
                        i + 1,
                        m.friendly_name().unwrap_or_default(),
                        m.width().ok()?,
                        m.height().ok()?
                    ),
                ))
            })
            .collect();
    }
    Vec::new()
}

#[cfg(test)]
fn capture(_: &Stats) -> Result<RgbaImage> {
    Ok(RgbaImage::new(64, 32))
}
#[cfg(not(test))]
use capture_live as capture;

#[cfg(any(not(test), target_os = "linux"))]
fn capture_live(stats: &Stats) -> Result<RgbaImage> {
    let screens = Monitor::all()?;
    let mut selected = stats.monitor.lock().unwrap();
    let screen = match *selected {
        Some(id) => screens.iter().find(|m| m.id().ok() == Some(id)),
        None => screens
            .iter()
            .find(|m| m.is_primary().unwrap_or(false))
            .or(screens.first()),
    }
    .context("Selected display disconnected")?;
    *selected = Some(screen.id()?);
    let bounds = Region {
        x: screen.x()?,
        y: screen.y()?,
        width: screen.width()?,
        height: screen.height()?,
    };
    drop(selected);
    let frame = screen
        .capture_image()
        .context("Check screen recording permissions")?;
    *stats.region.lock().unwrap() = bounds;
    Ok(frame)
}
fn encode(image: &RgbaImage, quality: Quality) -> Result<Vec<u8>> {
    let (width, height) = image.dimensions();
    let scale = (f64::from(quality.width) / f64::from(width))
        .min(f64::from(quality.height) / f64::from(height));
    let rgb = if scale < 1. {
        let fit = |size: u32| ((f64::from(size) * scale).round() as u32).max(1);
        let small = image::imageops::resize(
            image,
            fit(width),
            fit(height),
            image::imageops::FilterType::Nearest,
        );
        image::DynamicImage::ImageRgba8(small).into_rgb8()
    } else {
        image::buffer::ConvertBuffer::convert(image)
    };
    let mut data = Vec::new();
    JpegEncoder::new_with_quality(&mut data, quality.jpeg).encode_image(&rgb)?;
    ensure!(data.len() <= MAX_FRAME, "Frame too large");
    Ok(data)
}

fn decode(data: Vec<u8>) -> Result<eframe::egui::ColorImage> {
    let mut reader = ImageReader::with_format(Cursor::new(data), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1600);
    limits.max_image_height = Some(1000);
    limits.max_alloc = Some(24 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode()?.into_rgb8();
    Ok(eframe::egui::ColorImage::from_rgb(
        [img.width() as usize, img.height() as usize],
        &img,
    ))
}

/// Bytes that left the send buffer, without those that must be sent again.
fn departed(conn: &Connection) -> u64 {
    let stats = conn.stats();
    stats.sent_bytes.saturating_sub(stats.lost_bytes)
}

/// Sends one frame and waits until the connection has taken it. Writing alone returns while more
/// than a megabyte still waits in buffers, and every later frame would arrive that much too late.
async fn deliver(
    conn: &Connection,
    tx: &mut SendStream,
    data: &[u8],
    pace: &Pace,
) -> Result<Duration> {
    let start = Instant::now();
    let goal = departed(conn) + data.len() as u64;
    pace.message(tx, data).await?;
    // Counters are estimates, so never let them stop the picture.
    let _ = timeout(Duration::from_secs(5), async {
        while departed(conn) < goal {
            sleep(Duration::from_millis(4)).await;
        }
    })
    .await;
    Ok(start.elapsed())
}

struct Job {
    quality: Quality,
    repeat: Option<Quality>,
    bitrate: u32,
    reply: tokio::sync::oneshot::Sender<Result<Shot>>,
}
struct Shot {
    moving: bool,
    frame: Option<(Vec<u8>, Quality, u8)>,
}

// A single outstanding request keeps the capture worker on one native thread and
// stops it from accumulating frames while QUIC or an audio budget is the bottleneck.
fn worker(stats: Arc<Stats>, v4: bool, mut jobs: mpsc::Receiver<Job>) {
    let mut previous = None;
    let mut stream = crate::video::Stream::default();
    let mut last_mode = None;
    let mut failed = false;
    while let Some(job) = jobs.blocking_recv() {
        if job.reply.is_closed() {
            break;
        }
        let result = (|| {
            let image = capture(&stats)?;
            let h264 = v4 && !failed && !stats.jpeg.load(Relaxed) && !stats.fallback.load(Relaxed);
            let moving = previous.as_ref() != Some(&image) || last_mode != Some(h264);
            last_mode = Some(h264);
            let mut frame = None;
            if let Some(q) = if moving {
                Some(job.quality)
            } else {
                job.repeat
            } {
                let limit = if q == crate::pace::FULL {
                    (1920, 1080)
                } else {
                    (q.width, q.height)
                };
                let mut packet = None;
                if h264 {
                    match stream.encode(&image, limit, job.bitrate) {
                        Ok((_, data)) if data.is_empty() => {
                            // OpenH264 can skip a frame to meet its bitrate budget. Retry
                            // the most recent image, including the last update before idle.
                            previous = None;
                            return Ok(Shot {
                                moving,
                                frame: None,
                            });
                        }
                        Ok((tag, data)) if !data.is_empty() && data.len() <= MAX_FRAME => {
                            packet = Some((tag, data))
                        }
                        _ => failed = true,
                    }
                }
                let (tag, mut data) = if let Some(encoded) = packet {
                    encoded
                } else {
                    stream = crate::video::Stream::default();
                    (0, encode(&image, q)?)
                };
                if v4 {
                    data.insert(0, tag);
                }
                frame = Some((data, q, tag));
            }
            previous = Some(image);
            Ok(Shot { moving, frame })
        })();
        if job.reply.send(result).is_err() {
            break;
        }
    }
}

pub async fn broadcast(
    mut tx: SendStream,
    conn: &Connection,
    pace: &Pace,
    stats: Arc<Stats>,
) -> Result<()> {
    let v4 = conn.alpn() == crate::net::DESKTOP_V4;
    tx.set_priority(1)?;
    let (jobs, rx) = mpsc::channel(1);
    let counters = stats.clone();
    tokio::task::spawn_blocking(move || worker(counters, v4, rx));
    let mut ladder = Ladder::default();
    let mut shown = ladder.quality();
    let mut last_sent = Instant::now();
    loop {
        let start = Instant::now();
        let calling = pace.limited();
        let quality = if calling {
            pace.quality()
        } else {
            ladder.quality()
        };
        let idle = last_sent.elapsed();
        let repeat = if !calling
            && idle >= Duration::from_millis(700)
            && ladder.sharper().width > shown.width
        {
            Some(ladder.sharper())
        } else {
            (idle >= Duration::from_secs(if calling { 10 } else { 2 })).then_some(shown)
        };
        let relay = conn.paths().iter().any(|p| p.is_selected() && p.is_relay());
        let bitrate = match quality.width {
            ..=960 => 300_000,
            961..=1280 => 900_000,
            _ if calling => 1_200_000,
            _ if relay => 2_500_000,
            _ => 5_000_000,
        };
        let (reply, answer) = tokio::sync::oneshot::channel();
        jobs.send(Job {
            quality,
            repeat,
            bitrate,
            reply,
        })
        .await
        .map_err(|_| anyhow::anyhow!("Capture worker stopped"))?;
        let shot = answer.await??;
        if let Some((data, q, tag)) = shot.frame {
            stats.record(tag, start.elapsed().as_millis() as u64);
            let spent = deliver(conn, &mut tx, &data, pace).await?;
            stats.send_ms.store(spent.as_millis() as u64, Relaxed);
            if !calling {
                ladder.sent(spent, shot.moving);
            }
            shown = q;
            last_sent = Instant::now();
        }
        let ms = if v4 && stats.codec.load(Relaxed) != 0 && !calling {
            33
        } else {
            100
        };
        tokio::time::sleep_until(start + Duration::from_millis(ms)).await;
    }
}

pub async fn display(
    mut rx: RecvStream,
    ui: &mpsc::Sender<crate::net::Event>,
    v4: bool,
    stats: &Stats,
    fallback: &mpsc::Sender<Input>,
) -> Result<()> {
    let mut requested = false;
    let mut draining = 0;
    let mut reader = crate::video::Reader::default();
    loop {
        let mut data = wire::read(&mut rx, MAX_FRAME + usize::from(v4)).await?;
        ensure!(!data.is_empty(), "Missing frame");
        let tag = if v4 { data.remove(0) } else { 0 };
        if requested && tag != 0 {
            ensure!(draining < 8, "Expected JPEG fallback");
            draining += 1;
            continue;
        }
        let start = Instant::now();
        let result = tokio::task::spawn_blocking(move || {
            let image = match tag {
                0 => {
                    reader = crate::video::Reader::default();
                    decode(data)?
                }
                1 | 2 => reader.decode(&data)?,
                _ => anyhow::bail!("Unsupported video codec"),
            };
            Ok::<_, anyhow::Error>((reader, image))
        })
        .await?;
        let (next, image) = match result {
            Ok(pair) => pair,
            Err(_) if matches!(tag, 1 | 2) && !requested => {
                requested = true;
                reader = crate::video::Reader::default();
                fallback.send(Input::JpegFallback).await?;
                continue;
            }
            Err(e) => return Err(e),
        };
        reader = next;
        stats.record(tag, start.elapsed().as_millis() as u64);
        ui.send(crate::net::Event::Frame(image)).await?;
    }
}

fn point(r: Region, x: u16, y: u16) -> Result<(i32, i32)> {
    ensure!(r.width > 0 && r.height > 0, "No active monitor");
    let scale = |pos: u16, size: u32| (i64::from(pos) * i64::from(size - 1) / 65535) as i32;
    Ok((
        r.x.saturating_add(scale(x, r.width)),
        r.y.saturating_add(scale(y, r.height)),
    ))
}
fn apply(device: &mut Enigo, event: Input, region: Region) -> Result<()> {
    use Special::*;
    match event {
        Input::JpegFallback => anyhow::bail!("Unexpected video request"),
        Input::Move(x, y) => {
            let (x, y) = point(region, x, y)?;
            #[cfg(not(windows))]
            device.move_mouse(x, y, Coordinate::Abs)?;
            // Enigo's Windows absolute path normalizes to the primary display.
            #[cfg(windows)]
            {
                #[link(name = "user32")]
                unsafe extern "system" {
                    fn SetCursorPos(x: i32, y: i32) -> i32;
                }
                // SAFETY: SetCursorPos takes two signed virtual-desktop coordinates by value.
                ensure!(unsafe { SetCursorPos(x, y) } != 0, "Pointer move failed");
            }
        }
        Input::Shortcut {
            key,
            primary,
            alt,
            shift,
        } => {
            let key = match key {
                'a'..='z' | '0'..='9' => Key::Unicode(key),
                '\t' => Key::Tab,
                _ => anyhow::bail!("Invalid shortcut"),
            };
            ensure!(primary || alt || shift, "Missing modifier");
            let command = if cfg!(target_os = "macos") {
                Key::Meta
            } else {
                Key::Control
            };
            let mut pressed = Vec::new();
            let result = (|| {
                for (active, k) in [(primary, command), (alt, Key::Alt), (shift, Key::Shift)] {
                    if active {
                        device.key(k, Direction::Press)?;
                        pressed.push(k);
                    }
                }
                device.key(key, Direction::Click)
            })();
            for k in pressed.into_iter().rev() {
                let _ = device.key(k, Direction::Release);
            }
            result?;
        }
        Input::Button { right, down } => device.button(
            if right { Button::Right } else { Button::Left },
            if down {
                Direction::Press
            } else {
                Direction::Release
            },
        )?,
        Input::Scroll(lines) => device.scroll(i32::from(lines.clamp(-10, 10)), Axis::Vertical)?,
        Input::Text(text) => {
            ensure!(
                text.len() <= 512 && !text.chars().any(char::is_control),
                "Invalid text"
            );
            device.text(&text)?;
        }
        Input::Special(key) => device.key(
            match key {
                Up => Key::UpArrow,
                Down => Key::DownArrow,
                Left => Key::LeftArrow,
                Right => Key::RightArrow,
                Enter => Key::Return,
                Tab => Key::Tab,
                Backspace => Key::Backspace,
                Delete => Key::Delete,
                Escape => Key::Escape,
                Home => Key::Home,
                End => Key::End,
                PageUp => Key::PageUp,
                PageDown => Key::PageDown,
            },
            Direction::Click,
        )?,
    }
    Ok(())
}

// Remote input cannot answer a call that rings on this computer. Releases still pass so no
// button stays pressed.
fn allowed(event: &Input, ringing: bool) -> bool {
    !ringing || matches!(event, Input::Button { down: false, .. })
}

#[test]
fn ringing_blocks_remote_answers() {
    let button = |down| Input::Button { right: false, down };
    assert!(allowed(&button(true), false));
    assert!(!allowed(&button(true), true));
    assert!(allowed(&button(false), true));
    assert!(!allowed(&Input::Special(Special::Enter), true));
}

/// Skips pointer positions that are already outdated by the next one. Everything else keeps its
/// place, so a click still lands where it was made.
pub fn latest(mut event: Input, queue: &mut mpsc::Receiver<Input>) -> [Option<Input>; 2] {
    while matches!(event, Input::Move(..)) {
        match queue.try_recv() {
            Ok(next @ Input::Move(..)) => event = next,
            Ok(next) => return [Some(event), Some(next)],
            Err(_) => break,
        }
    }
    [Some(event), None]
}

#[test]
fn outdated_positions_are_skipped() {
    let (tx, mut rx) = mpsc::channel(8);
    let button = |down| Input::Button { right: false, down };
    for event in [
        Input::Move(1, 1),
        Input::Move(2, 2),
        button(true),
        Input::Move(3, 3),
        Input::Move(4, 4),
        button(false),
    ] {
        tx.try_send(event).unwrap();
    }
    let mut seen = Vec::new();
    while let Ok(event) = rx.try_recv() {
        seen.extend(latest(event, &mut rx).into_iter().flatten());
    }
    assert!(matches!(
        seen[..],
        [
            Input::Move(2, 2),
            Input::Button { down: true, .. },
            Input::Move(4, 4),
            Input::Button { down: false, .. },
        ]
    ));
}

// Keep native handles on one thread. A disconnected session discards queued input.
pub async fn control(
    mut rx: RecvStream,
    enabled: bool,
    ringing: &AtomicBool,
    stats: Arc<Stats>,
    v4: bool,
) -> Result<()> {
    if !enabled {
        loop {
            let event: Input = wire::recv(&mut rx).await?;
            ensure!(
                v4 && matches!(event, Input::JpegFallback) && !stats.fallback.swap(true, Relaxed),
                "Control denied"
            );
        }
    }
    // Short, because queued input was accepted before a call could start to ring.
    let (input, mut commands) = mpsc::channel(8);
    let status = stats.clone();
    let mut worker = tokio::task::spawn_blocking(move || -> Result<()> {
        let mut device =
            Enigo::new(&Settings::default()).context("Check accessibility permissions")?;
        while let Some(event) = commands.blocking_recv() {
            for event in latest(event, &mut commands).into_iter().flatten() {
                if commands.is_closed() {
                    return Ok(());
                }
                if allowed(&event, status.paused.load(Relaxed)) {
                    let region = *status.region.lock().unwrap();
                    apply(&mut device, event, region)?;
                }
            }
        }
        Ok(())
    });
    tokio::select! {
        result = &mut worker => result?,
        result = async {
            loop {
                let event:Input = wire::recv(&mut rx).await?;
                if matches!(event,Input::JpegFallback){
                    ensure!(v4 && !stats.fallback.swap(true,Relaxed),"Invalid video request");
                    continue;
                }
                ensure!(v4 || !matches!(event,Input::Shortcut{..}),"Shortcut unavailable");
                if allowed(&event, ringing.load(Relaxed)||stats.paused.load(Relaxed)) {
                    input.send(event).await?;
                }
            }
        } => result
    }
}

#[test]
fn bounded_jpeg_roundtrip() {
    let data = encode(&RgbaImage::new(1800, 900), crate::pace::FULL).unwrap();
    assert_eq!(decode(data).unwrap().resolution(), [1600, 800]);
    assert!(decode(vec![0; 100]).is_err());
}

#[cfg(all(test, target_os = "linux"))]
#[test]
#[ignore = "only for an isolated Xvfb display"]
fn virtual_display() -> Result<()> {
    ensure!(
        std::env::var("NODRELIO_TEST_XVFB").as_deref() == Ok("1"),
        "Requires isolated Xvfb"
    );
    let stats = Stats::default();
    let frame = decode(encode(&capture_live(&stats)?, crate::pace::FULL)?)?;
    let r = *stats.region.lock().unwrap();
    assert_eq!(frame.resolution(), [1024, 768]);
    let mut device = Enigo::new(&Settings::default())?;
    apply(&mut device, Input::Move(0, 0), r)?;
    assert_eq!(device.location()?, (0, 0));
    apply(&mut device, Input::Move(u16::MAX, u16::MAX), r)?;
    assert_eq!(device.location()?, (1023, 767));
    apply(&mut device, Input::Text("Test".into()), r)?;
    apply(&mut device, Input::Special(Special::Backspace), r)?;
    Ok(())
}

// Sends at a fixed rate, like a relay with a limit for each client.
#[cfg(test)]
#[derive(Clone, Debug)]
struct Slow;

#[cfg(test)]
impl noq_proto::congestion::Controller for Slow {
    fn on_congestion_event(
        &mut self,
        _: std::time::Instant,
        _: std::time::Instant,
        _: bool,
        _: bool,
        _: u64,
        _: u64,
    ) {
    }
    fn on_mtu_update(&mut self, _: u16) {}
    fn window(&self) -> u64 {
        1_000_000
    }
    fn metrics(&self) -> noq_proto::congestion::ControllerMetrics {
        let mut metrics = noq_proto::congestion::ControllerMetrics::default();
        metrics.congestion_window = self.window();
        metrics.pacing_rate = Some(1_000_000);
        metrics
    }
    fn clone_box(&self) -> Box<dyn noq_proto::congestion::Controller> {
        Box::new(self.clone())
    }
    fn initial_window(&self) -> u64 {
        self.window()
    }
    fn into_any(self: Box<Self>) -> Box<dyn std::any::Any> {
        self
    }
}

#[cfg(test)]
impl noq_proto::congestion::ControllerFactory for Slow {
    fn build(
        self: std::sync::Arc<Self>,
        _: std::time::Instant,
        _: u16,
    ) -> Box<dyn noq_proto::congestion::Controller> {
        Box::new(Slow)
    }
}

#[cfg(test)]
#[tokio::test]
async fn frames_do_not_pile_up_on_a_slow_connection() -> Result<()> {
    use iroh::{Endpoint, endpoint::presets};
    const FRAME: usize = 100_000;
    let slow = iroh::endpoint::QuicTransportConfig::builder()
        .congestion_controller_factory(std::sync::Arc::new(Slow))
        .build();
    let host = Endpoint::builder(presets::Minimal)
        .alpns(vec![b"test".to_vec()])
        .transport_config(slow)
        .bind()
        .await?;
    let viewer = Endpoint::bind(presets::Minimal).await?;
    let (incoming, outgoing) = tokio::join!(
        async { host.accept().await.unwrap().await },
        viewer.connect(host.addr(), b"test")
    );
    let (incoming, outgoing) = (incoming?, outgoing?);
    let origin = Instant::now();
    let receive = async {
        let mut rx = outgoing.accept_uni().await?;
        let mut worst = Duration::ZERO;
        for _ in 0..15 {
            let data = wire::read(&mut rx, FRAME).await?;
            let sent = Duration::from_micros(u64::from_be_bytes(data[..8].try_into()?));
            worst = worst.max(origin.elapsed() - sent);
        }
        Ok::<_, anyhow::Error>(worst)
    };
    let send = async {
        let mut tx = incoming.open_uni().await?;
        let mut data = vec![0; FRAME];
        for _ in 0..15 {
            data[..8].copy_from_slice(&(origin.elapsed().as_micros() as u64).to_be_bytes());
            deliver(&incoming, &mut tx, &data, &Pace::default()).await?;
        }
        Ok::<_, anyhow::Error>(tx)
    };
    let (worst, _tx) = tokio::try_join!(receive, send)?;
    eprintln!("oldest frame on arrival: {worst:?}");
    assert!(worst < Duration::from_millis(700), "{worst:?}");
    Ok(())
}

#[test]
fn pointer_tracks_negative_and_offset_displays() {
    let r = Region {
        x: -1920,
        y: 200,
        width: 1920,
        height: 1080,
    };
    assert_eq!(point(r, 0, 0).unwrap(), (-1920, 200));
    assert_eq!(point(r, u16::MAX, u16::MAX).unwrap(), (-1, 1279));
    assert!(point(Region::default(), 0, 0).is_err());
}
