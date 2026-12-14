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
//! - `radiation: … rads 212.4` (when the radiation around you changes);
//! - `hud: ammo count 7/24` (empty: no gun in hand), `combat: reloading round by round …`,
//!   `combat: closing`, `combat: reloaded 5, magazine 8`: the magazine, for R;
//! - `hud: sneak [HIDDEN]` (`[CAUTION]`, `[DANGER]`, `[DETECTED]`) and `hud: sneak off`;
//! - `compass: 4 actors (2 hostile), …` and `hud: enemy health …` / `hud: enemy health off`:
//!   whether there's anything to target, for V;
//! - `xp: level up sound; …` (a level earned), `xp meter: +25 XP (… in all): level 7, …` and
//!   `xp: level up taken: level 8 …` (the level, for the readout);
//! - `combat: <name> <id> killed, +10 XP` (no `by …`: the player's kill);
//! - `combat: critical effect …` (a critical with an effect; plain criticals aren't logged);
//! - `load: restored <save>: …` and `new game: …`: you're in the world. The
//!   bars are only logged when they change, so without these the keys waited for the first
//!   change (a sprint, or spending AP) before lighting.
//!
//! The states go to `crate::nvforever`, which draws them with `profiles::nvforever` (packets
//! from the game or a mod win over the log).

use crate::gsi::nvforever::{Hidden, HudColor, Snapshot, AMBER};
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
pub fn apply(s: &mut Snapshot, line: &str) -> bool {
    if line.contains("load: restored ") || line.contains(" new game: ") {
        // a save loaded or a new game began: the bars stand where they were (full until the log
        // says otherwise; a save's damaged bars are logged as soon as the HUD draws them)
        return true;
    }
    if let Some(i) = line.find("hud: ammo count") {
        // "7/24": loaded and carried; nothing after it: no gun in hand
        let rest = line[i + "hud: ammo count".len()..].trim();
        match rest.split_once('/').and_then(|(l, _)| l.trim().parse::<i64>().ok()) {
            Some(loaded) => {
                s.clip = Some(loaded);
                s.melee = false;
                // the magazine's size: the most seen in it (a reload's "magazine N" says it exactly)
                s.max_clip = Some(s.max_clip.map_or(loaded, |m| m.max(loaded)));
                if loaded > 0 && s.reloading && s.max_clip.map(|m| loaded >= m).unwrap_or(false) {
                    s.reloading = false;
                }
            }
            None => {
                s.clip = None;
                s.max_clip = None;
                s.melee = true;
                s.reloading = false;
            }
        }
        return true;
    }
    if line.contains("hud: ammo label ") {
        // another weapon (or ammo): its magazine size is learnt again, from what it holds now
        // (the HUD logs the new count just before the new label)
        s.max_clip = s.clip.filter(|_| !s.melee);
        return true;
    }
    if line.contains("combat: reloading") {
        s.reloading = true;
        return true;
    }
    if line.contains("combat: closing") {
        s.reloading = false; // a round-by-round reload ends (full, or the trigger was pulled)
        return true;
    }
    if let Some(i) = line.find("combat: reloaded ") {
        s.reloading = false;
        if let Some(m) = line[i..].rsplit_once("magazine ").and_then(|(_, m)| m.trim().parse::<i64>().ok()) {
            s.clip = Some(m);
            s.max_clip = Some(m);
        }
        return true;
    }
    if let Some(i) = line.find("hud: sneak ") {
        let word = line[i + "hud: sneak ".len()..].trim();
        s.sneaking = !word.starts_with("off");
        s.hidden = if word.starts_with("[HIDDEN]") {
            Some(Hidden::Hidden)
        } else if word.starts_with("[CAUTION]") {
            Some(Hidden::Caution)
        } else if word.starts_with("[DANGER]") || word.starts_with("[DETECTED]") {
            Some(Hidden::Danger)
        } else {
            None
        };
        return true;
    }
    if let Some(i) = line.find("compass: ") {
        // "compass: 4 actors (2 hostile), …"
        if let Some(h) = line[i..].split_once(" actors (").and_then(|(_, r)| r.split_once(" hostile")).and_then(|(h, _)| h.trim().parse::<i64>().ok()) {
            s.hostiles = Some(h);
            return true;
        }
        return false;
    }
    if line.contains("hud: enemy health") {
        s.enemy_in_sight = !line.trim_end().ends_with("hud: enemy health off");
        return true;
    }
    if line.contains("xp: level up sound") {
        s.level_ups = Some(s.level_ups.unwrap_or(0) + 1);
        return true;
    }
    if let Some(i) = line.find("xp: level up taken: level ").map(|i| i + "xp: level up taken: level ".len())
        .or_else(|| line.find("xp meter: +").and_then(|i| line[i..].find(": level ").map(|j| i + j + ": level ".len())))
    {
        let n: String = line[i..].chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(level) = n.parse::<i64>() {
            s.level = Some(s.level.map_or(level, |l| l.max(level)));
            return true;
        }
    }
    // the message's "combat: " (after the module's "nvf_play::combat: ")
    if let Some(i) = line.find(" combat: ").map(|i| i + 1) {
        let rest = &line[i..];
        let rest = rest.trim_end();
        // the player's kill: "combat: Gecko 0x0010ABCD killed, +10 XP" (others' end "killed by …")
        if (rest.contains(" killed, +") || rest.ends_with(" killed")) && !rest.contains(" killed by ") && !rest.contains("the player died") {
            s.kills = Some(s.kills.unwrap_or(0) + 1);
            return true;
        }
        if rest.starts_with("combat: critical effect ") {
            s.crits = Some(s.crits.unwrap_or(0) + 1);
            return true;
        }
    }
    if line.contains("interface colours: HUD ") {
        // logged whenever the HUD or Pip-Boy colour setting changes
        if let Some(c) = rgb_after(line, "interface colours: HUD ") {
            s.hud = HudColor::Custom(c);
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
    // nothing to target until the compass says otherwise
    let mut s = Snapshot {
        hud: HudColor::Custom(colour),
        hostiles: Some(0),
        level_ups: Some(0),
        kills: Some(0),
        crits: Some(0),
        ..Snapshot::default()
    };
    let mut pos = 0u64;
    let mut partial = String::new();
    let mut seen = false;
    let mut last_alive = Instant::now();
    loop {
        let now = Instant::now();
        let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if len > pos && f.seek(SeekFrom::Start(pos)).is_ok() {
            let mut buf = Vec::new();
            if Read::by_ref(&mut f).take(len - pos).read_to_end(&mut buf).is_ok() {
                pos += buf.len() as u64;
                partial.push_str(&String::from_utf8_lossy(&buf));
                // all the lines read so far make one state (the backlog doesn't flash)
                while let Some(i) = partial.find('\n') {
                    let line: String = partial.drain(..=i).collect();
                    seen |= apply(&mut s, &line);
                }
            }
        }
        if now.saturating_duration_since(last_alive) > Duration::from_secs(2) {
            last_alive = now;
            if !Path::new(&format!("/proc/{}", pid)).exists() {
                break;
            }
        }
        if seen {
            crate::nvforever::from_log(Some(s.clone()));
        }
        std::thread::sleep(Duration::from_millis(33));
    }
    crate::nvforever::from_log(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> Snapshot {
        Snapshot { hp: 0.0, max_hp: 0.0, ap: 0.0, max_ap: 0.0, ..Snapshot::default() }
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
        // in the world: a save loaded, or a new game
        let mut w = fresh();
        assert!(apply(&mut w, "2026-12-13T16:00:00Z  INFO nvf_play::script: load: restored /home/u/.local/share/nvforever/saves/Save 3.fos: 812 changed references, 140 quests, 2211 script instances"));
        assert!(apply(&mut w, "2026-12-13T16:00:00Z  INFO nvf_play::script: new game: 3 placed actors start dead (Base Health 0)"));
        // read with the settings, maybe at the main menu: not a sign of being in the world
        assert!(!apply(&mut w, "2026-12-13T16:00:00Z  INFO nvf_play::game_start: game start: ChargenQuest=1 Intro=(none) (the ini)"));
        assert!(!apply(&mut w, "2026  INFO nvforever::handoff: load: handing over to a new run with --menu"));
        // the magazine
        let mut g = fresh();
        assert!(apply(&mut g, "2026  INFO nvf_play::hud: hud: ammo count 8/24"));
        assert!(apply(&mut g, "2026  INFO nvf_play::hud: hud: ammo count 2/24"));
        assert_eq!((g.clip, g.max_clip, g.melee, g.needs_reload(), g.low_ammo()), (Some(2), Some(8), false, false, true));
        assert!(apply(&mut g, "2026  INFO nvf_play::hud: hud: ammo count 12/40"));
        assert!(apply(&mut g, "2026  INFO nvf_play::hud: hud: ammo label 10mm"));
        assert_eq!(g.max_clip, Some(12), "another weapon: learnt again from what it holds");
        assert!(apply(&mut g, "2026  INFO nvf_play::hud: hud: ammo count 0/24"));
        assert!(g.needs_reload());
        assert!(apply(&mut g, "2026  INFO nvf_play::combat: combat: reloaded 8, magazine 8"));
        assert_eq!((g.clip, g.max_clip, g.needs_reload()), (Some(8), Some(8), false));
        assert!(apply(&mut g, "2026  INFO nvf_play::combat: combat: reloading round by round (opens 0.40 s, 0.50 s a round, closes 0.30 s)"));
        assert!(g.needs_reload());
        assert!(apply(&mut g, "2026  INFO nvf_play::hud: hud: ammo count 8/16"));
        assert!(!g.needs_reload(), "a full magazine ends the reload");
        assert!(apply(&mut g, "2026  INFO nvf_play::hud: hud: ammo count "));
        assert!(g.melee && !g.needs_reload(), "a melee weapon: no R");
        // stealth
        assert!(apply(&mut g, "2026  INFO nvf_play::hud: hud: sneak [CAUTION]"));
        assert_eq!((g.sneaking, g.hidden), (true, Some(Hidden::Caution)));
        assert!(apply(&mut g, "2026  INFO nvf_play::hud: hud: sneak [DETECTED] (Cazador)"));
        assert_eq!(g.hidden, Some(Hidden::Danger));
        assert!(apply(&mut g, "2026  INFO nvf_play::hud: hud: sneak off"));
        assert!(!g.sneaking);
        // something to target
        let mut v = Snapshot { hostiles: Some(0), ..fresh() };
        v.ap = 80.0;
        v.max_ap = 85.0;
        assert!(!v.vats_ready(), "full AP but nothing to target");
        assert!(apply(&mut v, "2026  INFO nvf_play::compass: compass: 5 actors (2 hostile), 3 map markers (1 found) on the compass, Perception 6, 0 sneaking left off; 2 actors in range"));
        assert!(v.vats_ready());
        assert!(apply(&mut v, "2026  INFO nvf_play::compass: compass: 3 actors (0 hostile), 3 map markers (1 found) on the compass, Perception 6, 0 sneaking left off; 1 actors in range"));
        assert!(!v.vats_ready());
        assert!(apply(&mut v, "2026  INFO nvf_play::hud_target: hud: enemy health Gecko 0x0010ABCD 80 %"));
        assert!(v.vats_ready(), "an enemy under the crosshair");
        assert!(apply(&mut v, "2026  INFO nvf_play::hud_target: hud: enemy health off"));
        assert!(!v.vats_ready());
        assert!(!apply(&mut v, "2026  INFO nvf_play::compass: compass: 2 quest target(s) placed, 1 on the compass, 1 held at an end"));
        // level-ups and kills, as the events see them
        use crate::gsi::nvforever::{events, Event};
        let mut a = Snapshot { level_ups: Some(0), kills: Some(0), crits: Some(0), ..fresh() };
        a.hp = 100.0;
        a.max_hp = 100.0;
        let mut b = a.clone();
        assert!(apply(&mut b, "2026  INFO nvf_play::xp_meter: xp meter: +25 XP (1450 in all): level 6, 98 % to 7"));
        assert_eq!(b.level, Some(6));
        assert_eq!(events(&a, &b), vec![], "the level read, not raised");
        let mut c = b.clone();
        assert!(apply(&mut c, "2026  INFO nvf_play::xp_meter: xp meter: +50 XP (1500 in all): level 6, 0 % to 7, next level earned"));
        assert!(apply(&mut c, "2026  INFO nvf_play::xp_meter: xp: level up sound; the menu follows after 1.0 s of play once nothing holds it"));
        assert_eq!(events(&b, &c), vec![Event::LevelUp]);
        let mut d = c.clone();
        assert!(apply(&mut d, "2026  INFO nvf_play::xp_meter: xp: level up taken: level 7 (cap 50)"));
        assert_eq!((d.level, events(&c, &d)), (Some(7), vec![]), "taking it doesn't play it again");
        let mut e = d.clone();
        assert!(apply(&mut e, "2026  INFO nvf_play::combat: combat: Gecko 0x0010ABCD killed, +10 XP"));
        assert_eq!(events(&d, &e), vec![Event::CritOrKill]);
        let mut f = e.clone();
        assert!(!apply(&mut f, "2026  INFO nvf_play::combat: combat: Gecko 0x0010ABCE killed by 0x0010FFFF, +10 XP"));
        apply(&mut f, "2026  INFO nvf_play::combat: combat: the player died, killed by 0x0010ABCD");
        assert_eq!(f.kills, Some(1), "others' kills and the player's death aren't the player's kills");
        assert!(apply(&mut f, "2026  INFO nvf_play::combat: combat: critical effect CritBurn (0x0001) on Gecko 0x0010ABCF: 1 effect(s)"));
        assert_eq!(events(&e, &f), vec![Event::CritOrKill]);
    }

    #[test]
    fn colour_changes_from_the_log() {
        let mut s = fresh();
        assert!(apply(&mut s, "2026  INFO nvf_play::ui_colour: interface colours: HUD [26, 255, 128], Pip-Boy [255, 182, 66]"));
        assert_eq!(s.hud, HudColor::Custom([26, 255, 128]));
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
