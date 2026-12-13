//! Ship of Harkinian on a 60% board, in three layers (like `profiles::cs2`):
//!
//! 1. Tunic and surroundings: the whole board in your tunic's colour (Kokiri green, Goron red,
//!    Zora blue) at about a quarter; on the overworld brighter and warmer by day and a deep
//!    twilight blue at night, in dungeons a tense violet undertone, in boss rooms darker still
//!    with a slow throb.
//! 2. Keys: WASD white; J, K, L your C-left, C-down, C-right items in their colours (dimmed
//!    without ammo or magic); at two hearts or less the outer keys beat crimson twice like the
//!    game's low-health beep.
//! 3. Events over (x, y, t): a golden fanfare rising from Space to the number row with
//!    sparkles on a new item; a crimson bleed from the edges when hit; an emerald-to-pink fairy
//!    wash rising when healed; a slow crimson fade when Link falls, until he's back.

use super::{mix, scale, spots, Spot};
use crate::gsi::soh::{Event, SceneType, Snapshot, Tracker, Tunic};
use crate::overlay::Entry;
use std::time::Instant;

pub const KOKIRI: [u8; 3] = [0, 190, 70];
pub const GORON: [u8; 3] = [210, 20, 30];
pub const ZORA: [u8; 3] = [20, 80, 230];
const WHITE: [u8; 3] = [255, 255, 255];
const CRIMSON: [u8; 3] = [200, 0, 30];
const GOLD: [u8; 3] = [255, 190, 30];
/// The C-buttons' keys: C-left, C-down, C-right.
pub const C_KEYS: [&str; 3] = ["J", "K", "L"];
const PERIMETER: [&str; 7] = ["Tab", "Caps", "LShift", "LCtrl", "Backslash", "Enter", "RShift"];

pub fn tunic_colour(t: Tunic) -> [u8; 3] {
    match t {
        Tunic::Kokiri => KOKIRI,
        Tunic::Goron => GORON,
        Tunic::Zora => ZORA,
    }
}

/// How much daylight there is: 0 at night, 1 at noon (the game's clock: 0x8000 is noon, 0x4555
/// six in the morning, 0xC000 six in the evening).
pub fn daylight(time: u16) -> f32 {
    let h = time as f32 / 65536.0 * 24.0;
    ((h - 6.0) / 12.0 * std::f32::consts::PI).sin().max(0.0)
}

/// Layer 1.
fn surroundings(s: &Snapshot, t: f32) -> [u8; 3] {
    let tunic = tunic_colour(s.tunic);
    match s.scene {
        SceneType::Overworld => {
            let d = daylight(s.time_of_day);
            let warm = mix(tunic, [255, 200, 120], 0.25 * d);
            let c = mix(warm, [40, 50, 180], 0.5 * (1.0 - d));
            scale(c, 0.22 + 0.1 * d)
        }
        SceneType::Dungeon => scale(mix(tunic, [80, 20, 130], 0.55), 0.22),
        SceneType::Boss => {
            let throb = 0.5 + 0.5 * (t * 1.6).sin();
            scale(mix(tunic, [140, 10, 80], 0.6), 0.2 + 0.08 * throb)
        }
    }
}

/// An item's icon colour.
pub fn item_colour(item: u8) -> [u8; 3] {
    match item {
        0x07 | 0x08 => [0, 200, 255],             // ocarinas
        0x0A | 0x0B => [0, 170, 255],             // Hookshot, Longshot
        0x02 | 0x09 => [255, 90, 0],              // bombs, bombchus
        0x05 | 0x04 => [255, 50, 0],              // Din's Fire, fire arrows
        0x0D => [0, 230, 90],                     // Farore's Wind
        0x13 => [90, 190, 255],                   // Nayru's Love
        0x0F => [170, 60, 255],                   // Lens of Truth
        0x0C => [150, 225, 255],                  // ice arrows
        0x12 => [255, 235, 140],                  // light arrows
        0x03 => [230, 160, 40],                   // bow
        0x06 => [200, 140, 60],                   // slingshot
        0x00 | 0x01 => [170, 110, 40],            // Deku sticks, nuts
        0x0E => [60, 110, 255],                   // boomerang
        0x11 => [190, 190, 200],                  // Megaton Hammer
        0x10 => [120, 210, 60],                   // magic beans
        0x14..=0x20 => [180, 230, 255],           // bottles
        _ => [230, 200, 150],                     // masks and trade items
    }
}

/// The game's low-health beep: two quick beats, then a pause.
pub fn double_beat(t: f32) -> f32 {
    let p = (t / 0.9).fract() * 0.9;
    let beat = |c: f32| (-((p - c) / 0.05).powi(2)).exp();
    (beat(0.05) + beat(0.25)).min(1.0)
}

/// Layer 2.
fn key_state(s: &Snapshot, k: &Spot, t: f32) -> Option<[u8; 3]> {
    if let Some(i) = C_KEYS.iter().position(|id| *id == k.id) {
        return s.c_buttons[i].map(|c| {
            let col = item_colour(c.item);
            if c.usable { col } else { scale(col, 0.2) }
        });
    }
    if s.hearts > 0.0 && s.hearts <= 2.0 && PERIMETER.contains(&k.id) {
        return Some(mix([40, 0, 6], CRIMSON, double_beat(t)));
    }
    match k.id {
        "W" | "A" | "S" | "D" => Some(WHITE),
        _ => None,
    }
}

/// A steady pseudo-random number for a key and a moment (sparkles).
fn hash(led: u8, n: u32) -> f32 {
    let mut x = (led as u32).wrapping_mul(2654435761) ^ n.wrapping_mul(40503);
    x ^= x >> 13;
    x = x.wrapping_mul(1274126177);
    (x & 0xFFFF) as f32 / 65535.0
}

/// Dead: the board fades to near black with a slow crimson pulse, until Link is back.
fn death(k: &Spot, since: f32, t: f32) -> [u8; 3] {
    let pulse = 0.5 + 0.5 * (t * 1.1 + k.y * 2.0).sin();
    let fade = (1.0 - since / 4.0).max(0.25); // fading out over 4 s, then a low pulse
    scale(mix([20, 0, 4], CRIMSON, pulse), fade)
}

pub fn render(tr: &Tracker, now: Instant, t: f32) -> Vec<Entry> {
    let Some(s) = tr.current(now) else { return Vec::new() };
    let dead = tr.dead_since.map(|d| now.saturating_duration_since(d).as_secs_f32());
    let item = tr.since(Event::ItemGet, now, 1.8);
    let hit = tr.since(Event::Damage, now, 0.5);
    let heal = tr.since(Event::Heal, now, 1.0);
    spots().iter().map(|k| {
        let mut c = match dead {
            Some(since) => death(k, since, t),
            None => key_state(s, k, t).unwrap_or_else(|| surroundings(s, t)),
        };
        if let Some(age) = item {
            // a band of gold rising from Space to the number row, with sparkles in it
            let front = 1.1 - age / 1.2 * 1.3;
            let band = (-((k.y - front) / 0.22).powi(2)).exp() * (1.0 - (age - 1.2).max(0.0) / 0.6);
            c = mix(c, GOLD, band);
            if band > 0.3 && hash(k.led, (age * 12.0) as u32) > 0.7 {
                c = mix(c, [255, 250, 220], band);
            }
        }
        if let Some(age) = hit {
            let edge = ((k.x - 0.5).abs() * 2.0).max((k.y - 0.5).abs() * 2.0);
            c = mix(c, CRIMSON, edge.powi(2) * (1.0 - age / 0.5));
        }
        if let Some(age) = heal {
            // the fairy wash: rising from the bottom, emerald to pink across the board
            let front = 1.1 - age / 0.8 * 1.3;
            let band = (-((k.y - front) / 0.25).powi(2)).exp() * (1.0 - age / 1.0);
            c = mix(c, mix([0, 230, 120], [255, 120, 200], k.x), band);
        }
        (k.led, c, 1.0)
    }).collect()
}

/// Made-up moments, for previews and the Settings test buttons: kokiri-day, goron-night,
/// goron-day, zora-day, zora-dungeon, boss, low-hearts, item-get, damage, heal, death. `at` is seconds into it.
pub fn preview(scene: &str, at: f32) -> Option<Vec<Entry>> {
    let tr = sample_tracker(scene, at)?;
    let now = tr.last.as_ref().map(|(_, t)| *t)?;
    Some(render(&tr, now, at))
}

/// The tracker behind a made-up moment, `at` seconds into it.
pub fn sample_tracker(scene: &str, at: f32) -> Option<Tracker> {
    use crate::gsi::soh::sample;
    let c = [0x08, 0x02, 0x05]; // Ocarina, bombs, Din's Fire
    let (health, tunic, day, entrance) = match scene {
        "kokiri-day" | "item-get" | "damage" | "heal" | "death" => (160, 1, 0x8000, 0x00CD),
        "goron-night" => (160, 2, 0x0000, 0x00CD),
        "goron-day" => (160, 2, 0x8000, 0x00CD),
        "zora-day" => (160, 3, 0x8000, 0x00CD),
        "zora-dungeon" => (160, 3, 0x8000, 0x0010),
        "boss" => (160, 1, 0x8000, 0x000C),
        "low-hearts" => (28, 1, 0x8000, 0x00CD),
        _ => return None,
    };
    let start = Instant::now();
    let now = start + std::time::Duration::from_secs_f32(at);
    let mut tr = Tracker::default();
    let before = crate::gsi::soh::Snapshot::from_save(&sample(health, 160, tunic, c, day, entrance))?;
    let after = match scene {
        "item-get" => {
            let mut b = sample(health, 160, tunic, c, day, entrance);
            b[0xBC] = 0x40; // a song
            crate::gsi::soh::Snapshot::from_save(&b)?
        }
        "damage" => crate::gsi::soh::Snapshot::from_save(&sample(120, 160, tunic, c, day, entrance))?,
        "heal" => {
            tr.update(crate::gsi::soh::Snapshot::from_save(&sample(100, 160, tunic, c, day, entrance))?, start);
            before.clone()
        }
        "death" => crate::gsi::soh::Snapshot::from_save(&sample(0, 160, tunic, c, day, entrance))?,
        _ => before.clone(),
    };
    if !matches!(scene, "heal") {
        tr.update(before, start);
    }
    tr.update(after, start);
    // keep it fresh at `now`
    if let Some((_, t)) = tr.last.as_mut() {
        *t = now;
    }
    for (_, t) in tr.recent.iter_mut() {
        *t = start;
    }
    if tr.dead_since.is_some() {
        tr.dead_since = Some(start);
    }
    Some(tr)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(l: &[Entry], id: &str) -> [u8; 3] {
        let led = crate::protocol::key_by_id(id).unwrap().led;
        l.iter().find(|e| e.0 == led).unwrap().1
    }

    #[test]
    fn layer_one_follows_tunic_time_and_place() {
        let day = preview("kokiri-day", 0.0).unwrap();
        let night = preview("goron-night", 0.0).unwrap();
        let dungeon = preview("zora-dungeon", 0.0).unwrap();
        let g = at(&day, "G");
        assert!(g[1] > g[0] && g[1] > g[2] && g[1] > 30, "green by day: {:?}", g);
        let n = at(&night, "G");
        assert!(n[2] > n[1] && n.iter().map(|v| *v as u32).sum::<u32>() < g.iter().map(|v| *v as u32).sum::<u32>(),
                "darker, bluer at night: {:?}", n);
        let d = at(&dungeon, "G");
        assert!(d[2] > d[1] && d[0] > 10, "violet-blue in a dungeon: {:?}", d);
        assert_eq!(day.len(), crate::protocol::layout().len());
        assert!(daylight(0x8000) > 0.99 && daylight(0x0000) == 0.0);
    }

    #[test]
    fn layer_two_keys() {
        let l = preview("kokiri-day", 0.0).unwrap();
        assert_eq!(at(&l, "W"), WHITE);
        assert_eq!(at(&l, "J"), item_colour(0x08));
        assert_eq!(at(&l, "K"), item_colour(0x02));
        assert_eq!(at(&l, "L"), item_colour(0x05));
        assert_ne!(at(&l, "Tab"), CRIMSON);
        let low = preview("low-hearts", 0.05).unwrap(); // on the first beat
        assert!(at(&low, "Tab")[0] > 150, "{:?}", at(&low, "Tab"));
        let between = preview("low-hearts", 0.5).unwrap();
        assert!(at(&between, "Tab")[0] < 60, "{:?}", at(&between, "Tab"));
    }

    #[test]
    fn events() {
        let item = preview("item-get", 0.15).unwrap();
        let sp = at(&item, "Space");
        assert!(sp[0] > 150 && sp[1] > 100 && sp[2] < 120, "gold at the bottom first: {:?}", sp);
        let top = preview("item-get", 0.9).unwrap();
        assert!(at(&top, "5")[0] > 150, "{:?}", at(&top, "5"));
        let hit = preview("damage", 0.05).unwrap();
        assert!(at(&hit, "Esc")[0] > 120 && at(&hit, "G")[0] < 120, "edges bleed: {:?} {:?}", at(&hit, "Esc"), at(&hit, "G"));
        let heal = preview("heal", 0.1).unwrap();
        let rc = at(&heal, "RCtrl");
        assert!(rc[0] > 120 && rc[2] > 100, "pink on the right: {:?}", rc);
        let dead = preview("death", 0.3).unwrap();
        assert_ne!(at(&dead, "W"), WHITE);
        let late = preview("death", 6.0).unwrap();
        assert!(at(&late, "G")[0] < 120, "faded: {:?}", at(&late, "G"));
    }
}
