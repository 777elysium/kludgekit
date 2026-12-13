//! Slay the Spire 2, through the STS2MCP mod (github.com/Gennadiyev/STS2MCP): the mod serves the
//! game's state on 127.0.0.1:15526. The helper asks for it (`GET /api/v1/singleplayer`, read
//! only: KludgeKit never sends the mod an action) and draws it with the Slay the Spire profile
//! (`profiles::sts`), so the same layers and Watcher stances light up.

use crate::gsi::sts::{Snapshot, Tracker};
use crate::overlay::Entry;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

pub const PORT: u16 = 15526;
pub const SOURCE: &str = "Slay the Spire 2";

/// Ask the mod for the state. None when nothing answers (the game isn't running or the mod is off).
pub fn fetch(port: u16) -> Option<crate::json::Json> {
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let mut c = TcpStream::connect_timeout(&addr, Duration::from_millis(200)).ok()?;
    c.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    c.set_write_timeout(Some(Duration::from_secs(1))).ok()?;
    write!(c, "GET /api/v1/singleplayer HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", port).ok()?;
    let mut raw = Vec::new();
    c.take(4 << 20).read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n")?;
    if !head.starts_with("HTTP/1.") || !head.split_whitespace().nth(1).map(|c| c == "200").unwrap_or(false) {
        return None; // 409: a multiplayer run, which KludgeKit doesn't follow
    }
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { unchunk(body)? } else { body.to_string() };
    crate::json::parse(body.trim())
}

fn unchunk(mut body: &str) -> Option<String> {
    let mut out = String::new();
    loop {
        let (size, rest) = body.split_once("\r\n")?;
        let n = usize::from_str_radix(size.split(';').next()?.trim(), 16).ok()?;
        if n == 0 {
            return Some(out);
        }
        out.push_str(rest.get(..n)?);
        body = rest.get(n..)?.trim_start_matches("\r\n");
    }
}

pub fn status_path() -> std::path::PathBuf {
    crate::store::config_dir().join("sts2_status.json")
}

pub fn read_status() -> Option<(crate::json::Json, u64)> {
    let j = crate::json::parse(&std::fs::read_to_string(status_path()).ok()?)?;
    let at = j.get("at")?.int()? as u64;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    Some((j, now.saturating_sub(at)))
}

fn write_status(s: &Snapshot, tr: &Tracker) {
    use crate::json::{self, Json};
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let j = json::obj(vec![("at", json::n(now as i64)), ("in_game", Json::Bool(s.in_game)),
        ("character", json::s(s.character.label())), ("hp", json::n(s.hp)), ("max_hp", json::n(s.max_hp)),
        ("block", json::n(s.block)), ("energy", json::n(s.energy)), ("stance", json::s(&format!("{:?}", tr.stance))),
        ("in_combat", Json::Bool(s.in_combat))]);
    let _ = std::fs::write(status_path(), j.to_string());
}

/// The helper's watcher: looks for the mod every few seconds; while it answers, asks ten times a
/// second and draws the state.
pub fn watch_in_helper() {
    loop {
        std::thread::sleep(Duration::from_secs(3));
        let Some(first) = fetch(PORT).as_ref().and_then(Snapshot::from_sts2) else { continue };
        follow(first);
    }
}

fn follow(first: Snapshot) {
    let sender = crate::overlay::Sender::new(SOURCE);
    let mut tr = Tracker::default();
    let start = Instant::now();
    let mut heard = Instant::now();
    let mut asked = Instant::now();
    tr.update(first, heard);
    let mut sent: Option<(Vec<Entry>, Instant)> = None;
    loop {
        let now = Instant::now();
        if asked.elapsed() >= Duration::from_millis(100) {
            asked = now;
            if let Some(s) = fetch(PORT).as_ref().and_then(Snapshot::from_sts2) {
                heard = now;
                let copy = s.clone();
                tr.update(s, now);
                write_status(&copy, &tr);
            }
        }
        // the game closed (or the mod stopped answering): let go of the keyboard
        if heard.elapsed() > Duration::from_secs(5) {
            sender.send(&[]);
            return;
        }
        let layer = if tr.last.as_ref().map(|(s, _)| s.in_game).unwrap_or(false) {
            crate::profiles::sts::render(&tr, now, start.elapsed().as_secs_f32())
        } else {
            Vec::new() // the main menu: the normal lighting
        };
        let changed = sent.as_ref().map(|(l, _)| l != &layer).unwrap_or(true);
        let stale = sent.as_ref().map(|(_, t)| t.elapsed() > Duration::from_millis(500)).unwrap_or(true);
        let showing = sent.as_ref().map(|(l, _)| !l.is_empty()).unwrap_or(false);
        if (changed || stale) && (!layer.is_empty() || showing) {
            sender.send(&layer);
            sent = Some((layer, now));
        }
        std::thread::sleep(Duration::from_millis(16));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gsi::sts::{CardType, Character, Room, Stance};

    pub const EXAMPLE: &str = r#"{"state_type":"monster","battle":{"round":2,"turn":"player","is_play_phase":true,"enemies":[]},
      "run":{"act":1,"floor":3,"ascension":0},
      "player":{"character":"The Regent","hp":61,"max_hp":75,"block":5,"gold":99,"energy":2,"max_energy":3,"stars":2,
        "hand":[{"index":0,"id":"STRIKE_R","name":"Strike","type":"Attack","cost":"1","can_play":true},
                {"index":1,"id":"DAZED","name":"Dazed","type":"Status","cost":"0","can_play":false}],
        "status":[{"id":"STRENGTH","name":"Strength","amount":3}],
        "potions":[{"id":"SWIFT_POTION","slot":1,"can_use_in_combat":true}],"max_potion_slots":3}}"#;

    #[test]
    fn reads_sts2mcp_states() {
        let s = Snapshot::from_sts2(&crate::json::parse(EXAMPLE).unwrap()).unwrap();
        assert_eq!((s.in_game, s.character, s.room, s.in_combat, s.hp, s.max_hp, s.block, s.energy, s.turn),
                   (true, Character::Regent, Room::Monster, true, 61, 75, 5, 2, 2));
        assert_eq!(s.hand.iter().map(|c| (c.kind, c.can_play, c.id.as_str())).collect::<Vec<_>>(),
                   vec![(CardType::Attack, true, "striker"), (CardType::Status, false, "dazed")]);
        assert_eq!(s.potions, vec![None, Some(true), None]);
        assert_eq!(s.stance, None);
        let menu = Snapshot::from_sts2(&crate::json::parse(r#"{"state_type":"menu"}"#).unwrap()).unwrap();
        assert!(!menu.in_game);
        let map = Snapshot::from_sts2(&crate::json::parse(r#"{"state_type":"map","player":{"character":"The Necrobinder","hp":40,"max_hp":66}}"#).unwrap()).unwrap();
        assert!(map.in_game && !map.in_combat && map.character == Character::Necrobinder);
        let over = Snapshot::from_sts2(&crate::json::parse(r#"{"state_type":"game_over","player":{"character":"The Silent","hp":0,"max_hp":70}}"#).unwrap()).unwrap();
        assert_eq!(over.game_over, Some(false));
        let calm = Snapshot::from_sts2(&crate::json::parse(r#"{"state_type":"monster","player":{"character":"The Watcher","hp":1,"max_hp":1,"energy":1,"status":[{"id":"CALM_STANCE","amount":0}]}}"#).unwrap()).unwrap();
        assert_eq!(calm.stance, Some(Stance::Calm));
    }

    #[test]
    fn asks_a_local_server_and_reads_its_answer() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for chunked in [false, true] {
                let (mut c, _) = l.accept().unwrap();
                let mut buf = [0u8; 1024];
                let n = c.read(&mut buf).unwrap();
                assert!(String::from_utf8_lossy(&buf[..n]).starts_with("GET /api/v1/singleplayer "));
                let body = EXAMPLE;
                if chunked {
                    let (a, b) = body.split_at(40);
                    write!(c, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{}\r\n{:x}\r\n{}\r\n0\r\n\r\n", a.len(), a, b.len(), b).unwrap();
                } else {
                    write!(c, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
                }
            }
        });
        for _ in 0..2 {
            let j = fetch(port).expect("an answer");
            assert_eq!(Snapshot::from_sts2(&j).unwrap().character, Character::Regent);
        }
    }
}
