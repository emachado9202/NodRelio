//! Leaves room for speech. While a call is active, screen frames and files share a rate that
//! follows the delay of the connection. Without a call there is no rate limit, but screen frames
//! still wait for the connection and `Ladder` shrinks them when it is slow.
use anyhow::Result;
use iroh::endpoint::SendStream;
use std::{
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::Duration,
};
use tokio::{
    sync::Mutex,
    time::{Instant, sleep_until},
};

const FLOOR: f64 = 12_000.;
const CEILING: f64 = 4_000_000.;
/// Small enough to leave gaps for voice packets on the slowest supported rate.
const PIECE: usize = 2048;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quality {
    pub width: u32,
    pub height: u32,
    pub jpeg: u8,
}

pub const FULL: Quality = Quality {
    width: 1600,
    height: 1000,
    jpeg: 72,
};
const MEDIUM: Quality = Quality {
    width: 1280,
    height: 800,
    jpeg: 55,
};
const LOW: Quality = Quality {
    width: 960,
    height: 600,
    jpeg: 40,
};
const STEPS: [Quality; 3] = [FULL, MEDIUM, LOW];

/// Picks a frame size that the connection can send quickly, so that the picture stays close to
/// what happens on the shared computer.
#[derive(Default)]
pub struct Ladder(usize);

impl Ladder {
    const SLOW: Duration = Duration::from_millis(200);
    // The next size up takes about three times as long.
    const FAST: Duration = Duration::from_millis(60);

    pub fn quality(&self) -> Quality {
        STEPS[self.0]
    }

    /// One step sharper, for a screen that stopped changing.
    pub fn sharper(&self) -> Quality {
        STEPS[self.0.saturating_sub(1)]
    }

    /// `moving` is false for the sharper copy of a still screen, which may take longer.
    pub fn sent(&mut self, spent: Duration, moving: bool) {
        if spent < Self::FAST {
            self.0 = self.0.saturating_sub(1);
        } else if spent > Self::SLOW && moving {
            self.0 = (self.0 + 1).min(STEPS.len() - 1);
        }
    }
}

#[test]
fn ladder_follows_the_connection() {
    let mut ladder = Ladder::default();
    let ms = Duration::from_millis;
    ladder.sent(ms(300), true);
    assert_eq!(ladder.quality(), MEDIUM);
    assert_eq!(ladder.sharper(), FULL);
    ladder.sent(ms(300), false);
    ladder.sent(ms(120), true);
    assert_eq!(ladder.quality(), MEDIUM);
    ladder.sent(ms(900), true);
    ladder.sent(ms(900), true);
    assert_eq!(ladder.quality(), LOW);
    ladder.sent(ms(10), true);
    ladder.sent(ms(10), true);
    ladder.sent(ms(10), true);
    assert_eq!(ladder.quality(), FULL);
}

#[derive(Default)]
pub struct Pace {
    // Bytes per second. Zero means no limit.
    rate: AtomicU64,
    next: Mutex<Option<Instant>>,
}

impl Pace {
    pub fn set(&self, rate: Option<u64>) {
        self.rate.store(rate.unwrap_or(0), Relaxed);
    }

    pub fn limited(&self) -> bool {
        self.rate.load(Relaxed) != 0
    }

    pub fn quality(&self) -> Quality {
        match self.rate.load(Relaxed) {
            1..=50_000 => LOW,
            50_001..=250_000 => MEDIUM,
            _ => FULL,
        }
    }

    async fn wait(&self, bytes: usize) {
        let rate = self.rate.load(Relaxed);
        if rate == 0 {
            return;
        }
        let start = {
            let mut next = self.next.lock().await;
            let now = Instant::now();
            // The rate may have dropped or recovered since the last piece was scheduled.
            let limit = now + Duration::from_secs(1);
            let start = next.map_or(now, |n| n.clamp(now, limit));
            *next = Some(start + Duration::from_secs_f64(bytes as f64 / rate as f64));
            start
        };
        sleep_until(start).await;
    }

    pub async fn write(&self, tx: &mut SendStream, data: &[u8]) -> Result<()> {
        for piece in data.chunks(PIECE) {
            self.wait(piece.len()).await;
            tx.write_all(piece).await?;
        }
        Ok(())
    }

    pub async fn message(&self, tx: &mut SendStream, data: &[u8]) -> Result<()> {
        self.write(tx, &u32::try_from(data.len())?.to_be_bytes())
            .await?;
        self.write(tx, data).await
    }
}

/// Finds a rate that keeps queues short. A growing round trip is the first sign of congestion.
pub struct Governor {
    rate: f64,
    best: Duration,
    recent: Duration,
    samples: u32,
    sent: u64,
    lost: u64,
    bytes: u64,
    loss: f64,
}

impl Governor {
    pub fn new(sent: u64, lost: u64, bytes: u64) -> Self {
        Self {
            rate: 48_000.,
            best: Duration::MAX,
            recent: Duration::MAX,
            samples: 0,
            sent,
            lost,
            bytes,
            loss: 0.,
        }
    }

    /// Call twice per second with connection totals.
    pub fn update(&mut self, rtt: Duration, sent: u64, lost: u64, bytes: u64) {
        let used = bytes.saturating_sub(self.bytes) as f64 * 2.;
        self.bytes = bytes;
        let packets = sent.saturating_sub(self.sent);
        if packets >= 10 {
            let now = lost.saturating_sub(self.lost) as f64 / packets as f64;
            self.loss = self.loss * 0.7 + now.min(1.) * 0.3;
            self.sent = sent;
            self.lost = lost;
        }
        self.recent = self.recent.min(rtt);
        self.best = self.best.min(rtt);
        self.samples += 1;
        // Forget old paths, such as a direct route that fell back to the relay.
        if self.samples == 60 {
            self.best = self.recent;
            self.recent = Duration::MAX;
            self.samples = 0;
        }
        let busy = rtt > self.best.mul_f64(1.5) + Duration::from_millis(40);
        if busy || self.loss > 0.08 {
            self.rate *= 0.7;
        } else if used > self.rate * 0.7 {
            // Only traffic that really went out proves that the connection can take more.
            self.rate *= 1.12;
        }
        self.rate = self.rate.clamp(FLOOR, CEILING);
    }

    pub fn rate(&self) -> u64 {
        self.rate as u64
    }

    pub fn loss_percent(&self) -> u32 {
        (self.loss * 100.) as u32
    }

    pub fn bitrate(&self) -> u32 {
        match self.rate() {
            0..=20_000 => 12_000,
            20_001..=45_000 => 16_000,
            _ => 24_000,
        }
    }
}

#[test]
fn governor_backs_off_and_recovers() {
    // Each tick sends everything the limit allows, up to the capacity of the link.
    fn run(g: &mut Governor, ticks: u32, rtt: u64, capacity: u64, lost: u64) {
        for _ in 0..ticks {
            let bytes = g.bytes + g.rate().min(capacity) / 2;
            g.update(
                Duration::from_millis(rtt),
                g.sent + 100,
                g.lost + lost,
                bytes,
            );
        }
    }
    let fast = u64::MAX;
    let mut g = Governor::new(0, 0, 0);
    run(&mut g, 12, 50, fast, 0);
    assert!(g.rate() > 100_000);
    assert_eq!(g.bitrate(), 24_000);
    run(&mut g, 14, 600, fast, 0);
    assert_eq!(g.rate(), FLOOR as u64);
    assert_eq!(g.bitrate(), 12_000);
    run(&mut g, 40, 60, fast, 0);
    assert!(g.rate() > 500_000);
    // A slower path becomes the new normal instead of looking congested forever.
    run(&mut g, 200, 300, fast, 0);
    assert!(g.rate() > 500_000);
    run(&mut g, 12, 300, fast, 20);
    assert!((15..=20).contains(&g.loss_percent()));

    // Without queues to reveal it, the traffic itself shows the capacity.
    let mut g = Governor::new(0, 0, 0);
    run(&mut g, 100, 50, 30_000, 0);
    assert!((30_000..=50_000).contains(&g.rate()), "{}", g.rate());
}

#[tokio::test(start_paused = true)]
async fn rate_applies_only_during_a_call() {
    let pace = Pace::default();
    let start = Instant::now();
    for _ in 0..100 {
        pace.wait(PIECE).await;
    }
    assert!(start.elapsed().is_zero());
    assert_eq!(pace.quality(), FULL);
    pace.set(Some(20_480));
    for _ in 0..21 {
        pace.wait(PIECE).await;
    }
    let spent = start.elapsed();
    assert!(
        (Duration::from_millis(1950)..Duration::from_millis(2100)).contains(&spent),
        "{spent:?}"
    );
    assert_eq!(pace.quality().width, 960);
}
