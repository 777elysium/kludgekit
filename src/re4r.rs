//! Resident Evil 4 (2023) in the helper: finds the game folder (Settings, else the Steam
//! libraries), follows `reframework/data/kludgekit_re4r.json` while the KludgeKit script keeps it
//! fresh, and draws it with `profiles::re4r`. Only reads a file the game's script writes.

use crate::gsi::re4r::{self, Tracker};
use crate::overlay::Entry;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

pub const SOURCE: &str = "Resident Evil 4 Remake";

fn status(msg: &str) {
    eprintln!("kludgekit re4r: {}", msg);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crate::store::config_dir().join("re4r.log")) {
        let _ = writeln!(f, "{}", msg);
    }
}

fn chosen_dir() -> String {
    crate::store::Store::load().settings.re4r_dir
}

pub fn status_path() -> PathBuf {
    crate::store::config_dir().join("re4r_status.json")
}

pub fn read_status() -> Option<(crate::json::Json, u64)> {
    let j = crate::json::parse(&std::fs::read_to_string(status_path()).ok()?)?;
    let at = j.get("at")?.int()? as u64;
    let now = SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    Some((j, now.saturating_sub(at)))
}

fn write_status(s: &re4r::Snapshot) {
    use crate::json::{self, Json};
    let now = SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut f = vec![("at", json::n(now as i64)), ("in_game", Json::Bool(s.in_game)), ("hp", json::n(s.hp)),
        ("max_hp", json::n(s.max_hp)), ("health", json::s(&format!("{:?}", s.health))),
        ("zone", json::s(&format!("{:?}", s.zone))), ("who", json::s(&format!("{:?}", s.who))), ("merchant", Json::Bool(s.merchant)), ("paused", Json::Bool(s.paused))];
    if let Some(a) = s.ammo {
        f.push(("ammo", json::s(&match s.max_ammo { Some(m) => format!("{}/{}", a, m), None => a.to_string() })));
    }
    if let Some(k) = s.knife {
        f.push(("knife", json::n(k)));
    }
    if let Some(c) = s.chapter {
        f.push(("chapter", json::n(c)));
    }
    if s.mercenaries {
        f.push(("mercenaries", Json::Bool(true)));
        if let Some(t) = s.merc_time {
            f.push(("merc_time", json::n(t.round() as i64)));
        }
        if let Some(c) = s.merc_combo {
            f.push(("merc_combo", json::n(c)));
        }
        if let Some(k) = s.merc_kills {
            f.push(("merc_kills", json::n(k)));
        }
        if let Some(m) = s.mayhem {
            f.push(("mayhem", json::n((m * 100.0).round() as i64)));
        }
        if s.mayhem_on {
            f.push(("mayhem_on", Json::Bool(true)));
        }
    }
    let _ = std::fs::write(status_path(), json::obj(f).to_string());
}

/// The helper's watcher.
pub fn watch_in_helper() {
    let mut said: Option<PathBuf> = None;
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let Some(game) = re4r::game_dir(&chosen_dir()) else { continue };
        let file = re4r::state_file(&game);
        if re4r::read_fresh(&file).is_none() {
            continue;
        }
        if said.as_ref() != Some(&file) {
            status(&format!("following {}", file.display()));
            said = Some(file.clone());
        }
        follow(&file);
        status("the game stopped writing (closed?)");
    }
}

fn follow(file: &std::path::Path) {
    let sender = crate::overlay::Sender::new(SOURCE);
    let mut tr = Tracker::default();
    let start = Instant::now();
    let mut seen: Option<SystemTime> = None;
    let mut sent: Option<(Vec<Entry>, Instant)> = None;
    loop {
        let now = Instant::now();
        let modified = std::fs::metadata(file).and_then(|m| m.modified()).ok();
        if modified.is_some() && modified != seen {
            seen = modified;
            if let Some(s) = re4r::read_fresh(file) {
                write_status(&s);
                tr.update(s, now);
            }
        }
        if tr.current(now).is_none() {
            sender.send(&[]);
            return;
        }
        let layer = crate::profiles::re4r::render(&tr, now, start.elapsed().as_secs_f32());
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
