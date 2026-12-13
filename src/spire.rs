//! Slay the Spire on the keys, through the CommunicationMod mod (with ModTheSpire and BaseMod).
//!
//! CommunicationMod starts an outside program and sends it the game state as one JSON object
//! per line on stdin; the program says "ready" on stdout first. `kludgekit spire` is that
//! program: it turns the state into key colours and sends them to the helper's game-data layer
//! (overlay.rs). `kludgekit spire setup` writes CommunicationMod's config to start it.
//!
//! On the keys (RK61):
//!
//! - 1–0: the cards in your hand (the game's own card hotkeys): attacks red, skills green,
//!   powers blue, status and curses grey/purple; cards you can't play now are dim.
//! - Tab–\ row: HP, a bar from the left (green, yellow, red and pulsing when low).
//! - A–' row: energy, one warm-white key per point. Caps and Enter turn steel blue while you have block.
//! - Z–/ row: incoming damage this turn. Pulsing red if it's more than your block, steady blue
//!   if your block covers it.
//! - Bottom row: orange in an elite fight, pulsing purple against a boss.
//! - Esc, -, = and Backspace: the character's colour (Ironclad red, Silent green, Defect blue,
//!   Watcher purple), which also tints unlit slots.
//! - The whole board flashes red when you lose HP and green when you heal; at the end of a run
//!   it glows gold for a win or pulses red for a loss.
//!
//! Nothing here sends commands to the game except "state" (asking for the state again) when it
//! hasn't heard anything for a while, so it never plays for you.

use crate::profiles::mix;
use crate::overlay::Entry;
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const SOURCE: &str = "Slay the Spire";

#[derive(Clone, Copy, Debug)]
pub struct Flash(pub [u8; 3], pub Instant);

const FLASH: Duration = Duration::from_millis(450);

/// A whole-board flash over a layer, fading out over FLASH.
pub fn add_flash(out: &mut Vec<Entry>, flash: Option<Flash>, now: Instant) {
    if let Some(Flash(c, at)) = flash {
        let age = now.saturating_duration_since(at).as_secs_f32() / FLASH.as_secs_f32();
        if age < 1.0 {
            let a = 0.8 * (1.0 - age);
            for k in crate::protocol::layout() {
                let under = out.iter().rev().find(|(l, _, _)| *l == k.led).copied();
                let (base, ba) = under.map(|(_, c, a)| (c, a)).unwrap_or((c, 0.0));
                // blend the flash over whatever this key shows
                out.push((k.led, mix(base, c, a / (ba.max(a)).max(0.01)), ba.max(a)));
            }
        }
    }
}

/// Where CommunicationMod reads its settings (and the Steam Flatpak's copy, if that's used).
pub fn config_paths() -> Vec<std::path::PathBuf> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    let xdg = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| home.join(".config"));
    let mut v = vec![xdg.join("ModTheSpire/CommunicationMod/config.properties")];
    let flatpak = home.join(".var/app/com.valvesoftware.Steam/config");
    if flatpak.is_dir() {
        v.push(flatpak.join("ModTheSpire/CommunicationMod/config.properties"));
    }
    v
}

/// Make CommunicationMod start `kludgekit spire` with the game, keeping its other settings.
pub fn setup() -> Result<Vec<String>, String> {
    let exe = std::env::var_os("APPIMAGE").map(std::path::PathBuf::from)
        .or_else(|| std::env::current_exe().ok()).ok_or("can't find the KludgeKit program")?;
    let exe = exe.to_string_lossy().to_string();
    // CommunicationMod splits its command at spaces, so it runs a small launcher at a fixed path
    // instead of the program itself (which may live in "kludgekit (2)" or similar).
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).ok_or("HOME isn't set")?;
    let launcher = home.join(".local/share/kludgekit/spire-launcher");
    write_launcher(&launcher, &exe)?;
    let launcher = launcher.to_string_lossy().to_string();
    if launcher.contains(' ') {
        return Err(format!("your home folder's path has a space in it ({}), which CommunicationMod can't run.", launcher));
    }
    setup_into(&config_paths(), &launcher)
}

/// A shell script that runs `kludgekit spire`: this program if it's still there, otherwise
/// `kludgekit` from PATH (an install with install.sh).
fn write_launcher(path: &std::path::Path, exe: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {}", dir.display(), e))?;
    }
    let quoted = format!("'{}'", exe.replace('\'', "'\\''"));
    let script = format!("#!/bin/sh\n# Started by CommunicationMod (Slay the Spire). Written by `kludgekit spire setup`.\n\
                          if [ -x {q} ]; then exec {q} spire; fi\nexec kludgekit spire\n", q = quoted);
    std::fs::write(path, script).map_err(|e| format!("{}: {}", path.display(), e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).map_err(|e| format!("{}: {}", path.display(), e))?;
    }
    Ok(())
}

fn setup_into(paths: &[std::path::PathBuf], exe: &str) -> Result<Vec<String>, String> {
    let mut done = Vec::new();
    for path in paths {
        let old = std::fs::read_to_string(path).unwrap_or_default();
        let mut lines: Vec<String> = old.lines()
            .filter(|l| !l.trim_start().starts_with("command=") && !l.trim_start().starts_with("runAtGameStart="))
            .map(String::from).collect();
        lines.push(format!("command={}", exe.replace('\\', "\\\\").replace(':', "\\:")));
        lines.push("runAtGameStart=true".into());
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {}", dir.display(), e))?;
        }
        std::fs::write(path, lines.join("\n") + "\n").map_err(|e| format!("{}: {}", path.display(), e))?;
        done.push(path.display().to_string());
    }
    Ok(done)
}

fn log(msg: &str) {
    eprintln!("kludgekit spire: {}", msg);
    let path = crate::store::config_dir().join("spire.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{}", msg);
    }
}

/// Run as CommunicationMod's outside program: until the game closes stdin.
pub fn run() -> i32 {
    use crate::gsi::sts::{Snapshot, Tracker};
    // stdout is CommunicationMod's command channel: "ready" first, then only "state" requests
    let mut out = std::io::stdout();
    if writeln!(out, "ready").and_then(|_| out.flush()).is_err() {
        return 1;
    }
    let _ = std::fs::write(crate::store::config_dir().join("spire.log"), "");
    log("started by CommunicationMod; waiting for the game state");
    // the provider (gsi::sts) follows the states; the profile (profiles::sts) draws them
    let tracker: Arc<Mutex<(Tracker, Instant, bool)>> = Arc::new(Mutex::new((Tracker::default(), Instant::now(), false)));
    {
        let tracker = tracker.clone();
        std::thread::spawn(move || {
            let stdin = std::io::stdin();
            let mut first = true;
            for line in stdin.lock().lines() {
                let Ok(line) = line else { break };
                match crate::json::parse(line.trim()).as_ref().and_then(Snapshot::from_json) {
                    Some(s) => {
                        if first {
                            log("receiving the game state");
                            first = false;
                        }
                        if let Ok(mut t) = tracker.lock() {
                            let now = Instant::now();
                            let copy = s.clone();
                            t.0.update(s, now);
                            t.1 = now;
                            write_status(&copy, t.0.stance);
                        }
                    }
                    None if !line.trim().is_empty() => log(&format!("ignored a message: {}", line.chars().take(120).collect::<String>())),
                    None => {}
                }
            }
            if let Ok(mut t) = tracker.lock() {
                t.2 = true; // the game closed
            }
        });
    }
    let sender = crate::overlay::Sender::new(SOURCE);
    let start = Instant::now();
    let mut sent: Option<(Vec<Entry>, Instant)> = None;
    let mut asked = Instant::now();
    loop {
        let now = Instant::now();
        let (layer, at, closed) = match tracker.lock() {
            Ok(t) => (crate::profiles::sts::render(&t.0, now, start.elapsed().as_secs_f32()), t.1, t.2),
            Err(_) => (Vec::new(), now, true),
        };
        if closed {
            sender.send(&[]);
            log("the game closed");
            return 0;
        }
        let changed = sent.as_ref().map(|(l, _)| l != &layer).unwrap_or(true);
        let stale = sent.as_ref().map(|(_, t)| t.elapsed() > Duration::from_millis(500)).unwrap_or(true);
        let showing = sent.as_ref().map(|(l, _)| !l.is_empty()).unwrap_or(false);
        if (changed || stale) && (!layer.is_empty() || showing) {
            sender.send(&layer);
            sent = Some((layer, now));
        }
        // heard nothing for a while: ask for the state (never any other command)
        if now.saturating_duration_since(at) > Duration::from_secs(3) && asked.elapsed() > Duration::from_secs(3) {
            let _ = writeln!(out, "state").and_then(|_| out.flush());
            asked = now;
        }
        std::thread::sleep(Duration::from_millis(16));
    }
}

/// What a CommunicationMod state looks like (the parts KludgeKit uses), for the Settings guide.
pub const EXAMPLE_STATE: &str = r#"{"in_game": true, "game_state": {
  "class": "WATCHER", "room_type": "MonsterRoomElite", "room_phase": "COMBAT",
  "current_hp": 61, "max_hp": 72, "screen_type": "NONE",
  "potions": [{"id": "Fire Potion", "can_use": true}, {"id": "Potion Slot"}],
  "combat_state": {
    "player": {"current_hp": 61, "max_hp": 72, "block": 8, "energy": 2,
               "orbs": [], "stance": "Wrath"},
    "hand": [{"type": "ATTACK", "is_playable": true}, {"type": "CURSE", "is_playable": false}]}}}"#;

pub fn status_path() -> std::path::PathBuf {
    crate::store::config_dir().join("sts_status.json")
}

fn write_status(s: &crate::gsi::sts::Snapshot, stance: crate::gsi::sts::Stance) {
    use crate::json::{self, Json};
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let stance = format!("{:?}", stance);
    let j = json::obj(vec![("at", json::n(now as i64)), ("in_game", Json::Bool(s.in_game)),
        ("character", json::s(s.character.label())), ("hp", json::n(s.hp)), ("max_hp", json::n(s.max_hp)),
        ("block", json::n(s.block)), ("energy", json::n(s.energy)), ("stance", json::s(&stance)),
        ("in_combat", Json::Bool(s.in_combat))]);
    let _ = std::fs::write(status_path(), j.to_string());
}

/// The status file and how many seconds old it is.
pub fn read_status() -> Option<(crate::json::Json, u64)> {
    let j = crate::json::parse(&std::fs::read_to_string(status_path()).ok()?)?;
    let at = j.get("at")?.int()? as u64;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    Some((j, now.saturating_sub(at)))
}

#[cfg(test)]
pub mod tests {
    #[test]
    fn the_guide_example_is_a_state_kludgekit_reads() {
        let j = crate::json::parse(EXAMPLE_STATE).unwrap();
        let st = crate::gsi::sts::Snapshot::from_json(&j).unwrap();
        assert_eq!((st.hp, st.block, st.energy, st.hand.len()), (61, 8, 2, 2));
        assert_eq!(st.stance, Some(crate::gsi::sts::Stance::Wrath));
    }

    use super::*;

    /// A combat state shaped like CommunicationMod's (trimmed).
    pub const COMBAT: &str = r#"{"available_commands":["play","end","state"],"ready_for_command":true,"in_game":true,
      "game_state":{"screen_type":"NONE","room_phase":"COMBAT","room_type":"MonsterRoomElite","current_hp":40,"max_hp":80,
        "floor":6,"act":1,"gold":120,"class":"IRONCLAD",
        "combat_state":{"turn":2,
          "player":{"current_hp":40,"max_hp":80,"block":5,"energy":2,"powers":[]},
          "hand":[{"name":"Strike","type":"ATTACK","cost":1,"is_playable":true},
                  {"name":"Defend","type":"SKILL","cost":1,"is_playable":true},
                  {"name":"Inflame","type":"POWER","cost":3,"is_playable":false},
                  {"name":"Wound","type":"STATUS","cost":-2,"is_playable":false}],
          "monsters":[{"name":"Gremlin Nob","intent":"ATTACK","move_adjusted_damage":14,"move_hits":1,"is_gone":false,"half_dead":false},
                      {"name":"Cultist","intent":"ATTACK_BUFF","move_adjusted_damage":3,"move_hits":2,"is_gone":false,"half_dead":false},
                      {"name":"Gone","intent":"ATTACK","move_adjusted_damage":99,"move_hits":1,"is_gone":true,"half_dead":false},
                      {"name":"Buffer","intent":"BUFF","move_adjusted_damage":-1,"move_hits":0,"is_gone":false,"half_dead":false}],
          "draw_pile":[],"discard_pile":[]}}}"#;






    #[test]
    fn setup_writes_the_config_and_keeps_other_settings() {
        let dir = std::env::temp_dir().join(format!("kk-spire-{}", std::process::id()));
        let cfg = dir.join("ModTheSpire/CommunicationMod/config.properties");
        std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        std::fs::write(&cfg, "#comment\ncommand=python3 bot.py\nverbose=true\n").unwrap();
        let paths = setup_into(&[cfg.clone()], "/home/me/.local/share/kludgekit/spire-launcher").unwrap();
        assert!(paths[0].ends_with("config.properties"));
        let text = std::fs::read_to_string(&cfg).unwrap();
        assert!(text.contains("#comment") && text.contains("verbose=true") && !text.contains("bot.py"), "{}", text);
        assert!(text.lines().any(|l| l == "command=/home/me/.local/share/kludgekit/spire-launcher"), "{}", text);
        // the launcher runs a program whose path has spaces (and quotes) in it
        let launcher = dir.join("spire-launcher");
        let prog_dir = dir.join("kludgekit (2)/it's here");
        std::fs::create_dir_all(&prog_dir).unwrap();
        let prog = prog_dir.join("kludgekit");
        std::fs::write(&prog, "#!/bin/sh\necho \"ran with $1\"\n").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        write_launcher(&launcher, &prog.to_string_lossy()).unwrap();
        let out = std::process::Command::new(&launcher).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ran with spire");
        assert!(text.contains("runAtGameStart=true"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
