//! NVForever (Fallout: New Vegas) on a 60% board: the Mojave in three layers.
//!
//! 1. Pip-Boy and stealth: the whole board in your HUD colour (Pip-Boy amber #ffb000, phosphor
//!    green #1aff80, blue or white) at about a quarter. Sneaking shifts it by how hidden you are:
//!    a dim stealthy olive-amber when [HIDDEN], a pulsing yellow on [CAUTION], a sharp crimson
//!    tint on [DANGER]. With the Pip-Boy open it brightens, with a CRT scanline rolling down.
//! 2. Keys: WASD crisp white over the HUD colour, Tab glowing Pip-Boy, the assigned hotkeys 1–8.
//!    V pulses when you have half your AP or more; in V.A.T.S. it and the targeting cluster in
//!    the middle of the board flood phosphor green. R strobes amber-red when your gun is empty or
//!    reloading, and pulses amber with a quarter of the magazine or less left.
//! 3. Events over (x, y, t): a crimson bleed from the edges when hit and a slow heartbeat on them
//!    under a quarter HP; above 400 rads, toxic lime speckles drifting over the upper-right keys;
//!    an emerald-amber wash rising from the space bar when you heal; a Vault-Tec gold-and-blue
//!    sweep when you level up; a white-gold flash from the middle on a critical or a kill; a slow
//!    crimson fade when you die.

use super::{mix, scale, spots, Spot};
use crate::gsi::nvforever::{Event, Hidden, Snapshot, Tracker, GREEN};
use crate::overlay::Entry;
use std::time::Instant;

const LEVEL: f32 = 0.25;
const CRIMSON: [u8; 3] = [210, 0, 25];
const OLIVE: [u8; 3] = [110, 120, 20];
const CAUTION: [u8; 3] = [255, 225, 0];
const LIME: [u8; 3] = [150, 255, 20];
const EMERALD: [u8; 3] = [0, 220, 110];
const VAULT_GOLD: [u8; 3] = [255, 200, 30];
const VAULT_BLUE: [u8; 3] = [20, 80, 230];
const RELOAD: [u8; 3] = [255, 70, 0];
const WASD: [&str; 4] = ["W", "A", "S", "D"];
const HOTKEYS: [&str; 8] = ["1", "2", "3", "4", "5", "6", "7", "8"];

fn noise(led: u8, n: u32) -> f32 {
    let mut x = (led as u32).wrapping_mul(2654435761) ^ n.wrapping_mul(40503);
    x ^= x >> 13;
    x = x.wrapping_mul(1274126177);
    (x & 0xFFFF) as f32 / 65535.0
}

fn edge(k: &Spot) -> f32 {
    ((k.x - 0.5).abs() * 2.0).max((k.y - 0.5).abs() * 2.0)
}

/// Distance from the middle of the board, with rows counted closer (the board is wide).
fn from_centre(k: &Spot) -> f32 {
    ((k.x - 0.5).powi(2) + ((k.y - 0.5) * 0.45).powi(2)).sqrt()
}

/// V.A.T.S.'s targeting cluster: the keys around the middle.
fn targeting(k: &Spot) -> bool {
    from_centre(k) < 0.13
}

/// Layer 1.
fn base(s: &Snapshot, k: &Spot, t: f32) -> [u8; 3] {
    let hud = s.hud.rgb();
    if s.pipboy_open {
        // a lit Pip-Boy screen: brighter, alternate rows a touch apart, a scanline rolling down
        let line = (-((k.y - ((t * 0.7).fract() * 1.3 - 0.15)) / 0.07).powi(2)).exp();
        let rows = if ((k.y * 5.0) as i32) % 2 == 0 { 1.0 } else { 0.85 };
        let shimmer = 0.95 + 0.05 * (t * 31.0 + k.x * 13.0).sin();
        return scale(mix(hud, [255, 255, 255], line * 0.35), (0.42 * rows + 0.4 * line) * shimmer);
    }
    if s.sneaking {
        return match s.hidden {
            Some(Hidden::Hidden) => scale(mix(hud, OLIVE, 0.55), 0.13),
            Some(Hidden::Caution) => scale(mix(hud, CAUTION, 0.7), 0.2 + 0.12 * (0.5 + 0.5 * (t * 3.5).sin())),
            Some(Hidden::Danger) => scale(mix(hud, CRIMSON, 0.75), 0.32),
            None => scale(hud, 0.16),
        };
    }
    scale(hud, LEVEL)
}

/// Layer 2.
fn key_state(s: &Snapshot, k: &Spot, t: f32) -> Option<[u8; 3]> {
    let hud = s.hud.rgb();
    if s.in_vats && (k.id == "V" || targeting(k)) {
        // the targeting cluster sweeps; V stays full
        let sweep = if k.id == "V" { 1.0 } else { 0.7 + 0.3 * (t * 6.0 - from_centre(k) * 30.0).sin() };
        return Some(scale(GREEN, sweep));
    }
    if k.id == "R" && s.needs_reload() {
        return Some(if (t * 6.0).fract() < 0.5 { RELOAD } else { scale(RELOAD, 0.12) });
    }
    if k.id == "R" && s.low_ammo() {
        // a quarter of the magazine or less: a slow amber pulse
        return Some(scale([255, 150, 0], 0.25 + 0.75 * (0.5 + 0.5 * (t * 4.0).sin())));
    }
    if k.id == "V" && s.vats_ready() {
        return Some(scale(mix(hud, GREEN, 0.5), 0.45 + 0.55 * (0.5 + 0.5 * (t * 3.0).sin())));
    }
    if WASD.contains(&k.id) {
        return Some(mix(hud, [255, 255, 255], 0.6));
    }
    if k.id == "Tab" {
        let glow = if s.pipboy_open { 1.0 } else { 0.55 + 0.15 * (t * 1.5).sin() };
        return Some(scale(hud, glow));
    }
    if let Some(i) = HOTKEYS.iter().position(|id| *id == k.id) {
        return match s.hotkeys {
            Some(h) if h[i] => Some(scale(hud, 0.85)),
            _ => None,
        };
    }
    None
}

/// A band rising from the bottom row to the top over `secs`.
fn rising(k: &Spot, age: f32, secs: f32, width: f32) -> f32 {
    let front = 1.1 - age / secs * 1.3;
    (-((k.y - front) / width).powi(2)).exp()
}

/// Two quick beats a second, like a heartbeat.
fn heartbeat(t: f32) -> f32 {
    let p = t.fract();
    (-((p - 0.1) / 0.05).powi(2)).exp() + 0.7 * (-((p - 0.3) / 0.05).powi(2)).exp()
}

pub fn render(tr: &Tracker, now: Instant, t: f32) -> Vec<Entry> {
    let Some(s) = tr.current(now) else { return Vec::new() };
    let dead = tr.dead_since.map(|d| now.saturating_duration_since(d).as_secs_f32());
    let hit = tr.since(Event::Damage, now, 0.5);
    let heal = tr.since(Event::Heal, now, 1.2);
    let level = tr.since(Event::LevelUp, now, 2.5);
    let struck = tr.since(Event::CritOrKill, now, 0.45);
    let rads = ((s.rads - 400.0) / 600.0).clamp(0.0, 1.0);
    spots().iter().map(|k| {
        let mut c = match dead {
            Some(since) => {
                let pulse = 0.5 + 0.5 * (t * 1.1 + k.y * 2.0).sin();
                scale(mix([20, 0, 4], CRIMSON, pulse), (1.0 - since / 4.0).max(0.25))
            }
            None => key_state(s, k, t).unwrap_or_else(|| base(s, k, t)),
        };
        if dead.is_none() {
            if s.rads >= 400.0 {
                // toxic speckles drifting through the upper right; more of them the more rads
                let area = (((k.x - 0.45) / 0.55).clamp(0.0, 1.0) * (1.0 - k.y).clamp(0.0, 1.0)).powf(0.7);
                let n = noise(k.led, (t * 5.0 + k.x * 3.0) as u32);
                let speck = if n > 0.82 - 0.25 * rads { (n - 0.57).max(0.0) * 2.3 } else { 0.0 };
                let haze = 0.12 * area * (0.5 + 0.5 * (t * 0.9 - k.x * 4.0).sin());
                c = mix(c, LIME, ((speck * area) + haze).min(1.0) * (0.55 + 0.45 * rads));
            }
            if s.low_hp() {
                c = mix(c, CRIMSON, edge(k).powi(3) * (0.25 + 0.65 * heartbeat(t * 0.9)));
            }
        }
        if let Some(age) = hit {
            c = mix(c, CRIMSON, edge(k).powi(2) * (1.0 - age / 0.5));
        }
        if let Some(age) = heal {
            // a stimpak: emerald from the space bar up to the numbers, turning amber as it rises
            c = mix(c, mix(EMERALD, [255, 190, 60], 1.0 - k.y), rising(k, age, 0.9, 0.25) * (1.0 - age / 1.2));
        }
        if let Some(age) = level {
            // Vault-Tec: a diagonal sweep of blue then gold across the board, then a gold glow
            let front = age / 1.2 * 1.6 - 0.3;
            let d = k.x * 0.8 + k.y * 0.4 - front;
            let band = (-(d / 0.18).powi(2)).exp();
            let tint = if d > 0.0 { VAULT_BLUE } else { VAULT_GOLD };
            let after = if age > 1.2 { (1.0 - (age - 1.2) / 1.3).max(0.0) * 0.5 } else { 0.0 };
            c = mix(c, tint, band);
            c = mix(c, VAULT_GOLD, after * (0.6 + 0.4 * (t * 8.0 + k.x * 6.0).sin()));
        }
        if let Some(age) = struck {
            let ring = (-((from_centre(k) - age / 0.45 * 0.5) / 0.06).powi(2)).exp();
            c = mix(c, [255, 245, 200], ring * (1.0 - age / 0.45));
        }
        (k.led, c, 1.0)
    }).collect()
}

/// The preview gallery and the Settings test buttons.
pub const SCENES: [&str; 13] = ["amber", "green", "pipboy", "vats", "danger-stealth", "low-ammo", "rads", "damage",
                                "low-hp", "heal", "level-up", "crit", "death"];

pub fn preview(scene: &str, at: f32) -> Option<Vec<Entry>> {
    use crate::gsi::nvforever::sample;
    use crate::json::{n, s, Json};
    let calm = vec![("sneaking", Json::Bool(false)), ("rads", n(80))];
    let with = |extra: &[(&str, Json)]| {
        let mut v = calm.clone();
        v.extend_from_slice(extra);
        sample(&v)
    };
    let (before, after) = match scene {
        "amber" => (with(&[]), with(&[])),
        "green" => (with(&[("hud_color", s("Green"))]), with(&[("hud_color", s("Green"))])),
        "pipboy" => (with(&[("pipboy_open", Json::Bool(true))]), with(&[("pipboy_open", Json::Bool(true))])),
        "vats" => (with(&[("in_vats", Json::Bool(true))]), with(&[("in_vats", Json::Bool(true))])),
        "danger-stealth" => {
            let d = [("sneaking", Json::Bool(true)), ("hidden_status", s("Danger"))];
            (with(&d), with(&d))
        }
        "low-ammo" => (with(&[("weapon_clip", n(0))]), with(&[("weapon_clip", n(0))])),
        "rads" => (with(&[("rads", n(720))]), with(&[("rads", n(720))])),
        "damage" => (with(&[]), with(&[("current_hp", n(120))])),
        "low-hp" => (with(&[("current_hp", n(30))]), with(&[("current_hp", n(30))])),
        "heal" => (with(&[("current_hp", n(90))]), with(&[("current_hp", n(150))])),
        "level-up" => (with(&[]), with(&[("level", n(8))])),
        "crit" => (with(&[]), with(&[("kills", n(42))])),
        "death" => (with(&[("current_hp", n(10))]), with(&[("current_hp", n(0))])),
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
    use crate::gsi::nvforever::AMBER;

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
        assert_eq!(at(&preview("amber", 0.0).unwrap(), "J"), scale(AMBER, LEVEL));
        assert_eq!(at(&preview("green", 0.0).unwrap(), "J"), scale(GREEN, LEVEL));
        let pip = at(&preview("pipboy", 0.2).unwrap(), "J");
        assert!(pip[0] > scale(AMBER, LEVEL)[0] + 30, "the Pip-Boy brightens {:?}", pip);
        let danger = at(&preview("danger-stealth", 0.0).unwrap(), "J");
        assert!(danger[0] > danger[1] + 30, "crimson tint {:?}", danger);
    }

    #[test]
    fn layer_two() {
        let l = preview("amber", 0.0).unwrap();
        assert_eq!(at(&l, "W"), mix(AMBER, [255, 255, 255], 0.6));
        assert_eq!(at(&l, "1"), scale(AMBER, 0.85), "hotkey 1 assigned");
        assert_eq!(at(&l, "3"), scale(AMBER, LEVEL), "hotkey 3 not assigned");
        assert_ne!(at(&l, "V"), scale(AMBER, LEVEL), "V ready (61 of 85 AP)");
        let v = preview("vats", 0.0).unwrap();
        assert_eq!(at(&v, "V"), GREEN);
        assert!(at(&v, "H")[1] > 120 && at(&v, "Esc")[1] < 100, "the middle floods green");
        let r = (0..12).map(|i| at(&preview("low-ammo", i as f32 * 0.03).unwrap(), "R")).collect::<Vec<_>>();
        assert!(r.contains(&RELOAD) && r.iter().any(|c| *c != RELOAD), "R strobes");
    }

    #[test]
    fn layer_three() {
        let hit = preview("damage", 0.05).unwrap();
        assert!(at(&hit, "Esc")[0] > 150 && at(&hit, "G")[1] > 20);
        let beat = (0..30).map(|i| at(&preview("low-hp", i as f32 * 0.04).unwrap(), "Esc")[1]).min().unwrap();
        assert!(beat < 30, "the edges beat crimson");
        let speck = (0..40).map(|i| at(&preview("rads", i as f32 * 0.1).unwrap(), "0")).filter(|c| c[1] > c[0] + 20).count();
        assert!(speck > 0, "lime speckles in the upper right");
        let heal = preview("heal", 0.2).unwrap();
        assert!(at(&heal, "Space")[1] > 120);
        let lvl = (0..20).map(|i| at(&preview("level-up", i as f32 * 0.06).unwrap(), "G")[2]).max().unwrap();
        assert!(lvl > 150, "the blue sweep");
        let crit = (0..10).map(|i| at(&preview("crit", i as f32 * 0.04).unwrap(), "Y")[2]).max().unwrap();
        assert!(crit > 150);
        let dead = preview("death", 0.5).unwrap();
        assert!(at(&dead, "G")[0] > at(&dead, "G")[1] + 20);
    }
}
