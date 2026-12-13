//! Ship of Harkinian game state, from the save data KludgeKit reads (`crate::soh` finds it):
//! hearts, magic, rupees, tunic, C-button items, time of day and the kind of scene, plus
//! one-shot events found by comparing one read with the next (damage, healing, a new item,
//! death). Only stable save-data fields; nothing that moves between SoH versions.

use std::time::{Duration, Instant};

/// No read for this long (the game closed, or the save data was lost): back to the profile.
pub const STALE: Duration = Duration::from_secs(2);

// Where things are in SoH's SaveContext (its ItemEquips is 0x12 bytes, moving what follows).
const ENTRANCE_AT: usize = 0x00;
const DAY_TIME_AT: usize = 0x0C;
const CAPACITY_AT: usize = 0x2E;
const HEALTH_AT: usize = 0x30;
const MAGIC_LEVEL_AT: usize = 0x32;
const MAGIC_AT: usize = 0x33;
const RUPEES_AT: usize = 0x34;
const MAGIC_ACQUIRED_AT: usize = 0x3A;
const BUTTONS_AT: usize = 0x78; // equips.buttonItems: B, C-left, C-down, C-right
const EQUIPMENT_AT: usize = 0x88; // equips.equipment: tunic in bits 8-11
const ITEMS_AT: usize = 0x8C; // inventory.items[24]
const AMMO_AT: usize = 0xA4; // inventory.ammo[16]
const UPGRADES_AT: usize = 0xB8;
const QUEST_AT: usize = 0xBC;
/// Bytes of save data a snapshot needs.
pub const NEEDS: usize = 0xC0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tunic {
    Kokiri,
    Goron,
    Zora,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneType {
    Overworld,
    Dungeon,
    Boss,
}

/// The kind of scene an entrance leads to.
pub fn scene_type(entrance: u16) -> SceneType {
    let scene = super::soh_scenes::ENTRANCE_SCENE.get(entrance as usize).copied().unwrap_or(255);
    match scene {
        0x11..=0x19 | 0x4F => SceneType::Boss,      // Gohma … Ganondorf, Ganon
        0x00..=0x0F | 0x1A => SceneType::Dungeon,   // the dungeons, Ganon's castle and tower
        _ => SceneType::Overworld,
    }
}

/// An item on a C-button and whether it can be used now (ammo, magic).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CButton {
    pub item: u8,
    pub usable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub hearts: f32,
    pub max_hearts: f32,
    pub magic: u8,
    /// the meter's size: 0, 48 or 96
    pub magic_size: u8,
    pub rupees: i16,
    pub tunic: Tunic,
    /// C-left, C-down, C-right
    pub c_buttons: [Option<CButton>; 3],
    pub time_of_day: u16,
    pub entrance: u16,
    pub scene: SceneType,
    // for finding new items
    pub capacity: i16,
    pub items: [u8; 24],
    pub upgrades: u32,
    pub quest: u32,
}

/// Inventory slot whose ammo an item uses.
fn ammo_slot(item: u8) -> Option<usize> {
    Some(match item {
        0x00 => 0,                      // Deku stick
        0x01 => 1,                      // Deku nut
        0x02 => 2,                      // bombs
        0x03 | 0x04 | 0x0C | 0x12 => 3, // bow and magic arrows
        0x06 => 6,                      // slingshot
        0x09 => 8,                      // bombchus
        0x10 => 14,                     // magic beans
        _ => return None,
    })
}

/// Magic an item needs (0 = none).
fn magic_cost(item: u8) -> u8 {
    match item {
        0x05 | 0x0D => 6, // Din's Fire, Farore's Wind
        0x13 => 12,       // Nayru's Love
        0x0F => 1,        // Lens of Truth (drains while on)
        0x04 | 0x0C => 4, // fire, ice arrows
        0x12 => 8,        // light arrows
        _ => 0,
    }
}

impl Snapshot {
    /// From save data (at least `NEEDS` bytes, from the start of gSaveContext).
    pub fn from_save(b: &[u8]) -> Option<Snapshot> {
        if b.len() < NEEDS {
            return None;
        }
        let i16_at = |o: usize| i16::from_le_bytes([b[o], b[o + 1]]);
        let u32_at = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let capacity = i16_at(CAPACITY_AT);
        let health = i16_at(HEALTH_AT);
        if !(16..=320).contains(&capacity) || !(0..=capacity).contains(&health) {
            return None;
        }
        let magic_size = if b[MAGIC_ACQUIRED_AT] != 0 { (b[MAGIC_LEVEL_AT].min(2)) * 48 } else { 0 };
        let magic = (b[MAGIC_AT] as i8).max(0) as u8;
        let equipment = u16::from_le_bytes([b[EQUIPMENT_AT], b[EQUIPMENT_AT + 1]]);
        let tunic = match (equipment >> 8) & 0xF {
            2 => Tunic::Goron,
            3 => Tunic::Zora,
            _ => Tunic::Kokiri,
        };
        let mut items = [0u8; 24];
        items.copy_from_slice(&b[ITEMS_AT..ITEMS_AT + 24]);
        let ammo = |slot: usize| b[AMMO_AT + slot] as i8;
        let mut c_buttons = [None; 3];
        for (i, c) in c_buttons.iter_mut().enumerate() {
            let item = b[BUTTONS_AT + 1 + i];
            if item == 0xFF || item >= 0x80 {
                continue;
            }
            let has_ammo = ammo_slot(item).map(|s| ammo(s) > 0).unwrap_or(true);
            let cost = magic_cost(item);
            let has_magic = cost == 0 || (magic_size > 0 && magic >= cost);
            *c = Some(CButton { item, usable: has_ammo && has_magic });
        }
        let entrance = u16::from_le_bytes([b[ENTRANCE_AT], b[ENTRANCE_AT + 1]]);
        Some(Snapshot {
            hearts: health as f32 / 16.0,
            max_hearts: capacity as f32 / 16.0,
            magic,
            magic_size,
            rupees: i16_at(RUPEES_AT),
            tunic,
            c_buttons,
            time_of_day: u16::from_le_bytes([b[DAY_TIME_AT], b[DAY_TIME_AT + 1]]),
            entrance,
            scene: scene_type(entrance),
            capacity,
            items,
            upgrades: u32_at(UPGRADES_AT),
            quest: u32_at(QUEST_AT),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Damage,
    Heal,
    ItemGet,
    Death,
}

/// Bottle slots: what's in them changes all the time; only a new bottle counts.
const BOTTLES: std::ops::Range<usize> = 18..22;

/// Something new in the inventory: an item in an empty slot (or a different one, like the
/// Longshot after the Hookshot), a quest item or song, an upgrade, a heart container.
pub fn new_item(prev: &Snapshot, cur: &Snapshot) -> bool {
    let slot_new = (0..24).any(|i| {
        let (a, b) = (prev.items[i], cur.items[i]);
        if BOTTLES.contains(&i) {
            a == 0xFF && b != 0xFF
        } else {
            b != 0xFF && b != a
        }
    });
    slot_new || (cur.quest & !prev.quest) != 0 || cur.upgrades > prev.upgrades || cur.capacity > prev.capacity
}

pub fn events(prev: &Snapshot, cur: &Snapshot) -> Vec<Event> {
    let mut out = Vec::new();
    if cur.hearts <= 0.0 && prev.hearts > 0.0 {
        out.push(Event::Death);
    } else if cur.capacity == prev.capacity && prev.hearts > 0.0 {
        if cur.hearts < prev.hearts {
            out.push(Event::Damage);
        } else if cur.hearts > prev.hearts {
            out.push(Event::Heal);
        }
    }
    if new_item(prev, cur) {
        out.push(Event::ItemGet);
    }
    out
}

/// Follows the reads: the latest snapshot, recent events, and death until you're back.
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
                if e == Event::Death {
                    self.dead_since = Some(now);
                }
                self.recent.push((e, now));
            }
        }
        if s.hearts > 0.0 {
            self.dead_since = None;
        }
        self.recent.retain(|(_, t)| now.saturating_duration_since(*t) < Duration::from_secs(3));
        self.last = Some((s, now));
    }

    pub fn current(&self, now: Instant) -> Option<&Snapshot> {
        self.last.as_ref().filter(|(_, at)| now.saturating_duration_since(*at) < STALE).map(|(s, _)| s)
    }

    /// Seconds since the latest event of a kind, within `within` seconds.
    pub fn since(&self, e: Event, now: Instant, within: f32) -> Option<f32> {
        self.recent.iter().rev().find(|(x, _)| *x == e)
            .map(|(_, at)| now.saturating_duration_since(*at).as_secs_f32()).filter(|a| *a < within)
    }
}

/// Save data for tests and previews: hearts in sixteenths, the C-buttons, and so on.
pub fn sample(health: i16, capacity: i16, tunic: u16, c: [u8; 3], day_time: u16, entrance: u16) -> Vec<u8> {
    let mut b = vec![0u8; NEEDS];
    b[ENTRANCE_AT..ENTRANCE_AT + 2].copy_from_slice(&entrance.to_le_bytes());
    b[DAY_TIME_AT..DAY_TIME_AT + 2].copy_from_slice(&day_time.to_le_bytes());
    b[CAPACITY_AT..CAPACITY_AT + 2].copy_from_slice(&capacity.to_le_bytes());
    b[HEALTH_AT..HEALTH_AT + 2].copy_from_slice(&health.to_le_bytes());
    b[MAGIC_LEVEL_AT] = 1;
    b[MAGIC_AT] = 48;
    b[MAGIC_ACQUIRED_AT] = 1;
    b[RUPEES_AT..RUPEES_AT + 2].copy_from_slice(&99i16.to_le_bytes());
    b[BUTTONS_AT] = 0x3B; // Kokiri sword on B
    b[BUTTONS_AT + 1..BUTTONS_AT + 4].copy_from_slice(&c);
    b[EQUIPMENT_AT..EQUIPMENT_AT + 2].copy_from_slice(&(0x0011 | (tunic << 8)).to_le_bytes());
    for i in 0..24 {
        b[ITEMS_AT + i] = 0xFF;
    }
    b[ITEMS_AT + 2] = 0x02; // bombs
    b[ITEMS_AT + 7] = 0x08; // Ocarina of Time
    b[AMMO_AT + 2] = 10;
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_save_fields() {
        let b = sample(40, 96, 2, [0x08, 0x02, 0x05], 0x8000, 0x0000);
        let s = Snapshot::from_save(&b).unwrap();
        assert_eq!((s.hearts, s.max_hearts, s.tunic, s.magic_size), (2.5, 6.0, Tunic::Goron, 48));
        assert_eq!(s.c_buttons[0], Some(CButton { item: 0x08, usable: true }));
        assert_eq!(s.c_buttons[1], Some(CButton { item: 0x02, usable: true }));
        assert_eq!(s.c_buttons[2], Some(CButton { item: 0x05, usable: true }));
        assert_eq!(s.scene, SceneType::Dungeon); // entrance 0: the Deku Tree
        let mut empty = b.clone();
        empty[AMMO_AT + 2] = 0;
        empty[MAGIC_AT] = 3;
        let s = Snapshot::from_save(&empty).unwrap();
        assert!(!s.c_buttons[1].unwrap().usable && !s.c_buttons[2].unwrap().usable, "no bombs, no magic");
        assert!(Snapshot::from_save(&b[..0x40]).is_none());
    }

    #[test]
    fn scene_types() {
        assert_eq!(scene_type(0x0000), SceneType::Dungeon); // Deku Tree
        assert_eq!(scene_type(0x000C), SceneType::Boss);    // Phantom Ganon's room
        assert_eq!(scene_type(0x00CD), SceneType::Overworld); // Hyrule Field
        assert_eq!(scene_type(0xFFFF), SceneType::Overworld);
    }

    #[test]
    fn events_between_reads() {
        let t0 = Instant::now();
        let base = sample(96, 96, 1, [0xFF; 3], 0x8000, 0x00CD);
        let snap = |f: &dyn Fn(&mut Vec<u8>)| {
            let mut b = base.clone();
            f(&mut b);
            Snapshot::from_save(&b).unwrap()
        };
        let full = snap(&|_| {});
        let hurt = snap(&|b| b[HEALTH_AT] = 64);
        assert_eq!(events(&full, &hurt), vec![Event::Damage]);
        assert_eq!(events(&hurt, &full), vec![Event::Heal]);
        let dead = snap(&|b| b[HEALTH_AT] = 0);
        assert_eq!(events(&hurt, &dead), vec![Event::Death]);
        let hookshot = snap(&|b| b[ITEMS_AT + 9] = 0x0A);
        assert_eq!(events(&full, &hookshot), vec![Event::ItemGet]);
        let song = snap(&|b| b[QUEST_AT] = 0x40);
        assert_eq!(events(&full, &song), vec![Event::ItemGet]);
        let container = snap(&|b| {
            b[CAPACITY_AT] = 112;
            b[HEALTH_AT] = 112;
        });
        assert_eq!(events(&full, &container), vec![Event::ItemGet]);
        // a fairy in a bottle you already have isn't a new item
        let bottle = snap(&|b| b[ITEMS_AT + 18] = 0x14);
        let fairy = snap(&|b| b[ITEMS_AT + 18] = 0x18);
        assert!(events(&bottle, &fairy).is_empty());
        // dead until hearts come back
        let mut tr = Tracker::default();
        tr.update(hurt.clone(), t0);
        tr.update(dead.clone(), t0);
        assert!(tr.dead_since.is_some());
        tr.update(dead, t0);
        assert!(tr.dead_since.is_some());
        tr.update(full, t0);
        assert!(tr.dead_since.is_none());
        assert!(tr.current(t0 + STALE).is_none());
    }
}
