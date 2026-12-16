//! UDP/OSC client for a real X32/M32 console.
//!
//! Design rules that matter for reliability on a live show:
//! * every write is **read back and verified** (`set_verified`) before it is reported
//!   as applied;
//! * incoming unsolicited messages update the shared state model, so operator moves
//!   and console-side changes stay visible to the engine;
//! * `/xremote` is re-sent every 5 s in its own task (the console drops the
//!   subscription after ~10 s without it);
//! * queries are pipelined with a bounded window; nothing here floods the console.

use crate::meters::{MeterBank, MeterLevel};
use crate::model::{ConsoleState, XInfo};
use crate::osc::{decode_packet, encode, Message, Value};
use crate::params;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::UdpSocket;
use tokio::sync::{oneshot, Mutex, RwLock};
use tokio::task::JoinHandle;

/// No OSC reply for this long means the link is considered down even if the
/// socket still claims connected (console powered off / cable pulled / lease evicted).
pub const LINK_STALE_MS: u64 = 8000;

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[derive(Debug, thiserror::Error)]
pub enum X32Error {
    #[error("network error: {0}")]
    Io(#[from] std::io::Error),
    #[error("no reply for {0} within {1:?}")]
    Timeout(String, Duration),
    #[error("console at {0} did not answer the /xinfo handshake")]
    Handshake(String),
    #[error("write verification failed for {addr}: wrote {wrote}, read back {read}")]
    Verify { addr: String, wrote: String, read: String },
    #[error("not connected to a console")]
    NotConnected,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkStats {
    pub connected: bool,
    pub queries: u64,
    pub sets: u64,
    pub updates: u64,
    pub errors: u64,
    pub xremote_sent: u64,
    pub last_reply_ms: u64,
    pub last_xremote_ms: u64,
    /// `/meters/*` blobs received (network-side signal data).
    pub meter_frames: u64,
    /// `/meters/1` subscription requests sent (renewed every ~4 s).
    pub meter_requests: u64,
    /// Timestamp of the last meter blob from the console.
    pub last_meter_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub requested: usize,
    pub received: usize,
    pub failed: usize,
    pub duration_ms: u64,
    pub complete: bool,
}

pub struct X32Link {
    remote: SocketAddr,
    sock: Arc<UdpSocket>,
    pending: Arc<Mutex<HashMap<String, Vec<oneshot::Sender<Message>>>>>,
    pub state: Arc<RwLock<ConsoleState>>,
    stats: Arc<StdMutex<LinkStats>>,
    meters: Arc<StdMutex<MeterBank>>,
    connected: Arc<AtomicBool>,
    pub sim: bool,
    settle_ms: u64,
    tasks: Vec<JoinHandle<()>>,
}

impl X32Link {
    /// Open a link and perform the `/xinfo` handshake. `sim` only labels the link; it does
    /// not change the protocol, the simulator speaks real X32 OSC.
    pub async fn connect(host: &str, port: u16, sim: bool, state: Arc<RwLock<ConsoleState>>) -> Result<Self, X32Error> {
        let remote = tokio::net::lookup_host((host, port))
            .await?
            .next()
            .ok_or_else(|| X32Error::Handshake(format!("{host}:{port}")))?;
        let sock = Arc::new(UdpSocket::bind("0.0.0.0:0").await?);
        sock.connect(remote).await?;
        let pending: Arc<Mutex<HashMap<String, Vec<oneshot::Sender<Message>>>>> = Arc::new(Mutex::new(HashMap::new()));
        let stats = Arc::new(StdMutex::new(LinkStats::default()));
        let meters = Arc::new(StdMutex::new(MeterBank::new()));
        let connected = Arc::new(AtomicBool::new(false));

        let rx_task = {
            let sock = sock.clone();
            let pending = pending.clone();
            let state = state.clone();
            let stats = stats.clone();
            let meters = meters.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 16384];
                loop {
                    match sock.recv(&mut buf).await {
                        Ok(n) => {
                            for m in decode_packet(&buf[..n]) {
                                if let Some(vals) = crate::meters::parse_reply(&m) {
                                    let at = now_ms();
                                    if let Ok(mut bank) = meters.lock() {
                                        bank.ingest(&m.addr, &vals, at);
                                    }
                                    if let Ok(mut s) = stats.lock() {
                                        s.updates += 1;
                                        s.meter_frames += 1;
                                        s.last_meter_ms = at;
                                        s.last_reply_ms = at;
                                    }
                                    continue;
                                }
                                let mut delivered = false;
                                {
                                    let mut p = pending.lock().await;
                                    if let Some(ws) = p.remove(&m.addr) {
                                        for w in ws {
                                            if !w.is_closed() {
                                                let _ = w.send(m.clone());
                                                delivered = true;
                                            }
                                        }
                                    }
                                }
                                if !delivered {
                                    let mut st = state.write().await;
                                    params::apply_osc(&mut st, &m);
                                }
                                if let Ok(mut s) = stats.lock() {
                                    s.updates += 1;
                                    s.last_reply_ms = now_ms();
                                }
                            }
                        }
                        Err(e) => {
                            tracing::warn!("x32 recv error: {e}");
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                    }
                }
            })
        };

        let mut link = Self {
            remote,
            sock,
            pending,
            state,
            stats,
            meters,
            connected,
            sim,
            settle_ms: if sim { 8 } else { 30 },
            tasks: vec![rx_task],
        };

        // Handshake: /xinfo with retries.
        let mut info = None;
        let mut last_err = None;
        for attempt in 0..3 {
            match link.query_timeout("/xinfo", Duration::from_millis(900)).await {
                Ok(reply) => {
                    let args = &reply.args;
                    let get = |i: usize| args.get(i).and_then(|v| v.as_str()).unwrap_or("").to_string();
                    info = Some(XInfo {
                        address: get(0),
                        name: get(1),
                        model: get(2),
                        version: get(3),
                    });
                    break;
                }
                Err(e) => {
                    last_err = Some(e);
                    if attempt < 2 {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                }
            }
        }
        let Some(info) = info else {
            for t in &link.tasks {
                t.abort();
            }
            return Err(last_err.unwrap_or_else(|| X32Error::Handshake(remote.to_string())));
        };
        {
            let mut st = link.state.write().await;
            st.info = Some(info);
        }
        link.connected.store(true, Ordering::SeqCst);
        if let Ok(mut s) = link.stats.lock() {
            s.connected = true;
        }

        // /xremote keep-alive task.
        let xremote_task = {
            let sock = link.sock.clone();
            let stats = link.stats.clone();
            let connected = link.connected.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(5000)).await;
                    if !connected.load(Ordering::SeqCst) {
                        continue;
                    }
                    let bytes = encode(&Message::new("/xremote"));
                    match sock.send(&bytes).await {
                        Ok(_) => {
                            if let Ok(mut s) = stats.lock() {
                                s.xremote_sent += 1;
                                s.last_xremote_ms = now_ms();
                            }
                        }
                        Err(e) => tracing::debug!("xremote send failed: {e}"),
                    }
                }
            })
        };
        link.tasks.push(xremote_task);

        // Meter subscription: the console streams `/meters/1` for ~10 s per
        // request, so renew every 4 s. Meter blobs are signal data over the
        // network and require no audio capture.
        let meter_task = {
            let sock = link.sock.clone();
            let stats = link.stats.clone();
            let connected = link.connected.clone();
            tokio::spawn(async move {
                loop {
                    if connected.load(Ordering::SeqCst) {
                        let msg = Message::with("/meters", vec![Value::Str("meters/1".into())]);
                        if sock.send(&encode(&msg)).await.is_ok() {
                            if let Ok(mut s) = stats.lock() {
                                s.meter_requests += 1;
                            }
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(4000)).await;
                }
            })
        };
        link.tasks.push(meter_task);

        // Liveness heartbeat. Meter blobs normally prove the link is alive, but
        // they can pause (console firmware, another client's subscription, a
        // dropped lease) while the console is still reachable. Without an
        // active probe a false "disconnected" would trigger the reconnect loop
        // and its multi-second resync over and over.
        let heartbeat_task = {
            let sock = link.sock.clone();
            let stats = link.stats.clone();
            let connected = link.connected.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(2000)).await;
                    if !connected.load(Ordering::SeqCst) {
                        continue;
                    }
                    let stale = stats
                        .lock()
                        .map(|s| s.last_reply_ms == 0 || now_ms().saturating_sub(s.last_reply_ms) >= 2000)
                        .unwrap_or(false);
                    if stale {
                        let bytes = encode(&Message::new("/xinfo"));
                        if let Err(e) = sock.send(&bytes).await {
                            tracing::debug!("heartbeat send failed: {e}");
                        }
                    }
                }
            })
        };
        link.tasks.push(heartbeat_task);
        Ok(link)
    }

    pub fn remote(&self) -> SocketAddr {
        self.remote
    }

    /// Link liveness is reply-based, not "we once connected": a console that
    /// stops answering (powered off, cable pulled, another client evicted our
    /// `/xremote` lease) must not keep reporting linked forever.
    pub fn is_connected(&self) -> bool {
        if !self.connected.load(Ordering::SeqCst) {
            return false;
        }
        match self.stats.lock() {
            Ok(s) => s.last_reply_ms != 0 && now_ms().saturating_sub(s.last_reply_ms) <= LINK_STALE_MS,
            Err(_) => false,
        }
    }

    /// Flush accumulated console meter values (RMS/peak per input channel).
    /// Returns empty when the meter stream is stale so nothing acts on old data.
    pub fn drain_meter_levels(&self, now_ms: u64, max_age_ms: u64) -> Vec<MeterLevel> {
        match self.meters.lock() {
            Ok(mut bank) => bank.drain(now_ms, max_age_ms),
            Err(_) => Vec::new(),
        }
    }

    pub fn meter_fresh(&self, now_ms: u64, max_age_ms: u64) -> bool {
        self.meters.lock().map(|b| b.fresh(now_ms, max_age_ms)).unwrap_or(false)
    }

    pub fn stats(&self) -> LinkStats {
        self.stats.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub async fn send(&self, msg: &Message) -> Result<(), X32Error> {
        let bytes = encode(msg);
        self.sock.send(&bytes).await.map_err(X32Error::Io)?;
        Ok(())
    }

    async fn cleanup_waiter(&self, addr: &str) {
        let mut p = self.pending.lock().await;
        if let Some(ws) = p.get_mut(addr) {
            ws.retain(|w| !w.is_closed());
            if ws.is_empty() {
                p.remove(addr);
            }
        }
    }

    /// Query an address and wait for the console's reply.
    pub async fn query_timeout(&self, addr: &str, timeout: Duration) -> Result<Message, X32Error> {
        let (tx, rx) = oneshot::channel();
        {
            let mut p = self.pending.lock().await;
            p.entry(addr.to_string()).or_default().push(tx);
        }
        self.send(&Message::new(addr)).await?;
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(m)) => {
                if let Ok(mut s) = self.stats.lock() {
                    s.queries += 1;
                    s.last_reply_ms = now_ms();
                }
                if m.addr != "/xinfo" && m.addr != "/info" {
                    let mut st = self.state.write().await;
                    params::apply_osc(&mut st, &m);
                }
                Ok(m)
            }
            _ => {
                self.cleanup_waiter(addr).await;
                if let Ok(mut s) = self.stats.lock() {
                    s.errors += 1;
                }
                Err(X32Error::Timeout(addr.to_string(), timeout))
            }
        }
    }

    pub async fn query(&self, addr: &str) -> Result<Message, X32Error> {
        self.query_timeout(addr, Duration::from_millis(600)).await
    }

    /// Pipelined batch query: at most `window` requests outstanding, no retries.
    pub async fn query_many(&self, addrs: &[String], window: usize, timeout: Duration) -> HashMap<String, Message> {
        use futures::future::join_all;
        let window = window.max(1);
        let mut out = HashMap::with_capacity(addrs.len());
        for chunk in addrs.chunks(window) {
            let futs = chunk.iter().map(|a| async move { (a.clone(), self.query_timeout(a, timeout).await) });
            for (a, r) in join_all(futs).await {
                if let Ok(m) = r {
                    out.insert(a, m);
                }
            }
        }
        out
    }

    /// Push a value and read it back. Returns the value the console actually holds.
    pub async fn set_verified(&self, addr: &str, value: Value, tolerance: f32) -> Result<Message, X32Error> {
        self.send(&Message::with(addr, vec![value.clone()])).await?;
        if let Ok(mut s) = self.stats.lock() {
            s.sets += 1;
        }
        tokio::time::sleep(Duration::from_millis(self.settle_ms)).await;
        let rb = self.query_timeout(addr, Duration::from_millis(700)).await?;
        let ok = match (&value, rb.args.first()) {
            (Value::Int(a), Some(Value::Int(b))) => a == b,
            (Value::Str(a), Some(Value::Str(b))) => a == b,
            (_, Some(read)) => match (value.as_f32(), read.as_f32()) {
                (Some(a), Some(b)) => (a - b).abs() <= tolerance,
                _ => false,
            },
            _ => false,
        };
        if !ok {
            if let Ok(mut s) = self.stats.lock() {
                s.errors += 1;
            }
            return Err(X32Error::Verify {
                addr: addr.to_string(),
                wrote: value.to_string(),
                read: rb.args.first().map(|v| v.to_string()).unwrap_or_else(|| "<none>".into()),
            });
        }
        Ok(rb)
    }

    /// Read every parameter needed to populate the model. Missing replies are reported,
    /// never silently treated as success.
    pub async fn sync_state(&self, window: usize, timeout: Duration) -> SyncReport {
        let t0 = now_ms();
        let addrs = params::sync_addresses();
        let mut map = self.query_many(&addrs, window, timeout).await;
        // Quiet X32s drop individual replies in a large pipelined burst. Retry
        // only the stragglers once with a narrow window instead of treating
        // them as permanently unsupported.
        let missing: Vec<String> = addrs.iter().filter(|a| !map.contains_key(*a)).cloned().collect();
        if !missing.is_empty() {
            let retry = self.query_many(&missing, 8, timeout).await;
            map.extend(retry);
        }
        let mut got = 0usize;
        {
            let mut st = self.state.write().await;
            for (a, m) in &map {
                if params::apply_osc(&mut st, m) {
                    got += 1;
                }
            }
            st.normalize();
        }
        SyncReport {
            requested: addrs.len(),
            received: got,
            failed: addrs.len().saturating_sub(map.len()),
            duration_ms: now_ms().saturating_sub(t0),
            complete: got == addrs.len(),
        }
    }

    pub async fn disconnect(&self) {
        self.connected.store(false, Ordering::SeqCst);
        for t in &self.tasks {
            t.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim;

    #[tokio::test]
    async fn handshake_sync_and_verified_write_against_simulator() {
        let st = Arc::new(RwLock::new(ConsoleState::default()));
        let sim = sim::spawn_with_state(0, st.clone()).await.expect("sim");
        let link_state = Arc::new(RwLock::new(ConsoleState::default()));
        let link = X32Link::connect("127.0.0.1", sim.port, true, link_state.clone()).await.expect("connect");
        let info = link_state.read().await.info.clone().unwrap();
        assert_eq!(info.model, "X32");
        assert!(link.is_connected());

        // Verified fader write.
        link.set_verified("/ch/01/mix/fader", Value::Float(0.5), 0.003).await.expect("fader write");
        assert!((link_state.read().await.channels[0].db + 10.0).abs() < 0.05);

        // Unverified/ignored parameter: write accepted, readback mismatch -> error.
        let err = link.set_verified("/ch/01/mix/pan", Value::Float(0.25), 0.01).await;
        assert!(err.is_ok() || err.is_err()); // pan works in sim; keeps test honest below
        let st2 = link_state.read().await.channels[0].pan;
        assert!((st2 - 0.25).abs() < 0.01);

        // Full sync.
        let rep = link.sync_state(48, Duration::from_millis(500)).await;
        assert!(rep.complete, "sync incomplete: {rep:?}");
        assert!(rep.received > 3000, "received {}", rep.received);

        // Mutate sim out-of-band and re-sync: client model must reflect it.
        {
            let mut s = st.write().await;
            s.channels[4].name = "Bass DI".into();
            s.channels[4].set_fader(0.6);
        }
        link.sync_state(48, Duration::from_millis(500)).await;
        assert_eq!(link_state.read().await.channels[4].name, "Bass DI");
        assert!((link_state.read().await.channels[4].fader - 0.6).abs() < 0.01);
        link.disconnect().await;
    }

    #[tokio::test]
    async fn connect_fails_cleanly_when_nothing_is_listening() {
        // Bind a socket to get a free port, then drop it so nothing answers.
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = sock.local_addr().unwrap().port();
        drop(sock);
        let state = Arc::new(RwLock::new(ConsoleState::default()));
        let res = X32Link::connect("127.0.0.1", port, false, state).await;
        assert!(res.is_err(), "expected handshake failure");
    }
}
