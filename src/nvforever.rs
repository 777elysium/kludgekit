//! NVForever in the helper: listens for its state packets (UDP 127.0.0.1:41975, the Unix
//! datagram socket `$XDG_RUNTIME_DIR/nvf_gsi.sock`, the file `/dev/shm/nvf_gsi.json`), takes the
//! log follower's states (`crate::nvlog`) when no packets come, and draws them with
//! `profiles::nvforever`. Packets win over the log; when everything goes quiet the keyboard goes
//! back to your profile. Nothing is read from the game's memory.

use crate::gsi::nvforever::{self, Snapshot, Tracker, STALE};
use crate::overlay::Entry;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

pub const SOURCE: &str = "NVForever";

struct Hub {
    packet: Option<(Snapshot, Instant, &'static str)>,
    log: Option<(Snapshot, Instant)>,
}

static HUB: Mutex<Hub> = Mutex::new(Hub { packet: None, log: None });

fn packet(s: Snapshot, via: &'static str) {
    if let Ok(mut h) = HUB.lock() {
        h.packet = Some((s, Instant::now(), via));
    }
}

/// The log follower's latest state (None: the game closed).
pub fn from_log(s: Option<Snapshot>) {
    if let Ok(mut h) = HUB.lock() {
        h.log = s.map(|s| (s, Instant::now()));
    }
}

/// The state to show now, and where it came from.
fn pick(now: Instant) -> Option<(Snapshot, &'static str)> {
    let h = HUB.lock().ok()?;
    if let Some((s, at, via)) = &h.packet {
        if now.saturating_duration_since(*at) < STALE {
            return Some((s.clone(), via));
        }
    }
    h.log.as_ref().filter(|(_, at)| now.saturating_duration_since(*at) < STALE).map(|(s, _)| (s.clone(), "log"))
}

fn status(msg: &str) {
    eprintln!("kludgekit nvforever: {}", msg);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crate::store::config_dir().join("nvforever.log")) {
        let _ = writeln!(f, "{}", msg);
    }
}

pub fn socket_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()).map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    dir.join(nvforever::SOCKET_NAME)
}

pub fn status_path() -> PathBuf {
    crate::store::config_dir().join("nvforever_status.json")
}

pub fn read_status() -> Option<(crate::json::Json, u64)> {
    let j = crate::json::parse(&std::fs::read_to_string(status_path()).ok()?)?;
    let at = j.get("at")?.int()? as u64;
    let now = SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    Some((j, now.saturating_sub(at)))
}

fn write_status(s: &Snapshot, via: &str) {
    use crate::json::{self, Json};
    let now = SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut f = vec![("at", json::n(now as i64)), ("source", json::s(via)), ("hud", json::s(&s.hud.label())),
        ("rads", json::n(s.rads.round() as i64)), ("in_vats", Json::Bool(s.in_vats)),
        ("pipboy_open", Json::Bool(s.pipboy_open)), ("dead", Json::Bool(s.dead))];
    // the log's bars start full and unnumbered (1 of 1) until the first change is logged
    if s.max_hp > 1.0 {
        f.push(("hp", json::n(s.hp.round() as i64)));
        f.push(("max_hp", json::n(s.max_hp.round() as i64)));
    }
    if s.max_ap > 1.0 {
        f.push(("ap", json::n(s.ap.round() as i64)));
        f.push(("max_ap", json::n(s.max_ap.round() as i64)));
    }
    if s.sneaking {
        f.push(("stealth", json::s(&s.hidden.map(|h| format!("{:?}", h)).unwrap_or_else(|| "sneaking".into()))));
    }
    if let (Some(c), Some(m)) = (s.clip, s.max_clip) {
        f.push(("clip", json::s(&format!("{}/{}", c, m))));
    }
    if let Some(l) = s.level {
        f.push(("level", json::n(l)));
    }
    let _ = std::fs::write(status_path(), json::obj(f).to_string());
}

fn read_packet(bytes: &[u8]) -> Option<Snapshot> {
    Snapshot::from_json(&crate::json::parse(std::str::from_utf8(bytes).ok()?.trim())?)
}

fn listen_udp() {
    let sock = match std::net::UdpSocket::bind(("127.0.0.1", nvforever::UDP_PORT)) {
        Ok(s) => s,
        Err(e) => {
            status(&format!("can't listen on 127.0.0.1:{}: {}", nvforever::UDP_PORT, e));
            return;
        }
    };
    let mut buf = vec![0u8; 65536];
    loop {
        let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
        if from.ip().is_loopback() {
            if let Some(s) = read_packet(&buf[..n]) {
                packet(s, "UDP");
            }
        }
    }
}

fn listen_unix() {
    let path = socket_path();
    let _ = std::fs::remove_file(&path); // left over from an earlier helper
    let sock = match std::os::unix::net::UnixDatagram::bind(&path) {
        Ok(s) => s,
        Err(e) => {
            status(&format!("can't listen on {}: {}", path.display(), e));
            return;
        }
    };
    let mut buf = vec![0u8; 65536];
    loop {
        let Ok(n) = sock.recv(&mut buf) else { continue };
        if let Some(s) = read_packet(&buf[..n]) {
            packet(s, "socket");
        }
    }
}

/// Runs in the helper: the listeners, the shared-memory file, and a 30 fps painter.
pub fn serve() {
    std::thread::spawn(listen_udp);
    std::thread::spawn(listen_unix);
    let shm = PathBuf::from(nvforever::SHM_PATH);
    let mut shm_seen: Option<SystemTime> = None;
    let start = Instant::now();
    let mut tracker = Tracker::default();
    let mut fed: Option<(Snapshot, &'static str)> = None;
    let mut sender: Option<crate::overlay::Sender> = None;
    let mut sent: Option<(Vec<Entry>, Instant)> = None;
    let mut wrote = Instant::now();
    loop {
        let now = Instant::now();
        // the file, while it keeps changing
        if let Ok(m) = std::fs::metadata(&shm).and_then(|m| m.modified()) {
            let fresh = SystemTime::now().duration_since(m).map(|a| a < STALE).unwrap_or(true);
            if fresh && shm_seen != Some(m) {
                shm_seen = Some(m);
                if let Some(s) = std::fs::read(&shm).ok().and_then(|b| read_packet(&b)) {
                    packet(s, "shared memory");
                }
            }
        }
        match pick(now) {
            Some((s, via)) => {
                if sender.is_none() {
                    status(&format!("receiving from NVForever ({})", via));
                    sender = Some(crate::overlay::Sender::new(SOURCE));
                }
                // a new source starts fresh (no made-up damage between two sources' numbers)
                if fed.as_ref().map(|(_, v)| *v != via).unwrap_or(false) {
                    tracker = Tracker::default();
                }
                if fed.as_ref().map(|(f, v)| f != &s || *v != via).unwrap_or(true) {
                    tracker.update(s.clone(), now);
                    fed = Some((s.clone(), via));
                }
                tracker.touch(now);
                if wrote.elapsed() > Duration::from_millis(500) {
                    write_status(&s, via);
                    wrote = now;
                }
                let layer = crate::profiles::nvforever::render(&tracker, now, start.elapsed().as_secs_f32());
                let changed = sent.as_ref().map(|(l, _)| l != &layer).unwrap_or(true);
                let stale = sent.as_ref().map(|(_, t)| t.elapsed() > Duration::from_millis(500)).unwrap_or(true);
                if changed || stale {
                    sender.as_ref().unwrap().send(&layer);
                    sent = Some((layer, now));
                }
            }
            None => {
                if let Some(s) = sender.take() {
                    s.send(&[]);
                    status("NVForever stopped sending (closed?)");
                    tracker = Tracker::default();
                    fed = None;
                    sent = None;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(33));
    }
}
