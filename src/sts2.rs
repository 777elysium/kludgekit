//! Slay the Spire 2 in the helper: finds a source (`gsi::sts2::poll`: the companion mod's
//! /dev/shm file, STS2MCP's local HTTP API, or the run save while the game runs), follows it ten
//! times a second and draws it with `profiles::sts2`. Read only: KludgeKit never sends the game
//! or a mod an action.

use crate::gsi::sts2::{self, Snapshot, Source, Tracker};
use crate::overlay::Entry;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const SOURCE: &str = "Slay the Spire 2";

/// What a companion mod writes to /dev/shm/sts2_gsi.json, for the Settings guide.
pub const FLAT_EXAMPLE: &str = r#"{"character": "THE_REGENT", "room_type": "Combat", "in_combat": true,
 "current_hp": 61, "max_hp": 75, "block": 5, "energy": 2, "max_energy": 3,
 "stars": 3, "sovereign_blade": 18,
 "osty_hp": 12, "osty_max_hp": 15, "osty_alive": true,
 "orbs": ["Lightning", "Frost"], "orb_slots": 3,
 "hand": [{"type": "Attack", "can_play": true}, {"type": "Curse", "can_play": false}],
 "potions": [true, null, false], "game_over": null}"#;

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

fn game_running() -> bool {
    !crate::procmem::find(sts2::PROGRAM).is_empty() || !crate::procmem::find("SlayTheSpire2.exe").is_empty()
}

pub fn status_path() -> PathBuf {
    crate::store::config_dir().join("sts2_status.json")
}

pub fn read_status() -> Option<(crate::json::Json, u64)> {
    let j = crate::json::parse(&std::fs::read_to_string(status_path()).ok()?)?;
    let at = j.get("at")?.int()? as u64;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    Some((j, now.saturating_sub(at)))
}

fn write_status(s: &Snapshot, from: Source) {
    use crate::json::{self, Json};
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut fields = vec![("at", json::n(now as i64)), ("source", json::s(from.label())), ("in_game", Json::Bool(s.in_game)),
        ("character", json::s(s.character.label())), ("hp", json::n(s.hp)), ("max_hp", json::n(s.max_hp)),
        ("block", json::n(s.block)), ("energy", json::n(s.energy)), ("max_energy", json::n(s.max_energy)),
        ("in_combat", Json::Bool(s.in_combat))];
    if let Some(n) = s.stars {
        fields.push(("stars", json::n(n)));
    }
    if let Some(o) = s.osty {
        fields.push(("osty", json::s(&if o.alive { format!("{}/{}", o.hp, o.max_hp) } else { "down".into() })));
    }
    if !s.orbs.is_empty() || s.orb_slots > 0 {
        fields.push(("orbs", json::s(&format!("{}/{}", s.orbs.len(), s.orb_slots))));
    }
    let _ = std::fs::write(status_path(), json::obj(fields).to_string());
}

/// The helper's watcher: looks for a source every few seconds; while one answers, follows it.
pub fn watch_in_helper() {
    let shm = PathBuf::from(sts2::SHM_PATH);
    let home = home();
    loop {
        std::thread::sleep(Duration::from_secs(3));
        let running = game_running();
        let Some((first, from)) = sts2::poll(&shm, sts2::MCP_PORT, &home, running) else { continue };
        follow(first, from, &shm, &home);
    }
}

fn follow(first: Snapshot, from: Source, shm: &Path, home: &Path) {
    let sender = crate::overlay::Sender::new(SOURCE);
    let mut tr = Tracker::default();
    let start = Instant::now();
    let mut asked = Instant::now();
    let mut running = (Instant::now(), true);
    write_status(&first, from);
    tr.update(first, start);
    let mut sent: Option<(Vec<Entry>, Instant)> = None;
    loop {
        let now = Instant::now();
        if asked.elapsed() >= Duration::from_millis(100) {
            asked = now;
            if running.0.elapsed() > Duration::from_secs(2) {
                running = (now, game_running());
            }
            if let Some((s, from)) = sts2::poll(shm, sts2::MCP_PORT, home, running.1) {
                write_status(&s, from);
                tr.update(s, now);
            }
        }
        // nothing answered for a while (the game closed): let go of the keyboard
        if tr.current(now).is_none() {
            sender.send(&[]);
            return;
        }
        let layer = crate::profiles::sts2::render(&tr, now, start.elapsed().as_secs_f32());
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
