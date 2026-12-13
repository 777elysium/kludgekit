//! Slay the Spire game state, from CommunicationMod's JSON (one object per line on KludgeKit's
//! stdin; `crate::spire` runs that connection): character, room, HP, block, energy, stance, hand,
//! potions and orbs, plus one-shot events found by comparing one state with the next (damage,
//! block, a card played, healing, a won fight, death).

use crate::json::Json;
use std::time::{Duration, Instant};

/// CommunicationMod only sends when the game waits for you, so quiet stretches are normal; the
/// connection ending (the game closed) is what releases the keyboard. This only guards against
/// a game that hangs.
pub const STALE: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Character {
    Ironclad,
    Silent,
    Defect,
    Watcher,
    Other,
}

impl Character {
    pub fn from(class: &str) -> Character {
        match class {
            "IRONCLAD" => Character::Ironclad,
            "THE_SILENT" => Character::Silent,
            "DEFECT" => Character::Defect,
            "WATCHER" => Character::Watcher,
            _ => Character::Other,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Character::Ironclad => "Ironclad",
            Character::Silent => "Silent",
            Character::Defect => "Defect",
            Character::Watcher => "Watcher",
            Character::Other => "?",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    Monster,
    Elite,
    Boss,
    Rest,
    Shop,
    Event,
    Treasure,
    Other,
}

impl Room {
    fn from(name: &str) -> Room {
        match name {
            "MonsterRoom" => Room::Monster,
            "MonsterRoomElite" => Room::Elite,
            "MonsterRoomBoss" => Room::Boss,
            "RestRoom" => Room::Rest,
            "ShopRoom" => Room::Shop,
            "EventRoom" => Room::Event,
            "TreasureRoom" | "TreasureRoomBoss" => Room::Treasure,
            _ => Room::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stance {
    Neutral,
    Calm,
    Wrath,
    Divinity,
}

impl Stance {
    fn from(s: &str) -> Stance {
        match s.to_ascii_lowercase().as_str() {
            "calm" => Stance::Calm,
            "wrath" => Stance::Wrath,
            "divinity" => Stance::Divinity,
            _ => Stance::Neutral,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardType {
    Attack,
    Skill,
    Power,
    Status,
    Curse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Card {
    pub kind: CardType,
    pub can_play: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub in_game: bool,
    pub character: Character,
    pub room: Room,
    pub in_combat: bool,
    pub hp: i64,
    pub max_hp: i64,
    pub block: i64,
    pub energy: i64,
    /// the most energy seen this turn (CommunicationMod doesn't say the maximum)
    pub max_energy: i64,
    pub stance: Stance,
    pub hand: Vec<Card>,
    /// each potion slot: Some(usable) when it holds a potion
    pub potions: Vec<Option<bool>>,
    pub orbs: Vec<String>,
    /// on the game-over screen: Some(true) won the run, Some(false) died
    pub game_over: Option<bool>,
}

fn int(v: Option<&Json>) -> i64 {
    v.and_then(|v| v.int()).unwrap_or(0)
}

impl Snapshot {
    /// One CommunicationMod message (`{"in_game": …, "game_state": {…}}`).
    pub fn from_json(j: &Json) -> Option<Snapshot> {
        if j.get("in_game").is_none() && j.get("game_state").is_none() {
            return None;
        }
        let mut s = Snapshot {
            in_game: j.get("in_game").and_then(|v| v.boolean()).unwrap_or(false),
            character: Character::Other,
            room: Room::Other,
            in_combat: false,
            hp: 0,
            max_hp: 0,
            block: 0,
            energy: 0,
            max_energy: 0,
            stance: Stance::Neutral,
            hand: Vec::new(),
            potions: Vec::new(),
            orbs: Vec::new(),
            game_over: None,
        };
        let Some(g) = j.get("game_state") else { return Some(s) };
        s.character = Character::from(g.get("class").and_then(|v| v.str()).unwrap_or(""));
        s.room = Room::from(g.get("room_type").and_then(|v| v.str()).unwrap_or(""));
        s.hp = int(g.get("current_hp"));
        s.max_hp = int(g.get("max_hp"));
        if g.get("screen_type").and_then(|v| v.str()) == Some("GAME_OVER") {
            s.game_over = Some(g.get("screen_state").and_then(|st| st.get("victory")).and_then(|v| v.boolean()).unwrap_or(false));
        }
        if let Some(Json::Arr(ps)) = g.get("potions") {
            s.potions = ps.iter().map(|p| {
                let empty = p.get("id").and_then(|v| v.str()) == Some("Potion Slot");
                (!empty).then(|| p.get("can_use").and_then(|v| v.boolean()).unwrap_or(false))
            }).collect();
        }
        let combat = g.get("room_phase").and_then(|v| v.str()) == Some("COMBAT");
        if let Some(c) = g.get("combat_state").filter(|_| combat) {
            s.in_combat = true;
            if let Some(p) = c.get("player") {
                s.block = int(p.get("block"));
                s.energy = int(p.get("energy"));
                if p.get("current_hp").is_some() {
                    s.hp = int(p.get("current_hp"));
                    s.max_hp = int(p.get("max_hp")).max(s.max_hp);
                }
                // not in CommunicationMod itself; a fork or a test may send it
                s.stance = Stance::from(p.get("stance").and_then(|v| v.str()).unwrap_or(""));
                if let Some(Json::Arr(orbs)) = p.get("orbs") {
                    s.orbs = orbs.iter().filter_map(|o| o.get("id").and_then(|v| v.str()).map(String::from))
                        .filter(|id| id != "Empty").collect();
                }
            }
            if let Some(Json::Arr(hand)) = c.get("hand") {
                s.hand = hand.iter().map(|card| Card {
                    kind: match card.get("type").and_then(|v| v.str()).unwrap_or("") {
                        "ATTACK" => CardType::Attack,
                        "SKILL" => CardType::Skill,
                        "POWER" => CardType::Power,
                        "CURSE" => CardType::Curse,
                        _ => CardType::Status,
                    },
                    can_play: card.get("is_playable").and_then(|v| v.boolean()).unwrap_or(false),
                }).collect();
            }
        }
        s.max_energy = s.energy;
        Some(s)
    }

    /// Nothing left to do this turn: no energy, or no card you can play.
    pub fn out_of_moves(&self) -> bool {
        self.in_combat && (self.energy == 0 || !self.hand.iter().any(|c| c.can_play))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Damage,
    BlockGained,
    CardPlayed,
    Heal,
    Victory,
    Death,
}

pub fn events(prev: &Snapshot, cur: &Snapshot) -> Vec<Event> {
    let mut out = Vec::new();
    if cur.game_over == Some(false) && prev.game_over != Some(false) {
        out.push(Event::Death);
        return out;
    }
    if !(prev.in_game && cur.in_game) {
        return out;
    }
    if cur.max_hp > 0 && prev.max_hp > 0 {
        if cur.hp < prev.hp {
            out.push(if cur.hp <= 0 { Event::Death } else { Event::Damage });
        } else if cur.hp > prev.hp {
            out.push(Event::Heal);
        }
    }
    if cur.in_combat && prev.in_combat {
        if cur.block > prev.block {
            out.push(Event::BlockGained);
        }
        // one card fewer in hand and no less energy spent than before: a card played (the
        // end of a turn empties the whole hand)
        if cur.hand.len() + 1 == prev.hand.len() && cur.energy <= prev.energy {
            out.push(Event::CardPlayed);
        }
    }
    if prev.in_combat && !cur.in_combat && cur.hp > 0 {
        out.push(Event::Victory);
    }
    if cur.game_over == Some(true) && prev.game_over != Some(true) {
        out.push(Event::Victory);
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
    pub fn update(&mut self, mut s: Snapshot, now: Instant) {
        if let Some((prev, _)) = &self.last {
            // the most energy seen this turn stands for the turn's maximum
            if s.in_combat && prev.in_combat && s.hand.len() <= prev.hand.len() + 1 {
                s.max_energy = s.max_energy.max(prev.max_energy);
            }
            for e in events(prev, &s) {
                if e == Event::Death {
                    self.dead_since = Some(now);
                }
                self.recent.push((e, now));
            }
        }
        if s.in_game && s.hp > 0 && s.game_over.is_none() {
            self.dead_since = None;
        }
        self.recent.retain(|(_, t)| now.saturating_duration_since(*t) < Duration::from_secs(3));
        self.last = Some((s, now));
    }

    pub fn current(&self, now: Instant) -> Option<&Snapshot> {
        self.last.as_ref().filter(|(_, at)| now.saturating_duration_since(*at) < STALE).map(|(s, _)| s)
    }

    pub fn since(&self, e: Event, now: Instant, within: f32) -> Option<f32> {
        self.recent.iter().rev().find(|(x, _)| *x == e)
            .map(|(_, at)| now.saturating_duration_since(*at).as_secs_f32()).filter(|a| *a < within)
    }
}

/// A CommunicationMod message for tests, previews and the Settings test buttons.
#[allow(clippy::too_many_arguments)]
pub fn sample(class: &str, room: &str, combat: bool, hp: i64, block: i64, energy: i64, stance: &str, hand: &[(&str, bool)]) -> Json {
    let cards: Vec<String> = hand.iter().map(|(t, p)| format!(r#"{{"type":"{}","is_playable":{}}}"#, t, p)).collect();
    let combat_state = if combat {
        format!(r#","combat_state":{{"player":{{"current_hp":{hp},"max_hp":80,"block":{block},"energy":{energy},"stance":"{stance}",
          "orbs":[{{"id":"Lightning"}}]}},"hand":[{}],"monsters":[]}}"#, cards.join(","))
    } else {
        String::new()
    };
    crate::json::parse(&format!(r#"{{"in_game":true,"game_state":{{"class":"{class}","room_type":"{room}","room_phase":"{}",
      "current_hp":{hp},"max_hp":80,"screen_type":"NONE",
      "potions":[{{"id":"Fire Potion","can_use":true}},{{"id":"Potion Slot","can_use":false}},{{"id":"Block Potion","can_use":true}}]{combat_state}}}}}"#,
      if combat { "COMBAT" } else { "EVENT" })).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_communicationmod_state() {
        let j = sample("WATCHER", "MonsterRoomBoss", true, 50, 7, 2, "Wrath", &[("ATTACK", true), ("CURSE", false)]);
        let s = Snapshot::from_json(&j).unwrap();
        assert_eq!((s.character, s.room, s.in_combat, s.hp, s.block, s.energy, s.stance),
                   (Character::Watcher, Room::Boss, true, 50, 7, 2, Stance::Wrath));
        assert_eq!(s.hand, vec![Card { kind: CardType::Attack, can_play: true }, Card { kind: CardType::Curse, can_play: false }]);
        assert_eq!(s.potions, vec![Some(true), None, Some(true)]);
        assert_eq!(s.orbs, vec!["Lightning".to_string()]);
        assert!(!s.out_of_moves());
        let none = Snapshot::from_json(&sample("IRONCLAD", "MonsterRoom", true, 50, 0, 0, "", &[("ATTACK", true)])).unwrap();
        assert!(none.out_of_moves(), "no energy");
        assert!(Snapshot::from_json(&crate::json::parse(r#"{"other":1}"#).unwrap()).is_none());
    }

    #[test]
    fn events_between_states() {
        let snap = |hp, block, energy, hand: &[(&str, bool)], combat| {
            Snapshot::from_json(&sample("DEFECT", "MonsterRoom", combat, hp, block, energy, "", hand)).unwrap()
        };
        let a = snap(60, 0, 3, &[("ATTACK", true), ("SKILL", true)], true);
        let b = snap(60, 5, 2, &[("ATTACK", true)], true);
        assert_eq!(events(&a, &b), vec![Event::BlockGained, Event::CardPlayed]);
        let hit = snap(52, 0, 3, &[("ATTACK", true)], true);
        assert_eq!(events(&b, &hit), vec![Event::Damage]);
        let won = snap(52, 0, 0, &[], false);
        assert_eq!(events(&hit, &won), vec![Event::Victory]);
        let rest = snap(70, 0, 0, &[], false);
        assert_eq!(events(&won, &rest), vec![Event::Heal]);
        let mut over = rest.clone();
        over.game_over = Some(false);
        assert_eq!(events(&rest, &over), vec![Event::Death]);
        let mut t = Tracker::default();
        let t0 = Instant::now();
        t.update(rest.clone(), t0);
        t.update(over, t0);
        assert!(t.dead_since.is_some());
        t.update(rest, t0);
        assert!(t.dead_since.is_none(), "a new run");
    }
}
