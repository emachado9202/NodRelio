//! A presence connection never carries a desktop request or any screen data.
use anyhow::{Result, bail};
use iroh::{Endpoint, EndpointAddr, EndpointId, endpoint::Connection};
use std::{collections::HashMap, time::Duration};
use tokio::{
    sync::watch,
    task::JoinSet,
    time::{Instant, sleep_until, timeout},
};

pub const ALPN: &[u8] = b"nodrelio/presence/1";
const INTERVAL: Duration = Duration::from_secs(45);
const TIMEOUT: Duration = Duration::from_secs(7);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    Available,
    Busy,
    Unreachable,
}

pub async fn reply(conn: Connection, busy: bool) -> Result<()> {
    let mut tx = conn.open_uni().await?;
    tx.write_all(&[u8::from(busy)]).await?;
    tx.finish()?;
    tx.stopped().await?;
    Ok(())
}

async fn request(ep: &Endpoint, addr: EndpointAddr) -> Result<Status> {
    let conn = ep.connect(addr, ALPN).await?;
    let mut rx = conn.accept_uni().await?;
    let status = rx.read_to_end(1).await?;
    conn.close(0u32.into(), b"checked");
    match status.as_slice() {
        [0] => Ok(Status::Available),
        [1] => Ok(Status::Busy),
        _ => bail!("Invalid presence reply"),
    }
}

type Results = HashMap<EndpointId, Status>;

pub struct Monitor {
    targets: watch::Sender<Vec<EndpointId>>,
    pub results: watch::Receiver<Results>,
}

pub struct Worker {
    targets: watch::Receiver<Vec<EndpointId>>,
    results: watch::Sender<Results>,
}

pub fn channel() -> (Monitor, Worker) {
    let (targets, ids) = watch::channel(Vec::new());
    let (updates, results) = watch::channel(Results::new());
    (
        Monitor { targets, results },
        Worker {
            targets: ids,
            results: updates,
        },
    )
}

impl Monitor {
    pub fn update(&self, mut ids: Vec<EndpointId>, refresh: bool) {
        ids.sort_unstable();
        self.targets.send_if_modified(|current| {
            if refresh || *current != ids {
                *current = ids;
                true
            } else {
                false
            }
        });
    }
}

impl Worker {
    pub async fn run(mut self, ep: &Endpoint, network: &crate::directory::Network) {
        loop {
            let ids = self.targets.borrow_and_update().clone();
            self.results.send_replace(Results::new());
            let cycle = async {
                loop {
                    let next = Instant::now() + INTERVAL;
                    let mut jobs = JoinSet::new();
                    let mut pending = ids.iter().copied().filter(|id| *id != ep.id());
                    loop {
                        while jobs.len() < 4
                            && let Some(id) = pending.next()
                        {
                            let ep = ep.clone();
                            let route = network.route(id);
                            jobs.spawn(async move {
                                let status = match timeout(TIMEOUT, request(&ep, route)).await {
                                    Ok(Ok(s)) => s,
                                    _ => Status::Unreachable,
                                };
                                (id, status)
                            });
                        }
                        let Some(result) = jobs.join_next().await else {
                            break;
                        };
                        if let Ok((id, status)) = result {
                            self.results.send_modify(|map| {
                                map.insert(id, status);
                            });
                        }
                    }
                    sleep_until(next).await;
                }
            };
            // Dropping a cycle cancels outstanding probes, including forgotten devices.
            tokio::select! {
                changed = self.targets.changed() => if changed.is_err() { return },
                _ = cycle => unreachable!(),
            }
        }
    }
}

#[cfg(test)]
pub async fn check(ep: &Endpoint, addr: EndpointAddr) -> Result<Status> {
    timeout(TIMEOUT, request(ep, addr)).await?
}

#[tokio::test]
async fn missing_peer_and_pausing_checks() -> Result<()> {
    let ep = Endpoint::bind(iroh::endpoint::presets::Minimal).await?;
    let peer = iroh::SecretKey::generate().public();
    let (mut monitor, worker) = channel();
    monitor.update(vec![peer], false);
    let task =
        tokio::spawn(async move { worker.run(&ep, &crate::directory::Network::default()).await });
    timeout(
        Duration::from_secs(9),
        monitor
            .results
            .wait_for(|map| map.get(&peer) == Some(&Status::Unreachable)),
    )
    .await??;
    monitor.update(Vec::new(), false);
    timeout(
        Duration::from_secs(2),
        monitor.results.wait_for(|map| map.is_empty()),
    )
    .await??;
    drop(monitor);
    timeout(Duration::from_secs(2), task).await??;
    Ok(())
}
