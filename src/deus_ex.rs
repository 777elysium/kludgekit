//! Deus Ex (2000) in the helper: listens for KludgeKitGSI's packets (UDP 127.0.0.1:41976, or the
//! file `/dev/shm/deusex_gsi.json` while it keeps changing), follows the game's log while it runs
//! (KludgeKitGSI's `KKGSI:` lines when it couldn't open its socket; without the package, a loaded
//! map still lights the UNATCO base), and draws them with `profiles::deus_ex`. Packets win over the
//! log. Nothing is read from the game's memory.
//!
//! The game runs as the original `DeusEx.exe` (its log `System/DeusEx.log`) or on Port Ex
//! Machina's native engine, `DXEngine` (its log `DXE-Log-LastRun.txt` in `~/.config/DXEngine`, or
//! the folder its `--userdir=` names).

use crate::gsi::deus_ex::{self, Snapshot, Tracker, STALE};
use crate::overlay::Entry;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

pub const SOURCE: &str = "Deus Ex";
/// The original game's program, and Port Ex Machina's engine.
const PROGRAMS: [&str; 2] = ["deusex.exe", "dxengine"];
const DIRS: [&str; 2] = ["Deus Ex", "Deus Ex GOTY"];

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

fn from_log(s: Option<Snapshot>) {
    if let Ok(mut h) = HUB.lock() {
        h.log = s.map(|s| (s, Instant::now()));
    }
}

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
    eprintln!("kludgekit deusex: {}", msg);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crate::store::config_dir().join("deusex.log")) {
        let _ = writeln!(f, "{}", msg);
    }
}

/// The game folder: the one chosen in Settings, or Steam's.
pub fn game_dir(chosen: &str) -> Option<PathBuf> {
    let chosen = chosen.trim();
    if !chosen.is_empty() {
        return Some(PathBuf::from(chosen));
    }
    crate::gsi::steam_libraries().into_iter()
        .flat_map(|l| DIRS.iter().map(move |d| l.join("steamapps/common").join(d)))
        .find(|p| p.is_dir())
}

pub fn log_path(game: &Path) -> PathBuf {
    game.join("System/DeusEx.log")
}

const SOURCES: [(&str, &str); 3] = [
    ("KludgeKitGSI.uc", include_str!("../extras/deus_ex/KludgeKitGSI.uc")),
    ("KludgeKitLink.uc", include_str!("../extras/deus_ex/KludgeKitLink.uc")),
    ("KKGame.uc", include_str!("../extras/deus_ex/KKGame.uc")),
];

/// Copies the UnrealScript sources into `<game>/KludgeKitGSI/Classes` (to compile with UCC).
pub fn install_sources(game: &Path) -> std::io::Result<PathBuf> {
    let dir = game.join("KludgeKitGSI/Classes");
    std::fs::create_dir_all(&dir)?;
    for (name, text) in SOURCES {
        std::fs::write(dir.join(name), text)?;
    }
    Ok(dir)
}

/// How far the package's setup has got in this game folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setup {
    NoSources,
    NotCompiled,
    NotTurnedOn,
    Ready,
}

pub fn setup(game: &Path) -> Setup {
    let ini = std::fs::read_to_string(game.join("System/DeusEx.ini")).unwrap_or_default().to_lowercase();
    let on = ini.lines().any(|l| l.trim().replace(' ', "") == "defaultgame=kludgekitgsi.kkgame");
    if !game.join("System/KludgeKitGSI.u").is_file() {
        if game.join("KludgeKitGSI/Classes/KludgeKitGSI.uc").is_file() { Setup::NotCompiled } else { Setup::NoSources }
    } else if on {
        Setup::Ready
    } else {
        Setup::NotTurnedOn
    }
}

pub fn status_path() -> PathBuf {
    crate::store::config_dir().join("deusex_status.json")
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
    let mut f = vec![("at", json::n(now as i64)), ("source", json::s(via))];
    if !s.log_only {
        let belt: Vec<Json> = s.belt.iter().map(|b| json::s(&format!("{:?}", b))).collect();
        f.extend([("head", json::n(s.head)), ("torso", json::n(s.torso)), ("legs", json::n(s.legs)),
            ("bio", json::n(s.bio)), ("max_bio", json::n(s.bio_max)), ("alert", json::s(&format!("{:?}", s.alert))),
            ("cloaked", Json::Bool(s.cloaked)), ("menu", Json::Bool(s.menu)), ("poisoned", Json::Bool(s.poisoned)),
            ("augs", json::n(s.augs as i64)), ("reloading", Json::Bool(s.reloading)), ("dead", Json::Bool(s.dead)),
            ("belt", Json::Arr(belt))]);
        if let Some(a) = s.ammo {
            f.push(("ammo", json::n(a)));
        }
    }
    let _ = std::fs::write(status_path(), json::obj(f).to_string());
}

fn read_packet(bytes: &[u8]) -> Option<Snapshot> {
    Snapshot::from_json(&crate::json::parse(std::str::from_utf8(bytes).ok()?.trim())?)
}

fn listen_udp() {
    let sock = match std::net::UdpSocket::bind(("127.0.0.1", deus_ex::UDP_PORT)) {
        Ok(s) => s,
        Err(e) => {
            status(&format!("can't listen on 127.0.0.1:{}: {}", deus_ex::UDP_PORT, e));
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

/// What the log says so far: KludgeKitGSI's last line, or just that a map is loaded.
#[derive(Default)]
struct LogState {
    last: Option<Snapshot>,
    map: bool,
}

impl LogState {
    fn apply(&mut self, line: &str) {
        if let Some(s) = deus_ex::from_log_line(line) {
            self.last = Some(s);
        } else if deus_ex::is_map_load(line) {
            self.map = true;
        }
    }

    fn state(&self) -> Option<Snapshot> {
        self.last.clone().or_else(|| self.map.then(|| Snapshot { log_only: true, ..Snapshot::default() }))
    }
}

/// DXEngine's own folder: `--userdir=` on its command line, else `$XDG_CONFIG_HOME/DXEngine` or
/// `~/.config/DXEngine`.
fn dxengine_userdir(args: &[String]) -> Option<PathBuf> {
    if let Some(dir) = args.iter().find_map(|a| a.strip_prefix("--userdir=")) {
        return Some(PathBuf::from(dir));
    }
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(config.join("DXEngine"))
}

fn args_of(pid: i32) -> Vec<String> {
    std::fs::read(format!("/proc/{}/cmdline", pid)).map(|c| {
        c.split(|b| *b == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned()).collect()
    }).unwrap_or_default()
}

/// The running game's log: (pid, log, which engine).
fn running() -> Option<(i32, Option<PathBuf>, &'static str)> {
    for program in PROGRAMS {
        let Some((pid, _)) = crate::procmem::find(program).into_iter().next() else { continue };
        if program == "dxengine" {
            let log = dxengine_userdir(&args_of(pid)).map(|d| d.join("DXE-Log-LastRun.txt"));
            return Some((pid, log, "Port Ex Machina"));
        }
        // Proton starts it in its System folder; else the folder chosen in Settings, or Steam's
        let cwd = std::fs::read_link(format!("/proc/{}/cwd", pid)).ok().map(|d| d.join("DeusEx.log"));
        let chosen = crate::store::Store::load().settings.deus_ex_dir;
        let log = cwd.filter(|p| p.is_file()).or_else(|| game_dir(&chosen).map(|g| log_path(&g)));
        return Some((pid, log, "DeusEx.exe"));
    }
    None
}

/// Runs in the helper: waits for the game (DeusEx.exe or DXEngine), then follows its log until it
/// closes.
pub fn watch_log_in_helper() {
    let mut said = None;
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let Some((pid, log, engine)) = running() else { continue };
        let Some(log) = log.filter(|p| p.is_file()) else {
            if said != Some(pid) {
                status(&format!("Deus Ex is running ({}, pid {}), but its log wasn't found{}", engine, pid,
                    if engine == "DeusEx.exe" { ": choose the game folder in Settings" } else { "" }));
                said = Some(pid);
            }
            continue;
        };
        said = None;
        status(&format!("following {} ({})", log.display(), engine));
        follow(&log, pid);
        status("the game closed");
    }
}

fn follow(path: &Path, pid: i32) {
    let Ok(mut f) = std::fs::File::open(path) else { return };
    let mut st = LogState::default();
    let mut pos = 0u64;
    let mut partial = String::new();
    let mut checked = Instant::now();
    loop {
        let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if len < pos {
            // the game started a new log
            pos = 0;
            st = LogState::default();
        }
        if len > pos && f.seek(SeekFrom::Start(pos)).is_ok() {
            let mut buf = Vec::new();
            if Read::by_ref(&mut f).take(len - pos).read_to_end(&mut buf).is_ok() {
                pos += buf.len() as u64;
                partial.push_str(&String::from_utf8_lossy(&buf));
                while let Some(i) = partial.find('\n') {
                    let line: String = partial.drain(..=i).collect();
                    st.apply(&line);
                }
            }
        }
        if checked.elapsed() > Duration::from_secs(2) {
            checked = Instant::now();
            if !Path::new(&format!("/proc/{}", pid)).exists() {
                break;
            }
        }
        // the log only gets a line on a change: what it last said still stands
        if let Some(s) = st.state() {
            from_log(Some(s));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    from_log(None);
}

/// Runs in the helper: the UDP listener, the shared-memory file, and a 30 fps painter.
pub fn serve() {
    std::thread::spawn(listen_udp);
    let shm = PathBuf::from(deus_ex::SHM_PATH);
    let mut shm_seen: Option<SystemTime> = None;
    let start = Instant::now();
    let mut tracker = Tracker::default();
    let mut fed: Option<(Snapshot, &'static str)> = None;
    let mut sender: Option<crate::overlay::Sender> = None;
    let mut sent: Option<(Vec<Entry>, Instant)> = None;
    let mut wrote = Instant::now();
    loop {
        let now = Instant::now();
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
                    status(&format!("receiving from Deus Ex ({})", via));
                    sender = Some(crate::overlay::Sender::new(SOURCE));
                }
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
                let layer = crate::profiles::deus_ex::render(&tracker, now, start.elapsed().as_secs_f32());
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
                    status("Deus Ex stopped sending (closed?)");
                    tracker = Tracker::default();
                    fed = None;
                    sent = None;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(33));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_state() {
        let mut st = LogState::default();
        assert!(st.state().is_none());
        st.apply("Log: LoadMap: 01_NYC_UNATCOIsland?Name=JCDenton");
        assert!(st.state().unwrap().log_only);
        st.apply(&format!("ScriptLog: KKGSI:{}", deus_ex::EXAMPLE.replace('\n', "")));
        let s = st.state().unwrap();
        assert!(!s.log_only && s.bio == 80);
    }

    #[test]
    fn dxengine_log_folder() {
        assert_eq!(dxengine_userdir(&["DXEngine".into(), "--userdir=/games/dx".into()]), Some(PathBuf::from("/games/dx")));
        assert!(dxengine_userdir(&["DXEngine".into()]).unwrap().ends_with("DXEngine"));
    }

    #[test]
    fn setup_steps() {
        let game = std::env::temp_dir().join(format!("kk-deusex-{}", std::process::id()));
        std::fs::create_dir_all(game.join("System")).unwrap();
        assert_eq!(setup(&game), Setup::NoSources);
        install_sources(&game).unwrap();
        assert_eq!(setup(&game), Setup::NotCompiled);
        std::fs::write(game.join("System/KludgeKitGSI.u"), b"").unwrap();
        assert_eq!(setup(&game), Setup::NotTurnedOn);
        std::fs::write(game.join("System/DeusEx.ini"), "[Engine.Engine]\r\nDefaultGame=KludgeKitGSI.KKGame\r\n").unwrap();
        assert_eq!(setup(&game), Setup::Ready);
        let _ = std::fs::remove_dir_all(&game);
    }
}
