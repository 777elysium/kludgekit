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
    /// Slay the Spire 2
    Regent,
    Necrobinder,
    Other,
}

impl Character {
    pub fn from(class: &str) -> Character {
        match class {
            "IRONCLAD" => Character::Ironclad,
            "THE_SILENT" => Character::Silent,
            "DEFECT" => Character::Defect,
            "WATCHER" => Character::Watcher,
            "REGENT" => Character::Regent,
            "NECROBINDER" => Character::Necrobinder,
            _ => Character::Other,
        }
    }
    /// Slay the Spire 2's character titles ("The Ironclad", "The Regent"…)
    pub fn from_title(title: &str) -> Character {
        let t = title.to_ascii_lowercase();
        let t = t.trim_start_matches("the ").trim();
        match t {
            "ironclad" => Character::Ironclad,
            "silent" => Character::Silent,
            "defect" => Character::Defect,
            "watcher" => Character::Watcher,
            "regent" => Character::Regent,
            "necrobinder" => Character::Necrobinder,
            _ => Character::Other,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Character::Ironclad => "Ironclad",
            Character::Silent => "Silent",
            Character::Defect => "Defect",
            Character::Watcher => "Watcher",
            Character::Regent => "Regent",
            Character::Necrobinder => "Necrobinder",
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub kind: CardType,
    pub can_play: bool,
    /// the game's card id ("Eruption", "ClearTheMind"…), lower case without spaces
    pub id: String,
}

fn card_id(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

/// The stance a Watcher card puts you in when played (from the stance it's played in).
pub fn stance_after(card: &str, now: Stance) -> Option<Stance> {
    Some(match card {
        "eruption" | "tantrum" | "crescendo" => Stance::Wrath,
        "indignation" if now != Stance::Wrath => Stance::Wrath,
        "vigilance" | "clearthemind" | "tranquility" | "meditate" => Stance::Calm,
        "innerpeace" if now != Stance::Calm => Stance::Calm,
        "emptybody" | "emptyfist" | "emptymind" => Stance::Neutral,
        "blasphemy" => Stance::Divinity,
        _ => return None,
    })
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
    /// the stance, when the state says it (CommunicationMod doesn't; `Tracker::stance` follows it)
    pub stance: Option<Stance>,
    /// the Watcher's Mantra, while she has some
    pub mantra: Option<i64>,
    /// the fight's turn number
    pub turn: i64,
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
    /// A state from the STS2MCP mod for Slay the Spire 2 (`GET /api/v1/singleplayer`).
    pub fn from_sts2(j: &Json) -> Option<Snapshot> {
        let state = j.get("state_type")?.str()?;
        let mut s = Snapshot::from_json(&crate::json::parse(r#"{"in_game":false}"#)?)?;
        if state == "menu" {
            return Some(s);
        }
        s.in_game = true;
        let Some(p) = j.get("player") else { return Some(s) };
        s.character = Character::from_title(p.get("character").and_then(|v| v.str()).unwrap_or(""));
        s.hp = int(p.get("hp"));
        s.max_hp = int(p.get("max_hp"));
        s.block = int(p.get("block"));
        s.room = match state {
            "monster" => Room::Monster,
            "elite" => Room::Elite,
            "boss" => Room::Boss,
            "rest_site" => Room::Rest,
            "shop" | "fake_merchant" => Room::Shop,
            "event" => Room::Event,
            "treasure" => Room::Treasure,
            _ => Room::Other,
        };
        if state == "game_over" {
            s.game_over = Some(s.hp > 0);
        }
        // a slot for each of the belt's spaces; the potions say which they're in
        let slots = int(p.get("max_potion_slots")).clamp(0, 10) as usize;
        s.potions = vec![None; slots];
        if let Some(Json::Arr(ps)) = p.get("potions") {
            for (i, pot) in ps.iter().enumerate() {
                let slot = pot.get("slot").and_then(|v| v.int()).map(|n| n as usize).unwrap_or(i);
                if slot >= s.potions.len() {
                    s.potions.resize(slot + 1, None);
                }
                s.potions[slot] = Some(pot.get("can_use_in_combat").and_then(|v| v.boolean()).unwrap_or(false));
            }
        }
        if let Some(Json::Arr(powers)) = p.get("status") {
            let id = |pw: &Json| pw.get("id").and_then(|v| v.str()).unwrap_or("").to_ascii_lowercase();
            s.mantra = powers.iter().find(|pw| id(pw) == "mantra").map(|pw| int(pw.get("amount")));
            for pw in powers {
                let st = match id(pw).as_str() {
                    "calm" | "calmstance" | "calm_stance" => Some(Stance::Calm),
                    "wrath" | "wrathstance" | "wrath_stance" => Some(Stance::Wrath),
                    "divinity" | "divinitystance" | "divinity_stance" => Some(Stance::Divinity),
                    _ => None,
                };
                if st.is_some() {
                    s.stance = st;
                }
            }
        }
        // the combat-only fields are there while a fight is on (card choices mid-fight too)
        if p.get("energy").is_some() {
            s.in_combat = true;
            s.energy = int(p.get("energy"));
            s.max_energy = int(p.get("max_energy"));
            s.turn = j.get("battle").map(|b| int(b.get("round"))).unwrap_or(0);
            if let Some(Json::Arr(hand)) = p.get("hand") {
                s.hand = hand.iter().map(|card| Card {
                    kind: match card.get("type").and_then(|v| v.str()).unwrap_or("").to_ascii_lowercase().as_str() {
                        "attack" => CardType::Attack,
                        "power" => CardType::Power,
                        "status" => CardType::Status,
                        "curse" => CardType::Curse,
                        _ => CardType::Skill,
                    },
                    can_play: card.get("can_play").and_then(|v| v.boolean()).unwrap_or(false),
                    id: card_id(card.get("id").and_then(|v| v.str()).unwrap_or("")),
                }).collect();
            }
            if let Some(Json::Arr(orbs)) = p.get("orbs") {
                s.orbs = orbs.iter().filter_map(|o| o.get("id").and_then(|v| v.str()).map(String::from))
                    .filter(|id| !id.eq_ignore_ascii_case("empty")).collect();
            }
        }
        Some(s)
    }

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
            stance: None,
            mantra: None,
            turn: 0,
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
                s.stance = p.get("stance").and_then(|v| v.str()).map(Stance::from);
                if let Some(Json::Arr(powers)) = p.get("powers") {
                    s.mantra = powers.iter().find(|pw| pw.get("id").and_then(|v| v.str()) == Some("Mantra"))
                        .map(|pw| int(pw.get("amount")));
                }
                if let Some(Json::Arr(orbs)) = p.get("orbs") {
                    s.orbs = orbs.iter().filter_map(|o| o.get("id").and_then(|v| v.str()).map(String::from))
                        .filter(|id| id != "Empty").collect();
                }
            }
            s.turn = int(c.get("turn"));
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
                    id: card_id(card.get("id").and_then(|v| v.str()).unwrap_or("")),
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
    /// you entered a stance (`Tracker::stance` says which)
    StanceEntered,
}

/// The card that left the hand between two states (when exactly one did).
fn played_card(prev: &Snapshot, cur: &Snapshot) -> Option<String> {
    if cur.hand.len() + 1 != prev.hand.len() {
        return None;
    }
    let mut left: Vec<&str> = prev.hand.iter().map(|c| c.id.as_str()).collect();
    for c in &cur.hand {
        if let Some(i) = left.iter().position(|id| *id == c.id) {
            left.remove(i);
        }
    }
    (left.len() == 1).then(|| left[0].to_string())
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

pub struct Tracker {
    pub last: Option<(Snapshot, Instant)>,
    pub recent: Vec<(Event, Instant)>,
    pub dead_since: Option<Instant>,
    /// the stance you're in: as the state says, or followed from the cards you play
    pub stance: Stance,
}

impl Default for Tracker {
    fn default() -> Tracker {
        Tracker { last: None, recent: Vec::new(), dead_since: None, stance: Stance::Neutral }
    }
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
            // the stance: what the state says, else followed from the cards played
            let was = self.stance;
            let mut stance = self.stance;
            if !s.in_combat {
                stance = Stance::Neutral;
            } else if let Some(said) = s.stance {
                stance = said;
            } else {
                if stance == Stance::Divinity && s.turn > prev.turn {
                    stance = Stance::Neutral; // Divinity lasts until your next turn
                }
                if let Some(card) = played_card(prev, &s) {
                    if let Some(next) = stance_after(&card, stance) {
                        stance = next;
                    }
                }
                if prev.mantra.unwrap_or(0) > 0 && s.mantra.is_none() && prev.turn == s.turn {
                    stance = Stance::Divinity; // ten Mantra become Divinity
                }
            }
            self.stance = stance;
            if stance != was && stance != Stance::Neutral {
                self.recent.push((Event::StanceEntered, now));
            }
        } else if let Some(said) = s.stance {
            self.stance = said;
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
    let cards: Vec<String> = hand.iter().map(|(t, p)| {
        // "SKILL:Vigilance" gives the card an id
        let (kind, id) = t.split_once(':').unwrap_or((t, ""));
        format!(r#"{{"type":"{}","is_playable":{},"id":"{}"}}"#, kind, p, id)
    }).collect();
    let combat_state = if combat {
        let stance = if stance.is_empty() { String::new() } else { format!(r#""stance":"{}","#, stance) };
        format!(r#","combat_state":{{"turn":1,"player":{{"current_hp":{hp},"max_hp":80,"block":{block},"energy":{energy},{stance}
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
                   (Character::Watcher, Room::Boss, true, 50, 7, 2, Some(Stance::Wrath)));
        assert_eq!(s.hand.iter().map(|c| (c.kind, c.can_play)).collect::<Vec<_>>(),
                   vec![(CardType::Attack, true), (CardType::Curse, false)]);
        assert_eq!(s.potions, vec![Some(true), None, Some(true)]);
        assert_eq!(s.orbs, vec!["Lightning".to_string()]);
        assert!(!s.out_of_moves());
        let none = Snapshot::from_json(&sample("IRONCLAD", "MonsterRoom", true, 50, 0, 0, "", &[("ATTACK", true)])).unwrap();
        assert!(none.out_of_moves(), "no energy");
        assert!(Snapshot::from_json(&crate::json::parse(r#"{"other":1}"#).unwrap()).is_none());
    }

    #[test]
    fn follows_the_watchers_stance_from_the_cards_played() {
        let t0 = Instant::now();
        let state = |energy: i64, turn: i64, hand: &[(&str, bool)], mantra: Option<i64>| {
            let mut s = Snapshot::from_json(&sample("WATCHER", "MonsterRoom", true, 60, 0, energy, "", hand)).unwrap();
            s.turn = turn;
            s.mantra = mantra;
            s
        };
        let mut tr = Tracker::default();
        tr.update(state(3, 1, &[("ATTACK:Eruption", true), ("SKILL:Vigilance", true), ("ATTACK:Strike_P", true)], None), t0);
        assert_eq!(tr.stance, Stance::Neutral);
        tr.update(state(1, 1, &[("SKILL:Vigilance", true), ("ATTACK:Strike_P", true)], None), t0);
        assert_eq!(tr.stance, Stance::Wrath, "Eruption");
        assert!(tr.recent.iter().any(|(e, _)| *e == Event::StanceEntered));
        tr.update(state(0, 1, &[("ATTACK:Strike_P", true)], None), t0);
        assert_eq!(tr.stance, Stance::Calm, "Vigilance");
        tr.update(state(3, 2, &[("SKILL:EmptyMind", true), ("SKILL:Prostrate", true)], Some(8)), t0);
        tr.update(state(2, 2, &[("SKILL:EmptyMind", true)], None), t0);
        assert_eq!(tr.stance, Stance::Divinity, "Mantra reached 10");
        tr.update(state(3, 3, &[("SKILL:EmptyMind", true), ("ATTACK:Strike_P", true)], None), t0);
        assert_eq!(tr.stance, Stance::Neutral, "Divinity ends next turn");
        tr.update(state(3, 3, &[("SKILL:Tranquility", true), ("ATTACK:Strike_P", true)], None), t0);
        tr.update(state(1, 3, &[("ATTACK:Strike_P", true)], None), t0);
        assert_eq!(tr.stance, Stance::Calm, "Tranquility (ClearTheMind)");
        // a state that says the stance wins; leaving the fight resets it
        tr.update(Snapshot::from_json(&sample("WATCHER", "MonsterRoom", true, 60, 0, 1, "Wrath", &[])).unwrap(), t0);
        assert_eq!(tr.stance, Stance::Wrath);
        tr.update(Snapshot::from_json(&sample("WATCHER", "MonsterRoom", false, 60, 0, 0, "", &[])).unwrap(), t0);
        assert_eq!(tr.stance, Stance::Neutral);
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
