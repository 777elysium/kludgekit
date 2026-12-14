//! Deus Ex (2000) game state: the provider. `profiles::deus_ex` draws it; `crate::deus_ex`
//! runs the sources in the helper.
//!
//! Sources, best first:
//! - The KludgeKitGSI UnrealScript package (`extras/deus_ex/`): a JSON line ten times a second as
//!   a UDP datagram to 127.0.0.1:41976, or a file at `/dev/shm/deusex_gsi.json` (used while it
//!   keeps changing) from anything else that writes one.
//! - The game's log (`DeusEx.log`, or Port Ex Machina's `DXE-Log-LastRun.txt`): KludgeKitGSI's `KKGSI:` lines when it can't open its socket; without the
//!   package, the log's map loads say a game is running (the board shows the UNATCO base).
//!
//! A packet:
//!
//! ```json
//! {"game":"deusex","health_head":100,"health_torso":100,"health_legs":100,"bio_energy":80,
//!  "max_bio_energy":100,"alert_state":"Unaware","cloaked":false,"in_datavault_or_convo":false,
//!  "poisoned_or_gassed":false,"weapon_ammo":6,"is_melee":false,"is_reloading":false,
//!  "belt_slots":["Weapon","Tool","Medkit","Grenade","Empty",...],"active_augs_count":1,
//!  "skill_levels":12,"dead":false}
//! ```

use crate::json::Json;
use std::time::{Duration, Instant};

/// Packets stop for this long (the game closed or a level is loading): the keyboard goes back.
pub const STALE: Duration = Duration::from_secs(2);
pub const UDP_PORT: u16 = 41976;
pub const SHM_PATH: &str = "/dev/shm/deusex_gsi.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alert {
    Unaware,
    Searching,
    Hostile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Empty,
    Weapon,
    Tool,
    Medkit,
    Grenade,
}

impl Slot {
    fn from(s: &str) -> Slot {
        match s.to_ascii_lowercase().as_str() {
            "weapon" => Slot::Weapon,
            "tool" => Slot::Tool,
            "medkit" => Slot::Medkit,
            "grenade" => Slot::Grenade,
            _ => Slot::Empty,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// 0–100 each (the legs: the weaker one)
    pub head: i64,
    pub torso: i64,
    pub legs: i64,
    pub bio: i64,
    pub bio_max: i64,
    pub alert: Alert,
    pub cloaked: bool,
    /// a conversation, or the data vault or another menu
    pub menu: bool,
    pub poisoned: bool,
    /// rounds left in the clip (None: a melee weapon or nothing in hand)
    pub ammo: Option<i64>,
    pub reloading: bool,
    pub belt: [Slot; 10],
    pub augs: u8,
    /// all skill levels added up (None: not sent)
    pub skills: Option<i64>,
    pub dead: bool,
    /// only known from the log: no packets, so nothing but the base
    pub log_only: bool,
}

impl Default for Snapshot {
    fn default() -> Snapshot {
        Snapshot {
            head: 100,
            torso: 100,
            legs: 100,
            bio: 100,
            bio_max: 100,
            alert: Alert::Unaware,
            cloaked: false,
            menu: false,
            poisoned: false,
            ammo: None,
            reloading: false,
            belt: [Slot::Empty; 10],
            augs: 0,
            skills: None,
            dead: false,
            log_only: false,
        }
    }
}

fn int(j: &Json, k: &str) -> Option<i64> {
    match j.get(k)? {
        Json::Num(n) if n.is_finite() => Some(n.round() as i64),
        _ => None,
    }
}

fn flag(j: &Json, k: &str) -> bool {
    j.get(k).and_then(|v| v.boolean()).unwrap_or(false)
}

impl Snapshot {
    /// A packet; None for something that isn't one (another game's, or no health).
    pub fn from_json(j: &Json) -> Option<Snapshot> {
        if let Some(g) = j.get("game").and_then(|g| g.str()) {
            if g != "deusex" {
                return None;
            }
        }
        let mut s = Snapshot::default();
        s.head = int(j, "health_head")?.clamp(0, 100);
        s.torso = int(j, "health_torso").unwrap_or(100).clamp(0, 100);
        s.legs = int(j, "health_legs").unwrap_or(100).clamp(0, 100);
        s.bio_max = int(j, "max_bio_energy").unwrap_or(100).max(1);
        s.bio = int(j, "bio_energy").unwrap_or(s.bio_max).clamp(0, s.bio_max);
        s.alert = match j.get("alert_state").and_then(|v| v.str()).unwrap_or("").to_ascii_lowercase().as_str() {
            "hostile" => Alert::Hostile,
            "searching" => Alert::Searching,
            _ => Alert::Unaware,
        };
        s.cloaked = flag(j, "cloaked");
        s.menu = flag(j, "in_datavault_or_convo");
        s.poisoned = flag(j, "poisoned_or_gassed");
        let melee = flag(j, "is_melee");
        s.ammo = int(j, "weapon_ammo").filter(|a| *a >= 0 && !melee);
        s.reloading = flag(j, "is_reloading") && !melee;
        if let Some(Json::Arr(slots)) = j.get("belt_slots") {
            for (i, v) in slots.iter().take(10).enumerate() {
                s.belt[i] = Slot::from(v.str().unwrap_or(""));
            }
        }
        s.augs = int(j, "active_augs_count").unwrap_or(0).clamp(0, 255) as u8;
        s.skills = int(j, "skill_levels");
        s.dead = flag(j, "dead") || s.head <= 0 || s.torso <= 0;
        Some(s)
    }

    /// Head or torso under a quarter (Deus Ex's deadly parts).
    pub fn critical(&self) -> bool {
        !self.dead && (self.head < 25 || self.torso < 25)
    }

    pub fn needs_reload(&self) -> bool {
        self.reloading || self.ammo == Some(0)
    }

    pub fn low_energy(&self) -> bool {
        self.bio < 15
    }

    fn health_total(&self) -> i64 {
        self.head + self.torso + self.legs
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Damage,
    Heal,
    BioRecharge,
    SkillUpgrade,
    Death,
}

pub fn events(prev: &Snapshot, cur: &Snapshot) -> Vec<Event> {
    let mut out = Vec::new();
    if cur.log_only || prev.log_only {
        return out;
    }
    if cur.dead && !prev.dead {
        out.push(Event::Death);
        return out;
    }
    if cur.dead {
        return out;
    }
    if cur.health_total() < prev.health_total() {
        out.push(Event::Damage);
    } else if cur.health_total() > prev.health_total() && !prev.dead {
        out.push(Event::Heal);
    }
    // a bioelectric cell or a repair bot (augmentations only ever drain it otherwise)
    if cur.bio >= prev.bio + 3 {
        out.push(Event::BioRecharge);
    }
    if matches!((prev.skills, cur.skills), (Some(a), Some(b)) if b > a) {
        out.push(Event::SkillUpgrade);
    }
    out
}

#[derive(Default)]
pub struct Tracker {
    pub last: Option<(Snapshot, Instant)>,
    pub recent: Vec<(Event, Instant)>,
    pub dead_since: Option<Instant>,
}

impl Tracker {
    pub fn update(&mut self, s: Snapshot, now: Instant) {
        if let Some((prev, _)) = &self.last {
            for e in events(prev, &s) {
                self.recent.push((e, now));
            }
        }
        if s.dead {
            self.dead_since.get_or_insert(now);
        } else {
            self.dead_since = None;
        }
        self.recent.retain(|(_, t)| now.saturating_duration_since(*t) < Duration::from_secs(4));
        self.last = Some((s, now));
    }

    /// The state still stands (a source that only reports changes says so).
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

/// A log line's packet ("…KKGSI:{…}").
pub fn from_log_line(line: &str) -> Option<Snapshot> {
    let i = line.find("KKGSI:{")?;
    Snapshot::from_json(&crate::json::parse(line[i + "KKGSI:".len()..].trim())?)
}

/// A map load in the log, without the package: the game is running. Both the original and
/// DXEngine log "Bringing Level <map>.MyLevel up for play".
pub fn is_map_load(line: &str) -> bool {
    line.contains("Bringing Level ") || line.contains("LoadMap: ") || line.contains("Browse: ")
}

/// What a packet looks like, for the Settings guide and samples.
pub const EXAMPLE: &str = r#"{"game": "deusex", "map": "01_NYC_UNATCOIsland",
 "health_head": 100, "health_torso": 100, "health_legs": 100,
 "bio_energy": 80, "max_bio_energy": 100, "alert_state": "Unaware",
 "cloaked": false, "in_datavault_or_convo": false, "poisoned_or_gassed": false,
 "weapon_ammo": 6, "is_melee": false, "is_reloading": false,
 "belt_slots": ["Weapon", "Weapon", "Tool", "Medkit", "Empty",
                "Empty", "Grenade", "Empty", "Tool", "Empty"],
 "active_augs_count": 1, "skill_levels": 12, "dead": false}"#;

/// `EXAMPLE` with fields replaced.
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
    fn reads_packets() {
        let p = Snapshot::from_json(&crate::json::parse(EXAMPLE).unwrap()).unwrap();
        assert_eq!((p.head, p.torso, p.legs, p.bio, p.bio_max, p.alert), (100, 100, 100, 80, 100, Alert::Unaware));
        assert_eq!((p.ammo, p.augs, p.skills, p.dead), (Some(6), 1, Some(12), false));
        assert_eq!(&p.belt[..4], &[Slot::Weapon, Slot::Weapon, Slot::Tool, Slot::Medkit]);
        assert_eq!(p.belt[6], Slot::Grenade);
        let melee = sample(&[("is_melee", Json::Bool(true)), ("weapon_ammo", n(-1))]);
        assert_eq!((melee.ammo, melee.needs_reload()), (None, false));
        assert!(sample(&[("weapon_ammo", n(0))]).needs_reload());
        assert!(sample(&[("health_head", n(20))]).critical());
        assert!(sample(&[("health_torso", n(0))]).dead);
        assert_eq!(sample(&[("alert_state", s("Hostile"))]).alert, Alert::Hostile);
        assert!(Snapshot::from_json(&crate::json::parse(r#"{"game":"other","health_head":1}"#).unwrap()).is_none());
    }

    #[test]
    fn events_between_packets() {
        let a = sample(&[]);
        assert_eq!(events(&a, &sample(&[("health_legs", n(70))])), vec![Event::Damage]);
        assert_eq!(events(&sample(&[("health_torso", n(50))]), &a), vec![Event::Heal]);
        assert_eq!(events(&a, &sample(&[("bio_energy", n(100))])), vec![Event::BioRecharge]);
        assert_eq!(events(&a, &sample(&[("bio_energy", n(79))])), vec![], "an aug draining");
        assert_eq!(events(&a, &sample(&[("skill_levels", n(13))])), vec![Event::SkillUpgrade]);
        assert_eq!(events(&a, &sample(&[("dead", Json::Bool(true))])), vec![Event::Death]);
        let t0 = Instant::now();
        let mut tr = Tracker::default();
        tr.update(a.clone(), t0);
        tr.update(sample(&[("health_head", n(0))]), t0);
        assert!(tr.dead_since.is_some() && tr.since(Event::Death, t0, 1.0).is_some());
        assert!(tr.current(t0 + STALE).is_none());
    }

    #[test]
    fn log_lines() {
        let l = format!("ScriptLog: KKGSI:{}", EXAMPLE.replace('\n', ""));
        assert_eq!(from_log_line(&l).unwrap().bio, 80);
        assert!(from_log_line("ScriptLog: something else").is_none());
        assert!(is_map_load("Log: LoadMap: 01_NYC_UNATCOIsland?Name=JC"));
        assert!(is_map_load("Bringing Level 01_NYC_UNATCOIsland.MyLevel up for play..."));
        let dxe = format!("[KludgeKitGSI.KludgeKitGSI.Timer] KKGSI:{}", EXAMPLE.replace('\n', ""));
        assert_eq!(from_log_line(&dxe).unwrap().head, 100, "DXEngine names the script function first");
    }
}
