//! NVForever (the open-source Fallout: New Vegas engine) game state: the provider.
//! `profiles::nvforever` draws it; `crate::nvforever` runs the sources in the helper.
//!
//! Sources, best first (nothing is ever read from the game's memory):
//! - JSON packets from NVForever or a code mod: UDP datagrams to 127.0.0.1:41975, datagrams to the
//!   Unix socket `$XDG_RUNTIME_DIR/nvf_gsi.sock`, or the file `/dev/shm/nvf_gsi.json` (used
//!   while it keeps changing). A source that goes quiet for `STALE` lets go.
//! - NVForever's own log (`crate::nvlog`), with no setup: HP, AP, rads, V.A.T.S., the Pip-Boy
//!   and the HUD colour; the rest (stealth, weapon, hotkeys, level) needs packets.
//!
//! Packet (every field optional; NVForever's earlier `"game":"nvforever"` messages also read):
//!
//! ```json
//! {"hud_color":"Amber","current_hp":152,"max_hp":190,"ap":61,"max_ap":85,"rads":213,
//!  "hostiles":2,"enemy_in_sight":false,"in_vats":false,"pipboy_open":false,"sneaking":true,"hidden_status":"Caution",
//!  "weapon_clip":3,"weapon_max_clip":13,"is_reloading":false,"is_melee_or_unarmed":false,
//!  "hotkeys":[true,true,false,true,false,false,false,true],
//!  "level":7,"kills":41,"crits":9,"dead":false}
//! ```

use crate::json::Json;
use std::time::{Duration, Instant};

/// Packets stop for this long (the game closed): the keyboard goes back.
pub const STALE: Duration = Duration::from_secs(2);
pub const UDP_PORT: u16 = 41975;
pub const SHM_PATH: &str = "/dev/shm/nvf_gsi.json";
pub const SOCKET_NAME: &str = "nvf_gsi.sock";

pub const AMBER: [u8; 3] = [255, 176, 0];
pub const GREEN: [u8; 3] = [26, 255, 128];
pub const BLUE: [u8; 3] = [46, 207, 255];
pub const WHITE: [u8; 3] = [230, 240, 255];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudColor {
    Amber,
    Green,
    Blue,
    White,
    Custom([u8; 3]),
}

impl HudColor {
    /// "Amber", "green", "#1aff80", or an [r, g, b] array.
    pub fn from(j: &Json) -> Option<HudColor> {
        if let Json::Arr(v) = j {
            let c: Vec<u8> = v.iter().filter_map(|n| n.int()).map(|n| n.clamp(0, 255) as u8).collect();
            return (c.len() == 3).then(|| HudColor::Custom([c[0], c[1], c[2]]));
        }
        let s = j.str()?;
        Some(match s.to_ascii_lowercase().as_str() {
            "amber" => HudColor::Amber,
            "green" => HudColor::Green,
            "blue" => HudColor::Blue,
            "white" => HudColor::White,
            _ => HudColor::Custom(crate::store::parse_color(s)?),
        })
    }
    pub fn rgb(self) -> [u8; 3] {
        match self {
            HudColor::Amber => AMBER,
            HudColor::Green => GREEN,
            HudColor::Blue => BLUE,
            HudColor::White => WHITE,
            HudColor::Custom(c) => c,
        }
    }
    pub fn label(self) -> String {
        match self {
            HudColor::Custom(c) => crate::store::color_hex(c),
            other => format!("{:?}", other),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hidden {
    Hidden,
    Caution,
    Danger,
}

impl Hidden {
    fn from(s: &str) -> Option<Hidden> {
        match s.to_ascii_lowercase().as_str() {
            "hidden" => Some(Hidden::Hidden),
            "caution" => Some(Hidden::Caution),
            "danger" | "detected" => Some(Hidden::Danger),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub hud: HudColor,
    pub hp: f32,
    pub max_hp: f32,
    pub ap: f32,
    pub max_ap: f32,
    /// 0–1000
    pub rads: f32,
    pub in_vats: bool,
    pub pipboy_open: bool,
    pub sneaking: bool,
    pub hidden: Option<Hidden>,
    /// rounds loaded and the magazine's size, when known
    pub clip: Option<i64>,
    pub max_clip: Option<i64>,
    pub reloading: bool,
    pub melee: bool,
    /// hotkeys 1–8 assigned (None: not known, from the log)
    pub hotkeys: Option<[bool; 8]>,
    pub level: Option<i64>,
    /// level-ups earned while watched (the log's "level up sound"; packets give `level`)
    pub level_ups: Option<i64>,
    pub kills: Option<i64>,
    pub crits: Option<i64>,
    /// a packet's one-shot "crit"/"kill" flag
    pub struck: bool,
    /// hostiles on the compass (None: not known; then V goes by AP alone)
    pub hostiles: Option<i64>,
    /// the crosshair is on an enemy (its health bar is up)
    pub enemy_in_sight: bool,
    pub dead: bool,
}

impl Default for Snapshot {
    fn default() -> Snapshot {
        Snapshot {
            hud: HudColor::Amber,
            hp: 1.0,
            max_hp: 1.0,
            ap: 1.0,
            max_ap: 1.0,
            rads: 0.0,
            in_vats: false,
            pipboy_open: false,
            sneaking: false,
            hidden: None,
            clip: None,
            max_clip: None,
            reloading: false,
            melee: true,
            hotkeys: None,
            level: None,
            level_ups: None,
            kills: None,
            crits: None,
            struck: false,
            hostiles: None,
            enemy_in_sight: false,
            dead: false,
        }
    }
}

fn num(j: &Json, keys: &[&str]) -> Option<f32> {
    keys.iter().find_map(|k| match j.get(k)? {
        Json::Num(n) if n.is_finite() => Some(*n as f32),
        _ => None,
    })
}

fn flag(j: &Json, k: &str) -> Option<bool> {
    j.get(k).and_then(|v| v.boolean())
}

impl Snapshot {
    /// A packet. None for something that isn't one (another game's, or no HP).
    pub fn from_json(j: &Json) -> Option<Snapshot> {
        if let Some(g) = j.get("game").and_then(|g| g.str()) {
            if g != "nvforever" {
                return None;
            }
        }
        let mut s = Snapshot::default();
        s.hp = num(j, &["current_hp", "hp"])?.max(0.0);
        s.max_hp = num(j, &["max_hp"]).unwrap_or(s.hp).max(0.0);
        s.ap = num(j, &["ap", "current_ap"]).unwrap_or(0.0).max(0.0);
        s.max_ap = num(j, &["max_ap"]).unwrap_or(s.ap).max(0.0);
        let max_rads = num(j, &["max_rads"]).filter(|m| *m > 0.0).unwrap_or(1000.0);
        s.rads = (num(j, &["rads"]).unwrap_or(0.0) * 1000.0 / max_rads).clamp(0.0, 1000.0);
        if let Some(c) = j.get("hud_color").and_then(HudColor::from) {
            s.hud = c;
        }
        s.in_vats = flag(j, "in_vats").unwrap_or(false);
        s.pipboy_open = flag(j, "pipboy_open").unwrap_or(false);
        s.sneaking = flag(j, "sneaking").unwrap_or(false);
        s.hidden = j.get("hidden_status").and_then(|v| v.str()).and_then(Hidden::from);
        s.clip = j.get("weapon_clip").and_then(|v| v.int());
        s.max_clip = j.get("weapon_max_clip").and_then(|v| v.int());
        s.reloading = flag(j, "is_reloading").unwrap_or(false);
        s.melee = flag(j, "is_melee_or_unarmed").unwrap_or(s.clip.is_none());
        if let Some(Json::Arr(keys)) = j.get("hotkeys") {
            let mut h = [false; 8];
            for (i, k) in keys.iter().take(8).enumerate() {
                h[i] = k.boolean().unwrap_or(!matches!(k, Json::Null));
            }
            s.hotkeys = Some(h);
        }
        s.level = j.get("level").and_then(|v| v.int());
        s.kills = j.get("kills").and_then(|v| v.int());
        s.crits = j.get("crits").and_then(|v| v.int());
        s.struck = flag(j, "crit").unwrap_or(false) || flag(j, "kill").unwrap_or(false);
        s.hostiles = j.get("hostiles").and_then(|v| v.int());
        s.enemy_in_sight = flag(j, "enemy_in_sight").unwrap_or(false);
        s.dead = flag(j, "dead").unwrap_or(false) || (s.max_hp > 0.0 && s.hp <= 0.0);
        Some(s)
    }

    pub fn low_hp(&self) -> bool {
        !self.dead && self.max_hp > 0.0 && self.hp * 4.0 < self.max_hp
    }

    /// A gun with nothing loaded, or reloading.
    /// A quarter of the magazine or less left (and some): R pulses.
    pub fn low_ammo(&self) -> bool {
        !self.melee && matches!((self.clip, self.max_clip), (Some(c), Some(m)) if m >= 2 && c > 0 && c * 4 <= m)
    }

    pub fn needs_reload(&self) -> bool {
        !self.melee && (self.reloading || self.clip == Some(0))
    }

    /// Something to target: a hostile on the compass or an enemy under the crosshair (when
    /// that isn't known, assumed).
    pub fn has_target(&self) -> bool {
        self.enemy_in_sight || self.hostiles.map(|h| h > 0).unwrap_or(true)
    }

    /// Enough AP for V.A.T.S., and something to use it on.
    pub fn vats_ready(&self) -> bool {
        !self.in_vats && self.max_ap > 0.0 && self.ap >= self.max_ap * 0.5 && self.has_target()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Damage,
    Heal,
    LevelUp,
    CritOrKill,
    Death,
}

pub fn events(prev: &Snapshot, cur: &Snapshot) -> Vec<Event> {
    let mut out = Vec::new();
    if cur.dead && !prev.dead {
        out.push(Event::Death);
        return out;
    }
    if cur.dead {
        return out;
    }
    if cur.hp < prev.hp && !prev.dead {
        out.push(Event::Damage);
    } else if cur.hp > prev.hp && !prev.dead {
        out.push(Event::Heal);
    }
    let rose = |a: Option<i64>, b: Option<i64>| matches!((a, b), (Some(a), Some(b)) if b > a);
    // a counted level-up when there's a count (the log), else a higher level (packets)
    let levelled = if cur.level_ups.is_some() { rose(prev.level_ups, cur.level_ups) } else { rose(prev.level, cur.level) };
    if levelled {
        out.push(Event::LevelUp);
    }
    if rose(prev.kills, cur.kills) || rose(prev.crits, cur.crits) || cur.struck {
        out.push(Event::CritOrKill);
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

    /// The state still stands (a source that only reports changes, like the log, says so).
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

/// What a packet looks like, for the Settings guide.
pub const EXAMPLE: &str = r#"{"hud_color": "Amber", "current_hp": 152, "max_hp": 190,
 "ap": 61, "max_ap": 85, "rads": 213, "hostiles": 2, "enemy_in_sight": false,
 "in_vats": false, "pipboy_open": false,
 "sneaking": true, "hidden_status": "Caution",
 "weapon_clip": 3, "weapon_max_clip": 13,
 "is_reloading": false, "is_melee_or_unarmed": false,
 "hotkeys": [true, true, false, true, false, false, false, true],
 "level": 7, "kills": 41, "crits": 9, "dead": false}"#;

/// A packet for tests, previews and the Settings test buttons: `EXAMPLE` with fields replaced.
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
        assert_eq!((p.hud, p.hp, p.max_hp, p.ap, p.max_ap, p.rads), (HudColor::Amber, 152.0, 190.0, 61.0, 85.0, 213.0));
        assert_eq!((p.sneaking, p.hidden, p.clip, p.max_clip, p.melee), (true, Some(Hidden::Caution), Some(3), Some(13), false));
        assert_eq!(p.hotkeys, Some([true, true, false, true, false, false, false, true]));
        assert_eq!((p.level, p.kills, p.crits, p.dead), (Some(7), Some(41), Some(9), false));
        // NVForever's earlier message
        let old = crate::json::parse(r##"{"game":"nvforever","v":1,"hp":0,"max_hp":190,"ap":61,"max_ap":85,"rads":0.5,"max_rads":1,
            "hud_color":"#1aff80","in_vats":true,"pipboy_open":false,"dead":true}"##).unwrap();
        let o = Snapshot::from_json(&old).unwrap();
        assert_eq!((o.hud, o.rads, o.in_vats, o.dead, o.melee), (HudColor::Custom(GREEN), 500.0, true, true, true));
        assert!(Snapshot::from_json(&crate::json::parse(r#"{"game":"other","hp":1}"#).unwrap()).is_none());
        assert_eq!(HudColor::from(&crate::json::parse("[1,2,3]").unwrap()), Some(HudColor::Custom([1, 2, 3])));
    }

    #[test]
    fn helpers() {
        assert!(sample(&[("weapon_clip", n(0))]).needs_reload());
        assert!(sample(&[("is_reloading", Json::Bool(true))]).needs_reload());
        assert!(!sample(&[("weapon_clip", n(0)), ("is_melee_or_unarmed", Json::Bool(true))]).needs_reload());
        assert!(sample(&[("weapon_clip", n(3))]).low_ammo(), "3 of 13");
        assert!(!sample(&[("weapon_clip", n(4))]).low_ammo(), "4 of 13");
        assert!(!sample(&[("weapon_clip", n(0))]).low_ammo(), "empty is the strobe, not the pulse");
        assert!(sample(&[]).vats_ready());
        assert!(!sample(&[("ap", n(20))]).vats_ready());
        assert!(!sample(&[("hostiles", n(0))]).vats_ready(), "nothing to target");
        assert!(sample(&[("hostiles", n(2))]).vats_ready());
        assert!(sample(&[("hostiles", n(0)), ("enemy_in_sight", Json::Bool(true))]).vats_ready());
        assert!(sample(&[("current_hp", n(40))]).low_hp());
    }

    #[test]
    fn events_between_packets() {
        let a = sample(&[]);
        assert_eq!(events(&a, &sample(&[("current_hp", n(100))])), vec![Event::Damage]);
        assert_eq!(events(&a, &sample(&[("current_hp", n(180))])), vec![Event::Heal]);
        assert_eq!(events(&a, &sample(&[("level", n(8))])), vec![Event::LevelUp]);
        assert_eq!(events(&a, &sample(&[("kills", n(42))])), vec![Event::CritOrKill]);
        assert_eq!(events(&a, &sample(&[("crits", n(10))])), vec![Event::CritOrKill]);
        assert_eq!(events(&a, &sample(&[("current_hp", n(0))])), vec![Event::Death]);
        assert_eq!(events(&a, &sample(&[("hud_color", s("Green"))])), vec![]);
        let t0 = Instant::now();
        let mut tr = Tracker::default();
        tr.update(a.clone(), t0);
        tr.update(sample(&[("dead", Json::Bool(true))]), t0);
        assert!(tr.dead_since.is_some() && tr.since(Event::Death, t0, 1.0).is_some());
        assert!(tr.current(t0 + STALE).is_none(), "a quiet source lets go");
        tr.touch(t0 + STALE);
        assert!(tr.current(t0 + STALE).is_some());
    }
}
