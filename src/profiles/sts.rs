//! Slay the Spire on a 60% board, in three layers (like `profiles::cs2` and `profiles::soh`):
//!
//! 1. Character, stance and room: in a fight, the whole board in your character's colour at about
//!    a quarter (Ironclad crimson, Silent emerald, Defect sapphire, Watcher violet), or your
//!    stance's (Calm blue, Wrath red-orange, Divinity gold); outside fights a warm campfire gold.
//! 2. Keys: your hand on 1–0 by card type (red attack, cyan skill, gold power, purple status and
//!    curse), dim when you can't play it; E pulsing white-gold when you're out of moves; Q, W, R
//!    your potion slots when they hold a usable potion.
//! 3. Events over (x, y, t): a metallic shield wave rising when you gain block and a faint border
//!    while you have block; a crimson bleed from the edges when hit, and a slow edge pulse under a
//!    quarter HP; an emerald wash rising when you heal, a golden fanfare when you win a fight; a
//!    slow crimson fade when you die.

use super::{mix, scale, spots, Spot};
use crate::gsi::sts::{CardType, Character, Event, Snapshot, Stance, Tracker};
use crate::overlay::Entry;
use std::time::Instant;

pub const IRONCLAD: [u8; 3] = [200, 20, 30];
pub const SILENT: [u8; 3] = [0, 190, 90];
pub const DEFECT: [u8; 3] = [30, 90, 230];
pub const WATCHER: [u8; 3] = [140, 60, 220];
const CALM: [u8; 3] = [60, 140, 255];
const WRATH: [u8; 3] = [255, 70, 0];
const DIVINITY: [u8; 3] = [255, 210, 60];
const CAMPFIRE: [u8; 3] = [255, 160, 50];
pub const CRIMSON: [u8; 3] = [200, 0, 30];
pub const SHIELD: [u8; 3] = [120, 190, 255];
pub const GOLD: [u8; 3] = [255, 190, 30];
pub const POTION: [u8; 3] = [230, 110, 255];
pub const LEVEL: f32 = 0.25;
pub const HAND: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];
pub const POTIONS: [&str; 3] = ["Q", "W", "R"];

pub fn character_colour(c: Character) -> [u8; 3] {
    match c {
        Character::Ironclad => IRONCLAD,
        Character::Silent => SILENT,
        Character::Defect => DEFECT,
        Character::Watcher => WATCHER,
        Character::Other => [200, 200, 200],
    }
}

pub fn card_colour(k: CardType) -> [u8; 3] {
    match k {
        CardType::Attack => [240, 30, 30],
        CardType::Skill => [0, 210, 230],
        CardType::Power => [255, 190, 0],
        CardType::Status | CardType::Curse => [150, 0, 200],
    }
}

/// A steady pseudo-random number for a key and a moment (fire flicker).
fn noise(led: u8, n: u32) -> f32 {
    let mut x = (led as u32).wrapping_mul(2654435761) ^ n.wrapping_mul(40503);
    x ^= x >> 13;
    x = x.wrapping_mul(1274126177);
    (x & 0xFFFF) as f32 / 65535.0
}

/// Calm: a slow tide of blues rolling across the board.
pub fn calm(k: &Spot, t: f32) -> [u8; 3] {
    let wave = 0.5 + 0.5 * (t * 1.1 - k.x * 5.0 + (k.y * 3.0 + t * 0.6).sin()).sin();
    scale(mix([20, 60, 170], [120, 200, 255], wave), 0.25 + 0.2 * wave)
}

/// Wrath: flickering fire, hottest at the bottom.
pub fn wrath(k: &Spot, t: f32) -> [u8; 3] {
    let f = (t * 14.0) as u32;
    let flick = noise(k.led, f) * (1.0 - (t * 14.0).fract()) + noise(k.led, f + 1) * (t * 14.0).fract();
    let heat = (0.25 + 0.75 * k.y) * (0.45 + 0.55 * flick);
    let c = if heat > 0.6 { mix([255, 90, 0], [255, 200, 40], (heat - 0.6) / 0.4) } else { mix([110, 0, 0], [255, 90, 0], heat / 0.6) };
    scale(c, 0.3 + 0.35 * heat)
}

/// Divinity: golden rays turning around the middle.
pub fn divinity(k: &Spot, t: f32) -> [u8; 3] {
    let (dx, dy) = (k.x - 0.5, (k.y - 0.5) * 0.45);
    let angle = dy.atan2(dx);
    let rays = 0.5 + 0.5 * (angle * 6.0 - t * 1.4).cos();
    let glow = (1.0 - (dx * dx + dy * dy).sqrt() / 0.55).max(0.0);
    scale(mix([200, 140, 20], [255, 245, 200], rays * 0.7 + glow * 0.3), 0.3 + 0.35 * rays.max(glow))
}

/// Layer 1.
fn base(tr: &Tracker, s: &Snapshot, k: &Spot, t: f32) -> [u8; 3] {
    if !s.in_combat {
        return scale(CAMPFIRE, LEVEL);
    }
    match tr.stance {
        Stance::Calm => calm(k, t),
        Stance::Wrath => wrath(k, t),
        Stance::Divinity => divinity(k, t),
        Stance::Neutral => scale(character_colour(s.character), LEVEL),
    }
}

fn stance_colour(st: Stance) -> [u8; 3] {
    match st {
        Stance::Calm => CALM,
        Stance::Wrath => WRATH,
        Stance::Divinity => DIVINITY,
        Stance::Neutral => [255, 255, 255],
    }
}

/// Layer 2, shared with Slay the Spire 2: the hand on 1–0, potions on Q W R, E when you're out
/// of moves.
pub fn hand_and_potions(hand: &[crate::gsi::sts::Card], potions: &[Option<bool>], out_of_moves: bool, k: &Spot, t: f32) -> Option<[u8; 3]> {
    if let Some(i) = HAND.iter().position(|id| *id == k.id) {
        return hand.get(i).map(|c| if c.can_play { card_colour(c.kind) } else { scale(card_colour(c.kind), 0.18) });
    }
    if let Some(i) = POTIONS.iter().position(|id| *id == k.id) {
        return match potions.get(i) {
            Some(Some(true)) => Some(POTION),
            _ => None,
        };
    }
    if k.id == "E" && out_of_moves {
        return Some(mix([60, 50, 20], [255, 240, 180], 0.5 + 0.5 * (t * 4.0).sin()));
    }
    None
}

fn key_state(s: &Snapshot, k: &Spot, t: f32) -> Option<[u8; 3]> {
    hand_and_potions(&s.hand, &s.potions, s.out_of_moves(), k, t)
}

/// How close a key is to the board's edge (1 on the edge).
pub fn edge(k: &Spot) -> f32 {
    ((k.x - 0.5).abs() * 2.0).max((k.y - 0.5).abs() * 2.0)
}

/// A band rising from the bottom row to the top over `secs`, `age` seconds in.
pub fn rising(k: &Spot, age: f32, secs: f32, width: f32) -> f32 {
    let front = 1.1 - age / secs * 1.3;
    (-((k.y - front) / width).powi(2)).exp()
}

/// After death: a slow crimson pulse that fades over four seconds.
pub fn death(k: &Spot, t: f32, since: f32) -> [u8; 3] {
    let pulse = 0.5 + 0.5 * (t * 1.1 + k.y * 2.0).sin();
    scale(mix([20, 0, 4], CRIMSON, pulse), (1.0 - since / 4.0).max(0.25))
}

/// What layer 3 draws over a key (both games): the state and how long ago each event was.
pub struct Fx {
    pub dead: bool,
    pub armoured: bool,
    pub low: bool,
    pub block: Option<f32>,
    pub hit: Option<f32>,
    pub heal: Option<f32>,
}

/// Layer 3's shared shaders: a faint shield border while you have block, the low-HP edge pulse,
/// the rising steel-blue shield wave, the crimson edge bleed and the rising emerald heal wash.
pub fn combat_fx(mut c: [u8; 3], k: &Spot, t: f32, fx: &Fx) -> [u8; 3] {
    if !fx.dead {
        if fx.armoured {
            c = mix(c, SHIELD, edge(k).powi(4) * 0.45);
        }
        if fx.low {
            c = mix(c, CRIMSON, edge(k).powi(3) * (0.35 + 0.35 * (t * 2.0).sin()));
        }
    }
    if let Some(age) = fx.block {
        c = mix(c, mix(SHIELD, [230, 240, 255], k.x), rising(k, age, 0.6, 0.18) * (1.0 - age / 0.8));
    }
    if let Some(age) = fx.hit {
        c = mix(c, CRIMSON, edge(k).powi(2) * (1.0 - age / 0.5));
    }
    if let Some(age) = fx.heal {
        c = mix(c, [0, 220, 110], rising(k, age, 0.8, 0.25) * (1.0 - age / 1.0));
    }
    c
}

pub fn render(tr: &Tracker, now: Instant, t: f32) -> Vec<Entry> {
    let Some(s) = tr.current(now) else { return Vec::new() };
    if !s.in_game && tr.dead_since.is_none() {
        return Vec::new(); // the main menu
    }
    let dead = tr.dead_since.map(|d| now.saturating_duration_since(d).as_secs_f32());
    let block = tr.since(Event::BlockGained, now, 0.8);
    let hit = tr.since(Event::Damage, now, 0.5);
    let heal = tr.since(Event::Heal, now, 1.0);
    let won = tr.since(Event::Victory, now, 1.8);
    let entered = tr.since(Event::StanceEntered, now, 0.7);
    let low = s.in_game && s.max_hp > 0 && s.hp > 0 && s.hp * 4 < s.max_hp;
    let fx = Fx { dead: dead.is_some(), armoured: s.in_combat && s.block > 0, low, block, hit, heal };
    spots().iter().map(|k| {
        let mut c = match dead {
            Some(since) => death(k, t, since),
            None => key_state(s, k, t).unwrap_or_else(|| base(tr, s, k, t)),
        };
        c = combat_fx(c, k, t, &fx);
        if let Some(age) = entered {
            // a burst from the middle in the stance's colour
            let d = ((k.x - 0.5).powi(2) + ((k.y - 0.5) * 0.6).powi(2)).sqrt();
            let ring = age / 0.7 * 0.7;
            let a = (-((d - ring) / 0.08).powi(2)).exp() * (1.0 - age / 0.7);
            c = mix(c, stance_colour(tr.stance), a);
        }
        if let Some(age) = won {
            c = mix(c, GOLD, rising(k, age, 1.2, 0.22) * (1.0 - (age - 1.2).max(0.0) / 0.6));
        }
        (k.led, c, 1.0)
    }).collect()
}

/// Made-up moments for previews and the Settings test buttons: ironclad, silent, defect,
/// watcher, calm, wrath, divinity, campfire, block, damage, no-moves, low-hp, heal, victory, death.
pub fn preview(scene: &str, at: f32) -> Option<Vec<Entry>> {
    use crate::gsi::sts::{sample, Snapshot};
    let hand: &[(&str, bool)] = &[("ATTACK", true), ("ATTACK", true), ("SKILL", true), ("POWER", true), ("CURSE", false)];
    let snap = |class: &str, room: &str, combat: bool, hp: i64, block: i64, energy: i64, stance: &str, hand: &[(&str, bool)]| {
        Snapshot::from_json(&sample(class, room, combat, hp, block, energy, stance, hand))
    };
    let (before, after) = match scene {
        "ironclad" | "silent" | "defect" | "watcher" => {
            let class = match scene { "ironclad" => "IRONCLAD", "silent" => "THE_SILENT", "defect" => "DEFECT", _ => "WATCHER" };
            let s = snap(class, "MonsterRoom", true, 70, 0, 3, "", hand)?;
            (s.clone(), s)
        }
        // from no stance into one: the burst, then the stance's own effect
        "calm" | "wrath" | "divinity" => (snap("WATCHER", "MonsterRoom", true, 70, 0, 3, "Neutral", hand)?,
                                          snap("WATCHER", "MonsterRoom", true, 70, 0, 3, scene, hand)?),
        "campfire" => {
            let s = snap("IRONCLAD", "RestRoom", false, 70, 0, 0, "", &[])?;
            (s.clone(), s)
        }
        "block" => (snap("IRONCLAD", "MonsterRoom", true, 70, 0, 3, "", hand)?, snap("IRONCLAD", "MonsterRoom", true, 70, 8, 2, "", &hand[1..])?),
        "damage" => (snap("IRONCLAD", "MonsterRoom", true, 70, 0, 3, "", hand)?, snap("IRONCLAD", "MonsterRoom", true, 58, 0, 3, "", hand)?),
        "no-moves" => {
            let s = snap("THE_SILENT", "MonsterRoom", true, 70, 0, 0, "", &[("ATTACK", false), ("SKILL", false)])?;
            (s.clone(), s)
        }
        "low-hp" => {
            let s = snap("DEFECT", "MonsterRoomElite", true, 15, 0, 2, "", hand)?;
            (s.clone(), s)
        }
        "heal" => (snap("IRONCLAD", "RestRoom", false, 40, 0, 0, "", &[])?, snap("IRONCLAD", "RestRoom", false, 64, 0, 0, "", &[])?),
        "victory" => (snap("IRONCLAD", "MonsterRoomBoss", true, 50, 0, 1, "", hand)?, snap("IRONCLAD", "MonsterRoomBoss", false, 50, 0, 0, "", &[])?),
        "death" => {
            let s = snap("IRONCLAD", "MonsterRoom", true, 5, 0, 1, "", hand)?;
            let mut d = s.clone();
            d.game_over = Some(false);
            d.hp = 0;
            (s, d)
        }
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

    fn at(l: &[Entry], id: &str) -> [u8; 3] {
        let led = crate::protocol::key_by_id(id).unwrap().led;
        l.iter().find(|e| e.0 == led).unwrap().1
    }

    #[test]
    fn base_follows_character_stance_and_room() {
        assert_eq!(at(&preview("ironclad", 0.0).unwrap(), "G"), scale(IRONCLAD, LEVEL));
        assert_eq!(at(&preview("watcher", 0.0).unwrap(), "G"), scale(WATCHER, LEVEL));
        // the stances move: blue tide, fire, golden rays
        for t in [1.0, 2.3, 3.7] {
            let [r, g, b] = at(&preview("calm", t).unwrap(), "G");
            assert!(b > r + 30 && b > g, "calm {:?}", [r, g, b]);
            let [r, g, b] = at(&preview("wrath", t).unwrap(), "G");
            assert!(r > g + 20 && r > b + 40, "wrath {:?}", [r, g, b]);
            let [r, g, b] = at(&preview("divinity", t).unwrap(), "G");
            assert!(r > b + 20 && g > b, "divinity {:?}", [r, g, b]);
        }
        assert_ne!(at(&preview("calm", 1.0).unwrap(), "G"), at(&preview("calm", 2.0).unwrap(), "G"), "calm moves");
        assert_ne!(at(&preview("wrath", 1.0).unwrap(), "G"), at(&preview("wrath", 1.03).unwrap(), "G"), "fire flickers");
        // entering a stance bursts out from the middle in its colour
        let burst = |scene: &str| {
            (0..20).map(|i| preview(scene, i as f32 * 0.03).unwrap()).map(|l| at(&l, "Y")[0] as u32).max().unwrap()
        };
        assert!(burst("divinity") > 200);
        assert_eq!(at(&preview("campfire", 0.0).unwrap(), "G"), scale(CAMPFIRE, LEVEL));
    }

    #[test]
    fn hand_potions_and_end_turn() {
        let l = preview("silent", 0.0).unwrap();
        assert_eq!(at(&l, "1"), card_colour(CardType::Attack));
        assert_eq!(at(&l, "3"), card_colour(CardType::Skill));
        assert_eq!(at(&l, "4"), card_colour(CardType::Power));
        assert_eq!(at(&l, "5"), scale(card_colour(CardType::Curse), 0.18), "unplayable: dim");
        assert_eq!(at(&l, "6"), scale(SILENT, LEVEL), "no 6th card");
        assert_eq!(at(&l, "Q"), [230, 110, 255]);
        assert_eq!(at(&l, "W"), scale(SILENT, LEVEL), "empty potion slot");
        assert_eq!(at(&l, "E"), scale(SILENT, LEVEL), "moves left");
        let stuck = preview("no-moves", 0.4).unwrap();
        assert!(at(&stuck, "E")[0] > 150, "{:?}", at(&stuck, "E"));
    }

    #[test]
    fn event_shaders() {
        let b = preview("block", 0.1).unwrap();
        assert!(at(&b, "Space")[2] > 150, "the shield rises from the bottom: {:?}", at(&b, "Space"));
        let hit = preview("damage", 0.05).unwrap();
        assert!(at(&hit, "Esc")[0] > 120 && at(&hit, "G")[0] < 120);
        let low = preview("low-hp", 0.8).unwrap();
        assert!(at(&low, "Esc")[0] > at(&low, "G")[0] + 30, "low HP edge pulse: {:?}", at(&low, "Esc"));
        let won = preview("victory", 0.2).unwrap();
        assert!(at(&won, "Space")[0] > 150 && at(&won, "Space")[1] > 100);
        let dead = preview("death", 0.5).unwrap();
        assert!(at(&dead, "G")[0] > at(&dead, "G")[1] + 20);
        assert!(preview("nope", 0.0).is_none());
    }
}
