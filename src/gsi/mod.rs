//! Valve's game state integration (CS2, Dota 2): the game itself POSTs its state as JSON to a
//! local address named in a `gamestate_integration_*.cfg` file in its cfg folder. This is
//! Valve's official feature (tournament overlays and RGB keyboards use it); nothing is read from
//! the game, so it's safe in online games.
//!
//! KludgeKit listens on 127.0.0.1 only (port 47664 unless set otherwise), and ignores posts
//! without its own token. CS2 is tracked in `cs2` and drawn by `profiles::cs2`; Dota 2 here.

pub mod cs2;
pub mod soh;
pub mod sts;
pub mod sts2;
pub mod nvforever;
pub mod re4r;
pub mod deus_ex;
mod soh_scenes;

use crate::json::Json;
use crate::overlay::Entry;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const DEFAULT_PORT: u16 = 47664;

/// The port from the settings.
pub fn port() -> u16 {
    let p = crate::store::Store::load().settings.gsi_port;
    if p == 0 { DEFAULT_PORT } else { p }
}
/// The games send at least every `heartbeat` seconds (10) while running.
const GONE_AFTER: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Game {
    Cs2,
    Dota2,
}

impl Game {
    pub fn name(self) -> &'static str {
        match self {
            Game::Cs2 => "Counter-Strike 2",
            Game::Dota2 => "Dota 2",
        }
    }
    fn from_appid(id: i64) -> Option<Game> {
        match id {
            730 => Some(Game::Cs2),
            570 => Some(Game::Dota2),
            _ => None,
        }
    }
}

/// This install's token (made once, kept in the config folder).
pub fn token() -> String {
    let path = crate::store::config_dir().join("gsi_token");
    if let Ok(t) = std::fs::read_to_string(&path) {
        let t = t.trim().to_string();
        if t.len() >= 16 {
            return t;
        }
    }
    let mut seed = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut seed);
    }
    let t: String = seed.iter().map(|b| format!("{:02x}", b)).collect();
    let _ = std::fs::create_dir_all(crate::store::config_dir());
    let _ = std::fs::write(&path, &t);
    t
}

/// A post's game, if it carries our token.
pub fn accept(j: &Json, token: &str) -> Option<Game> {
    if j.get("auth").and_then(|a| a.get("token")).and_then(|t| t.str()) != Some(token) {
        return None;
    }
    Game::from_appid(j.get("provider")?.get("appid")?.int()?)
}

fn int(j: Option<&Json>) -> Option<i64> {
    j.and_then(|v| v.int())
}

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    [m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2])]
}

fn health_colour(f: f32) -> [u8; 3] {
    if f > 0.5 { [0, 220, 60] } else if f > 0.2 { [255, 150, 0] } else { [230, 0, 0] }
}

/// `frac` of `ids` lit in `c`, the rest dim.
fn bar(out: &mut Vec<Entry>, ids: &[&str], frac: f32, c: [u8; 3]) {
    let lit = frac.clamp(0.0, 1.0) * ids.len() as f32;
    for (i, id) in ids.iter().enumerate() {
        if let Some(k) = crate::protocol::key_by_id(id) {
            out.push((k.led, mix(mix([0, 0, 0], c, 0.12), c, lit - i as f32), 1.0));
        }
    }
}

fn put(out: &mut Vec<Entry>, id: &str, c: [u8; 3], a: f32) {
    if let Some(k) = crate::protocol::key_by_id(id) {
        out.push((k.led, c, a));
    }
}

const NUMBERS: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];
const ZROW: [&str; 10] = ["Z", "X", "C", "V", "B", "N", "M", "Comma", "Period", "Slash"];

/// Dota 2: health on 1–0, mana on the Z row, abilities on Q W E D F (R the ultimate): teal when
/// ready, dark red on cooldown. While dead the board pulses dim red.
pub fn render_dota(j: &Json, t: f32) -> Vec<Entry> {
    let mut out = Vec::new();
    let Some(h) = j.get("hero") else { return out };
    if h.get("alive").and_then(|a| a.boolean()) == Some(false) {
        for k in crate::protocol::layout() {
            out.push((k.led, [200, 0, 0], 0.2 + 0.25 * (0.5 + 0.5 * (t * 2.0).sin())));
        }
        return out;
    }
    let Some(hp) = int(h.get("health_percent")) else { return out };
    let f = hp as f32 / 100.0;
    let hc = health_colour(f);
    bar(&mut out, &NUMBERS, f, hc);
    bar(&mut out, &ZROW, int(h.get("mana_percent")).unwrap_or(0) as f32 / 100.0, [30, 90, 255]);
    if let Some(abs) = j.get("abilities") {
        let mut normal = ["Q", "W", "E", "D", "F"].into_iter();
        for (_, a) in abs.obj() {
            let name = a.get("name").and_then(|n| n.str()).unwrap_or("");
            if a.get("passive").and_then(|p| p.boolean()) == Some(true) || name.starts_with("plus_") || name.contains("hidden") {
                continue;
            }
            let key = if a.get("ultimate").and_then(|u| u.boolean()) == Some(true) { Some("R") } else { normal.next() };
            let Some(key) = key else { continue };
            if int(a.get("level")).unwrap_or(0) == 0 {
                continue;
            }
            if int(a.get("cooldown")).unwrap_or(0) > 0 {
                put(&mut out, key, [120, 0, 0], 1.0);
            } else if a.get("can_cast").and_then(|c| c.boolean()) == Some(true) {
                put(&mut out, key, [0, 200, 180], 1.0);
            }
        }
    }
    out
}

/// What the GUI shows: written by the helper about once a second while a game sends.
pub fn status_path() -> PathBuf {
    crate::store::config_dir().join("gsi_status.json")
}

fn write_status(game: Game, s: Option<&cs2::Snapshot>, port: u16) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut f: Vec<(&str, Json)> = vec![("game", crate::json::s(game.name())), ("at", crate::json::n(now as i64)),
                                        ("port", crate::json::n(port as i64))];
    if let Some(s) = s {
        f.push(("team", crate::json::s(s.team.map(|t| t.label()).unwrap_or(""))));
        f.push(("health", crate::json::n(s.health)));
        f.push(("own", Json::Bool(s.own)));
        f.push(("map", crate::json::s(s.map.as_deref().unwrap_or(""))));
    }
    let _ = std::fs::write(status_path(), crate::json::obj(f).to_string());
}

/// The status file, and how many seconds old it is.
pub fn read_status() -> Option<(Json, u64)> {
    let j = crate::json::parse(&std::fs::read_to_string(status_path()).ok()?)?;
    let at = j.get("at")?.int()? as u64;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    Some((j, now.saturating_sub(at)))
}

fn status(msg: &str) {
    eprintln!("kludgekit gsi: {}", msg);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crate::store::config_dir().join("gsi.log")) {
        let _ = writeln!(f, "{}", msg);
    }
}

/// Reads one HTTP request and returns its body.
fn read_request(s: &mut TcpStream) -> Option<String> {
    s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut data = Vec::new();
    let mut buf = [0u8; 8192];
    let (head_end, len) = loop {
        let n = s.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        data.extend_from_slice(&buf[..n]);
        if let Some(i) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&data[..i]).to_lowercase();
            if !head.starts_with("post ") {
                return None;
            }
            let len = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok())?;
            break (i + 4, len);
        }
        if data.len() > 64 * 1024 {
            return None;
        }
    };
    if len > 4 << 20 {
        return None;
    }
    while data.len() < head_end + len {
        let n = s.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        data.extend_from_slice(&buf[..n]);
    }
    let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    Some(String::from_utf8_lossy(&data[head_end..head_end + len]).into_owned())
}

/// Runs in the helper: the listener, and a 60 fps sender that draws between posts.
pub fn serve() {
    let settings = crate::store::Store::load().settings;
    let port = if settings.gsi_port == 0 { DEFAULT_PORT } else { settings.gsi_port };
    let cs2_on = settings.gsi_cs2;
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(l) => l,
        Err(e) => {
            status(&format!("can't listen on 127.0.0.1:{}: {}", port, e));
            std::thread::sleep(Duration::from_secs(60));
            return;
        }
    };
    status(&format!("listening on 127.0.0.1:{}", port));
    let token = token();
    let tracker: Arc<Mutex<cs2::Tracker>> = Arc::new(Mutex::new(cs2::Tracker::default()));
    let dota: Arc<Mutex<Option<(Json, Instant)>>> = Arc::new(Mutex::new(None));
    let (t2, d2) = (tracker.clone(), dota.clone());
    std::thread::spawn(move || {
        let start = Instant::now();
        let mut sender: Option<(Game, crate::overlay::Sender)> = None;
        let mut flash = 0.0f32;
        let mut last = Instant::now();
        let mut said = Instant::now() - Duration::from_secs(5);
        loop {
            let now = Instant::now();
            let dt = now.saturating_duration_since(last).as_secs_f32();
            last = now;
            let t = start.elapsed().as_secs_f32();
            // CS2 first, then Dota 2
            let mut frame: Option<(Game, Vec<Entry>)> = None;
            {
                let tr = t2.lock().unwrap();
                if let Some(s) = tr.current(now) {
                    flash = crate::profiles::cs2::smooth_flash(flash, s.flashed as f32 / 255.0, dt);
                    if said.elapsed() >= Duration::from_secs(1) {
                        write_status(Game::Cs2, Some(s), port);
                        said = now;
                    }
                    frame = Some((Game::Cs2, crate::profiles::cs2::render(&tr, flash, now, t)));
                }
            }
            if frame.is_none() {
                if let Some((j, at)) = d2.lock().unwrap().clone() {
                    if at.elapsed() < GONE_AFTER {
                        if said.elapsed() >= Duration::from_secs(1) {
                            write_status(Game::Dota2, None, port);
                            said = now;
                        }
                        frame = Some((Game::Dota2, render_dota(&j, t)));
                    }
                }
            }
            match frame {
                Some((game, layer)) => {
                    if sender.as_ref().map(|(g, _)| *g != game).unwrap_or(true) {
                        if let Some((_, s)) = &sender {
                            s.send(&[]);
                        }
                        status(&format!("receiving from {}", game.name()));
                        sender = Some((game, crate::overlay::Sender::new(game.name())));
                    }
                    sender.as_ref().unwrap().1.send(&layer);
                }
                None => {
                    if let Some((g, s)) = sender.take() {
                        s.send(&[]); // back to the profile
                        status(&format!("{} stopped sending (left the match or closed)", g.name()));
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(16));
        }
    });
    for conn in listener.incoming() {
        let Ok(mut s) = conn else { continue };
        let Some(body) = read_request(&mut s) else { continue };
        let Some(j) = crate::json::parse(&body) else { continue };
        match accept(&j, &token) {
            Some(Game::Cs2) if cs2_on => tracker.lock().unwrap().update(cs2::parse(&j), Instant::now()),
            Some(Game::Dota2) => *dota.lock().unwrap() = Some((j, Instant::now())),
            _ => {}
        }
    }
}

/// Every Steam library (native and Flatpak Steam).
pub fn steam_libraries() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return Vec::new() };
    let mut out: Vec<PathBuf> = Vec::new();
    for s in [home.join(".local/share/Steam"), home.join(".steam/steam"), home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam")] {
        if let Ok(vdf) = std::fs::read_to_string(s.join("steamapps/libraryfolders.vdf")) {
            for line in vdf.lines() {
                if let Some(rest) = line.trim().strip_prefix("\"path\"") {
                    out.push(PathBuf::from(rest.trim().trim_matches('"').replace("\\\\", "\\")));
                }
            }
        }
        out.push(s);
    }
    let mut seen = Vec::new();
    out.retain(|p| {
        let c = std::fs::canonicalize(p).unwrap_or(p.clone());
        let new = p.is_dir() && !seen.contains(&c);
        seen.push(c);
        new
    });
    out
}

pub fn config_text(game: Game, token: &str, port: u16) -> String {
    let data = match game {
        Game::Cs2 => "\"provider\" \"1\"\n        \"map\" \"1\"\n        \"round\" \"1\"\n        \"player_id\" \"1\"\n        \"player_state\" \"1\"\n        \"player_weapons\" \"1\"\n        \"player_match_stats\" \"1\"\n        \"phase_countdowns\" \"1\"",
        Game::Dota2 => "\"provider\" \"1\"\n        \"map\" \"1\"\n        \"player\" \"1\"\n        \"hero\" \"1\"\n        \"abilities\" \"1\"",
    };
    format!("\"KludgeKit\"\n{{\n    \"uri\" \"http://127.0.0.1:{}/\"\n    \"timeout\" \"1.0\"\n    \"buffer\" \"0.1\"\n    \"throttle\" \"0.1\"\n    \
             \"heartbeat\" \"10.0\"\n    \"auth\"\n    {{\n        \"token\" \"{}\"\n    }}\n    \"data\"\n    {{\n        {}\n    }}\n}}\n",
            port, token, data)
}

/// CS2's config file text, for copying by hand.
pub fn cs2_config_text() -> String {
    config_text(Game::Cs2, &token(), port())
}

/// Writes CS2's config file into its cfg folder; when CS2 isn't found, saves it in KludgeKit's
/// config folder instead (Err says where, to copy it by hand).
pub fn setup_cs2() -> Result<PathBuf, String> {
    match setup().into_iter().find(|(g, _)| *g == Game::Cs2).map(|(_, r)| r) {
        Some(Ok(p)) => Ok(p),
        other => {
            let why = match other {
                Some(Err(e)) => e,
                _ => "not found".into(),
            };
            let copy = crate::store::config_dir().join("gamestate_integration_kludgekit.cfg");
            let _ = std::fs::create_dir_all(crate::store::config_dir());
            match std::fs::write(&copy, cs2_config_text()) {
                Ok(()) => Err(format!("CS2 {}: saved {} to copy into CS2's game/csgo/cfg folder", why, copy.display())),
                Err(e) => Err(format!("CS2 {}, and saving a copy failed: {}", why, e)),
            }
        }
    }
}

/// Writes gamestate_integration_kludgekit.cfg into each installed game's cfg folder.
/// Returns what was done per game.
pub fn setup() -> Vec<(Game, Result<PathBuf, String>)> {
    let token = token();
    let port = port();
    let libs = steam_libraries();
    let mut out = Vec::new();
    for (game, game_dir, cfg) in [
        (Game::Cs2, "Counter-Strike Global Offensive", "game/csgo/cfg"),
        (Game::Dota2, "dota 2 beta", "game/dota/cfg/gamestate_integration"),
    ] {
        let Some(root) = libs.iter().map(|l| l.join("steamapps/common").join(game_dir)).find(|p| p.is_dir()) else {
            out.push((game, Err("not installed in your Steam libraries".into())));
            continue;
        };
        let dir = root.join(cfg);
        let file = dir.join("gamestate_integration_kludgekit.cfg");
        let r = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&file, config_text(game, &token, port)));
        out.push((game, r.map(|_| file).map_err(|e| e.to_string())));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cs2(health: i64, armor: i64, flashed: i64, clip: i64, bomb: &str, me: &str) -> Json {
        crate::json::parse(&format!(r#"{{"provider":{{"name":"Counter-Strike: Global Offensive","appid":730,"steamid":"7656"}},
          "player":{{"steamid":"{me}","activity":"playing","state":{{"health":{health},"armor":{armor},"flashed":{flashed},"burning":0}},
            "weapons":{{"weapon_0":{{"name":"weapon_knife","state":"holstered"}},
                        "weapon_1":{{"name":"weapon_ak47","ammo_clip":{clip},"ammo_clip_max":30,"state":"active"}}}}}},
          "round":{{"phase":"live","bomb":"{bomb}"}},"auth":{{"token":"secret-token-123456"}}}}"#)).unwrap()
    }

    fn at(l: &[Entry], id: &str) -> Option<[u8; 3]> {
        let led = crate::protocol::key_by_id(id)?.led;
        l.iter().rev().find(|e| e.0 == led).map(|e| e.1)
    }

    #[test]
    fn only_posts_with_our_token_count() {
        let j = cs2(100, 0, 0, 30, "", "7656");
        assert_eq!(accept(&j, "secret-token-123456"), Some(Game::Cs2));
        assert_eq!(accept(&j, "someone-else"), None);
    }

    #[test]
    fn dota_health_mana_abilities() {
        let j = crate::json::parse(r#"{"provider":{"appid":570},"hero":{"alive":true,"health_percent":100,"mana_percent":50},
          "abilities":{"ability0":{"name":"a","level":1,"can_cast":true,"passive":false,"cooldown":0,"ultimate":false},
                       "ability1":{"name":"b","level":1,"can_cast":false,"passive":false,"cooldown":7,"ultimate":false},
                       "ability2":{"name":"c","level":1,"can_cast":true,"passive":true,"cooldown":0,"ultimate":false},
                       "ability3":{"name":"d","level":0,"can_cast":false,"passive":false,"cooldown":0,"ultimate":false},
                       "ability5":{"name":"u","level":1,"can_cast":true,"passive":false,"cooldown":0,"ultimate":true}}}"#).unwrap();
        let l = render_dota(&j, 0.0);
        assert_eq!(at(&l, "1"), Some([0, 220, 60]));
        assert_eq!(at(&l, "Z"), Some([30, 90, 255]));
        assert_eq!(at(&l, "Q"), Some([0, 200, 180]));
        assert_eq!(at(&l, "W"), Some([120, 0, 0]));
        assert_eq!(at(&l, "E"), None); // the passive is skipped, the unlearned one shows nothing
        assert_eq!(at(&l, "R"), Some([0, 200, 180]));
    }

    #[test]
    fn listens_and_accepts_a_post() {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            read_request(&mut s)
        });
        let body = r#"{"provider":{"appid":570}}"#;
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(c, "POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
        let mut reply = String::new();
        c.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 200"));
        assert_eq!(h.join().unwrap().as_deref(), Some(body));
    }

    #[test]
    fn config_file_points_here_with_the_token() {
        let t = config_text(Game::Cs2, "tok", 47664);
        assert!(t.contains("\"uri\" \"http://127.0.0.1:47664/\"") && t.contains("\"token\" \"tok\""));
        assert!(t.contains("player_state") && t.contains("phase_countdowns"));
        assert!(config_text(Game::Dota2, "tok", 47664).contains("abilities"));
    }
}
