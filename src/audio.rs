//! Sound devices. Callbacks only touch lock-free queues and carry 10 ms blocks at 48 kHz.
use anyhow::Result;

pub const RATE: usize = 48_000;
pub const TICK: usize = RATE / 100;
pub type Tick = [f32; TICK];

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
}

#[derive(Default)]
pub struct Devices {
    pub inputs: Vec<Device>,
    pub outputs: Vec<Device>,
}

#[cfg(not(test))]
pub use live::{Input, Output, devices};
#[cfg(test)]
pub use synthetic::{Input, Output, devices};

#[cfg(not(test))]
mod live {
    use super::*;
    use anyhow::{Context, ensure};
    use cpal::{
        ErrorKind, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig,
        traits::{DeviceTrait, HostTrait, StreamTrait},
    };
    use rtrb::{Consumer, Producer, RingBuffer};
    use sonora_common_audio::push_sinc_resampler::PushSincResampler;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    };

    pub fn devices() -> Devices {
        let mut found = Devices::default();
        let Ok(all) = cpal::default_host().devices() else {
            return found;
        };
        for device in all {
            let Ok(id) = device.id() else { continue };
            let entry = Device {
                id: id.to_string(),
                name: device.to_string(),
            };
            if device.default_input_config().is_ok() {
                found.inputs.push(entry.clone());
            }
            if device.default_output_config().is_ok() {
                found.outputs.push(entry);
            }
        }
        found
    }

    // A device that was unplugged falls back to the system default.
    fn find(id: Option<&str>, input: bool) -> Result<cpal::Device> {
        let host = cpal::default_host();
        id.and_then(|id| host.device_by_id(&id.parse().ok()?))
            .or_else(|| {
                if input {
                    host.default_input_device()
                } else {
                    host.default_output_device()
                }
            })
            .context("No sound device")
    }

    fn block(rate: u32) -> Result<usize> {
        let block = rate as usize / 100;
        // The resampler accepts blocks of up to 10 ms at 384 kHz.
        ensure!(
            rate.is_multiple_of(100) && (80..=3840).contains(&block),
            "Unsupported sample rate"
        );
        Ok(block)
    }

    fn fatal(kind: ErrorKind) -> bool {
        matches!(
            kind,
            ErrorKind::DeviceNotAvailable
                | ErrorKind::HostUnavailable
                | ErrorKind::PermissionDenied
                | ErrorKind::StreamInvalidated
        )
    }

    macro_rules! typed {
        ($format:expr, $build:ident($($arg:expr),*)) => {
            match $format {
                SampleFormat::F32 => $build::<f32>($($arg),*),
                SampleFormat::F64 => $build::<f64>($($arg),*),
                SampleFormat::I8 => $build::<i8>($($arg),*),
                SampleFormat::I16 => $build::<i16>($($arg),*),
                SampleFormat::I32 => $build::<i32>($($arg),*),
                SampleFormat::U8 => $build::<u8>($($arg),*),
                SampleFormat::U16 => $build::<u16>($($arg),*),
                SampleFormat::U32 => $build::<u32>($($arg),*),
                _ => anyhow::bail!("Unsupported sample format"),
            }
        };
    }

    #[cfg(target_os = "linux")]
    struct MonitorProcess(std::process::Child);
    #[cfg(target_os = "linux")]
    impl Drop for MonitorProcess {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    pub struct Input {
        _stream: Option<Stream>,
        #[cfg(target_os = "linux")]
        _monitor: Option<MonitorProcess>,
        queue: Consumer<f32>,
        failed: Arc<AtomicBool>,
        block: Vec<f32>,
        resampler: Option<PushSincResampler>,
    }

    fn record<T: SizedSample>(
        device: &cpal::Device,
        config: StreamConfig,
        mut queue: Producer<f32>,
        failed: Arc<AtomicBool>,
    ) -> Result<Stream>
    where
        f32: FromSample<T>,
    {
        let channels = config.channels as usize;
        Ok(device.build_input_stream(
            config,
            move |data: &[T], _| {
                for frame in data.chunks_exact(channels) {
                    let sum: f32 = frame.iter().map(|s| f32::from_sample(*s)).sum();
                    let _ = queue.push(sum / channels as f32);
                }
            },
            move |error| {
                if fatal(error.kind()) {
                    failed.store(true, Relaxed);
                }
            },
            None,
        )?)
    }

    impl Input {
        pub fn open(id: Option<&str>) -> Result<Self> {
            let device = find(id, true)?;
            let supported = device.default_input_config()?;
            Self::start(device, supported)
        }
        pub fn loopback() -> Result<Self> {
            // CPAL uses a CoreAudio tap or WASAPI loopback on output-only devices.
            // Never substitute the default microphone for missing playback capture.
            #[cfg(any(windows, target_os = "macos"))]
            {
                let output = find(None, false)?;
                #[cfg(target_os = "macos")]
                ensure!(
                    output.supported_input_configs()?.next().is_none(),
                    "Output has microphone inputs"
                );
                let format = output.default_output_config()?;
                Self::start(output, format)
            }
            #[cfg(target_os = "linux")]
            {
                // Use the playback monitor explicitly. Opening the default capture source
                // here would record a microphone on most PulseAudio/PipeWire desktops.
                use std::{
                    io::Read,
                    process::{Command, Stdio},
                };
                let mut child = MonitorProcess(
                    Command::new("/usr/bin/parec")
                        .args([
                            "--raw",
                            "--device=@DEFAULT_MONITOR@",
                            "--rate=48000",
                            "--channels=1",
                            "--format=float32le",
                            "--latency-msec=20",
                        ])
                        .stdin(Stdio::null())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null())
                        .spawn()?,
                );
                let mut out = child.0.stdout.take().context("Missing system monitor")?;
                let (mut writer, queue) = RingBuffer::new(TICK * 20);
                let failed = Arc::new(AtomicBool::new(false));
                let closed = failed.clone();
                std::thread::Builder::new()
                    .name("system-monitor".into())
                    .spawn(move || {
                        let mut buf = [0; TICK * 4];
                        while out.read_exact(&mut buf).is_ok() {
                            let mut tick = [0.; TICK];
                            for (dst, src) in tick.iter_mut().zip(buf.as_chunks::<4>().0) {
                                *dst = f32::from_le_bytes(*src);
                            }
                            let _ = writer.push_entire_slice(&tick);
                        }
                        closed.store(true, Relaxed);
                    })?;
                Ok(Self {
                    _stream: None,
                    _monitor: Some(child),
                    queue,
                    failed,
                    block: vec![0.; TICK],
                    resampler: None,
                })
            }
            #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
            anyhow::bail!("System audio unavailable")
        }
        fn start(device: cpal::Device, supported: cpal::SupportedStreamConfig) -> Result<Self> {
            let config = supported.config();
            let size = block(config.sample_rate)?;
            let (producer, queue) = RingBuffer::new(size * 50);
            let failed = Arc::new(AtomicBool::new(false));
            let stream = typed!(
                supported.sample_format(),
                record(&device, config, producer, failed.clone())
            )?;
            stream.play()?;
            Ok(Self {
                _stream: Some(stream),
                #[cfg(target_os = "linux")]
                _monitor: None,
                queue,
                failed,
                block: vec![0.; size],
                resampler: (size != TICK).then(|| PushSincResampler::new(size, TICK)),
            })
        }
        pub fn failed(&self) -> bool {
            self.failed.load(Relaxed)
        }
        pub fn read(&mut self, tick: &mut Tick) -> bool {
            if self.queue.pop_entire_slice(&mut self.block).is_err() {
                return false;
            }
            match &mut self.resampler {
                Some(r) => {
                    r.resample(&self.block, tick);
                }
                None => tick.copy_from_slice(&self.block),
            }
            true
        }
    }

    pub struct Output {
        _stream: Stream,
        queue: Producer<f32>,
        capacity: usize,
        // The largest callback decides how much audio must be queued to avoid gaps.
        request: Arc<AtomicUsize>,
        failed: Arc<AtomicBool>,
        block: Vec<f32>,
        resampler: Option<PushSincResampler>,
    }

    fn play<T: SizedSample + FromSample<f32>>(
        device: &cpal::Device,
        config: StreamConfig,
        mut queue: Consumer<f32>,
        request: Arc<AtomicUsize>,
        failed: Arc<AtomicBool>,
    ) -> Result<Stream> {
        let channels = config.channels as usize;
        Ok(device.build_output_stream(
            config,
            move |data: &mut [T], _| {
                request.fetch_max(data.len() / channels, Relaxed);
                for frame in data.chunks_mut(channels) {
                    frame.fill(T::from_sample(queue.pop().unwrap_or(0.)));
                }
            },
            move |error| {
                if fatal(error.kind()) {
                    failed.store(true, Relaxed);
                }
            },
            None,
        )?)
    }

    impl Output {
        pub fn open(id: Option<&str>) -> Result<Self> {
            let device = find(id, false)?;
            let supported = device.default_output_config()?;
            let config = supported.config();
            let size = block(config.sample_rate)?;
            let capacity = size * 50;
            let (queue, consumer) = RingBuffer::new(capacity);
            let failed = Arc::new(AtomicBool::new(false));
            let request = Arc::new(AtomicUsize::new(size));
            let stream = typed!(
                supported.sample_format(),
                play(&device, config, consumer, request.clone(), failed.clone())
            )?;
            stream.play()?;
            Ok(Self {
                _stream: stream,
                queue,
                capacity,
                request,
                failed,
                block: vec![0.; size],
                resampler: (size != TICK).then(|| PushSincResampler::new(TICK, size)),
            })
        }
        pub fn failed(&self) -> bool {
            self.failed.load(Relaxed)
        }
        pub fn ready(&self) -> bool {
            let size = self.block.len();
            let goal = (self.request.load(Relaxed) + size * 2).min(self.capacity - size);
            self.capacity - self.queue.slots() < goal
        }
        pub fn write(&mut self, tick: &Tick) {
            match &mut self.resampler {
                Some(r) => {
                    r.resample(tick, &mut self.block);
                }
                None => self.block.copy_from_slice(tick),
            }
            let _ = self.queue.push_entire_slice(&self.block);
        }
    }
}

// Default tests never open a sound device. This clocked stand-in produces speech-like bursts.
#[cfg(test)]
mod synthetic {
    use super::*;
    use std::time::Instant;

    struct Clock(Instant, u128);
    impl Clock {
        fn due(&self) -> bool {
            self.0.elapsed().as_millis() / 10 > self.1
        }
    }

    pub fn devices() -> Devices {
        Devices::default()
    }

    pub struct Input(Clock);
    impl Input {
        pub fn loopback() -> Result<Self> {
            Self::open(None)
        }
    }
    impl Input {
        pub fn open(_: Option<&str>) -> Result<Self> {
            Ok(Self(Clock(Instant::now(), 0)))
        }
        pub fn failed(&self) -> bool {
            false
        }
        pub fn read(&mut self, tick: &mut Tick) -> bool {
            if !self.0.due() {
                return false;
            }
            for (i, sample) in tick.iter_mut().enumerate() {
                *sample = crate::voice::speech(self.0.1 as usize * TICK + i);
            }
            self.0.1 += 1;
            true
        }
    }

    pub struct Output(Clock);
    impl Output {
        pub fn open(_: Option<&str>) -> Result<Self> {
            Ok(Self(Clock(Instant::now(), 0)))
        }
        pub fn failed(&self) -> bool {
            false
        }
        pub fn ready(&self) -> bool {
            self.0.due()
        }
        pub fn write(&mut self, _: &Tick) {
            self.0.1 += 1;
        }
    }
}
