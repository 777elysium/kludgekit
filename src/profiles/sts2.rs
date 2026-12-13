//! Slay the Spire 2 on a 60% board, in three layers (built on `profiles::sts`, whose hand,
//! potion and event shaders it shares):
//!
//! 1. Character and room, about a quarter bright and slowly moving: Ironclad forged
//!    crimson-charcoal (embers hotter toward the bottom), Silent deep forest emerald, Defect
//!    electric sapphire-cyan, Regent celestial royal blue with twinkling gold stars, Necrobinder
//!    spectral bone-violet drifting into eerie teal. At a campfire or in a shop, warm amber-gold.
//! 2. Keys: your hand on 1–0 by card type (dim when unplayable), E pulsing cream-gold when you're
//!    out of moves, Q W R your usable potions. Class resources: the Regent's Stars on Y U I O in
//!    bright gold (all four twinkle past four), the Defect's orbs on Y U I O P in their colours,
//!    Tab breathing spectral teal while the Necrobinder's Osty is alive and guarding.
//! 3. Events over (x, y, t): the steel-blue shield wave and border, crimson edge bleed when hit
//!    and the low-HP edge pulse, the rising emerald heal wash, a golden fanfare sweeping out along
//!    the home row when you win a fight, a gold spark ring from the space bar when the Regent
//!    forges, a teal ring from Tab when Osty is summoned, and the slow crimson death fade.

use super::sts::{combat_fx, death, hand_and_potions, Fx, GOLD, LEVEL};
use super::{mix, scale, spots, Spot};
use crate::gsi::sts2::{Character, Event, Orb, Room, Snapshot, Tracker};
use crate::overlay::Entry;
use std::time::Instant;

pub const IRONCLAD: [u8; 3] = [210, 25, 20];
pub const CHARCOAL: [u8; 3] = [55, 35, 30];
pub const SILENT: [u8; 3] = [0, 190, 90];
pub const FOREST: [u8; 3] = [0, 70, 35];
pub const SAPPHIRE: [u8; 3] = [20, 60, 235];
pub const CYAN: [u8; 3] = [0, 210, 255];
pub const ROYAL: [u8; 3] = [30, 50, 210];
pub const STAR_GOLD: [u8; 3] = [255, 195, 50];
pub const BONE_VIOLET: [u8; 3] = [175, 140, 215];
pub const TEAL: [u8; 3] = [0, 200, 170];
pub const AMBER: [u8; 3] = [255, 160, 40];
const RESOURCE: [&str; 4] = ["Y", "U", "I", "O"];
const ORB_KEYS: [&str; 5] = ["Y", "U", "I", "O", "P"];

/// A character's main colour (for readouts and tests).
pub fn character_colour(c: Character) -> [u8; 3] {
    match c {
        Character::Ironclad => IRONCLAD,
        Character::Silent => SILENT,
        Character::Defect => SAPPHIRE,
        Character::Regent => ROYAL,
        Character::Necrobinder => BONE_VIOLET,
        Character::Other => [200, 200, 200],
    }
}

pub fn orb_colour(o: Orb) -> [u8; 3] {
    match o {
        Orb::Lightning => [255, 245, 120],
        Orb::Frost => [120, 220, 255],
        Orb::Dark => [120, 30, 200],
        Orb::Glass => [220, 255, 250],
        Orb::Plasma => [255, 90, 200],
        Orb::Other => [200, 200, 200],
    }
}

/// A steady pseudo-random number for a key and a moment.
fn noise(led: u8, n: u32) -> f32 {
    let mut x = (led as u32).wrapping_mul(2654435761) ^ n.wrapping_mul(40503);
    x ^= x >> 13;
    x = x.wrapping_mul(1274126177);
    (x & 0xFFFF) as f32 / 65535.0
}

/// Layer 1: the character's slowly moving two-tone ambience.
pub fn ambience(c: Character, k: &Spot, t: f32) -> [u8; 3] {
    match c {
        Character::Ironclad => {
            // a forge: charcoal on top, crimson embers glowing up from the bottom
            let ember = 0.5 + 0.5 * (t * 0.8 + k.x * 6.0 + (t * 0.3 + k.y * 3.0).sin()).sin();
            scale(mix(CHARCOAL, IRONCLAD, 0.25 + 0.6 * k.y * (0.6 + 0.4 * ember)), LEVEL + 0.08 * k.y)
        }
        Character::Silent => {
            let sway = 0.5 + 0.5 * (t * 0.5 - k.x * 3.0 + k.y * 1.5).sin();
            scale(mix(FOREST, SILENT, 0.35 + 0.5 * sway), LEVEL)
        }
        Character::Defect => {
            // sapphire into cyan, with a current running through it
            let current = (-(((k.x - (t * 0.35).fract() * 1.4 + 0.2) / 0.08).powi(2))).exp();
            scale(mix(mix(SAPPHIRE, CYAN, k.x), [220, 250, 255], current * 0.5), LEVEL + 0.1 * current)
        }
        Character::Regent => {
            // royal blue sky; a few keys twinkle gold, different ones every few seconds
            let epoch = (t / 3.0) as u32;
            let star = noise(k.led, epoch) > 0.86;
            let twinkle = 0.5 + 0.5 * (t * 2.5 + k.led as f32).sin();
            if star { scale(STAR_GOLD, 0.2 + 0.25 * twinkle) } else { scale(mix(ROYAL, [60, 30, 140], k.y * 0.4), LEVEL) }
        }
        Character::Necrobinder => {
            let wisp = 0.5 + 0.5 * (t * 0.6 + k.x * 4.0 - k.y * 2.0).sin() * (t * 0.37 + k.y * 3.0).cos();
            scale(mix(BONE_VIOLET, TEAL, wisp), LEVEL)
        }
        Character::Other => scale([200, 200, 200], LEVEL),
    }
}

fn base(s: &Snapshot, k: &Spot, t: f32) -> [u8; 3] {
    if !s.in_combat && matches!(s.room, Room::Rest | Room::Shop) {
        let flicker = 0.9 + 0.1 * (t * 3.1 + k.x * 7.0).sin();
        return scale(AMBER, LEVEL * flicker);
    }
    ambience(s.character, k, t)
}

/// Layer 2: the hand, E, potions, and the class's resource keys.
fn key_state(s: &Snapshot, k: &Spot, t: f32) -> Option<[u8; 3]> {
    if let Some(c) = hand_and_potions(&s.hand, &s.potions, s.out_of_moves(), k, t) {
        return Some(c);
    }
    match s.character {
        Character::Regent => {
            let stars = s.stars? .max(0) as usize;
            let i = RESOURCE.iter().position(|id| *id == k.id)?;
            if i < stars.min(4) {
                let twinkle = if stars > 4 { 0.75 + 0.25 * (t * 6.0 + i as f32 * 1.7).sin() } else { 1.0 };
                return Some(scale(STAR_GOLD, twinkle));
            }
            None
        }
        Character::Defect if s.in_combat => {
            let i = ORB_KEYS.iter().position(|id| *id == k.id)?;
            match s.orbs.get(i) {
                Some(o) => Some(scale(orb_colour(*o), 0.8 + 0.2 * (t * 3.0 + i as f32).sin())),
                None if i < s.orb_slots => Some([25, 30, 45]), // an empty slot
                None => None,
            }
        }
        Character::Necrobinder if k.id == "Tab" => {
            let o = s.osty.filter(|o| o.alive)?;
            let life = if o.max_hp > 0 { (o.hp as f32 / o.max_hp as f32).clamp(0.2, 1.0) } else { 1.0 };
            Some(scale(TEAL, (0.45 + 0.55 * (0.5 + 0.5 * (t * 2.2).sin())) * life))
        }
        _ => None,
    }
}

/// A ring spreading from (cx, cy) over `secs`.
fn ring(k: &Spot, cx: f32, cy: f32, age: f32, secs: f32) -> f32 {
    let d = ((k.x - cx).powi(2) + ((k.y - cy) * 0.45).powi(2)).sqrt();
    (-((d - age / secs * 0.9) / 0.07).powi(2)).exp() * (1.0 - age / secs).max(0.0)
}

pub fn render(tr: &Tracker, now: Instant, t: f32) -> Vec<Entry> {
    let Some(s) = tr.current(now) else { return Vec::new() };
    if !s.in_game && tr.dead_since.is_none() {
        return Vec::new(); // the main menu
    }
    let dead = tr.dead_since.map(|d| now.saturating_duration_since(d).as_secs_f32());
    let fx = Fx {
        dead: dead.is_some(),
        armoured: s.in_combat && s.block > 0,
        low: s.in_game && s.max_hp > 0 && s.hp > 0 && s.hp * 4 < s.max_hp,
        block: tr.since(Event::BlockGained, now, 0.8),
        hit: tr.since(Event::Damage, now, 0.5),
        heal: tr.since(Event::Heal, now, 1.0),
    };
    let won = tr.since(Event::Victory, now, 1.8);
    let grew = tr.since(Event::ForgeOrSummon, now, 0.9);
    spots().iter().map(|k| {
        let mut c = match dead {
            Some(since) => death(k, t, since),
            None => key_state(s, k, t).unwrap_or_else(|| base(s, k, t)),
        };
        c = combat_fx(c, k, t, &fx);
        if let Some(age) = grew {
            c = match s.character {
                Character::Necrobinder => mix(c, TEAL, ring(k, 0.05, 0.3, age, 0.9)),
                _ => mix(c, mix(STAR_GOLD, [255, 255, 230], noise(k.led, (t * 20.0) as u32)), ring(k, 0.5, 0.9, age, 0.9)),
            };
        }
        if let Some(age) = won {
            // a golden fanfare sweeping out from the middle of the home row, glowing over the rows
            let reach = age / 1.0 * 0.6;
            let dx = (k.x - 0.5).abs();
            // a bright front, and the row behind it stays lit
            let along = (-((dx - reach) / 0.12).powi(2)).exp().max(((reach - dx) / 0.1).clamp(0.0, 1.0) * 0.75);
            let row = (-((k.y - 0.5) / 0.14).powi(2)).exp();
            let fade = 1.0 - (age - 1.2).max(0.0) / 0.6;
            let a = (along * row + 0.35 * row * (age / 1.0).min(1.0)).min(1.0) * fade;
            c = mix(c, GOLD, a);
        }
        (k.led, c, 1.0)
    }).collect()
}

/// The preview gallery and Settings test buttons.
pub const SCENES: [&str; 15] = ["ironclad", "silent", "defect", "regent", "necrobinder", "campfire", "block", "damage",
                                "no-moves", "low-hp", "heal", "victory", "death", "forge", "summon"];

/// Made-up moments (`SCENES`) for previews and the Settings test buttons.
pub fn preview(scene: &str, at: f32) -> Option<Vec<Entry>> {
    use crate::gsi::sts2::sample;
    let hand: &[(&str, bool)] = &[("Attack", true), ("Attack", true), ("Skill", true), ("Power", true), ("Curse", false)];
    let regent = r#""stars":3,"sovereign_blade":10"#;
    let necro = r#""osty_hp":12,"osty_max_hp":15,"osty_alive":true"#;
    let defect = r#""orbs":["Lightning","Frost","Dark"],"orb_slots":4"#;
    let fight = |who: &str, hp: i64, extra: &str| sample(who, "Combat", hp, 0, 3, extra, hand);
    let (before, after) = match scene {
        "ironclad" => (fight("IRONCLAD", 70, ""), fight("IRONCLAD", 70, "")),
        "silent" => (fight("THE_SILENT", 70, ""), fight("THE_SILENT", 70, "")),
        "defect" => (fight("DEFECT", 70, defect), fight("DEFECT", 70, defect)),
        "regent" => (fight("THE_REGENT", 70, regent), fight("THE_REGENT", 70, regent)),
        "necrobinder" => (fight("THE_NECROBINDER", 70, necro), fight("THE_NECROBINDER", 70, necro)),
        "campfire" => {
            let s = sample("IRONCLAD", "Campfire", 70, 0, 0, r#""in_combat":false"#, &[]);
            (s.clone(), s)
        }
        "block" => (fight("IRONCLAD", 70, ""), sample("IRONCLAD", "Combat", 70, 8, 2, "", &hand[1..])),
        "damage" => (fight("IRONCLAD", 70, ""), fight("IRONCLAD", 58, "")),
        "no-moves" => {
            let s = sample("THE_SILENT", "Combat", 70, 0, 0, "", &[("Attack", false), ("Skill", false)]);
            (s.clone(), s)
        }
        "low-hp" => (fight("DEFECT", 15, defect), fight("DEFECT", 15, defect)),
        "heal" => {
            let rest = |hp| sample("IRONCLAD", "Campfire", hp, 0, 0, r#""in_combat":false"#, &[]);
            (rest(40), rest(64))
        }
        "victory" => (sample("THE_REGENT", "Boss", 50, 0, 1, regent, hand),
                      sample("THE_REGENT", "Boss", 50, 0, 0, r#""in_combat":false,"stars":3"#, &[])),
        "death" => (fight("IRONCLAD", 5, ""), fight("IRONCLAD", 0, "")),
        "forge" => (fight("THE_REGENT", 70, regent), fight("THE_REGENT", 70, r#""stars":3,"sovereign_blade":16"#)),
        "summon" => (fight("THE_NECROBINDER", 70, r#""osty_hp":0,"osty_alive":false"#), fight("THE_NECROBINDER", 70, necro)),
        _ => return None,
    };
    let start = Instant::now();
    let now = start + std::time::Duration::from_secs_f32(at);
    let mut tr = Tracker::default();
    tr.update(before, start);
    tr.update(after, start);
    if let Some((_, t)) = tr.last.as_mut() {
        *t = now;
    }
    Some(render(&tr, now, at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::sts::{card_colour, POTION};
    use crate::gsi::sts::CardType;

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
    fn character_and_room_bases() {
        let g = |scene: &str| at(&preview(scene, 1.0).unwrap(), "G");
        let [r, gr, b] = g("ironclad");
        assert!(r > gr + 20 && r > b + 20, "forged crimson {:?}", [r, gr, b]);
        let [r, gr, b] = g("silent");
        assert!(gr > r + 20 && gr > b, "emerald {:?}", [r, gr, b]);
        let [r, gr, b] = g("defect");
        assert!(b > r + 40, "sapphire-cyan {:?}", [r, gr, b]);
        let [r, gr, b] = g("necrobinder");
        assert!(b > 20 && gr > 15, "bone-violet/teal {:?}", [r, gr, b]);
        let [r, gr, b] = g("campfire");
        assert!(r > gr && gr > b + 10, "amber {:?}", [r, gr, b]);
        // ~25%: nothing in the base is near full brightness
        for k in spots() {
            let c = at(&preview("silent", 2.0).unwrap(), k.id);
            if !["1", "2", "3", "4", "5", "Q", "R"].contains(&k.id) {
                assert!(c.iter().all(|v| *v < 130), "{} {:?}", k.id, c);
            }
        }
    }

    #[test]
    fn hand_potions_and_class_resources() {
        let l = preview("regent", 0.0).unwrap();
        assert_eq!(at(&l, "1"), card_colour(CardType::Attack));
        assert_eq!(at(&l, "3"), card_colour(CardType::Skill));
        assert_eq!(at(&l, "5"), scale(card_colour(CardType::Curse), 0.18));
        assert_eq!(at(&l, "Q"), POTION);
        assert_eq!(at(&l, "Y"), STAR_GOLD, "three stars");
        assert_eq!(at(&l, "I"), STAR_GOLD);
        assert_ne!(at(&l, "O"), STAR_GOLD, "no fourth star");
        let d = preview("defect", 0.0).unwrap();
        assert!(at(&d, "Y")[0] > 150 && at(&d, "Y")[1] > 150, "lightning {:?}", at(&d, "Y"));
        assert!(at(&d, "U")[2] > 150, "frost {:?}", at(&d, "U"));
        assert_eq!(at(&d, "O"), [25, 30, 45], "an empty orb slot");
        let n = (0..10).map(|i| at(&preview("necrobinder", i as f32 * 0.15).unwrap(), "Tab")[1]).max().unwrap();
        assert!(n > 120, "Osty guarding: Tab teal");
        let stuck = preview("no-moves", 0.4).unwrap();
        assert!(at(&stuck, "E")[0] > 150);
    }

    #[test]
    fn event_shaders() {
        let b = preview("block", 0.1).unwrap();
        assert!(at(&b, "Space")[2] > 150, "shield wave: {:?}", at(&b, "Space"));
        let hit = preview("damage", 0.05).unwrap();
        assert!(at(&hit, "Esc")[0] > 120 && at(&hit, "G")[0] < 120);
        let low = preview("low-hp", 0.8).unwrap();
        assert!(at(&low, "Esc")[0] > at(&low, "G")[0] + 30);
        let won = preview("victory", 0.5).unwrap();
        assert!(at(&won, "G")[0] > 150 && at(&won, "G")[1] > 100, "home row fanfare {:?}", at(&won, "G"));
        let dead = preview("death", 0.5).unwrap();
        assert!(at(&dead, "G")[0] > at(&dead, "G")[1] + 20);
        let forge = (0..15).map(|i| at(&preview("forge", i as f32 * 0.05).unwrap(), "B")[0]).max().unwrap();
        assert!(forge > 180, "forge sparks from the space bar");
        let summon = (0..15).map(|i| at(&preview("summon", i as f32 * 0.05).unwrap(), "Caps")[1]).max().unwrap();
        assert!(summon > 140, "summon ring from Tab");
    }
}
