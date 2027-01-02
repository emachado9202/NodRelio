//! Low-delay Annex B access units. Keep hardware sessions on their capture thread.
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use openh264::{
    OpenH264API,
    decoder::Decoder,
    encoder::{BitRate, Encoder, EncoderConfig, FrameRate, IntraFramePeriod},
    formats::{RgbaSliceU8, YUVBuffer, YUVSource},
};
#[cfg(any(windows, target_os = "macos"))]
use std::num::NonZeroU32;

#[cfg(windows)]
use kodecs_mediafoundation as hw;
#[cfg(target_os = "macos")]
use kodecs_videotoolbox as hw;

#[derive(Default)]
pub struct Stream {
    size: (u32, u32),
    bitrate: u32,
    frames: u64,
    software: Option<Encoder>,
    #[cfg(any(windows, target_os = "macos"))]
    accelerated: Option<hw::Encoder>,
}

#[cfg(any(windows, target_os = "macos"))]
fn n(x: u32) -> NonZeroU32 {
    NonZeroU32::new(x).expect("positive encoder setting")
}

impl Stream {
    #[cfg(target_os = "macos")]
    fn hardware(&mut self, yuv: &YUVBuffer) -> Result<Vec<u8>> {
        let (w, h) = self.size;
        if self.accelerated.is_none() {
            let mut cfg = hw::Config::new(
                hw::Profile::H264Main,
                n(w),
                n(h),
                hw::FrameRate::new(n(30), n(1)),
                n(self.bitrate),
            )?;
            cfg.rate.frame_drops = hw::FrameDrops::Never;
            self.accelerated = Some(hw::Encoder::new(cfg)?);
        }
        let buffer = hw::PixelBuffer::from_i420(
            w as usize,
            h as usize,
            hw::Range::Video,
            &[yuv.y(), yuv.u(), yuv.v()].concat(),
        )?;
        let out = self
            .accelerated
            .as_mut()
            .unwrap()
            .encode(&buffer, self.frames, self.frames.is_multiple_of(60))?
            .context("Delayed frame")?;
        Ok(out.payload.to_vec())
    }

    #[cfg(windows)]
    fn hardware(&mut self, yuv: &YUVBuffer) -> Result<Vec<u8>> {
        let (w, h) = self.size;
        if self.accelerated.is_none() {
            let cfg = hw::Config::new(
                hw::Profile::H264Main,
                n(w),
                n(h),
                hw::FrameRate {
                    numerator: n(30),
                    denominator: n(1),
                },
                hw::RateControl::Capped(n(self.bitrate)),
            );
            self.accelerated = Some(hw::Encoder::open(&cfg)?);
        }
        let mut pixels = yuv.y().to_vec();
        for (&u, &v) in yuv.u().iter().zip(yuv.v()) {
            pixels.extend([u, v]);
        }
        let frame = hw::Nv12Frame {
            width: n(w),
            height: n(h),
            stride: w as usize,
            data: &pixels,
        };
        let frames = self.accelerated.as_mut().unwrap().encode(
            frame,
            self.frames * 33333,
            self.frames.is_multiple_of(60),
        )?;
        ensure!(frames.len() == 1, "Delayed frame");
        Ok(frames[0].payload.to_vec())
    }

    pub fn encode(
        &mut self,
        image: &RgbaImage,
        limit: (u32, u32),
        bitrate: u32,
    ) -> Result<(u8, Vec<u8>)> {
        let scale = (limit.0 as f64 / image.width() as f64)
            .min(limit.1 as f64 / image.height() as f64)
            .min(1.);
        let fit = |d: u32| ((d as f64 * scale) as u32 & !1).max(2);
        let (w, h) = (fit(image.width()), fit(image.height()));
        ensure!(w >= 16 && h >= 16, "Small display");
        if self.size != (w, h) || self.bitrate != bitrate {
            *self = Self {
                size: (w, h),
                bitrate,
                ..Self::default()
            };
        }
        let small;
        let source = if (w, h) == image.dimensions() {
            image
        } else {
            small = image::imageops::resize(image, w, h, image::imageops::FilterType::Nearest);
            &small
        };
        let yuv = YUVBuffer::from_rgba8_source(RgbaSliceU8::new(
            source.as_raw(),
            (w as usize, h as usize),
        ));
        #[cfg(any(windows, target_os = "macos"))]
        if self.software.is_none() {
            if let Ok(packet) = self.hardware(&yuv) {
                self.frames += 1;
                return Ok((2, packet));
            }
            self.accelerated = None;
        }
        self.encode_software(&yuv)
    }

    fn encode_software(&mut self, yuv: &YUVBuffer) -> Result<(u8, Vec<u8>)> {
        if self.software.is_none() {
            let cfg = EncoderConfig::new()
                .bitrate(BitRate::from_bps(self.bitrate))
                .max_frame_rate(FrameRate::from_hz(30.))
                .intra_frame_period(IntraFramePeriod::from_num_frames(60))
                .rate_control_mode(openh264::encoder::RateControlMode::Bitrate)
                .skip_frames(true);
            self.software = Some(Encoder::with_api_config(OpenH264API::from_source(), cfg)?);
        }
        let packet = self.software.as_mut().unwrap().encode(yuv)?.to_vec();
        self.frames += 1;
        Ok((1, packet))
    }
}

#[derive(Default)]
pub struct Reader(Option<Decoder>);
impl Reader {
    pub fn decode(&mut self, data: &[u8]) -> Result<eframe::egui::ColorImage> {
        // Bound the coded dimensions before the native decoder allocates reference pictures.
        ensure!(
            data.starts_with(&[0, 0, 0, 1]) || data.starts_with(&[0, 0, 1]),
            "Invalid video"
        );
        let mut picture = false;
        for (i, unit) in openh264::nal_units(data).enumerate() {
            ensure!(i < 256 && unit.len() > 3, "Invalid NAL");
            let nal = &unit[3..];
            match nal[0] & 31 {
                7 => {
                    let s = kodecs_h264::Sps::parse(nal, 4096)
                        .map_err(|_| anyhow::anyhow!("Invalid SPS"))?;
                    ensure!(
                        s.width_mbs <= 120
                            && s.height_mbs <= 68
                            && s.frame_mbs_only
                            && s.max_num_ref_frames <= 8
                            && s.chroma_format_idc == 1
                            && s.bit_depth_luma == 8
                            && s.bit_depth_chroma == 8,
                        "Unsupported H.264 format"
                    );
                }
                1 | 5 => picture = true,
                6 | 8 | 9 | 12 => {}
                _ => anyhow::bail!("Unsupported NAL"),
            }
        }
        ensure!(picture, "Missing picture");
        if self.0.is_none() {
            self.0 = Some(Decoder::new()?);
        }
        let frame = self
            .0
            .as_mut()
            .unwrap()
            .decode(data)?
            .context("Missing video frame")?;
        let (w, h) = frame.dimensions();
        ensure!(
            (1..=1920).contains(&w) && (1..=1080).contains(&h),
            "Invalid dimensions"
        );
        let mut rgb = vec![0; w * h * 3];
        frame.write_rgb8(&mut rgb);
        Ok(eframe::egui::ColorImage::from_rgb([w, h], &rgb))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn video_round_trip_and_resize() -> Result<()> {
        let mut stream = Stream::default();
        let mut reader = Reader::default();
        for w in [320, 320, 640] {
            let frame = RgbaImage::from_pixel(w, 240, image::Rgba([250, 10, 10, 255]));
            let (backend, data) = stream.encode(&frame, (1920, 1080), 2_000_000)?;
            eprintln!("video backend {backend}");
            let image = reader.decode(&data)?;
            assert_eq!(image.resolution(), [w as usize, 240]);
            assert!(image.pixels()[0].r() > 180);
        }
        assert!(reader.decode(&[0, 0, 1, 7, 1]).is_err());
        Ok(())
    }
}

#[test]
fn full_hd_software_and_automatic_encode_decode() -> Result<()> {
    let mut image = RgbaImage::from_pixel(1920, 1080, image::Rgba([26, 80, 145, 255]));
    let mut cpu = Stream {
        bitrate: 3_000_000,
        ..Default::default()
    };
    let yuv = YUVBuffer::from_rgba8_source(RgbaSliceU8::new(image.as_raw(), (1920, 1080)));
    let (_, bytes) = cpu.encode_software(&yuv)?;
    assert_eq!(Reader::default().decode(&bytes)?.resolution(), [1920, 1080]);
    let mut stream = Stream::default();
    let mut reader = Reader::default();
    for i in 0..3 {
        for pixel in image.rows_mut().nth(i * 20).unwrap() {
            *pixel = image::Rgba([244, 244, 244, 255]);
        }
        let start = std::time::Instant::now();
        let (backend, bytes) = stream.encode(&image, (1920, 1080), 3_000_000)?;
        let decoded = reader.decode(&bytes)?;
        assert_eq!(decoded.resolution(), [1920, 1080]);
        eprintln!(
            "1080p synthetic backend {backend}, {} bytes, encode + decode {:?}",
            bytes.len(),
            start.elapsed()
        );
    }
    Ok(())
}
