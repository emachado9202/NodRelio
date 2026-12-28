use crate::{
    pace::{Ladder, Pace, Quality},
    wire,
};
use anyhow::{Context, Result, ensure};
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use image::{ImageReader, RgbaImage, codecs::jpeg::JpegEncoder};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use serde::{Deserialize, Serialize};
use std::{
    io::Cursor,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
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
    Move(u16, u16),
    Button { right: bool, down: bool },
    Scroll(i8),
    Text(String),
    Special(Special),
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

#[cfg(test)]
fn capture() -> Result<RgbaImage> {
    Ok(RgbaImage::new(64, 32))
}

#[cfg(not(test))]
use capture_live as capture;

#[cfg(any(not(test), target_os = "linux"))]
fn capture_live() -> Result<RgbaImage> {
    let monitors = Monitor::all()?;
    let screen = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or(monitors.first())
        .context("No display found")?;
    screen
        .capture_image()
        .context("Check screen recording permissions")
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

pub async fn broadcast(mut tx: SendStream, conn: &Connection, pace: &Pace) -> Result<()> {
    const STILL: Duration = Duration::from_millis(700);
    // Ahead of files, which use the default of zero.
    tx.set_priority(1)?;
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut ladder = Ladder::default();
    let mut previous = None;
    let mut shown = ladder.quality();
    let mut last_sent = Instant::now();
    loop {
        tick.tick().await;
        let calling = pace.limited();
        let (quality, sharper) = if calling {
            (pace.quality(), pace.quality())
        } else {
            (ladder.quality(), ladder.sharper())
        };
        // Sharpen a still desktop, then refresh it occasionally. Changes are sent at once.
        let idle = last_sent.elapsed();
        let refresh = Duration::from_secs(if calling { 10 } else { 2 });
        let repeat = if idle >= STILL && sharper.width > shown.width {
            Some(sharper)
        } else {
            (idle >= refresh).then_some(shown)
        };
        let (image, moving, frame) = tokio::task::spawn_blocking(move || {
            let image = capture()?;
            let moving = previous.as_ref() != Some(&image);
            let quality = if moving { Some(quality) } else { repeat };
            let frame = match quality {
                Some(quality) => Some((encode(&image, quality)?, quality)),
                None => None,
            };
            Ok::<_, anyhow::Error>((image, moving, frame))
        })
        .await??;
        previous = Some(image);
        if let Some((data, quality)) = frame {
            let spent = deliver(conn, &mut tx, &data, pace).await?;
            if !calling {
                ladder.sent(spent, moving);
            }
            shown = quality;
            last_sent = Instant::now();
        }
    }
}

pub async fn display(mut rx: RecvStream, ui: &mpsc::Sender<crate::net::Event>) -> Result<()> {
    loop {
        let data = wire::read(&mut rx, MAX_FRAME).await?;
        let image = tokio::task::spawn_blocking(move || decode(data)).await??;
        ui.send(crate::net::Event::Frame(image)).await?;
    }
}

fn apply(device: &mut Enigo, event: Input) -> Result<()> {
    use Special::*;
    match event {
        Input::Move(x, y) => {
            let (w, h) = device.main_display()?;
            let scale =
                |value: u16, size: i32| (i64::from(value) * i64::from(size - 1) / 65535) as i32;
            device.move_mouse(scale(x, w), scale(y, h), Coordinate::Abs)?;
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
pub async fn control(mut rx: RecvStream, enabled: bool, ringing: &AtomicBool) -> Result<()> {
    if !enabled {
        let _: Input = wire::recv(&mut rx).await?;
        anyhow::bail!("Control denied");
    }
    // Short, because queued input was accepted before a call could start to ring.
    let (input, mut commands) = mpsc::channel(8);
    let mut worker = tokio::task::spawn_blocking(move || -> Result<()> {
        let mut device =
            Enigo::new(&Settings::default()).context("Check accessibility permissions")?;
        while let Some(event) = commands.blocking_recv() {
            for event in latest(event, &mut commands).into_iter().flatten() {
                if commands.is_closed() {
                    return Ok(());
                }
                apply(&mut device, event)?;
            }
        }
        Ok(())
    });
    tokio::select! {
        result = &mut worker => result?,
        result = async {
            loop {
                let event:Input = wire::recv(&mut rx).await?;
                if allowed(&event, ringing.load(Relaxed)) {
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
    let frame = decode(encode(&capture_live()?, crate::pace::FULL)?)?;
    assert_eq!(frame.resolution(), [1024, 768]);
    let mut device = Enigo::new(&Settings::default())?;
    apply(&mut device, Input::Move(0, 0))?;
    assert_eq!(device.location()?, (0, 0));
    apply(&mut device, Input::Move(u16::MAX, u16::MAX))?;
    assert_eq!(device.location()?, (1023, 767));
    apply(&mut device, Input::Text("Test".into()))?;
    apply(&mut device, Input::Special(Special::Backspace))?;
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
