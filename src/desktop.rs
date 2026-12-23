use crate::{
    pace::{Pace, Quality},
    wire,
};
use anyhow::{Context, Result, ensure};
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use image::{ImageReader, codecs::jpeg::JpegEncoder};
use iroh::endpoint::{RecvStream, SendStream};
use serde::{Deserialize, Serialize};
use std::{
    io::Cursor,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::Duration,
};
use tokio::sync::mpsc;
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
fn capture(quality: Quality) -> Result<Vec<u8>> {
    encode(image::RgbaImage::new(64, 32), quality)
}

#[cfg(not(test))]
use capture_live as capture;

#[cfg(any(not(test), target_os = "linux"))]
fn capture_live(quality: Quality) -> Result<Vec<u8>> {
    let monitors = Monitor::all()?;
    let screen = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or(monitors.first())
        .context("No display found")?;
    let image = screen
        .capture_image()
        .context("Check screen recording permissions")?;
    encode(image, quality)
}

fn encode(image: image::RgbaImage, quality: Quality) -> Result<Vec<u8>> {
    let mut image = image::DynamicImage::ImageRgba8(image);
    if image.width() > quality.width || image.height() > quality.height {
        image = image.resize(
            quality.width,
            quality.height,
            image::imageops::FilterType::Nearest,
        );
    }
    let mut data = Vec::new();
    JpegEncoder::new_with_quality(&mut data, quality.jpeg).encode_image(&image.to_rgb8())?;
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

pub async fn broadcast(mut tx: SendStream, pace: &Pace) -> Result<()> {
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut previous = Vec::new();
    let mut last_sent = tokio::time::Instant::now();
    loop {
        tick.tick().await;
        let data = tokio::task::spawn_blocking({
            let quality = pace.quality();
            move || capture(quality)
        })
        .await??;
        // Refresh static desktops occasionally while keeping interactive changes immediate.
        let refresh = Duration::from_secs(if pace.limited() { 10 } else { 2 });
        if data != previous || last_sent.elapsed() >= refresh {
            pace.message(&mut tx, &data).await?;
            previous = data;
            last_sent = tokio::time::Instant::now();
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

// Keep native handles on one thread. A disconnected session discards queued input.
pub async fn control(mut rx: RecvStream, enabled: bool, ringing: &AtomicBool) -> Result<()> {
    if !enabled {
        let _: Input = wire::recv(&mut rx).await?;
        anyhow::bail!("Control denied");
    }
    let (input, mut commands) = mpsc::channel(8);
    let mut worker = tokio::task::spawn_blocking(move || -> Result<()> {
        let mut device =
            Enigo::new(&Settings::default()).context("Check accessibility permissions")?;
        while let Some(event) = commands.blocking_recv() {
            if commands.is_closed() {
                break;
            }
            apply(&mut device, event)?;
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
    let data = encode(image::RgbaImage::new(1800, 900), crate::pace::FULL).unwrap();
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
    let frame = decode(capture_live(crate::pace::FULL)?)?;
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
