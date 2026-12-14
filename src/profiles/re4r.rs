//! Resident Evil 4 (2023) on a 60% board, in three layers:
//!
//! 1. Zone mood, about a quarter bright: a cold slate-blue in the village, crimson-amber in the
//!    castle, steel on the island; warm merchant violet with a flame flicker at the merchant or
//!    the typewriter. Cutscenes and the pause menu dim the board and hide the combat keys.
//! 2. Keys: WASD crisp white; the assigned quick-select slots on 1–8 (amber 1–4, cyan 5–8); Space
//!    the knife, emerald-cyan as bright as it is sharp, a dim red pulse once it breaks (in the 2005
//!    game, whose knife never breaks: Ashley's health in the game's green, amber or red while she's
//!    with you); R strobing crimson on an empty magazine or while reloading, pulsing amber when a
//!    quarter or less is left, and blinking green after a reload.
//!
//! Playing as Ada, the area's colours take a crimson tint, and Esc and Backspace show her red.
//!
//! Both games use it: `crate::re4r` (the 2023 remake, through its REFramework script) and
//! `crate::re4` (the 2005 game).
//! 3. Events over (x, y, t): the health border (a faint green edge when Fine, amber on Caution, a
//!    slow pulsing crimson bleed in Danger); a sharp crimson edge flash when hit; a green-herb
//!    wash rising when you heal; a quick steel slash cutting across the board when the knife takes
//!    wear (a parry, a slash that lands or a stealth kill: the game doesn't say which); a
//!    slow crimson fade when Leon dies.

use super::{mix, scale, spots, Spot};
use crate::gsi::re4r::{Event, Health, Snapshot, Tracker, Who, Zone};
use crate::overlay::Entry;
use std::time::Instant;

const LEVEL: f32 = 0.25;
pub const VILLAGE: [u8; 3] = [70, 100, 150];
pub const CASTLE_CRIMSON: [u8; 3] = [190, 20, 25];
pub const CASTLE_AMBER: [u8; 3] = [230, 130, 30];
pub const ISLAND: [u8; 3] = [140, 160, 180];
pub const MERCHANT: [u8; 3] = [130, 40, 210];
pub const FLAME: [u8; 3] = [255, 120, 30];
pub const ADA: [u8; 3] = [220, 0, 50];
const CRIMSON: [u8; 3] = [210, 0, 20];
const AMBER: [u8; 3] = [255, 165, 30];
const CYAN: [u8; 3] = [0, 210, 230];
const EMERALD: [u8; 3] = [0, 220, 120];
const HERB: [u8; 3] = [60, 230, 60];
const WASD: [&str; 4] = ["W", "A", "S", "D"];
const SLOTS: [&str; 8] = ["1", "2", "3", "4", "5", "6", "7", "8"];

fn noise(led: u8, n: u32) -> f32 {
    let mut x = (led as u32).wrapping_mul(2654435761) ^ n.wrapping_mul(40503);
    x ^= x >> 13;
    x = x.wrapping_mul(1274126177);
    (x & 0xFFFF) as f32 / 65535.0
}

fn edge(k: &Spot) -> f32 {
    ((k.x - 0.5).abs() * 2.0).max((k.y - 0.5).abs() * 2.0)
}

/// Layer 1.
fn base(s: &Snapshot, k: &Spot, t: f32) -> [u8; 3] {
    if s.merchant {
        // "What're ya buyin'?": violet, with a fire flickering up from the bottom rows
        let f = (t * 9.0) as u32;
        let flick = noise(k.led, f) * (1.0 - (t * 9.0).fract()) + noise(k.led, f + 1) * (t * 9.0).fract();
        let fire = (k.y - 0.45).max(0.0) / 0.55 * (0.5 + 0.5 * flick);
        return scale(mix(MERCHANT, FLAME, fire), LEVEL + 0.15 * fire);
    }
    let c = match s.zone {
        Zone::Village => mix(VILLAGE, [40, 60, 90], 0.5 + 0.5 * (t * 0.3 + k.x * 2.0).sin() * 0.5),
        Zone::Castle => mix(CASTLE_CRIMSON, CASTLE_AMBER, (0.35 + 0.3 * (t * 0.7 + k.x * 3.0).sin() + 0.25 * (1.0 - k.y)).clamp(0.0, 1.0)),
        Zone::Island => mix(ISLAND, [90, 110, 130], 0.5 + 0.5 * (t * 0.4 - k.y * 3.0).sin()),
        Zone::Unknown => [110, 110, 120],
    };
    let c = if s.who == Who::Ada { mix(c, ADA, 0.45) } else { c };
    scale(c, if s.paused { LEVEL * 0.4 } else { LEVEL })
}

/// Layer 2.
fn key_state(s: &Snapshot, k: &Spot, t: f32) -> Option<[u8; 3]> {
    if s.paused || s.merchant {
        return None;
    }
    if WASD.contains(&k.id) {
        return Some([235, 235, 235]);
    }
    if s.who == Who::Ada && (k.id == "Esc" || k.id == "Backspace") {
        return Some(ADA);
    }
    if k.id == "R" {
        if s.needs_reload() {
            return Some(if (t * 7.0).fract() < 0.5 { CRIMSON } else { scale(CRIMSON, 0.1) });
        }
        if s.low_ammo() {
            return Some(scale(AMBER, 0.3 + 0.7 * (0.5 + 0.5 * (t * 5.0).sin())));
        }
    }
    if k.id == "Space" {
        if let (None, Some((hp, max))) = (s.knife, s.ashley) {
            return Some(match Health::of(hp, max) {
                Health::Fine => [40, 200, 70],
                Health::Caution => AMBER,
                Health::Danger => scale(CRIMSON, 0.4 + 0.6 * (0.5 + 0.5 * (t * 4.0).sin())),
            });
        }
        let pct = s.knife? as f32 / 100.0;
        if pct <= 0.0 {
            return Some(scale([160, 0, 10], 0.3 + 0.2 * (0.5 + 0.5 * (t * 2.0).sin())));
        }
        return Some(scale(mix(EMERALD, CYAN, pct), 0.25 + 0.75 * pct));
    }
    if let Some(i) = SLOTS.iter().position(|id| *id == k.id) {
        return match s.quick_slots {
            Some(q) if q[i] => Some(if i < 4 { AMBER } else { CYAN }),
            _ => None,
        };
    }
    None
}

fn rising(k: &Spot, age: f32, secs: f32, width: f32) -> f32 {
    let front = 1.1 - age / secs * 1.3;
    (-((k.y - front) / width).powi(2)).exp()
}

pub fn render(tr: &Tracker, now: Instant, t: f32) -> Vec<Entry> {
    let Some(s) = tr.current(now) else { return Vec::new() };
    if !s.in_game && tr.dead_since.is_none() {
        return Vec::new(); // the title screen
    }
    let dead = tr.dead_since.map(|d| now.saturating_duration_since(d).as_secs_f32());
    let hit = tr.since(Event::Damage, now, 0.35);
    let heal = tr.since(Event::Heal, now, 1.2);
    let parry = tr.since(Event::ParryOrMelee, now, 0.5);
    let reloaded = tr.since(Event::Reloaded, now, 0.6);
    spots().iter().map(|k| {
        let mut lit = if dead.is_none() { key_state(s, k, t) } else { None };
        if let (Some(age), "R", None) = (reloaded, k.id, dead) {
            if !s.paused && !s.merchant {
                lit = Some(scale([0, 255, 80], 1.0 - age / 0.6 * 0.6));
            }
        }
        let mut c = match dead {
            Some(since) => {
                let pulse = 0.5 + 0.5 * (t * 1.1 + k.y * 2.0).sin();
                scale(mix([20, 0, 4], CRIMSON, pulse), (1.0 - since / 4.0).max(0.25))
            }
            None => lit.unwrap_or_else(|| base(s, k, t)),
        };
        // the health border goes round the lit keys, which stay crisp
        if dead.is_none() && lit.is_none() && !s.paused && !s.merchant {
            c = match s.health {
                Health::Fine => mix(c, [40, 200, 70], edge(k).powi(6) * 0.3),
                Health::Caution => mix(c, AMBER, edge(k).powi(4) * 0.55),
                Health::Danger => mix(c, CRIMSON, edge(k).powi(2) * (0.35 + 0.4 * (0.5 + 0.5 * (t * 1.6).sin()))),
            };
        }
        if let Some(age) = hit {
            c = mix(c, [255, 20, 20], edge(k).powi(2) * (1.0 - age / 0.35));
        }
        if let Some(age) = heal {
            c = mix(c, HERB, rising(k, age, 0.9, 0.25) * (1.0 - age / 1.2));
        }
        if let Some(age) = parry {
            // a knife slash: a thin steel-white edge cutting diagonally across the board in a
            // quarter of a second, leaving a faint cold trail; Space (the knife) flashes as it starts
            let along = k.x - (1.0 - k.y) * 0.35; // a slanted cut, sweeping from left to right
            let front = -0.4 + age / 0.25 * 1.8;
            let d = along - front;
            let edge_line = (-(d / 0.05).powi(2)).exp();
            let trail = if d < 0.0 { (1.0 + d / 0.5).max(0.0) * 0.35 } else { 0.0 };
            let fade = (1.0 - age / 0.5).max(0.0);
            c = mix(c, [170, 230, 255], trail * fade);
            c = mix(c, [245, 250, 255], edge_line * fade);
            if k.id == "Space" && age < 0.15 {
                c = mix(c, [255, 255, 255], 1.0 - age / 0.15);
            }
        }
        (k.led, c, 1.0)
    }).collect()
}

/// The preview gallery and Settings test buttons.
pub const SCENES: [&str; 13] = ["village", "castle", "island", "merchant", "ada", "caution", "danger", "empty-mag",
                                "knife-broken", "damage", "heal", "parry", "death"];

/// The 2005 game's looks (no quick-select, a knife that never breaks, Ashley on Space).
pub const SCENES_2005: [&str; 14] = ["village", "castle", "island", "merchant", "ada", "caution", "danger", "low-ammo",
                                     "empty-mag", "reload", "ashley", "damage", "heal", "death"];

/// Previews for the 2005 game: the same looks without the remake's extras.
pub fn preview_2005(scene: &str, at: f32) -> Option<Vec<Entry>> {
    use crate::gsi::re4r::sample;
    use crate::json::{n, s, Json};
    let classic = |c: &[(&str, Json)]| {
        let mut v: Vec<(&str, Json)> = vec![("quick_slots", Json::Null), ("knife_durability_pct", Json::Null), ("knife_uses", Json::Null)];
        v.extend_from_slice(c);
        let mut snap = sample(&v);
        if scene == "ashley" {
            snap.ashley = Some((150, 600));
        }
        snap
    };
    let hold = |c: &[(&str, Json)]| (classic(c), classic(c));
    let (before, after) = match scene {
        "village" | "ashley" => hold(&[]),
        "castle" => hold(&[("chapter_zone", s("Castle"))]),
        "island" => hold(&[("chapter_zone", s("Island"))]),
        "merchant" => hold(&[("in_merchant_or_typewriter", Json::Bool(true))]),
        "ada" => hold(&[("character", s("Ada")), ("chapter_zone", s("Castle"))]),
        "caution" => hold(&[("current_hp", n(500)), ("health_state", s("Caution"))]),
        "danger" => hold(&[("current_hp", n(200)), ("health_state", s("Danger"))]),
        "low-ammo" => hold(&[("weapon_ammo", n(2))]),
        "empty-mag" => hold(&[("weapon_ammo", n(0))]),
        "reload" => (classic(&[("weapon_ammo", n(0))]), classic(&[])),
        "damage" => (classic(&[]), classic(&[("current_hp", n(820))])),
        "heal" => (classic(&[("current_hp", n(500)), ("health_state", s("Caution"))]), classic(&[])),
        "death" => (classic(&[("current_hp", n(100)), ("health_state", s("Danger"))]),
                    classic(&[("current_hp", n(0)), ("health_state", s("Danger"))])),
        _ => return None,
    };
    let start = Instant::now();
    let now = start + std::time::Duration::from_secs_f32(at);
    let mut tr = Tracker::default();
    tr.update(before, start);
    tr.update(after, start);
    tr.touch(now);
    Some(render(&tr, now, at))
}

pub fn preview(scene: &str, at: f32) -> Option<Vec<Entry>> {
    use crate::gsi::re4r::sample;
    use crate::json::{n, s, Json};
    let hold = |c: &[(&str, Json)]| (sample(c), sample(c));
    let (before, after) = match scene {
        "village" => hold(&[]),
        "castle" => hold(&[("chapter_zone", s("Castle"))]),
        "island" => hold(&[("chapter_zone", s("Island"))]),
        "merchant" => hold(&[("in_merchant_or_typewriter", Json::Bool(true))]),
        "ada" => hold(&[("character", s("Ada")), ("chapter_zone", s("Castle"))]),
        "caution" => hold(&[("current_hp", n(500)), ("health_state", s("Caution"))]),
        "danger" => hold(&[("current_hp", n(200)), ("health_state", s("Danger"))]),
        "empty-mag" => hold(&[("weapon_ammo", n(0))]),
        "knife-broken" => hold(&[("knife_durability_pct", n(0))]),
        "damage" => (sample(&[]), sample(&[("current_hp", n(820))])),
        "heal" => (sample(&[("current_hp", n(500)), ("health_state", s("Caution"))]), sample(&[])),
        "parry" => (sample(&[]), sample(&[("knife_uses", n(13)), ("knife_durability_pct", n(60))])),
        "death" => (sample(&[("current_hp", n(100)), ("health_state", s("Danger"))]),
                    sample(&[("current_hp", n(0)), ("health_state", s("Danger"))])),
        _ => return None,
    };
    let start = Instant::now();
    let now = start + std::time::Duration::from_secs_f32(at);
    let mut tr = Tracker::default();
    tr.update(before, start);
    tr.update(after, start);
    tr.touch(now);
    Some(render(&tr, now, at))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(l: &[Entry], id: &str) -> [u8; 3] {
        let led = crate::protocol::key_by_id(id).unwrap().led;
        l.iter().find(|e| e.0 == led).unwrap().1
    }

    #[test]
    fn every_scene_draws_the_whole_board() {
        for scene in SCENES {
            assert_eq!(preview(scene, 0.3).unwrap().len(), spots().len(), "{}", scene);
        }
        assert!(preview("nope", 0.0).is_none());
    }

    #[test]
    fn zones() {
        let g = |scene: &str| at(&preview(scene, 1.0).unwrap(), "G");
        let [r, gr, b] = g("village");
        assert!(b > r + 10 && b > gr, "slate-blue {:?}", [r, gr, b]);
        let [r, gr, b] = g("castle");
        assert!(r > gr + 10 && r > b + 20, "crimson-amber {:?}", [r, gr, b]);
        let [r, gr, b] = g("island");
        assert!(b >= gr && gr >= r && b < 60, "steel {:?}", [r, gr, b]);
        let [r, gr, b] = at(&preview("merchant", 1.0).unwrap(), "T");
        assert!(b > gr && r > gr, "violet {:?}", [r, gr, b]);
        assert_ne!(at(&preview("merchant", 1.0).unwrap(), "W"), [235, 235, 235], "no combat keys at the merchant");
    }

    #[test]
    fn keys() {
        let l = preview("village", 0.0).unwrap();
        assert_eq!(at(&l, "W"), [235, 235, 235]);
        assert_eq!(at(&l, "1"), AMBER);
        assert_eq!(at(&l, "8"), CYAN);
        assert_ne!(at(&l, "3"), AMBER, "slot 3 empty");
        assert_eq!(at(&l, "Space"), scale(mix(EMERALD, CYAN, 0.64), 0.25 + 0.75 * 0.64));
        let broken = at(&preview("knife-broken", 0.0).unwrap(), "Space");
        assert!(broken[0] > broken[1] + 20, "broken knife red {:?}", broken);
        let r = (0..12).map(|i| at(&preview("empty-mag", i as f32 * 0.03).unwrap(), "R")).collect::<Vec<_>>();
        assert!(r.contains(&CRIMSON) && r.iter().any(|c| *c != CRIMSON), "R strobes");
    }

    #[test]
    fn ada() {
        for l in [preview("ada", 1.0).unwrap(), preview_2005("ada", 1.0).unwrap()] {
            assert_eq!(at(&l, "Esc"), ADA);
            assert_eq!(at(&l, "Backspace"), ADA);
            let [r, g, b] = at(&l, "G");
            assert!(r > g + 20 && r > b + 20, "crimson-tinted castle {:?}", [r, g, b]);
        }
        let leon = preview("castle", 1.0).unwrap();
        assert_ne!(at(&leon, "Esc"), ADA);
        assert_ne!(at(&leon, "G"), at(&preview("ada", 1.0).unwrap(), "G"));
    }

    #[test]
    fn the_2005_looks() {
        for scene in SCENES_2005 {
            assert_eq!(preview_2005(scene, 0.3).unwrap().len(), spots().len(), "{}", scene);
        }
        let l = preview_2005("village", 0.0).unwrap();
        assert_ne!(at(&l, "1"), AMBER, "no quick-select in 2005");
        let ash = at(&preview_2005("ashley", 0.0).unwrap(), "Space");
        assert!(ash[0] > ash[1] + 30, "Ashley at a quarter: red {:?}", ash);
        assert_eq!(at(&preview_2005("reload", 0.0).unwrap(), "R"), [0, 255, 80]);
        let low = (0..10).map(|i| at(&preview_2005("low-ammo", i as f32 * 0.1).unwrap(), "R")[0]).max().unwrap();
        assert!(low > 200, "low ammo pulses amber");
    }

    #[test]
    fn health_border_and_events() {
        let fine = at(&preview("village", 0.0).unwrap(), "Esc");
        assert!(fine[1] > fine[0], "a faint green edge {:?}", fine);
        let caution = at(&preview("caution", 0.0).unwrap(), "Esc");
        assert!(caution[0] > 100 && caution[1] > 60 && caution[0] > caution[2] + 50, "amber edge {:?}", caution);
        let danger = (0..20).map(|i| at(&preview("danger", i as f32 * 0.2).unwrap(), "Esc")[0]).max().unwrap();
        assert!(danger > 120);
        let hit = at(&preview("damage", 0.03).unwrap(), "Esc");
        assert!(hit[0] > 200 && at(&preview("damage", 0.03).unwrap(), "G")[0] < 120);
        let heal = at(&preview("heal", 0.2).unwrap(), "Space");
        assert!(heal[1] > 150, "{:?}", heal);
        // the slash crosses the middle of the board, and Space flashes as it starts
        let slash = (0..12).map(|i| at(&preview("parry", i as f32 * 0.03).unwrap(), "G")[2]).max().unwrap();
        assert!(slash > 200, "the slash crosses G");
        assert!(at(&preview("parry", 0.02).unwrap(), "Space").iter().all(|v| *v > 200));
        assert!(at(&preview("parry", 0.6).unwrap(), "G")[2] < 100, "gone by 0.6 s");
        let dead = at(&preview("death", 0.5).unwrap(), "G");
        assert!(dead[0] > dead[1] + 20);
    }
}
