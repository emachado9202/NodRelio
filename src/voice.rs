//! Voice processing for one call. Opus frames travel as datagrams, so a lost packet never
//! delays the next one. The microphone only opens for an accepted call.
use crate::audio::{Input, Output, RATE, TICK, Tick};
use anyhow::Result;
use iroh::endpoint::Connection;
use opus::{Application, Bitrate, Channels, Decoder, Encoder};
use sonora::{AudioProcessing, Config, StreamConfig, config};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};

/// Packet headers outweigh speech at 20 ms, so each packet carries 40 ms.
const FRAME: usize = TICK * 4;
const HEADER: usize = 8;
const MAX_PAYLOAD: usize = 400;
/// Start with 80 ms buffered and never keep more than one second.
const START: usize = 2;
const MAX_DEPTH: usize = 25;
const MAX_REWIND: i64 = 15;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Choice {
    pub input: Option<String>,
    pub output: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
pub enum Mic {
    Closed,
    Open,
    Silent,
    Failed,
}

/// State shared by the interface, the network task and the audio thread.
pub struct Shared {
    pub muted: AtomicBool,
    choice: Mutex<Choice>,
    changes: AtomicU32,
    mic: AtomicU8,
    speaker_failed: AtomicBool,
    level: AtomicU32,
    heard: AtomicU32,
    pub bitrate: AtomicU32,
    pub loss: AtomicU32,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            muted: false.into(),
            choice: Default::default(),
            changes: 0.into(),
            mic: (Mic::Closed as u8).into(),
            speaker_failed: false.into(),
            level: 0.into(),
            heard: 0.into(),
            bitrate: 24_000.into(),
            loss: 0.into(),
        }
    }
}

impl Shared {
    pub fn choose(&self, choice: &Choice) {
        let mut current = self.choice.lock().unwrap();
        if *current != *choice {
            *current = choice.clone();
            self.changes.fetch_add(1, Relaxed);
        }
    }
    pub fn mic(&self) -> Mic {
        match self.mic.load(Relaxed) {
            1 => Mic::Open,
            2 => Mic::Silent,
            3 => Mic::Failed,
            _ => Mic::Closed,
        }
    }
    fn set_mic(&self, mic: Mic) {
        self.mic.store(mic as u8, Relaxed);
    }
    pub fn speaker_failed(&self) -> bool {
        self.speaker_failed.load(Relaxed)
    }
    /// Recent peaks of the local microphone and the other person, from 0 to 1.
    pub fn levels(&self) -> [f32; 2] {
        [&self.level, &self.heard].map(|v| f32::from_bits(v.load(Relaxed)))
    }
}

fn meter(level: &AtomicU32, tick: &Tick) {
    let peak = tick.iter().fold(0_f32, |m, s| m.max(s.abs())).min(1.);
    let old = f32::from_bits(level.load(Relaxed));
    level.store(peak.max(old * 0.92).to_bits(), Relaxed);
}

/// Returns the sequence number and the Opus payload if the packet belongs to this call.
pub fn parse(data: &[u8], call: u32) -> Option<(u32, &[u8])> {
    let (header, payload) = data.split_at_checked(HEADER)?;
    let (id, seq) = header.split_at(4);
    (id == call.to_be_bytes() && (1..=MAX_PAYLOAD).contains(&payload.len()))
        .then(|| (u32::from_be_bytes(seq.try_into().unwrap()), payload))
}

struct Talk {
    encoder: Encoder,
    pending: Vec<f32>,
    call: u32,
    seq: u32,
}

impl Talk {
    fn new(call: u32) -> Result<Self> {
        let mut encoder = Encoder::new(RATE as u32, Channels::Mono, Application::Voip)?;
        encoder.set_inband_fec(true)?;
        encoder.set_dtx(true)?;
        Ok(Self {
            encoder,
            pending: Vec::with_capacity(FRAME),
            call,
            seq: 0,
        })
    }

    // Silent frames advance the sequence without using the network.
    fn push(&mut self, tick: &Tick, bitrate: u32, loss: u32) -> Result<Option<Vec<u8>>> {
        self.pending.extend_from_slice(tick);
        if self.pending.len() < FRAME {
            return Ok(None);
        }
        self.encoder.set_bitrate(Bitrate::Bits(bitrate as i32))?;
        self.encoder
            .set_packet_loss_perc(loss.clamp(5, 30) as i32)?;
        let mut packet = vec![0; HEADER + MAX_PAYLOAD];
        let size = self
            .encoder
            .encode_float(&self.pending, &mut packet[HEADER..])?;
        self.pending.clear();
        packet[..4].copy_from_slice(&self.call.to_be_bytes());
        packet[4..HEADER].copy_from_slice(&self.seq.to_be_bytes());
        packet.truncate(HEADER + size);
        self.seq = self.seq.wrapping_add(1);
        Ok((size > 2).then_some(packet))
    }
}

/// Reorders packets, hides losses and adapts the delay to the connection.
struct Listen {
    decoder: Decoder,
    packets: BTreeMap<u32, Vec<u8>>,
    next: Option<u32>,
    played: Option<u32>,
    waited: usize,
    window: usize,
    shallowest: usize,
    spare: usize,
    // Packets of delay to restore after a pause. Late packets raise it and calm lowers it.
    target: usize,
    // Frames in a row without a packet.
    missing: usize,
}

impl Listen {
    fn new() -> Result<Self> {
        Ok(Self {
            decoder: Decoder::new(RATE as u32, Channels::Mono)?,
            packets: BTreeMap::new(),
            next: None,
            played: None,
            waited: 0,
            window: 0,
            shallowest: MAX_DEPTH,
            spare: 0,
            target: START,
            missing: 0,
        })
    }

    fn insert(&mut self, seq: u32, payload: &[u8]) {
        if let Some(next) = self.next {
            let gap = i64::from(seq) - i64::from(next);
            if gap < 0 {
                // A late packet can still play when nothing newer has. This grows the delay.
                if -gap > MAX_REWIND || self.played.is_some_and(|p| seq <= p) {
                    return;
                }
                self.next = Some(seq);
                self.target = (self.target + -gap as usize).min(MAX_REWIND as usize);
            } else if gap > MAX_DEPTH as i64 {
                self.packets.clear();
                self.next = None;
                self.played = None;
                self.waited = 0;
            } else if gap > self.target as i64 && self.missing > 2 && self.packets.is_empty() {
                // Speech resumes after a pause, so extra delay can go without cutting a word.
                self.next = Some(seq - self.target as u32);
            }
        }
        self.packets.insert(seq, payload.to_vec());
        while self.packets.len() > MAX_DEPTH {
            self.packets.pop_first();
        }
    }

    fn decode(&mut self, payload: &[u8], fec: bool, out: &mut [f32; FRAME]) {
        let size = self.decoder.decode_float(payload, out, fec).unwrap_or(0);
        out[size.min(FRAME)..].fill(0.);
    }

    fn pull(&mut self, out: &mut [f32; FRAME]) {
        let Some(&first) = self.packets.keys().next().or(self.next.as_ref()) else {
            out.fill(0.);
            return;
        };
        let next = match self.next {
            Some(next) => next,
            None => {
                self.waited += 1;
                if self.packets.len() < START && self.waited <= START {
                    out.fill(0.);
                    return;
                }
                first
            }
        };
        self.step(next, out);
        let depth = self.packets.len();
        self.shallowest = self.shallowest.min(depth);
        self.window += 1;
        if self.window == 125 {
            // Five seconds without using the extra packets means the delay can shrink.
            self.spare = self.shallowest.saturating_sub(1);
            self.target = START + (self.target - START) / 2;
            self.window = 0;
            self.shallowest = MAX_DEPTH;
        }
        let quiet = out.iter().all(|s| s.abs() < 0.02);
        if self.spare > 0
            && (quiet || depth > 5)
            && let Some(next) = self.next.filter(|n| self.packets.contains_key(n))
        {
            self.spare -= 1;
            self.step(next, out);
        }
    }

    fn step(&mut self, seq: u32, out: &mut [f32; FRAME]) {
        let after = seq.wrapping_add(1);
        self.missing = if self.packets.contains_key(&seq) {
            0
        } else {
            self.missing + 1
        };
        if let Some(payload) = self.packets.remove(&seq) {
            self.decode(&payload, false, out);
            self.played = Some(seq);
        } else if let Some(payload) = self.packets.get(&after).cloned() {
            self.decode(&payload, true, out);
        } else {
            self.decode(&[], false, out);
        }
        self.next = Some(after);
        // A jump of the first key leaves older packets behind.
        while self
            .packets
            .first_key_value()
            .is_some_and(|(k, _)| *k < after)
        {
            self.packets.pop_first();
        }
    }
}

struct Engine {
    apm: AudioProcessing,
    talk: Talk,
    listen: Listen,
    playout: VecDeque<f32>,
}

impl Engine {
    fn new(call: u32) -> Result<Self> {
        let stream = StreamConfig::new(RATE as u32, 1);
        let apm = AudioProcessing::builder()
            .config(Config {
                echo_canceller: Some(Default::default()),
                noise_suppression: Some(Default::default()),
                gain_controller2: Some(config::GainController2 {
                    adaptive_digital: Some(Default::default()),
                    ..Default::default()
                }),
                ..Default::default()
            })
            .capture_config(stream)
            .render_config(stream)
            .build();
        Ok(Self {
            apm,
            talk: Talk::new(call)?,
            listen: Listen::new()?,
            playout: VecDeque::with_capacity(FRAME),
        })
    }

    fn render(&mut self) -> Tick {
        if self.playout.is_empty() {
            let mut frame = [0.; FRAME];
            self.listen.pull(&mut frame);
            self.playout.extend(frame);
        }
        let mut raw = [0.; TICK];
        for (sample, value) in raw.iter_mut().zip(self.playout.drain(..TICK)) {
            *sample = value;
        }
        let mut tick = [0.; TICK];
        if self
            .apm
            .process_render_f32(&[&raw], &mut [&mut tick])
            .is_err()
        {
            return raw;
        }
        tick
    }

    fn capture(&mut self, raw: &Tick, shared: &Shared) -> Result<Option<Vec<u8>>> {
        let mut tick = [0.; TICK];
        self.apm
            .process_capture_f32(&[raw], &mut [&mut tick])
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
        if shared.muted.load(Relaxed) {
            tick.fill(0.);
        }
        meter(&shared.level, &tick);
        self.talk.push(
            &tick,
            shared.bitrate.load(Relaxed),
            shared.loss.load(Relaxed),
        )
    }
}

/// Synthesized so no sound file is needed. The caller hears a softer, slower tone.
fn ring(position: usize, incoming: bool) -> f32 {
    let time = position as f32 / RATE as f32;
    let (notes, length, period, volume): (&[[f32; 2]], _, _, _) = if incoming {
        (
            &[[659.3, 830.6], [784., 987.8], [659.3, 830.6], [784., 987.8]],
            0.22,
            2.4,
            0.16,
        )
    } else {
        (&[[440., 480.]], 1.2, 4., 0.05)
    };
    let time = time % period;
    let index = (time / length) as usize;
    let Some(note) = notes.get(index) else {
        return 0.;
    };
    let within = time - index as f32 * length;
    let edge = (within.min(length - within) / 0.015).clamp(0., 1.);
    let wave = |f: f32| (std::f32::consts::TAU * f * time).sin();
    volume * edge * (wave(note[0]) + wave(note[1]))
}

pub enum Mode {
    Ring {
        incoming: bool,
    },
    Talk {
        call: u32,
        conn: Connection,
        packets: mpsc::Receiver<(u32, Vec<u8>)>,
    },
}

/// Owns the audio thread. Dropping it stops the thread, which releases both devices.
pub struct Line(Arc<AtomicBool>);

impl Drop for Line {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}

struct Slot<T> {
    device: Option<T>,
    retry: Instant,
}

impl<T> Slot<T> {
    fn new() -> Self {
        Self {
            device: None,
            retry: Instant::now(),
        }
    }
    // Reports whether a new attempt was made.
    fn keep(&mut self, failed: fn(&T) -> bool, open: impl FnOnce() -> Result<T>) -> bool {
        if self.device.as_ref().is_some_and(failed) {
            self.device = None;
        }
        if self.device.is_some() || Instant::now() < self.retry {
            return false;
        }
        self.retry = Instant::now() + Duration::from_secs(2);
        self.device = open().ok();
        true
    }
}

impl Line {
    pub fn open(shared: Arc<Shared>, mode: Mode) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let line = Self(stop.clone());
        std::thread::Builder::new()
            .name("voice".into())
            .spawn(move || {
                let talking = matches!(mode, Mode::Talk { .. });
                let _ = run(&shared, &stop, mode);
                // A ring can overlap the start of the call that replaces it.
                if talking {
                    shared.set_mic(Mic::Closed);
                    shared.level.store(0, Relaxed);
                    shared.heard.store(0, Relaxed);
                }
            })?;
        Ok(line)
    }
}

fn run(shared: &Shared, stop: &AtomicBool, mode: Mode) -> Result<()> {
    let mut engine = match &mode {
        Mode::Talk { call, .. } => Some(Engine::new(*call)?),
        Mode::Ring { .. } => None,
    };
    let mut speaker = Slot::new();
    let mut microphone = Slot::new();
    let mut changes = shared.changes.load(Relaxed);
    let mut position = 0;
    let mut zeros = 0;
    while !stop.load(Relaxed) {
        let latest = shared.changes.load(Relaxed);
        if latest != changes {
            changes = latest;
            speaker = Slot::new();
            microphone = Slot::new();
        }
        let choice = || shared.choice.lock().unwrap().clone();
        if speaker.keep(Output::failed, || Output::open(choice().output.as_deref())) {
            shared
                .speaker_failed
                .store(speaker.device.is_none(), Relaxed);
        }
        if let Mode::Talk { packets, conn, .. } = &mode
            && let Some(engine) = &mut engine
        {
            while let Ok((seq, payload)) = packets.try_recv() {
                engine.listen.insert(seq, &payload);
            }
            if microphone.keep(Input::failed, || Input::open(choice().input.as_deref())) {
                zeros = 0;
                shared.set_mic(if microphone.device.is_some() {
                    Mic::Open
                } else {
                    Mic::Failed
                });
            }
            if let Some(input) = &mut microphone.device {
                let mut tick = [0.; TICK];
                while input.read(&mut tick) {
                    // Operating systems deliver exact zeros when they deny the microphone.
                    zeros = if tick.iter().all(|s| *s == 0.) {
                        zeros + 1
                    } else {
                        0
                    };
                    shared.set_mic(if zeros > 300 { Mic::Silent } else { Mic::Open });
                    if let Some(packet) = engine.capture(&tick, shared)? {
                        let _ = conn.send_datagram(packet.into());
                    }
                }
            }
        }
        if let Some(output) = &mut speaker.device {
            while output.ready() {
                let tick = match (&mut engine, &mode) {
                    (Some(engine), _) => {
                        let tick = engine.render();
                        meter(&shared.heard, &tick);
                        tick
                    }
                    (None, mode) => {
                        let incoming = matches!(mode, Mode::Ring { incoming: true });
                        let start = position;
                        position += TICK;
                        std::array::from_fn(|i| ring(start + i, incoming))
                    }
                };
                output.write(&tick);
            }
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    Ok(())
}

#[cfg(test)]
pub fn speech(position: usize) -> f32 {
    let time = position as f32 / RATE as f32;
    let pitch = 140. + 25. * (time * 7.).sin();
    let burst = (time * std::f32::consts::TAU * 2.5).sin().max(0.);
    burst
        * (1..8)
            .map(|n| (time * std::f32::consts::TAU * pitch * n as f32).sin() * 0.12 / n as f32)
            .sum::<f32>()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(count: usize) -> Vec<(u32, Vec<u8>)> {
        let mut talk = Talk::new(7).unwrap();
        // The encoder treats this constant voice as active, so every frame has a packet.
        (0..count * 4)
            .filter_map(|n| {
                let tick = std::array::from_fn(|i| {
                    let t = (n * TICK + i) as f32 / RATE as f32;
                    (1..6)
                        .map(|k| (t * 900. * k as f32).sin() * 0.1)
                        .sum::<f32>()
                });
                talk.push(&tick, 24_000, 10).unwrap()
            })
            .map(|p| {
                let (seq, data) = parse(&p, 7).unwrap();
                (seq, data.to_vec())
            })
            .collect()
    }

    fn pull(listen: &mut Listen) -> f32 {
        let mut out = [0.; FRAME];
        listen.pull(&mut out);
        (out.iter().map(|s| s * s).sum::<f32>() / FRAME as f32).sqrt()
    }

    #[test]
    fn packets_are_bounded_and_belong_to_one_call() {
        let packets = frames(3);
        assert_eq!(packets.len(), 3);
        let mut data = 7_u32.to_be_bytes().to_vec();
        data.extend(5_u32.to_be_bytes());
        assert!(parse(&data, 7).is_none());
        data.push(1);
        assert_eq!(parse(&data, 7), Some((5, &[1][..])));
        assert!(parse(&data, 8).is_none());
        data.resize(HEADER + MAX_PAYLOAD + 1, 0);
        assert!(parse(&data, 7).is_none());
        assert!(parse(&[0; 3], 0).is_none());
    }

    #[test]
    fn losses_and_reordering_do_not_interrupt_speech() {
        let mut listen = Listen::new().unwrap();
        let mut packets = frames(40);
        packets.swap(10, 11);
        let mut quiet = 0;
        for (i, (seq, data)) in packets.iter().enumerate() {
            if i % 8 != 5 {
                listen.insert(*seq, data);
            }
            if pull(&mut listen) < 0.02 && i > 4 {
                quiet += 1;
            }
        }
        assert_eq!(quiet, 0);
    }

    #[test]
    fn delay_grows_for_late_packets_and_recovers() {
        let mut listen = Listen::new().unwrap();
        let packets = frames(500);
        for (seq, data) in &packets[..20] {
            listen.insert(*seq, data);
            pull(&mut listen);
        }
        // The connection stalls for 320 ms and then delivers everything at once.
        for _ in 0..8 {
            pull(&mut listen);
        }
        for (seq, data) in &packets[20..28] {
            listen.insert(*seq, data);
        }
        assert_eq!(listen.next, Some(20));
        assert!(listen.packets.len() >= 8);
        for (seq, data) in &packets[28..] {
            listen.insert(*seq, data);
            pull(&mut listen);
        }
        assert!(listen.packets.len() < 8, "{}", listen.packets.len());
    }

    #[test]
    fn delay_recovers_in_a_conversation_with_pauses() {
        let mut listen = Listen::new().unwrap();
        let packets = frames(1_000);
        // Two seconds of speech, then one second of silence that sends nothing.
        let spoken = |seq: usize| seq % 75 < 50;
        let lag = |listen: &Listen, seq: usize| seq as i64 - i64::from(listen.next.unwrap());
        for (seq, data) in &packets[..40] {
            listen.insert(*seq, data);
            pull(&mut listen);
        }
        for _ in 0..12 {
            pull(&mut listen);
        }
        for (seq, data) in &packets[40..50] {
            listen.insert(*seq, data);
        }
        assert!(lag(&listen, 49) >= 9);
        let mut skipped = 0;
        for (seq, data) in &packets[50..] {
            let before = listen.next.unwrap();
            if spoken(*seq as usize) {
                listen.insert(*seq, data);
            }
            let jump = before..listen.next.unwrap();
            skipped += jump.filter(|n| spoken(*n as usize)).count();
            pull(&mut listen);
        }
        assert_eq!(skipped, 0);
        assert!(
            lag(&listen, 999) <= START as i64 + 1,
            "{}",
            lag(&listen, 999)
        );
    }

    #[test]
    fn hostile_packets_cannot_grow_the_buffer_or_stop_playback() {
        let mut listen = Listen::new().unwrap();
        for seq in 0..5_000_u32 {
            listen.insert(seq.wrapping_mul(2_654_435_761), &[0xff; 60]);
            assert!(listen.packets.len() <= MAX_DEPTH);
            if seq % 3 == 0 {
                pull(&mut listen);
            }
        }
        for (seq, data) in frames(10) {
            listen.insert(u32::MAX - 5 + seq.min(5), &data);
            pull(&mut listen);
        }
    }

    #[test]
    fn silence_and_mute_save_bandwidth() -> Result<()> {
        let shared = Shared::default();
        let mut engine = Engine::new(1)?;
        let mut sent = [0; 2];
        for (phase, count) in sent.iter_mut().enumerate() {
            shared.muted.store(phase == 1, Relaxed);
            for n in 0..400 {
                let tick = std::array::from_fn(|i| speech(n * TICK + i));
                engine.render();
                if let Some(packet) = engine.capture(&tick, &shared)? {
                    *count += packet.len();
                }
            }
        }
        // Four seconds of speech stay near the requested 24 kbps.
        assert!((4_000..16_000).contains(&sent[0]), "{sent:?}");
        assert!(sent[1] < 1_000, "{sent:?}");
        Ok(())
    }

    #[test]
    fn echo_is_reduced() -> Result<()> {
        let shared = Shared::default();
        let mut engine = Engine::new(1)?;
        let mut history = VecDeque::from(vec![[0_f32; TICK]; 6]);
        let (mut echo, mut left) = (0., 0.);
        for n in 0..1000 {
            let far: Tick = std::array::from_fn(|i| speech(n * TICK + i));
            let mut played = [0.; TICK];
            engine
                .apm
                .process_render_f32(&[&far], &mut [&mut played])
                .unwrap();
            history.push_back(played);
            let mic = history.pop_front().unwrap().map(|s| s * 0.4);
            let mut out = [0.; TICK];
            engine
                .apm
                .process_capture_f32(&[&mic], &mut [&mut out])
                .unwrap();
            if n > 500 {
                echo += mic.iter().map(|s| s * s).sum::<f32>();
                left += out.iter().map(|s| s * s).sum::<f32>();
            }
        }
        assert!(left < echo * 0.05, "{left} of {echo}");
        let _ = shared;
        Ok(())
    }

    #[test]
    fn ring_tones_have_pauses_and_do_not_clip() {
        for incoming in [true, false] {
            let samples: Vec<_> = (0..RATE * 4).map(|i| ring(i, incoming)).collect();
            assert!(samples.iter().all(|s| s.abs() < 0.4));
            assert!(samples.iter().any(|s| s.abs() > 0.05));
            assert!(
                samples[RATE * 2..RATE * 2 + RATE / 4]
                    .iter()
                    .all(|s| *s == 0.)
            );
        }
    }
}
