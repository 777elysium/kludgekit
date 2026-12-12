//! Path of Exile 2: events from the game's own log file (logs/Client.txt), for lighting.
//!
//! PoE2 is an online game with anti-cheat, so KludgeKit never touches its process: no memory
//! reads (procmem refuses anything that isn't an allowlisted offline game anyway), no injection,
//! no input sent to it. This only reads a plain text file the game writes for everyone (trade
//! tools read the same file), and the keys' own reactive styles (flasks, spotlights) come from
//! your keyboard's key presses, as for any profile.
//!
//! Events: you level up (gold flash), you die (red pulse), you enter an area (a soft flash: blue
//! in towns and hideouts).

use crate::overlay::Entry;
use crate::spire::{add_flash, Flash};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const SOURCE: &str = "Path of Exile 2";

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Entered { area: String, town: bool },
    Level { name: String, level: u32 },
    Slain(String),
}

/// One Client.txt line, e.g. `2025/06/28 21:17:36 631383515 cff945b9 [INFO Client 35268] : You have
/// entered Defiled Cathedral.`
pub fn parse_line(line: &str) -> Option<Event> {
    let (_, msg) = line.split_once("] : ")?;
    let msg = msg.trim();
    if let Some(area) = msg.strip_prefix("You have entered ") {
        let area = area.trim_end_matches('.').to_string();
        let l = area.to_lowercase();
        let town = ["hideout", "encampment", "caravan", "refuge", "town", "ziggurat"].iter().any(|t| l.contains(t));
        return Some(Event::Entered { area, town });
    }
    if let Some(name) = msg.strip_suffix(" has been slain.") {
        if !name.contains(' ') {
            return Some(Event::Slain(name.to_string()));
        }
    }
    // "Name (Class) is now level 12"
    if let Some((who, lvl)) = msg.split_once(" is now level ") {
        let level = lvl.trim().trim_end_matches('.').parse().ok()?;
        let name = who.split(" (").next()?.trim().to_string();
        if !name.is_empty() && !name.contains(' ') {
            return Some(Event::Level { name, level });
        }
    }
    None
}

/// Where Steam keeps Path of Exile 2's log: every Steam library (native and Flatpak Steam).
pub fn find_log() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var("HOME").ok()?);
    let steams = [
        home.join(".local/share/Steam"),
        home.join(".steam/steam"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ];
    let mut libraries: Vec<PathBuf> = Vec::new();
    for s in &steams {
        libraries.push(s.clone());
        if let Ok(vdf) = std::fs::read_to_string(s.join("steamapps/libraryfolders.vdf")) {
            for line in vdf.lines() {
                let t = line.trim();
                if let Some(rest) = t.strip_prefix("\"path\"") {
                    let p = rest.trim().trim_matches('"').replace("\\\\", "\\");
                    libraries.push(PathBuf::from(p));
                }
            }
        }
    }
    libraries.into_iter()
        .map(|l| l.join("steamapps/common/Path of Exile 2/logs/Client.txt"))
        .find(|p| p.is_file())
}

pub fn log_path(setting: &str) -> Option<PathBuf> {
    let s = setting.trim();
    if !s.is_empty() {
        let p = PathBuf::from(s);
        return Some(if p.is_dir() { p.join("Client.txt") } else { p });
    }
    find_log()
}

fn status(msg: &str) {
    eprintln!("kludgekit poe2: {}", msg);
    let path = crate::store::config_dir().join("poe2.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{}", msg);
    }
}

/// What the keys show for an event, and for how long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Show {
    Flash([u8; 3]),
    Died,
}

pub fn show_for(e: &Event, me: Option<&str>) -> Option<(Show, Duration)> {
    match e {
        Event::Entered { town: true, .. } => Some((Show::Flash([40, 120, 255]), Duration::from_millis(700))),
        Event::Entered { .. } => Some((Show::Flash([200, 200, 200]), Duration::from_millis(450))),
        Event::Level { name, .. } if me.map(|m| m == name).unwrap_or(true) => Some((Show::Flash([255, 190, 0]), Duration::from_millis(1500))),
        Event::Slain(name) if me.map(|m| m == name).unwrap_or(true) => Some((Show::Died, Duration::from_secs(3))),
        _ => None,
    }
}

pub fn render(show: Show, at: Instant, now: Instant) -> Vec<Entry> {
    let age = now.saturating_duration_since(at).as_secs_f32();
    let mut out = Vec::new();
    match show {
        Show::Flash(c) => add_flash(&mut out, Some(Flash(c, at)), now),
        Show::Died => {
            let a = (0.3 + 0.5 * (0.5 + 0.5 * (age * 5.0).sin())) * (1.0 - age / 3.0).max(0.0);
            for k in crate::protocol::layout() {
                out.push((k.led, [200, 0, 0], a));
            }
        }
    }
    out
}

/// Runs in the helper: follows the log while it exists. Lines already in it are skipped.
pub fn watch_in_helper() {
    let mut said_missing = false;
    loop {
        let setting = crate::store::Store::load().settings.poe_log;
        let Some(path) = log_path(&setting).filter(|p| p.is_file()) else {
            if !said_missing && !setting.trim().is_empty() {
                status(&format!("couldn't find {}", setting.trim()));
                said_missing = true;
            }
            std::thread::sleep(Duration::from_secs(10));
            continue;
        };
        said_missing = false;
        follow(&path);
        std::thread::sleep(Duration::from_secs(5));
    }
}

fn follow(path: &Path) {
    let Ok(mut f) = std::fs::File::open(path) else { return };
    let mut pos = f.seek(SeekFrom::End(0)).unwrap_or(0);
    status(&format!("following {}", path.display()));
    let sender = crate::overlay::Sender::new(SOURCE);
    let mut me: Option<String> = None;
    let mut showing: Option<(Show, Instant, Duration)> = None;
    let mut partial = String::new();
    let mut last_check = Instant::now();
    loop {
        let now = Instant::now();
        // new text?
        let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if len < pos {
            pos = 0; // the game started a new file
        }
        if len > pos && f.seek(SeekFrom::Start(pos)).is_ok() {
            let mut buf = Vec::new();
            if Read::by_ref(&mut f).take(len - pos).read_to_end(&mut buf).is_ok() {
                pos += buf.len() as u64;
                partial.push_str(&String::from_utf8_lossy(&buf));
                while let Some(i) = partial.find('\n') {
                    let line: String = partial.drain(..=i).collect();
                    let Some(e) = parse_line(&line) else { continue };
                    if let Event::Level { name, .. } = &e {
                        me.get_or_insert_with(|| name.clone()); // your own level-ups come first
                    }
                    if let Some((show, len)) = show_for(&e, me.as_deref()) {
                        showing = Some((show, now, len));
                    }
                }
            }
        }
        if let Some((show, at, len)) = showing {
            if now.saturating_duration_since(at) < len {
                sender.send(&render(show, at, now));
            } else {
                sender.send(&[]);
                showing = None;
            }
        }
        if now.saturating_duration_since(last_check) > Duration::from_secs(10) {
            last_check = now;
            if !path.is_file() {
                status("the log file went away");
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(if showing.is_some() { 33 } else { 250 }));
    }
}

/// Reactive keys for PoE2: flasks on 1–5 (they drain over their duration), Shift, Ctrl and
/// Alt spotlight while held, skills on Q–T heat up with use.
pub fn reactive_preset() -> Vec<crate::reactive::KeyReactive> {
    use crate::reactive::{KeyReactive, Style};
    let flask = |id: &str, c: [u8; 3]| KeyReactive { id: id.into(), color: Some(c), style: Some(Style::Flask), duration_ms: Some(4000), ..Default::default() };
    let spot = |id: &str| KeyReactive { id: id.into(), color: Some([255, 255, 255]), style: Some(Style::Spotlight), ..Default::default() };
    let heat = |id: &str| KeyReactive { id: id.into(), style: Some(Style::Heatmap), ..Default::default() };
    vec![
        flask("1", [230, 0, 30]),  // life
        flask("2", [30, 80, 255]), // mana
        flask("3", [255, 160, 0]),
        flask("4", [0, 200, 120]),
        flask("5", [180, 60, 255]),
        spot("LShift"), spot("LCtrl"), spot("LAlt"),
        heat("Q"), heat("W"), heat("E"), heat("R"), heat("T"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_client_txt_lines() {
        let entered = "2025/06/28 21:17:36 631383515 cff945b9 [INFO Client 35268] : You have entered Defiled Cathedral.";
        assert_eq!(parse_line(entered), Some(Event::Entered { area: "Defiled Cathedral".into(), town: false }));
        let hideout = "2025/11/11 17:31:33 10806906 cff945bb [INFO Client 23728] : You have entered Cartographer's Hideout.";
        assert!(matches!(parse_line(hideout), Some(Event::Entered { town: true, .. })));
        let slain = "2025/11/15 20:24:16 35688156 cff945bb [INFO Client 23072] : ZbyszkoZBoltanca has been slain.";
        assert_eq!(parse_line(slain), Some(Event::Slain("ZbyszkoZBoltanca".into())));
        let level = "2025/11/15 20:24:16 35688156 cff945bb [INFO Client 23072] : Elly (Mercenary) is now level 12";
        assert_eq!(parse_line(level), Some(Event::Level { name: "Elly".into(), level: 12 }));
        assert_eq!(parse_line("2025/11/15 20:24:19 35691343 88a9052f [DEBUG Client 23072] Got Instance Details from login server"), None);
        assert_eq!(parse_line("... [INFO Client 1] : @From Someone: hi, has been slain."), None);
    }

    #[test]
    fn deaths_of_others_are_ignored_once_we_know_who_you_are() {
        assert!(show_for(&Event::Slain("Other".into()), Some("Elly")).is_none());
        assert_eq!(show_for(&Event::Slain("Elly".into()), Some("Elly")).unwrap().0, Show::Died);
        assert_eq!(show_for(&Event::Slain("Elly".into()), None).unwrap().0, Show::Died);
        let now = Instant::now();
        assert_eq!(render(Show::Died, now, now).len(), crate::protocol::layout().len());
        assert!(!render(Show::Flash([1, 2, 3]), now, now).is_empty());
    }

    #[test]
    fn the_preset_uses_flasks_and_spotlights() {
        let p = reactive_preset();
        assert_eq!(p.iter().filter(|k| k.style == Some(crate::reactive::Style::Flask)).count(), 5);
        for k in &p {
            assert!(crate::protocol::key_by_id(&k.id).is_some(), "{}", k.id);
        }
    }
}
