//! Resident Evil 4 (2023) game state, from the REFramework script KludgeKit ships
//! (`extras/reframework/autorun/kludgekit_re4r.lua`): it writes
//! `<game>/reframework/data/kludgekit_re4r.json` while the game runs, and this reads it. Nothing
//! is read from the game's memory by KludgeKit. `profiles::re4r` draws it; `crate::re4r` runs it.
//!
//! ```json
//! {"in_game":true,"current_hp":1000,"max_hp":1200,"health_state":"Fine","weapon_id":4000,
//!  "weapon_ammo":7,"weapon_max_ammo":10,"is_reloading":false,"knife_durability_pct":64,
//!  "knife_uses":12,"quick_slots":[true,true,false,true,false,false,false,true],
//!  "in_merchant_or_typewriter":false,"in_cutscene_or_pause":false,"chapter":3,
//!  "chapter_zone":"Village","at":1797180000}
//! ```

use crate::json::Json;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// The script rewrites the file at least once a second while the game runs.
pub const STALE: Duration = Duration::from_secs(3);
pub const FILE_NAME: &str = "kludgekit_re4r.json";
/// The game's folder in a Steam library (two spaces after the 4).
pub const GAME_DIR: &str = "RESIDENT EVIL 4  BIOHAZARD RE4";
/// The script, for Install Lua script.
pub const SCRIPT: &str = include_str!("../../extras/reframework/autorun/kludgekit_re4r.lua");
pub const SCRIPT_NAME: &str = "kludgekit_re4r.lua";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Village,
    Castle,
    Island,
    /// the Mercenaries' fourth stage
    Docks,
    Unknown,
}

impl Zone {
    fn from(s: &str) -> Zone {
        match s.to_ascii_lowercase().as_str() {
            "village" => Zone::Village,
            "castle" => Zone::Castle,
            "island" => Zone::Island,
            "docks" => Zone::Docks,
            _ => Zone::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Leon,
    Ashley,
    Ada,
    /// the Mercenaries' (and the 2005 game's other modes')
    Luis,
    Krauser,
    Hunk,
    Wesker,
    /// Resident Evil Requiem's
    Grace,
    Other,
}

impl Who {
    pub fn from(s: &str) -> Who {
        match s.to_ascii_lowercase().as_str() {
            "" | "leon" => Who::Leon,
            "ashley" => Who::Ashley,
            "ada" => Who::Ada,
            "luis" => Who::Luis,
            "krauser" => Who::Krauser,
            "hunk" => Who::Hunk,
            "wesker" => Who::Wesker,
            "grace" => Who::Grace,
            _ => Who::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Fine,
    Caution,
    Danger,
}

impl Health {
    /// The game's own bands are close to these: caution at half, danger at a quarter.
    pub fn of(hp: i64, max: i64) -> Health {
        if max <= 0 || hp * 4 <= max {
            Health::Danger
        } else if hp * 2 <= max {
            Health::Caution
        } else {
            Health::Fine
        }
    }
    fn from(s: &str) -> Option<Health> {
        match s.to_ascii_lowercase().as_str() {
            "fine" => Some(Health::Fine),
            "caution" => Some(Health::Caution),
            "danger" => Some(Health::Danger),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub in_game: bool,
    pub hp: i64,
    pub max_hp: i64,
    pub health: Health,
    /// rounds loaded, for a gun in hand
    pub ammo: Option<i64>,
    pub max_ammo: Option<i64>,
    pub reloading: bool,
    /// 0–100, once the knife has been used this session
    pub knife: Option<i64>,
    /// every knife slash, parry or stealth kill counts one
    pub knife_uses: Option<i64>,
    pub quick_slots: Option<[bool; 8]>,
    /// the weapon in hand (to tell a reload from a weapon change)
    pub weapon_id: Option<i64>,
    /// Ashley's health while she's with you (the 2005 game)
    pub ashley: Option<(i64, i64)>,
    /// who's playing (Leon when not said)
    pub who: Who,
    pub merchant: bool,
    pub paused: bool,
    pub zone: Zone,
    pub chapter: Option<i64>,
    /// in The Mercenaries
    pub mercenaries: bool,
    /// the Mercenaries' clock, combo and kills, when the script can read them
    pub merc_time: Option<f32>,
    pub merc_combo: Option<i64>,
    pub merc_kills: Option<i64>,
    /// Mayhem Mode: the gauge (0–1), whether it's on, and full gauges stocked
    pub mayhem: Option<f32>,
    pub mayhem_on: bool,
    pub mayhem_stock: Option<i64>,
    /// the script saw a time bonus picked up (just now)
    pub time_bonus: bool,
    /// Resident Evil Requiem (its script says "game": "re9")
    pub requiem: bool,
}

fn int(j: &Json, k: &str) -> Option<i64> {
    j.get(k).and_then(|v| v.int())
}

fn flag(j: &Json, k: &str) -> bool {
    j.get(k).and_then(|v| v.boolean()).unwrap_or(false)
}

impl Snapshot {
    pub fn from_json(j: &Json) -> Option<Snapshot> {
        let hp = int(j, "current_hp");
        let max_hp = int(j, "max_hp").unwrap_or(0);
        let mut s = Snapshot {
            in_game: j.get("in_game").and_then(|v| v.boolean()).unwrap_or(hp.is_some()),
            hp: hp.unwrap_or(0).max(0),
            max_hp,
            health: Health::Fine,
            ammo: int(j, "weapon_ammo"),
            max_ammo: int(j, "weapon_max_ammo"),
            reloading: flag(j, "is_reloading"),
            knife: int(j, "knife_durability_pct").map(|p| p.clamp(0, 100)),
            knife_uses: int(j, "knife_uses"),
            quick_slots: None,
            weapon_id: int(j, "weapon_id"),
            ashley: None,
            who: Who::from(j.get("character").and_then(|v| v.str()).unwrap_or("")),
            merchant: flag(j, "in_merchant_or_typewriter"),
            paused: flag(j, "in_cutscene_or_pause"),
            zone: Zone::from(j.get("chapter_zone").and_then(|v| v.str()).unwrap_or("")),
            chapter: int(j, "chapter"),
            mercenaries: j.get("mode").and_then(|v| v.str()).map(|m| m.eq_ignore_ascii_case("mercenaries")).unwrap_or(false),
            merc_time: j.get("merc_time_left").and_then(|v| match v { Json::Num(n) => Some(*n as f32), _ => None }),
            merc_combo: int(j, "merc_combo"),
            merc_kills: int(j, "merc_kills"),
            mayhem: j.get("merc_mayhem").and_then(|v| match v { Json::Num(n) => Some((*n as f32).clamp(0.0, 1.0)), _ => None }),
            mayhem_on: flag(j, "merc_mayhem_on"),
            mayhem_stock: int(j, "merc_mayhem_stock"),
            time_bonus: flag(j, "merc_time_bonus"),
            requiem: j.get("game").and_then(|v| v.str()) == Some("re9"),
        };
        if s.requiem && j.get("character").and_then(|v| v.str()).is_none() {
            s.who = Who::Other; // Requiem's script couldn't tell who's playing
        }
        s.health = j.get("health_state").and_then(|v| v.str()).and_then(Health::from).unwrap_or(Health::of(s.hp, s.max_hp));
        if let Some(Json::Arr(slots)) = j.get("quick_slots") {
            let mut q = [false; 8];
            for (i, v) in slots.iter().take(8).enumerate() {
                q[i] = v.boolean().unwrap_or(false);
            }
            s.quick_slots = Some(q);
        }
        Some(s)
    }

    pub fn dead(&self) -> bool {
        self.in_game && self.max_hp > 0 && self.hp <= 0
    }

    /// A gun with an empty magazine, or reloading.
    pub fn needs_reload(&self) -> bool {
        self.reloading || self.ammo == Some(0)
    }

    /// A quarter of the magazine or less left (and some).
    pub fn low_ammo(&self) -> bool {
        matches!((self.ammo, self.max_ammo), (Some(a), Some(m)) if m >= 2 && a > 0 && a * 4 <= m.max(4))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Damage,
    Heal,
    ParryOrMelee,
    /// more rounds in the same weapon
    Reloaded,
    /// the Mercenaries' clock jumped up (a time bonus)
    TimeBonus,
    /// the combo reached another ten
    ComboMilestone,
    /// Mayhem Mode switched on
    MayhemOn,
    Death,
}

pub fn events(prev: &Snapshot, cur: &Snapshot) -> Vec<Event> {
    let mut out = Vec::new();
    if !(prev.in_game && cur.in_game) {
        return out;
    }
    if cur.dead() && !prev.dead() {
        out.push(Event::Death);
        return out;
    }
    if cur.max_hp > 0 && prev.max_hp > 0 && !prev.dead() {
        if cur.hp < prev.hp {
            out.push(Event::Damage);
        } else if cur.hp > prev.hp {
            out.push(Event::Heal);
        }
    }
    if matches!((prev.knife_uses, cur.knife_uses), (Some(a), Some(b)) if b > a) {
        out.push(Event::ParryOrMelee);
    }
    if prev.mercenaries && cur.mercenaries {
        if matches!((prev.merc_time, cur.merc_time), (Some(a), Some(b)) if b > a + 4.0) || (cur.time_bonus && !prev.time_bonus) {
            out.push(Event::TimeBonus);
        }
        if matches!((prev.merc_combo, cur.merc_combo), (Some(a), Some(b)) if b >= 10 && b / 10 > a / 10) {
            out.push(Event::ComboMilestone);
        }
        if cur.mayhem_on && !prev.mayhem_on {
            out.push(Event::MayhemOn);
        }
    }
    if prev.weapon_id.is_some() && prev.weapon_id == cur.weapon_id && matches!((prev.ammo, cur.ammo), (Some(a), Some(b)) if b > a) {
        out.push(Event::Reloaded);
    }
    out
}

#[derive(Default)]
pub struct Tracker {
    pub last: Option<(Snapshot, Instant)>,
    pub recent: Vec<(Event, Instant)>,
    pub dead_since: Option<Instant>,
    /// the most time on the Mercenaries' clock this run (the clock bar's full length)
    pub merc_full: f32,
}

impl Tracker {
    pub fn update(&mut self, s: Snapshot, now: Instant) {
        match (s.mercenaries, s.merc_time) {
            (true, Some(t)) => {
                // a new run starts with more time than the last one had left at its end
                let fresh = self.last.as_ref().map(|(p, _)| !p.mercenaries || p.merc_time.map(|pt| t > pt + 60.0).unwrap_or(true)).unwrap_or(true);
                self.merc_full = if fresh { t } else { self.merc_full.max(t) };
            }
            _ => self.merc_full = 0.0,
        }
        if let Some((prev, _)) = &self.last {
            for e in events(prev, &s) {
                self.recent.push((e, now));
            }
        }
        if s.dead() {
            self.dead_since.get_or_insert(now);
        } else {
            self.dead_since = None;
        }
        self.recent.retain(|(_, t)| now.saturating_duration_since(*t) < Duration::from_secs(3));
        self.last = Some((s, now));
    }

    /// The file is still being written (unchanged state).
    pub fn touch(&mut self, now: Instant) {
        if let Some((_, at)) = self.last.as_mut() {
            *at = now;
        }
    }

    pub fn current(&self, now: Instant) -> Option<&Snapshot> {
        self.last.as_ref().filter(|(_, at)| now.saturating_duration_since(*at) < STALE).map(|(s, _)| s)
    }

    pub fn since(&self, e: Event, now: Instant, within: f32) -> Option<f32> {
        self.recent.iter().rev().find(|(x, _)| *x == e)
            .map(|(_, at)| now.saturating_duration_since(*at).as_secs_f32()).filter(|a| *a < within)
    }
}

// ---- the game folder and the file ----

/// A game KludgeKit lights through a REFramework script of its own.
pub struct RefGame {
    pub name: &'static str,
    /// the folder's name in a Steam library (any of these)
    pub dirs: &'static [&'static str],
    pub exe: &'static str,
    /// what the script writes in reframework/data
    pub file_name: &'static str,
    pub script: &'static str,
    pub script_name: &'static str,
}

pub const RE4_REMAKE: RefGame = RefGame {
    name: "Resident Evil 4",
    dirs: &[GAME_DIR],
    exe: "re4.exe",
    file_name: FILE_NAME,
    script: SCRIPT,
    script_name: SCRIPT_NAME,
};

pub const RE9: RefGame = RefGame {
    name: "Resident Evil Requiem",
    dirs: &["RESIDENT EVIL REQUIEM BIOHAZARD REQUIEM", "Resident Evil Requiem"],
    exe: "re9.exe",
    file_name: "kludgekit_re9.json",
    script: include_str!("../../extras/reframework/autorun/kludgekit_re9.lua"),
    script_name: "kludgekit_re9.lua",
};

impl RefGame {
    /// The game folder: the one set in Settings, else the first Steam library that has it.
    pub fn game_dir(&self, chosen: &str) -> Option<PathBuf> {
        let chosen = chosen.trim();
        if !chosen.is_empty() {
            return Some(PathBuf::from(chosen));
        }
        crate::gsi::steam_libraries().into_iter()
            .flat_map(|l| self.dirs.iter().map(move |d| l.join("steamapps/common").join(d)))
            .find(|p| p.is_dir())
    }

    pub fn state_file(&self, game: &Path) -> PathBuf {
        game.join("reframework/data").join(self.file_name)
    }

    /// Copies the script into `<game>/reframework/autorun/`.
    pub fn install_script(&self, game: &Path) -> Result<Install, String> {
        if !game.join(self.exe).exists() && !game.join("reframework").is_dir() {
            return Err(format!("{} doesn't look like the game's folder (no {})", game.display(), self.exe));
        }
        let dir = game.join("reframework/autorun");
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {}", dir.display(), e))?;
        std::fs::create_dir_all(game.join("reframework/data")).map_err(|e| format!("{}: {}", game.display(), e))?;
        let path = dir.join(self.script_name);
        std::fs::write(&path, self.script).map_err(|e| format!("{}: {}", path.display(), e))?;
        Ok(if game.join("dinput8.dll").exists() { Install::Done(path) } else { Install::NeedsReframework(path) })
    }
}

/// The remake's folder (see `RefGame::game_dir`).
pub fn game_dir(chosen: &str) -> Option<PathBuf> {
    RE4_REMAKE.game_dir(chosen)
}

pub fn state_file(game: &Path) -> PathBuf {
    RE4_REMAKE.state_file(game)
}

/// The file's state, if it was written in the last `STALE`.
pub fn read_fresh(path: &Path) -> Option<Snapshot> {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
    if SystemTime::now().duration_since(modified).map(|a| a > STALE).unwrap_or(false) {
        return None;
    }
    Snapshot::from_json(&crate::json::parse(std::fs::read_to_string(path).ok()?.trim())?)
}

/// What Install Lua script found and did.
#[derive(Debug, PartialEq)]
pub enum Install {
    /// written; REFramework's dinput8.dll is there too
    Done(PathBuf),
    /// written, but REFramework isn't installed yet
    NeedsReframework(PathBuf),
}

/// Copies the remake's script into `<game>/reframework/autorun/`.
pub fn install_script(game: &Path) -> Result<Install, String> {
    RE4_REMAKE.install_script(game)
}

/// A state for tests, previews and the Settings test buttons: `EXAMPLE` with fields replaced.
pub const EXAMPLE: &str = r#"{"in_game": true, "current_hp": 1000, "max_hp": 1200, "health_state": "Fine",
 "weapon_id": 4000, "weapon_ammo": 7, "weapon_max_ammo": 10, "is_reloading": false,
 "knife_durability_pct": 64, "knife_uses": 12,
 "quick_slots": [true, true, false, true, false, false, false, true],
 "in_merchant_or_typewriter": false, "in_cutscene_or_pause": false,
 "chapter": 3, "chapter_zone": "Village"}"#;

pub fn sample(changes: &[(&str, Json)]) -> Snapshot {
    let Some(Json::Obj(mut fields)) = crate::json::parse(EXAMPLE) else { unreachable!() };
    for (k, v) in changes {
        match fields.iter_mut().find(|(name, _)| name == k) {
            Some(f) => f.1 = v.clone(),
            None => fields.push((k.to_string(), v.clone())),
        }
    }
    Snapshot::from_json(&Json::Obj(fields)).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::{n, s};

    #[test]
    fn reads_the_scripts_file() {
        let p = Snapshot::from_json(&crate::json::parse(EXAMPLE).unwrap()).unwrap();
        assert_eq!((p.in_game, p.hp, p.max_hp, p.health, p.ammo, p.max_ammo, p.knife, p.zone, p.chapter),
                   (true, 1000, 1200, Health::Fine, Some(7), Some(10), Some(64), Zone::Village, Some(3)));
        assert_eq!(p.quick_slots, Some([true, true, false, true, false, false, false, true]));
        assert_eq!(p.who, Who::Leon);
        assert_eq!(sample(&[("character", s("Ada"))]).who, Who::Ada);
        let m = sample(&[("mode", s("Mercenaries")), ("chapter_zone", s("Docks")), ("character", s("Krauser")),
                         ("merc_time_left", n(95)), ("merc_combo", n(12)), ("merc_kills", n(40))]);
        assert_eq!((m.mercenaries, m.zone, m.who, m.merc_time, m.merc_combo, m.merc_kills),
                   (true, Zone::Docks, Who::Krauser, Some(95.0), Some(12), Some(40)));
        // health from the numbers when the script leaves it out
        let q = Snapshot::from_json(&crate::json::parse(r#"{"current_hp":250,"max_hp":1200}"#).unwrap()).unwrap();
        assert_eq!((q.health, q.ammo, q.knife, q.zone, q.quick_slots), (Health::Danger, None, None, Zone::Unknown, None));
        assert_eq!(Health::of(600, 1200), Health::Caution);
        assert_eq!(Health::of(601, 1200), Health::Fine);
        assert!(sample(&[("weapon_ammo", n(0))]).needs_reload());
        assert!(sample(&[("is_reloading", Json::Bool(true))]).needs_reload());
    }

    #[test]
    fn events_between_states() {
        let a = sample(&[]);
        assert_eq!(events(&a, &sample(&[("current_hp", n(800))])), vec![Event::Damage]);
        assert_eq!(events(&a, &sample(&[("current_hp", n(1200))])), vec![Event::Heal]);
        assert_eq!(events(&a, &sample(&[("knife_uses", n(13))])), vec![Event::ParryOrMelee]);
        assert_eq!(events(&a, &sample(&[("current_hp", n(0))])), vec![Event::Death]);
        assert_eq!(events(&a, &sample(&[("chapter_zone", s("Castle"))])), vec![]);
        assert_eq!(events(&sample(&[("weapon_ammo", n(0))]), &a), vec![Event::Reloaded]);
        assert_eq!(events(&sample(&[("weapon_ammo", n(0))]), &sample(&[("weapon_id", n(4100))])), vec![], "a weapon change");
        assert!(sample(&[("weapon_ammo", n(2))]).low_ammo() && !a.low_ammo());
        let merc = |t: i64, c: i64| sample(&[("mode", s("Mercenaries")), ("merc_time_left", n(t)), ("merc_combo", n(c))]);
        assert_eq!(events(&merc(60, 3), &merc(59, 4)), vec![]);
        assert_eq!(events(&merc(60, 9), &merc(90, 10)), vec![Event::TimeBonus, Event::ComboMilestone]);
        assert_eq!(events(&merc(60, 19), &merc(59, 0)), vec![], "a combo that ends");
        let on = sample(&[("mode", s("Mercenaries")), ("merc_mayhem_on", Json::Bool(true)), ("merc_mayhem", n(1))]);
        assert_eq!((on.mayhem, on.mayhem_on), (Some(1.0), true));
        assert_eq!(events(&merc(60, 3), &on), vec![Event::MayhemOn]);
        let t0 = Instant::now();
        let mut tr = Tracker::default();
        tr.update(merc(180, 0), t0);
        tr.update(merc(170, 0), t0);
        assert_eq!(tr.merc_full, 180.0);
        tr.update(merc(200, 0), t0);
        assert_eq!(tr.merc_full, 200.0, "a bonus past the start fills the bar");
        // menus and loading (no player) make no events
        assert_eq!(events(&sample(&[("in_game", Json::Bool(false))]), &sample(&[("current_hp", n(10))])), vec![]);
        let t0 = Instant::now();
        let mut tr = Tracker::default();
        tr.update(a, t0);
        tr.update(sample(&[("current_hp", n(0))]), t0);
        assert!(tr.dead_since.is_some());
        assert!(tr.current(t0 + STALE).is_none());
    }

    #[test]
    fn installs_the_script_and_reads_fresh_files() {
        let dir = std::env::temp_dir().join(format!("kk-re4r-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(install_script(&dir).is_err(), "not the game's folder");
        std::fs::write(dir.join("re4.exe"), "").unwrap();
        assert!(matches!(install_script(&dir), Ok(Install::NeedsReframework(_))));
        std::fs::write(dir.join("dinput8.dll"), "").unwrap();
        let Ok(Install::Done(path)) = install_script(&dir) else { panic!() };
        assert_eq!(std::fs::read_to_string(path).unwrap(), SCRIPT);
        let file = state_file(&dir);
        assert!(read_fresh(&file).is_none());
        std::fs::write(&file, EXAMPLE).unwrap();
        assert_eq!(read_fresh(&file).unwrap().hp, 1000);
        assert_eq!(game_dir(" /x/y "), Some(PathBuf::from("/x/y")));
        // Requiem: its own exe, script and file
        let req = dir.join("req");
        std::fs::create_dir_all(&req).unwrap();
        assert!(RE9.install_script(&req).is_err(), "no re9.exe");
        std::fs::write(req.join("re9.exe"), "").unwrap();
        let Ok(Install::NeedsReframework(p)) = RE9.install_script(&req) else { panic!() };
        assert!(p.ends_with("reframework/autorun/kludgekit_re9.lua") && std::fs::read_to_string(p).unwrap() == RE9.script);
        std::fs::write(RE9.state_file(&req), r#"{"game":"re9","in_game":true,"current_hp":700,"max_hp":1000,"character":"Grace"}"#).unwrap();
        let r = read_fresh(&RE9.state_file(&req)).unwrap();
        assert_eq!((r.requiem, r.who, r.hp), (true, Who::Grace, 700));
        let unknown = Snapshot::from_json(&crate::json::parse(r#"{"game":"re9","current_hp":7,"max_hp":10}"#).unwrap()).unwrap();
        assert_eq!(unknown.who, Who::Other);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
