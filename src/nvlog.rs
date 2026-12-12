//! NVForever (the open-source Fallout: New Vegas engine) without changing the game: it logs
//! the HUD's numbers to its own log file (`<home>/logs/nvforever-<time>-<pid>.log`), and the
//! helper follows that file while the game runs. Nothing is read from the game's memory.
//!
//! Lines used (NVForever's own log, INFO level, on by default):
//! - `hud: bars health 30 of 37 (152 of 190)` and `hud: bars action points 25 of 37 (61 of 85)`,
//!   written when a bar's pips change (37 pips, so about every 3%);
//! - `vats mode: on (…)` / `vats mode: off (…)`;
//! - `pipboy: up, …` / `pipboy: down`;
//! - `player controls: all held, the player is dead`;
//! - `radiation: … rads 212.4` (when the radiation around you changes).
//!
//! The lighting is NVForever's from `push` (the same keys as its State out messages).

use crate::push::{flash_for, render_nvforever, NvState, AMBER};
use crate::spire::Flash;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const PROGRAM: &str = "nvforever";

/// NVForever's home: `NVFOREVER_HOME`, else the folder named in
/// `~/.local/share/nvforever/home-location.txt`, else `~/.local/share/nvforever`.
pub fn home() -> Option<PathBuf> {
    if let Some(h) = std::env::var_os("NVFOREVER_HOME").filter(|h| !h.is_empty()) {
        return Some(PathBuf::from(h));
    }
    let data = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()).map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    let default = data.join("nvforever");
    let chosen = std::fs::read_to_string(default.join("home-location.txt")).ok().and_then(|t| {
        t.trim_start_matches('\u{feff}').lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).map(PathBuf::from)
    });
    Some(chosen.unwrap_or(default))
}

/// The HUD colour from `[Settings]` in NVForever.ini (`hud-red=1.00` …), amber if unset.
pub fn hud_colour(ini: &str) -> [u8; 3] {
    let mut c = AMBER;
    let mut in_settings = false;
    for line in ini.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_settings = l.eq_ignore_ascii_case("[Settings]");
            continue;
        }
        if !in_settings {
            continue;
        }
        let Some((k, v)) = l.split_once('=') else { continue };
        let i = match k.trim() {
            "hud-red" => 0,
            "hud-green" => 1,
            "hud-blue" => 2,
            _ => continue,
        };
        if let Ok(f) = v.trim().parse::<f32>() {
            c[i] = (f.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    c
}

/// "(152 of 190)" at the end of a line.
fn of(line: &str) -> Option<(f32, f32)> {
    let inner = line.rsplit_once('(')?.1.trim_end().strip_suffix(')')?;
    let (a, b) = inner.split_once(" of ")?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// "[255, 182, 66]" after `key`.
fn rgb_after(line: &str, key: &str) -> Option<[u8; 3]> {
    let rest = &line[line.find(key)? + key.len()..];
    let inner = rest.trim_start().strip_prefix('[')?.split(']').next()?;
    let v: Vec<u8> = inner.split(',').filter_map(|p| p.trim().parse().ok()).collect();
    (v.len() == 3).then(|| [v[0], v[1], v[2]])
}

/// Applies one log line; true if it changed something.
pub fn apply(s: &mut NvState, line: &str) -> bool {
    if line.contains("interface colours: HUD ") {
        // logged whenever the HUD or Pip-Boy colour setting changes
        if let Some(c) = rgb_after(line, "interface colours: HUD ") {
            s.hud_color = c;
            return true;
        }
    } else if let Some(i) = line.find("hud: bars health ") {
        if let Some((hp, max)) = of(&line[i..]) {
            s.hp = hp;
            s.max_hp = max;
            if hp > 0.0 {
                s.dead = false;
            } else if max > 0.0 {
                s.dead = true;
            }
            return true;
        }
    } else if let Some(i) = line.find("hud: bars action points ") {
        if let Some((ap, max)) = of(&line[i..]) {
            s.ap = ap;
            s.max_ap = max;
            return true;
        }
    } else if line.contains("vats mode: on (") {
        s.in_vats = true;
        return true;
    } else if line.contains("vats mode: off (") {
        s.in_vats = false;
        return true;
    } else if line.contains("pipboy: up") || line.contains("pipboy: raised") {
        s.pipboy_open = true;
        return true;
    } else if line.trim_end().ends_with("pipboy: down") {
        s.pipboy_open = false;
        return true;
    } else if line.contains("player controls: all held, the player is dead") {
        s.dead = true;
        return true;
    } else if line.contains("radiation: ") {
        if let Some(r) = line.rsplit_once(", rads ").or_else(|| line.rsplit_once(" rads ")).and_then(|(_, r)| r.trim().parse::<f32>().ok()) {
            s.rads = r.max(0.0);
            return true;
        }
    }
    false
}

/// The game's log for a running engine process.
fn log_for(logs: &Path, pid: i32) -> Option<PathBuf> {
    let tail = format!("-{}.log", pid);
    std::fs::read_dir(logs).ok()?.flatten().map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("nvforever-") && n.ends_with(&tail)))
        .max()
}

fn status(msg: &str) {
    eprintln!("kludgekit nvforever: {}", msg);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crate::store::config_dir().join("nvforever.log")) {
        let _ = writeln!(f, "{}", msg);
    }
}

/// Runs in the helper: waits for the engine (`nvforever`, not its launcher), then follows its log.
pub fn watch_in_helper() {
    let mut said = None;
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let Some((pid, _)) = crate::procmem::find(PROGRAM).into_iter().next() else { continue };
        let Some(home) = home() else { continue };
        let Some(log) = log_for(&home.join("logs"), pid) else {
            if said != Some(pid) {
                status(&format!("NVForever is running (pid {}), but its log isn't in {}", pid, home.join("logs").display()));
                said = Some(pid);
            }
            continue;
        };
        said = None;
        status(&format!("following {}", log.display()));
        follow(&log, pid, &home);
        status("the game closed");
    }
}

fn follow(path: &Path, pid: i32, home: &Path) {
    let Ok(mut f) = std::fs::File::open(path) else { return };
    let colour = std::fs::read_to_string(home.join("NVForever.ini")).map(|t| hud_colour(&t)).unwrap_or(AMBER);
    // NVForever only logs a bar when it changes, so both start full until it does
    let mut s = NvState { hp: 1.0, max_hp: 1.0, ap: 1.0, max_ap: 1.0, rads: 0.0, max_rads: 1000.0, in_vats: false,
                          pipboy_open: false, dead: false, hud_color: colour };
    let sender = crate::overlay::Sender::new("NVForever");
    let start = Instant::now();
    let mut pos = 0u64;
    let mut partial = String::new();
    let mut flash: Option<Flash> = None;
    let mut seen = false;
    let mut last_alive = Instant::now();
    loop {
        let now = Instant::now();
        let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if len > pos && f.seek(SeekFrom::Start(pos)).is_ok() {
            let mut buf = Vec::new();
            if Read::by_ref(&mut f).take(len - pos).read_to_end(&mut buf).is_ok() {
                // the lines already there build the state without flashing
                let catching_up = pos == 0;
                pos += buf.len() as u64;
                partial.push_str(&String::from_utf8_lossy(&buf));
                while let Some(i) = partial.find('\n') {
                    let line: String = partial.drain(..=i).collect();
                    let before = s.clone();
                    if apply(&mut s, &line) {
                        seen = true;
                        if !catching_up {
                            if let Some(c) = flash_for(&before, &s) {
                                flash = Some(Flash(c, now));
                            }
                        }
                    }
                }
            }
        }
        if now.saturating_duration_since(last_alive) > Duration::from_secs(2) {
            last_alive = now;
            if !Path::new(&format!("/proc/{}", pid)).exists() {
                break;
            }
        }
        // a game that sends its own state (NVF_STATE_OUT) wins
        if seen && !crate::push::receiving() {
            sender.send(&render_nvforever(&s, start.elapsed().as_secs_f32(), flash, now));
        }
        std::thread::sleep(Duration::from_millis(33));
    }
    if seen {
        sender.send(&[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> NvState {
        NvState { hp: 0.0, max_hp: 0.0, ap: 0.0, max_ap: 0.0, rads: 0.0, max_rads: 1000.0, in_vats: false, pipboy_open: false, dead: false, hud_color: AMBER }
    }

    #[test]
    fn reads_nvforevers_log_lines() {
        let mut s = fresh();
        let t = "2026-12-12T17:00:00.123456Z  INFO nvf_play::hud: ";
        assert!(apply(&mut s, &format!("{t}hud: bars health 30 of 37 (152 of 190)\n")));
        assert!(apply(&mut s, &format!("{t}hud: bars action points 25 of 37 (61 of 85)\n")));
        assert_eq!((s.hp, s.max_hp, s.ap, s.max_ap), (152.0, 190.0, 61.0, 85.0));
        assert!(apply(&mut s, "2026  INFO nvf_play::vats_mode: vats mode: on (WeapNV9mmPistol, 17 AP a shot, 13 rounds loaded, 61 AP; at most 3 marks)"));
        assert!(s.in_vats);
        assert!(apply(&mut s, "2026  INFO nvf_play::vats_mode: vats mode: off (3 shots fired, 51 AP spent; all fired)"));
        assert!(!s.in_vats);
        assert!(apply(&mut s, "2026  INFO nvf_play::pipboy: pipboy: up, page STATS tab STATUS"));
        assert!(s.pipboy_open);
        assert!(apply(&mut s, "2026  INFO nvf_play::pipboy: pipboy: down\n"));
        assert!(!s.pipboy_open);
        assert!(apply(&mut s, "2026  INFO nvf_play::radiation: radiation: level 4.0 rads/s (a marker), taking 3.20/s (Rad Resistance 20 %), rads 212.4"));
        assert_eq!(s.rads, 212.4);
        assert!(apply(&mut s, "2026  INFO nvf_play::radiation: radiation: out of radiation, rads 230.0"));
        assert_eq!(s.rads, 230.0);
        assert!(apply(&mut s, "2026  INFO nvf_play::hud: hud: bars health 0 of 37 (0 of 190)"));
        assert!(s.dead);
        assert!(apply(&mut s, "2026  INFO nvf_play::hud: hud: bars health 37 of 37 (190 of 190)"));
        assert!(!s.dead);
        assert!(!apply(&mut s, "2026  INFO nvf_play::radiation: radiation: water Goodsprings takes 5 health (1 hit(s) in all)"));
        assert!(!apply(&mut s, "2026  INFO something else entirely"));
    }

    #[test]
    fn colour_changes_from_the_log() {
        let mut s = fresh();
        assert!(apply(&mut s, "2026  INFO nvf_play::ui_colour: interface colours: HUD [26, 255, 128], Pip-Boy [255, 182, 66]"));
        assert_eq!(s.hud_color, [26, 255, 128]);
    }

    #[test]
    fn hud_colour_from_the_ini() {
        assert_eq!(hud_colour(""), AMBER);
        assert_eq!(hud_colour("[Settings]\nhud-colour=Custom\nhud-red=0.10\nhud-green=1.00\nhud-blue=0.50\n"), [26, 255, 128]);
        assert_eq!(hud_colour("[Other]\nhud-red=0.0\n"), AMBER);
    }

    #[test]
    fn finds_the_log_of_the_running_engine() {
        let dir = std::env::temp_dir().join(format!("kk-nvlog-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["nvforever-20261212-170000-41.log", "nvforever-20261212-180000-42.log", "settings.ini"] {
            std::fs::write(dir.join(n), "").unwrap();
        }
        assert_eq!(log_for(&dir, 42).unwrap().file_name().unwrap(), "nvforever-20261212-180000-42.log");
        assert!(log_for(&dir, 7).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
