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
//! The Mercenaries: the stage's mood (the docks a sea-teal), Esc and Backspace in your
//! character's colour (Leon blue, Luis brown, Krauser olive, HUNK grey, Ada red, Wesker gold),
//! the clock as a bar draining along the bottom row (green, amber below half, red pulsing below a
//! fifth and in the last 30 seconds), Caps glowing gold with the combo, a gold ring from the middle
//! at every tenth of a combo, and a green wash rising from the bar on a time bonus. Mayhem Mode:
//! its gauge fills the number row in your character's colour (gold once full), the stocked gauges
//! light - and =; switched on, the board burns in your character's colour round a white-hot gauge
//! draining along the number row, starting with a burst from the middle.
//!
//! Resident Evil Requiem: Grace's cold blue-teal, breathing slowly (faster as her health drops),
//! or Leon's warm amber-steel; the same keys, border and events.
//!
//! The games that use it: `crate::re4r` (the 2023 remake, through its REFramework script) and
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
pub const DOCKS: [u8; 3] = [30, 120, 130];
const CLOCK: [&str; 10] = ["Z", "X", "C", "V", "B", "N", "M", "Comma", "Period", "Slash"];

/// Who's playing, as a colour.
pub fn who_colour(w: Who) -> [u8; 3] {
    match w {
        Who::Leon | Who::Other => [60, 120, 255],
        Who::Ashley => [255, 120, 20],
        Who::Ada => ADA,
        Who::Luis => [190, 110, 50],
        Who::Krauser => [150, 140, 40],
        Who::Hunk => [120, 140, 130],
        Who::Wesker => [255, 200, 40],
        Who::Grace => [90, 180, 220],
    }
}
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

/// Resident Evil Requiem's mood: Grace's or Leon's.
fn requiem_base(s: &Snapshot, k: &Spot, t: f32) -> [u8; 3] {
    let fear = match s.health {
        Health::Fine => 0.5,
        Health::Caution => 0.9,
        Health::Danger => 1.4,
    };
    let breath = 0.5 + 0.5 * (t * fear * 1.6).sin();
    let c = match s.who {
        Who::Leon => mix([150, 100, 50], [90, 100, 110], 0.3 + 0.3 * (t * 0.4 + k.x * 3.0).sin().abs()),
        _ => mix([20, 70, 110], [70, 160, 190], 0.35 + 0.4 * breath * (1.0 - k.y * 0.5)),
    };
    scale(c, if s.paused { LEVEL * 0.4 } else { LEVEL * (0.85 + 0.15 * breath) })
}

/// Layer 1.
fn base(s: &Snapshot, k: &Spot, t: f32) -> [u8; 3] {
    if s.requiem {
        return requiem_base(s, k, t);
    }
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
        Zone::Docks => mix(DOCKS, [150, 80, 40], (0.12 + 0.12 * (t * 0.5 + k.x * 4.0 - k.y * 2.0).sin()).clamp(0.0, 1.0)),
        Zone::Unknown => [110, 110, 120],
    };
    let c = if s.who == Who::Ada { mix(c, ADA, 0.45) } else { c };
    scale(c, if s.paused { LEVEL * 0.4 } else { LEVEL })
}

/// The Mercenaries' clock along the bottom row, and the combo on Caps.
fn merc_keys(s: &Snapshot, full: f32, k: &Spot, t: f32) -> Option<[u8; 3]> {
    if !s.mercenaries {
        return None;
    }
    if let (Some(left), Some(i)) = (s.merc_time, CLOCK.iter().position(|id| *id == k.id)) {
        if full <= 0.0 {
            return None;
        }
        let share = (left / full).clamp(0.0, 1.0);
        let lit = (share * 10.0).ceil() as usize;
        if i >= lit {
            return Some([20, 20, 24]);
        }
        let urgent = share < 0.2 || left < 30.0;
        let c = if urgent { [255, 20, 20] } else if share < 0.5 { AMBER } else { [40, 220, 80] };
        let pulse = if urgent { 0.35 + 0.65 * (0.5 + 0.5 * (t * if left < 10.0 { 9.0 } else { 5.0 }).sin()) } else { 1.0 };
        // the last lit key holds what's left of its tenth
        let part = if i + 1 == lit { (share * 10.0 - i as f32).clamp(0.25, 1.0) } else { 1.0 };
        return Some(scale(c, pulse * part));
    }
    if k.id == "Caps" {
        let combo = s.merc_combo.filter(|c| *c > 0)?;
        return Some(scale(GOLD_COMBO, 0.35 + 0.65 * (combo.min(50) as f32 / 50.0)));
    }
    None
}

const GOLD_COMBO: [u8; 3] = [255, 190, 30];
const MAYHEM_ROW: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];

/// Mayhem Mode's gauge on the number row and its stock on - and =.
fn mayhem_keys(s: &Snapshot, k: &Spot, t: f32) -> Option<[u8; 3]> {
    if !s.mercenaries {
        return None;
    }
    let me = who_colour(s.who);
    if let Some(i) = MAYHEM_ROW.iter().position(|id| *id == k.id) {
        let g = s.mayhem?;
        let lit = (g * 10.0).ceil() as usize;
        if i >= lit {
            return Some([18, 14, 14]);
        }
        let c = if s.mayhem_on {
            mix([255, 255, 230], me, 0.3 + 0.3 * (0.5 + 0.5 * (t * 12.0 + i as f32).sin()))
        } else if g >= 1.0 {
            scale(GOLD_COMBO, 0.7 + 0.3 * (0.5 + 0.5 * (t * 3.0).sin()))
        } else {
            me
        };
        return Some(c);
    }
    if k.id == "Minus" || k.id == "Equal" {
        let n = s.mayhem_stock?;
        let need = if k.id == "Minus" { 1 } else { 2 };
        return Some(if n >= need { GOLD_COMBO } else { [18, 14, 14] });
    }
    None
}

/// Layer 2.
fn key_state(s: &Snapshot, k: &Spot, t: f32) -> Option<[u8; 3]> {
    if s.paused || s.merchant {
        return None;
    }
    if WASD.contains(&k.id) {
        return Some([235, 235, 235]);
    }
    let known = !(s.requiem && s.who == Who::Other);
    if known && (s.who != Who::Leon || s.mercenaries) && (k.id == "Esc" || k.id == "Backspace") {
        return Some(who_colour(s.who));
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
    let bonus = tr.since(Event::TimeBonus, now, 1.0);
    let milestone = tr.since(Event::ComboMilestone, now, 0.8);
    let mayhem_start = tr.since(Event::MayhemOn, now, 0.9);
    spots().iter().map(|k| {
        let mut lit = if dead.is_none() {
            merc_keys(s, tr.merc_full, k, t).or_else(|| mayhem_keys(s, k, t)).or_else(|| key_state(s, k, t))
        } else {
            None
        };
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
        if s.mercenaries && s.mayhem_on && dead.is_none() && lit.is_none() {
            // Mayhem: the board burns in your colour, flaring at the edges
            let f = (t * 10.0) as u32;
            let flick = noise(k.led, f) * (1.0 - (t * 10.0).fract()) + noise(k.led, f + 1) * (t * 10.0).fract();
            let heat = (0.35 + 0.65 * edge(k).powi(2)) * (0.6 + 0.4 * flick);
            c = mix(c, mix(who_colour(s.who), [255, 230, 160], heat * 0.4), 0.55 * heat + 0.2);
        }
        if let Some(age) = mayhem_start {
            let d = ((k.x - 0.5).powi(2) + ((k.y - 0.5) * 0.45).powi(2)).sqrt();
            let ring = (-((d - age / 0.9 * 0.75) / 0.1).powi(2)).exp();
            c = mix(c, [255, 245, 220], ring * (1.0 - age / 0.9));
        }
        if let Some(age) = bonus {
            // time won back: a green wash rising from the clock
            c = mix(c, [60, 255, 110], rising(k, age, 0.8, 0.25) * (1.0 - age / 1.0));
        }
        if let Some(age) = milestone {
            let d = ((k.x - 0.5).powi(2) + ((k.y - 0.5) * 0.45).powi(2)).sqrt();
            let ring = (-((d - age / 0.8 * 0.7) / 0.07).powi(2)).exp();
            c = mix(c, GOLD_COMBO, ring * (1.0 - age / 0.8));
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
pub const SCENES: [&str; 19] = ["village", "castle", "island", "merchant", "ada", "caution", "danger", "empty-mag",
                                "knife-broken", "damage", "heal", "parry", "death", "mercs-docks", "mercs-last-seconds",
                                "mercs-time-bonus", "mercs-combo", "mercs-mayhem-ready", "mercs-mayhem"];

/// Resident Evil Requiem's looks.
pub const SCENES_RE9: [&str; 9] = ["grace", "leon", "caution", "danger", "empty-mag", "reload", "damage", "heal", "death"];

/// Previews for Resident Evil Requiem.
pub fn preview_re9(scene: &str, at: f32) -> Option<Vec<Entry>> {
    use crate::gsi::re4r::sample;
    use crate::json::{n, s, Json};
    let req = |c: &[(&str, Json)]| {
        let mut v: Vec<(&str, Json)> = vec![("game", s("re9")), ("character", s(if scene == "leon" { "Leon" } else { "Grace" })),
            ("quick_slots", Json::Null), ("knife_durability_pct", Json::Null), ("knife_uses", Json::Null),
            ("chapter_zone", Json::Null), ("chapter", Json::Null)];
        v.extend_from_slice(c);
        sample(&v)
    };
    let hold = |c: &[(&str, Json)]| (req(c), req(c));
    let (before, after) = match scene {
        "grace" | "leon" => hold(&[]),
        "caution" => hold(&[("current_hp", n(500)), ("health_state", s("Caution"))]),
        "danger" => hold(&[("current_hp", n(200)), ("health_state", s("Danger"))]),
        "empty-mag" => hold(&[("weapon_ammo", n(0))]),
        "reload" => (req(&[("weapon_ammo", n(0))]), req(&[])),
        "damage" => (req(&[]), req(&[("current_hp", n(820))])),
        "heal" => (req(&[("current_hp", n(500)), ("health_state", s("Caution"))]), req(&[])),
        "death" => (req(&[("current_hp", n(100)), ("health_state", s("Danger"))]),
                    req(&[("current_hp", n(0)), ("health_state", s("Danger"))])),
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
    // Krauser on the docks, no quick-select shown
    let merc = |c: &[(&str, Json)]| {
        let mut v: Vec<(&str, Json)> = vec![("mode", s("Mercenaries")), ("chapter_zone", s("Docks")), ("character", s("Krauser")),
                                            ("quick_slots", Json::Null), ("merc_kills", n(31))];
        v.extend_from_slice(c);
        sample(&v)
    };
    let hold_merc = |c: &[(&str, Json)]| (merc(c), merc(c));
    let (before, after) = match scene {
        "village" => hold(&[]),
        "castle" => hold(&[("chapter_zone", s("Castle"))]),
        "island" => hold(&[("chapter_zone", s("Island"))]),
        "merchant" => hold(&[("in_merchant_or_typewriter", Json::Bool(true))]),
        "ada" => hold(&[("character", s("Ada")), ("chapter_zone", s("Castle"))]),
        "mercs-docks" => {
            let start = merc(&[("merc_time_left", n(180))]);
            (start, merc(&[("merc_time_left", n(130)), ("merc_combo", n(7))]))
        }
        "mercs-last-seconds" => (merc(&[("merc_time_left", n(180))]), merc(&[("merc_time_left", n(22))])),
        "mercs-time-bonus" => (merc(&[("merc_time_left", n(70))]), merc(&[("merc_time_left", n(100))])),
        "mercs-mayhem-ready" => hold_merc(&[("merc_time_left", n(140)), ("merc_mayhem", n(1)), ("merc_mayhem_stock", n(1))]),
        "mercs-mayhem" => (merc(&[("merc_time_left", n(140)), ("merc_mayhem", n(1))]),
                           merc(&[("merc_time_left", n(139)), ("merc_mayhem", Json::Num(0.7)), ("merc_mayhem_on", Json::Bool(true))])),
        "mercs-combo" => (merc(&[("merc_time_left", n(150)), ("merc_combo", n(19))]), merc(&[("merc_time_left", n(149)), ("merc_combo", n(20))])),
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
    fn mercenaries() {
        for scene in ["mercs-docks", "mercs-last-seconds", "mercs-time-bonus", "mercs-combo"] {
            assert_eq!(preview(scene, 0.3).unwrap().len(), spots().len(), "{}", scene);
        }
        let l = preview("mercs-docks", 1.0).unwrap();
        assert_eq!(at(&l, "Esc"), who_colour(Who::Krauser));
        let [r, g, b] = at(&l, "H");
        assert!(g > r && b > r, "sea-teal docks {:?}", [r, g, b]);
        // 130 of 180 s: 8 of the 10 clock keys (Z to Comma), green
        assert_eq!(at(&l, "Z"), [40, 220, 80]);
        assert_ne!(at(&l, "Comma"), [20, 20, 24]);
        assert_eq!(at(&l, "Period"), [20, 20, 24]);
        assert_eq!(at(&l, "Slash"), [20, 20, 24]);
        assert!(at(&l, "Caps")[0] > 100, "the combo on Caps");
        // the last seconds: red, pulsing
        // 22 of 180 s: Z full, X with the little that's left of its tenth
        let reds = (0..10).map(|i| at(&preview("mercs-last-seconds", i as f32 * 0.07).unwrap(), "Z")).collect::<Vec<_>>();
        assert!(reds.iter().all(|c| c[0] > c[1] + 20) && reds.iter().any(|c| c[0] > 200) && reds.iter().any(|c| c[0] < 180));
        assert_eq!(at(&preview("mercs-last-seconds", 0.1).unwrap(), "C"), [20, 20, 24]);
        let bonus = (0..10).map(|i| at(&preview("mercs-time-bonus", i as f32 * 0.06).unwrap(), "G")[1]).max().unwrap();
        assert!(bonus > 150, "the time-bonus wash rises past G");
        let ring = (0..12).map(|i| at(&preview("mercs-combo", i as f32 * 0.06).unwrap(), "U")[0]).max().unwrap();
        assert!(ring > 200, "the combo ring");
        // Mayhem: a full gauge pulses gold on the number row, one stock on -
        let ready = preview("mercs-mayhem-ready", 0.5).unwrap();
        assert!(at(&ready, "1")[0] > 150 && at(&ready, "0")[0] > 150 && at(&ready, "1")[2] < 60, "gold {:?}", at(&ready, "1"));
        assert_eq!(at(&ready, "Minus"), GOLD_COMBO);
        assert_eq!(at(&ready, "Equal"), [18, 14, 14]);
        // on: the gauge white-hot and draining (7 of 10), the board burning
        let on = preview("mercs-mayhem", 1.2).unwrap();
        assert!(at(&on, "1")[0] > 180 && at(&on, "1")[1] > 150, "white-hot {:?}", at(&on, "1"));
        assert_eq!(at(&on, "8"), [18, 14, 14]);
        assert!(at(&on, "H")[0] > at(&preview("mercs-docks", 1.2).unwrap(), "H")[0] + 30, "the board burns");
        let burst = (0..12).map(|i| at(&preview("mercs-mayhem", i as f32 * 0.07).unwrap(), "U")[2]).max().unwrap();
        assert!(burst > 170, "the burst as it starts");
    }

    #[test]
    fn requiem() {
        for scene in SCENES_RE9 {
            assert_eq!(preview_re9(scene, 0.3).unwrap().len(), spots().len(), "{}", scene);
        }
        let grace = preview_re9("grace", 1.0).unwrap();
        let [r, g, b] = at(&grace, "H");
        assert!(b > r + 10 && g > r, "Grace's blue-teal {:?}", [r, g, b]);
        assert_eq!(at(&grace, "Esc"), who_colour(Who::Grace));
        let [r, g, b] = at(&preview_re9("leon", 1.0).unwrap(), "H");
        assert!(r > b, "Leon's amber {:?}", [r, g, b]);
        assert_ne!(at(&grace, "1"), AMBER, "no quick-select");
        assert_eq!(at(&preview_re9("reload", 0.0).unwrap(), "R"), [0, 255, 80]);
        let dead = at(&preview_re9("death", 0.5).unwrap(), "G");
        assert!(dead[0] > dead[1] + 20);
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
