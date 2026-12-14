//! Deus Ex (2000) on a 60% board: UNATCO in three layers.
//!
//! 1. UNATCO and stealth, about a quarter: deep UNATCO steel-blue (#14385c) drifting slowly;
//!    a shimmering midnight indigo while cloaked; a warning amber pulse while enemies search; a
//!    crimson tint when they're hostile; terminal cyan-green with a scanline in a conversation or
//!    the data vault.
//! 2. Keys: the belt on 1–0 by what's in each slot (white-blue weapons, amber tools, emerald
//!    medkits, orange-red grenades); Q E Z X pulsing bioelectric cyan while augmentations are on
//!    (warning amber under 15 energy); R strobing crimson on an empty clip or a reload.
//! 3. Events over (x, y, t): a crimson edge bleed when hit and a heartbeat on the edges while
//!    the head or torso is under a quarter (and the bottom row red while the legs are); a toxic
//!    green-yellow drift while poisoned or gassed; an emerald wash rising on healing; an electric
//!    cyan surge on a bioelectric recharge; a gold-cyan sweep along the home row on a skill
//!    upgrade; a slow crimson fade on death.

use super::{mix, scale, spots, Spot};
use crate::gsi::deus_ex::{Alert, Event, Slot, Snapshot, Tracker};
use crate::overlay::Entry;
use std::time::Instant;

pub const UNATCO: [u8; 3] = [0x14, 0x38, 0x5c];
const INDIGO: [u8; 3] = [50, 20, 120];
const WARN_AMBER: [u8; 3] = [255, 150, 0];
const CRIMSON: [u8; 3] = [210, 0, 25];
const TERMINAL: [u8; 3] = [0, 220, 150];
pub const BIO_CYAN: [u8; 3] = [0, 220, 255];
const TOXIC: [u8; 3] = [170, 230, 20];
const GOLD: [u8; 3] = [255, 200, 40];
const BELT: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];
const AUG_KEYS: [&str; 4] = ["Q", "E", "Z", "X"];

pub fn slot_colour(s: Slot) -> Option<[u8; 3]> {
    match s {
        Slot::Empty => None,
        Slot::Weapon => Some([190, 215, 255]),
        Slot::Tool => Some([255, 170, 30]),
        Slot::Medkit => Some([0, 210, 60]),
        Slot::Grenade => Some([255, 70, 20]),
    }
}

fn noise(led: u8, n: u32) -> f32 {
    let mut x = (led as u32).wrapping_mul(2654435761) ^ n.wrapping_mul(40503);
    x ^= x >> 13;
    x = x.wrapping_mul(1274126177);
    (x & 0xFFFF) as f32 / 65535.0
}

fn edge(k: &Spot) -> f32 {
    ((k.x - 0.5).abs() * 2.0).max((k.y - 0.5).abs() * 2.0)
}

fn rising(k: &Spot, age: f32, secs: f32, width: f32) -> f32 {
    let front = 1.1 - age / secs * 1.3;
    (-((k.y - front) / width).powi(2)).exp()
}

fn heartbeat(t: f32) -> f32 {
    let p = t.fract();
    (-((p - 0.1) / 0.05).powi(2)).exp() + 0.7 * (-((p - 0.3) / 0.05).powi(2)).exp()
}

/// Layer 1.
fn base(s: &Snapshot, k: &Spot, t: f32) -> [u8; 3] {
    if s.menu {
        // a terminal: cyan-green, a scanline rolling down
        let line = (-((k.y - ((t * 0.6).fract() * 1.3 - 0.15)) / 0.07).powi(2)).exp();
        return scale(mix(TERMINAL, [200, 255, 230], line * 0.4), 0.22 + 0.25 * line);
    }
    if s.cloaked {
        let shimmer = 0.5 + 0.5 * (t * 2.3 + k.x * 9.0 + (t * 1.1 + k.y * 4.0).sin()).sin();
        return scale(mix(INDIGO, [110, 70, 200], shimmer * 0.4), 0.18 + 0.1 * shimmer);
    }
    let drift = 0.5 + 0.5 * (t * 0.35 + k.x * 2.5 - k.y * 1.5).sin();
    let c = scale(mix(UNATCO, [40, 90, 140], drift * 0.35), 1.0);
    match s.alert {
        Alert::Unaware => c,
        Alert::Searching => mix(c, scale(WARN_AMBER, 0.35), 0.4 + 0.35 * (0.5 + 0.5 * (t * 3.0).sin())),
        Alert::Hostile => mix(c, scale(CRIMSON, 0.4), 0.7),
    }
}

/// Layer 2.
fn key_state(s: &Snapshot, k: &Spot, t: f32) -> Option<[u8; 3]> {
    if s.menu {
        return None;
    }
    if k.id == "R" && s.needs_reload() {
        return Some(if (t * 7.0).fract() < 0.5 { CRIMSON } else { scale(CRIMSON, 0.1) });
    }
    if let Some(i) = BELT.iter().position(|id| *id == k.id) {
        return slot_colour(s.belt[i]);
    }
    if s.augs > 0 && AUG_KEYS.contains(&k.id) {
        let c = if s.low_energy() { WARN_AMBER } else { BIO_CYAN };
        let rate = if s.low_energy() { 5.0 } else { 2.2 };
        return Some(scale(c, 0.35 + 0.65 * (0.5 + 0.5 * (t * rate).sin())));
    }
    None
}

pub fn render(tr: &Tracker, now: Instant, t: f32) -> Vec<Entry> {
    let Some(s) = tr.current(now) else { return Vec::new() };
    let dead = tr.dead_since.map(|d| now.saturating_duration_since(d).as_secs_f32());
    let hit = tr.since(Event::Damage, now, 0.5);
    let heal = tr.since(Event::Heal, now, 1.2);
    let recharge = tr.since(Event::BioRecharge, now, 1.0);
    let skill = tr.since(Event::SkillUpgrade, now, 1.8);
    spots().iter().map(|k| {
        let mut c = match dead {
            Some(since) => {
                let pulse = 0.5 + 0.5 * (t * 1.1 + k.y * 2.0).sin();
                scale(mix([20, 0, 4], CRIMSON, pulse), (1.0 - since / 4.0).max(0.25))
            }
            None => key_state(s, k, t).unwrap_or_else(|| base(s, k, t)),
        };
        if dead.is_none() && !s.log_only {
            if s.legs < 25 && k.y > 0.8 {
                c = mix(c, CRIMSON, 0.35 + 0.15 * (t * 2.0).sin());
            }
            if s.critical() {
                c = mix(c, CRIMSON, edge(k).powi(3) * (0.25 + 0.65 * heartbeat(t * 0.9)));
            }
            if s.poisoned {
                // a toxic haze drifting across, with brighter specks
                let drift = 0.5 + 0.5 * (t * 0.8 - k.x * 5.0 + (t * 0.5 + k.y * 3.0).sin() * 1.5).sin();
                let speck = if noise(k.led, (t * 6.0 + k.x * 2.0) as u32) > 0.85 { 0.35 } else { 0.0 };
                c = mix(c, TOXIC, (0.15 + 0.3 * drift + speck).min(0.7));
            }
        }
        if let Some(age) = hit {
            c = mix(c, CRIMSON, edge(k).powi(2) * (1.0 - age / 0.5));
        }
        if let Some(age) = heal {
            c = mix(c, [0, 220, 110], rising(k, age, 0.9, 0.25) * (1.0 - age / 1.2));
        }
        if let Some(age) = recharge {
            // an electric surge from the middle out, crackling
            let d = ((k.x - 0.5).powi(2) + ((k.y - 0.5) * 0.45).powi(2)).sqrt();
            let ring = (-((d - age / 1.0 * 0.8) / 0.08).powi(2)).exp();
            let crackle = if noise(k.led, (t * 25.0) as u32) > 0.5 { 1.0 } else { 0.6 };
            c = mix(c, mix(BIO_CYAN, [230, 255, 255], 0.3), ring * crackle * (1.0 - age / 1.0));
        }
        if let Some(age) = skill {
            // gold then cyan, sweeping out along the home row; the rows above and below glow
            let reach = age / 1.0 * 0.6;
            let dx = (k.x - 0.5).abs();
            let along = (-((dx - reach) / 0.12).powi(2)).exp().max(((reach - dx) / 0.1).clamp(0.0, 1.0) * 0.6);
            let row = (-((k.y - 0.5) / 0.16).powi(2)).exp();
            let fade = 1.0 - (age - 1.2).max(0.0) / 0.6;
            let tint = mix(GOLD, BIO_CYAN, (age / 1.5).min(1.0));
            c = mix(c, tint, (along * row).min(1.0) * fade);
        }
        (k.led, c, 1.0)
    }).collect()
}

/// The preview gallery and Settings test buttons.
pub const SCENES: [&str; 13] = ["unatco", "cloaked", "searching", "hostile", "datavault", "low-energy", "empty-clip",
                                "poisoned", "damaged", "low-hp", "bio-recharge", "skill-upgrade", "death"];

pub fn preview(scene: &str, at: f32) -> Option<Vec<Entry>> {
    use crate::gsi::deus_ex::sample;
    use crate::json::{n, s, Json};
    let hold = |c: &[(&str, Json)]| (sample(c), sample(c));
    let (before, after) = match scene {
        "unatco" => hold(&[]),
        "cloaked" => hold(&[("cloaked", Json::Bool(true)), ("active_augs_count", n(2))]),
        "searching" => hold(&[("alert_state", s("Searching"))]),
        "hostile" => hold(&[("alert_state", s("Hostile"))]),
        "datavault" => hold(&[("in_datavault_or_convo", Json::Bool(true))]),
        "low-energy" => hold(&[("bio_energy", n(9)), ("active_augs_count", n(1))]),
        "empty-clip" => hold(&[("weapon_ammo", n(0))]),
        "poisoned" => hold(&[("poisoned_or_gassed", Json::Bool(true))]),
        "damaged" => (sample(&[]), sample(&[("health_torso", n(70))])),
        "low-hp" => hold(&[("health_head", n(18)), ("health_legs", n(15))]),
        "bio-recharge" => (sample(&[("bio_energy", n(20))]), sample(&[("bio_energy", n(100))])),
        "skill-upgrade" => (sample(&[]), sample(&[("skill_levels", n(13))])),
        "death" => (sample(&[("health_torso", n(10))]), sample(&[("health_torso", n(0)), ("dead", Json::Bool(true))])),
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
    fn layer_one() {
        let [r, g, b] = at(&preview("unatco", 0.0).unwrap(), "H");
        assert!(b > g && g > r && b < 120, "UNATCO steel-blue {:?}", [r, g, b]);
        let [r, g, b] = at(&preview("cloaked", 0.5).unwrap(), "H");
        assert!(b > g + 10 && r > g, "indigo {:?}", [r, g, b]);
        let amber = (0..10).map(|i| at(&preview("searching", i as f32 * 0.1).unwrap(), "H")[0]).max().unwrap();
        assert!(amber > 60, "amber pulse");
        let [r, g, b] = at(&preview("hostile", 0.0).unwrap(), "H");
        assert!(r > g + 20 && r > b, "crimson {:?}", [r, g, b]);
        let [r, g, b] = at(&preview("datavault", 0.3).unwrap(), "H");
        assert!(g > r + 20 && g >= b, "terminal {:?}", [r, g, b]);
    }

    #[test]
    fn layer_two() {
        let l = preview("unatco", 0.0).unwrap();
        assert_eq!(at(&l, "1"), slot_colour(Slot::Weapon).unwrap());
        assert_eq!(at(&l, "3"), slot_colour(Slot::Tool).unwrap());
        assert_eq!(at(&l, "4"), slot_colour(Slot::Medkit).unwrap());
        assert_eq!(at(&l, "7"), slot_colour(Slot::Grenade).unwrap());
        assert_ne!(at(&l, "5"), slot_colour(Slot::Weapon).unwrap(), "an empty slot");
        let aug = (0..10).map(|i| at(&preview("unatco", i as f32 * 0.15).unwrap(), "Q")[2]).max().unwrap();
        assert!(aug > 200, "an aug on: cyan");
        let low = (0..10).map(|i| at(&preview("low-energy", i as f32 * 0.07).unwrap(), "Q")).collect::<Vec<_>>();
        assert!(low.iter().all(|c| c[0] > c[2]), "low energy: amber");
        let r = (0..12).map(|i| at(&preview("empty-clip", i as f32 * 0.03).unwrap(), "R")).collect::<Vec<_>>();
        assert!(r.contains(&CRIMSON) && r.iter().any(|c| *c != CRIMSON), "R strobes");
        let vault = at(&preview("datavault", 0.0).unwrap(), "1");
        assert!(vault[1] > vault[0] + 20 && vault[1] < 150, "the data vault hides the belt {:?}", vault);
    }

    #[test]
    fn layer_three() {
        let hit = preview("damaged", 0.05).unwrap();
        assert!(at(&hit, "Esc")[0] > 150);
        let beat = (0..30).map(|i| at(&preview("low-hp", i as f32 * 0.04).unwrap(), "Esc")[0]).max().unwrap();
        assert!(beat > 120, "the heartbeat");
        assert!(at(&preview("low-hp", 0.0).unwrap(), "Space")[0] > 50, "the legs: a red bottom row");
        let tox = (0..20).map(|i| at(&preview("poisoned", i as f32 * 0.1).unwrap(), "H")).collect::<Vec<_>>();
        assert!(tox.iter().any(|c| c[1] > 80 && c[0] > 50), "toxic drift");
        let surge = (0..12).map(|i| at(&preview("bio-recharge", i as f32 * 0.07).unwrap(), "U")[2]).max().unwrap();
        assert!(surge > 200, "the cyan surge");
        let sweep = (0..20).map(|i| at(&preview("skill-upgrade", i as f32 * 0.08).unwrap(), "J")[0]).max().unwrap();
        assert!(sweep > 180, "the gold sweep along the home row");
        let dead = at(&preview("death", 0.5).unwrap(), "G");
        assert!(dead[0] > dead[1] + 20);
    }
}
