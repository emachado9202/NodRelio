//! Call signaling inside an approved session. Either side can ring. Nobody's microphone opens
//! before that person starts or accepts the call.
use crate::{
    net::Event,
    pace::{Governor, Pace},
    voice::{self, Line, Mode, Shared},
    wire,
};
use anyhow::Result;
use iroh::endpoint::Connection;
use rand::{RngCore, rngs::OsRng};
use serde::{Deserialize, Serialize};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{SyncSender, sync_channel},
    },
    time::Duration,
};
use tokio::{
    sync::mpsc,
    time::{Instant, MissedTickBehavior, interval, sleep_until},
};

type Packets = SyncSender<(u32, Vec<u8>)>;

const RING_TIME: Duration = Duration::from_secs(45);
/// Ignore new rings for a moment after a person declines.
const COOLDOWN: Duration = Duration::from_secs(5);

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Copy)]
enum Signal {
    Ring(u32),
    Accept(u32),
    End(u32),
}

#[derive(Debug, Clone, Copy)]
pub enum Command {
    Call,
    Accept,
    HangUp,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum Status {
    #[default]
    Idle,
    Outgoing,
    Incoming,
    Talking,
}

/// Interface side of a session that supports calls.
#[derive(Clone)]
pub struct Voice {
    pub commands: mpsc::Sender<Command>,
    pub shared: Arc<Shared>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum State {
    #[default]
    Idle,
    Outgoing(u32),
    Incoming(u32),
    Talking(u32),
}

#[derive(Default)]
struct Phone {
    state: State,
    declined: Option<Instant>,
}

impl Phone {
    fn status(&self) -> Status {
        match self.state {
            State::Idle => Status::Idle,
            State::Outgoing(_) => Status::Outgoing,
            State::Incoming(_) => Status::Incoming,
            State::Talking(_) => Status::Talking,
        }
    }

    fn command(&mut self, command: Command) -> Option<Signal> {
        match (command, self.state) {
            (Command::Call, State::Idle) => {
                let id = OsRng.next_u32();
                self.state = State::Outgoing(id);
                Some(Signal::Ring(id))
            }
            (Command::Accept, State::Incoming(id)) => {
                self.state = State::Talking(id);
                Some(Signal::Accept(id))
            }
            (Command::HangUp, State::Outgoing(id) | State::Talking(id)) => {
                self.state = State::Idle;
                Some(Signal::End(id))
            }
            (Command::HangUp, State::Incoming(id)) => {
                self.state = State::Idle;
                self.declined = Some(Instant::now());
                Some(Signal::End(id))
            }
            _ => None,
        }
    }

    // Returns the reply for the other person and a notice for this one.
    fn signal(&mut self, signal: Signal) -> (Option<Signal>, Option<&'static str>) {
        match (signal, self.state) {
            (Signal::Ring(id), State::Idle) => {
                if self.declined.is_some_and(|t| t.elapsed() < COOLDOWN) {
                    return (Some(Signal::End(id)), None);
                }
                self.state = State::Incoming(id);
                (None, None)
            }
            // Both people pressed Call. Each side picks the same identifier and is connected.
            (Signal::Ring(id), State::Outgoing(own)) => {
                self.state = State::Talking(id.max(own));
                (None, None)
            }
            (Signal::Ring(id), _) => (Some(Signal::End(id)), None),
            (Signal::Accept(id), State::Outgoing(own)) if id == own => {
                self.state = State::Talking(id);
                (None, None)
            }
            // The answer crossed with a hang-up.
            (Signal::Accept(id), State::Idle) => (Some(Signal::End(id)), None),
            (Signal::End(id), State::Outgoing(own)) if id == own => {
                self.state = State::Idle;
                (None, Some("Call declined"))
            }
            (Signal::End(id), State::Incoming(own)) if id == own => {
                self.state = State::Idle;
                (None, Some("Missed call"))
            }
            (Signal::End(id), State::Talking(own)) if id == own => {
                self.state = State::Idle;
                (None, Some("Call ended"))
            }
            _ => (None, None),
        }
    }
}

// Clears shared state however the session ends.
struct Reset<'a>(&'a Pace, &'a AtomicBool);
impl Drop for Reset<'_> {
    fn drop(&mut self) {
        self.0.set(None);
        self.1.store(false, Relaxed);
    }
}

/// `ringing` is set while this computer shows an incoming call.
pub async fn run(
    conn: &Connection,
    ui: &mpsc::Sender<Event>,
    mut commands: mpsc::Receiver<Command>,
    shared: Arc<Shared>,
    pace: &Pace,
    ringing: &AtomicBool,
    pause_sound: &AtomicBool,
) -> Result<()> {
    let _reset = Reset(pace, ringing);
    let (forward, mut signals) = mpsc::channel(4);
    let receive = async {
        let mut rx = conn.accept_uni().await?;
        loop {
            forward.send(wire::recv::<Signal>(&mut rx).await?).await?;
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    let talk = async {
        let mut tx = conn.open_uni().await?;
        // Voice stays ahead of video, and so must the messages that start and stop it.
        tx.set_priority(1)?;
        let mut phone = Phone::default();
        let mut line: Option<(Line, Packets)> = None;
        let mut since = Instant::now();
        let mut governor = Governor::new(0, 0, 0);
        let mut check = interval(Duration::from_millis(500));
        check.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let before = phone.state;
            let ring = matches!(before, State::Outgoing(_) | State::Incoming(_));
            let (reply, notice) = tokio::select! {
                Some(command) = commands.recv() => (phone.command(command), None),
                Some(signal) = signals.recv() => phone.signal(signal),
                data = conn.read_datagram() => {
                    let data = data?;
                    if let State::Talking(id) = phone.state
                        && let Some((seq, payload)) = voice::parse(&data, id)
                        && let Some((_, packets)) = &line
                    {
                        let _ = packets.try_send((seq, payload.to_vec()));
                    }
                    continue;
                }
                _ = sleep_until(since + RING_TIME), if ring => {
                    let notice = match before {
                        State::Outgoing(_) => "No answer",
                        _ => "Missed call",
                    };
                    (phone.command(Command::HangUp), Some(notice))
                }
                _ = check.tick(), if matches!(before, State::Talking(_)) => {
                    let rtt = conn.paths().iter().find(|p| p.is_selected()).map(|p| p.rtt());
                    if let Some(rtt) = rtt {
                        let stats = conn.stats();
                        governor.update(rtt, stats.sent_packets, stats.lost_packets, stats.udp_tx.bytes);
                        pace.set(Some(governor.rate()));
                        shared.bitrate.store(governor.bitrate(), Relaxed);
                        shared.loss.store(governor.loss_percent(), Relaxed);
                    }
                    continue;
                }
            };
            if phone.state != before {
                pause_sound.store(!matches!(phone.state, State::Idle), Relaxed);
                since = Instant::now();
                // Release the previous devices before anything else can fail or wait.
                drop(line.take());
                ringing.store(matches!(phone.state, State::Incoming(_)), Relaxed);
                let (packets, incoming) = sync_channel(64);
                let mode = match phone.state {
                    State::Idle => None,
                    State::Outgoing(_) => Some(Mode::Ring { incoming: false }),
                    State::Incoming(_) => Some(Mode::Ring { incoming: true }),
                    State::Talking(call) => {
                        shared.muted.store(false, Relaxed);
                        let stats = conn.stats();
                        governor = Governor::new(
                            stats.sent_packets,
                            stats.lost_packets,
                            stats.udp_tx.bytes,
                        );
                        Some(Mode::Talk {
                            call,
                            conn: conn.clone(),
                            packets: incoming,
                        })
                    }
                };
                pace.set(matches!(phone.state, State::Talking(_)).then(|| governor.rate()));
                if let Some(mode) = mode {
                    line = Some((Line::open(shared.clone(), mode)?, packets));
                }
                ui.send(Event::Call(phone.status())).await?;
            }
            if let Some(reply) = reply {
                wire::send(&mut tx, &reply).await?;
            }
            if let Some(notice) = notice {
                ui.send(Event::Notice(notice.into())).await?;
            }
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    tokio::select! {
        result = receive => result,
        result = talk => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_transitions() {
        let (mut a, mut b) = (Phone::default(), Phone::default());
        let ring = a.command(Command::Call).unwrap();
        assert!(a.command(Command::Accept).is_none());
        assert_eq!(b.signal(ring), (None, None));
        assert_eq!(b.status(), Status::Incoming);
        let accept = b.command(Command::Accept).unwrap();
        a.signal(accept);
        assert_eq!(a.state, b.state);
        assert_eq!(a.status(), Status::Talking);
        // A stale or foreign identifier cannot end the call.
        a.signal(Signal::End(0));
        assert_eq!(a.status(), Status::Talking);
        let end = b.command(Command::HangUp).unwrap();
        assert_eq!(a.signal(end).1, Some("Call ended"));
        assert_eq!(a.status(), Status::Idle);

        // Simultaneous calls connect on the same identifier.
        let (x, y) = (
            a.command(Command::Call).unwrap(),
            b.command(Command::Call).unwrap(),
        );
        a.signal(y);
        b.signal(x);
        assert_eq!(a.state, b.state);
        assert_eq!(a.status(), Status::Talking);
    }

    #[tokio::test(start_paused = true)]
    async fn unsolicited_and_repeated_rings() {
        let mut phone = Phone::default();
        assert_eq!(phone.signal(Signal::Accept(3)).0, Some(Signal::End(3)));
        assert_eq!(phone.status(), Status::Idle);
        phone.signal(Signal::Ring(4));
        phone.command(Command::HangUp);
        assert_eq!(phone.signal(Signal::Ring(5)).0, Some(Signal::End(5)));
        assert_eq!(phone.status(), Status::Idle);
        tokio::time::advance(COOLDOWN).await;
        phone.signal(Signal::Ring(6));
        assert_eq!(phone.status(), Status::Incoming);
    }
}
