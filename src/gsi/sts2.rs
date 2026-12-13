//! Slay the Spire 2 game state (the provider; `profiles::sts2` draws it, `crate::sts2` runs the
//! connection). Three ways in, best first:
//!
//! 1. `/dev/shm/sts2_gsi.json`, written by a companion mod in the flat format below.
//! 2. The STS2MCP mod's local HTTP API (`GET http://127.0.0.1:15526/api/v1/singleplayer`).
//! 3. The game's own `current_run.save`, only while the game runs and nothing live answers:
//!    character and HP between rooms, nothing from inside a fight.
//!
//! Flat format (every field optional except `character`):
//!
//! ```json
//! {"character":"THE_REGENT","room_type":"Combat","in_combat":true,"current_hp":61,"max_hp":75,
//!  "block":5,"energy":2,"max_energy":3,"stars":3,"osty_hp":12,"osty_max_hp":18,"osty_alive":true,
//!  "orbs":["Lightning","Frost"],"orb_slots":3,"sovereign_blade":18,"game_over":null,
//!  "hand":[{"type":"Attack","can_play":true}],"potions":[true,null,false]}
//! ```
//!
//! States are compared one with the next for one-shot events (damage, block, healing, a won
//! fight, death, a Forge or a Summon); a source that stops answering for `STALE` lets go.

use crate::gsi::sts::{Card, CardType};
use crate::json::Json;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// No state for this long (the game closed, crashed or paused the mod): the keyboard goes back.
pub const STALE: Duration = Duration::from_secs(5);
pub const MCP_PORT: u16 = 15526;
pub const SHM_PATH: &str = "/dev/shm/sts2_gsi.json";
/// The game's process name (native Linux build).
pub const PROGRAM: &str = "SlayTheSpire2";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Character {
    Ironclad,
    Silent,
    Defect,
    Regent,
    Necrobinder,
    Other,
}

impl Character {
    /// "IRONCLAD", "THE_SILENT", "The Regent", "Necrobinder"…
    pub fn from(name: &str) -> Character {
        let name = name.rsplit('.').next().unwrap_or(name); // "CHARACTER.REGENT"
        let n: String = name.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
        match n.trim_start_matches("the") {
            "ironclad" => Character::Ironclad,
            "silent" => Character::Silent,
            "defect" => Character::Defect,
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
            Character::Regent => "Regent",
            Character::Necrobinder => "Necrobinder",
            Character::Other => "?",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    Combat,
    Elite,
    Boss,
    Rest,
    Shop,
    Event,
    Treasure,
    Other,
}

impl Room {
    pub fn from(name: &str) -> Room {
        match name.to_ascii_lowercase().replace(['_', ' '], "").as_str() {
            "combat" | "monster" | "monsterroom" => Room::Combat,
            "elite" | "monsterroomelite" => Room::Elite,
            "boss" | "monsterroomboss" => Room::Boss,
            "rest" | "restsite" | "campfire" | "restroom" => Room::Rest,
            "shop" | "merchant" | "fakemerchant" | "shoproom" => Room::Shop,
            "event" | "eventroom" => Room::Event,
            "treasure" | "treasureroom" => Room::Treasure,
            _ => Room::Other,
        }
    }
    pub fn is_fight(self) -> bool {
        matches!(self, Room::Combat | Room::Elite | Room::Boss)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orb {
    Lightning,
    Frost,
    Dark,
    Glass,
    Plasma,
    Other,
}

impl Orb {
    pub fn from(name: &str) -> Option<Orb> {
        Some(match name.to_ascii_lowercase().as_str() {
            "lightning" => Orb::Lightning,
            "frost" => Orb::Frost,
            "dark" => Orb::Dark,
            "glass" => Orb::Glass,
            "plasma" => Orb::Plasma,
            "" | "empty" | "emptyorbslot" | "empty_orb_slot" => return None,
            _ => Orb::Other,
        })
    }
}

/// The Necrobinder's companion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Osty {
    pub hp: i64,
    pub max_hp: i64,
    pub alive: bool,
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
    pub max_energy: i64,
    /// the Regent's Stars
    pub stars: Option<i64>,
    /// the Necrobinder's Osty
    pub osty: Option<Osty>,
    /// the Defect's channelled orbs, oldest first
    pub orbs: Vec<Orb>,
    pub orb_slots: usize,
    pub hand: Vec<Card>,
    /// each potion slot: None empty, Some(usable now)
    pub potions: Vec<Option<bool>>,
    /// the Regent's Sovereign Blade damage (it grows with each Forge)
    pub blade: Option<i64>,
    /// Some(true) the run was won, Some(false) lost
    pub game_over: Option<bool>,
}

fn int(v: Option<&Json>) -> i64 {
    v.and_then(|v| v.int()).unwrap_or(0)
}

fn text<'a>(v: Option<&'a Json>) -> &'a str {
    v.and_then(|v| v.str()).unwrap_or("")
}

fn card_kind(s: &str) -> CardType {
    match s.to_ascii_lowercase().as_str() {
        "attack" => CardType::Attack,
        "power" => CardType::Power,
        "status" => CardType::Status,
        "curse" => CardType::Curse,
        _ => CardType::Skill,
    }
}

fn card(j: &Json) -> Card {
    Card {
        kind: card_kind(text(j.get("type"))),
        can_play: j.get("can_play").or_else(|| j.get("is_playable")).and_then(|v| v.boolean()).unwrap_or(false),
        id: text(j.get("id")).chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase(),
    }
}

/// The first number in a card's text ("Deal 18 damage.").
fn first_number(s: &str) -> Option<i64> {
    let digits: String = s.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

impl Snapshot {
    fn empty() -> Snapshot {
        Snapshot {
            in_game: false,
            character: Character::Other,
            room: Room::Other,
            in_combat: false,
            hp: 0,
            max_hp: 0,
            block: 0,
            energy: 0,
            max_energy: 0,
            stars: None,
            osty: None,
            orbs: Vec::new(),
            orb_slots: 0,
            hand: Vec::new(),
            potions: Vec::new(),
            blade: None,
            game_over: None,
        }
    }

    /// Either format: STS2MCP's (it has `state_type`) or the companion mod's flat one.
    pub fn from_json(j: &Json) -> Option<Snapshot> {
        if j.get("state_type").is_some() { Snapshot::from_mcp(j) } else { Snapshot::from_flat(j) }
    }

    /// The flat format (see the module notes).
    pub fn from_flat(j: &Json) -> Option<Snapshot> {
        let mut s = Snapshot::empty();
        s.character = Character::from(j.get("character")?.str()?);
        s.in_game = j.get("in_game").and_then(|v| v.boolean()).unwrap_or(true);
        s.room = Room::from(text(j.get("room_type")));
        s.in_combat = j.get("in_combat").and_then(|v| v.boolean()).unwrap_or(s.room.is_fight());
        s.hp = int(j.get("current_hp").or_else(|| j.get("hp")));
        s.max_hp = int(j.get("max_hp"));
        s.block = int(j.get("block"));
        s.energy = int(j.get("energy"));
        s.max_energy = int(j.get("max_energy"));
        s.stars = j.get("stars").and_then(|v| v.int());
        if j.get("osty_alive").is_some() || j.get("osty_hp").is_some() {
            let hp = int(j.get("osty_hp"));
            s.osty = Some(Osty {
                hp,
                max_hp: j.get("osty_max_hp").and_then(|v| v.int()).unwrap_or(hp),
                alive: j.get("osty_alive").and_then(|v| v.boolean()).unwrap_or(hp > 0),
            });
        }
        if let Some(Json::Arr(orbs)) = j.get("orbs") {
            s.orbs = orbs.iter().filter_map(|o| Orb::from(o.str().unwrap_or_else(|| text(o.get("id"))))).collect();
        }
        s.orb_slots = j.get("orb_slots").and_then(|v| v.int()).map(|n| n.max(0) as usize).unwrap_or(s.orbs.len());
        if let Some(Json::Arr(hand)) = j.get("hand") {
            s.hand = hand.iter().map(card).collect();
        }
        if let Some(Json::Arr(ps)) = j.get("potions") {
            s.potions = ps.iter().map(|p| match p {
                Json::Bool(b) => Some(*b),
                Json::Null => None,
                o => Some(o.get("can_use").and_then(|v| v.boolean()).unwrap_or(false)),
            }).collect();
        }
        s.blade = j.get("sovereign_blade").and_then(|v| v.int());
        s.game_over = j.get("game_over").and_then(|v| v.boolean());
        Some(s)
    }

    /// STS2MCP's `GET /api/v1/singleplayer` answer.
    pub fn from_mcp(j: &Json) -> Option<Snapshot> {
        let state = j.get("state_type")?.str()?;
        let mut s = Snapshot::empty();
        if state == "menu" {
            return Some(s);
        }
        s.in_game = true;
        let Some(p) = j.get("player") else { return Some(s) };
        s.character = Character::from(text(p.get("character")));
        s.hp = int(p.get("hp"));
        s.max_hp = int(p.get("max_hp"));
        s.block = int(p.get("block"));
        s.room = Room::from(state);
        if state == "game_over" {
            s.game_over = Some(s.hp > 0);
        }
        // a slot for each of the belt's spaces; the potions say which they're in
        s.potions = vec![None; int(p.get("max_potion_slots")).clamp(0, 10) as usize];
        if let Some(Json::Arr(ps)) = p.get("potions") {
            for (i, pot) in ps.iter().enumerate() {
                let slot = pot.get("slot").and_then(|v| v.int()).map(|n| n as usize).unwrap_or(i).min(9);
                if slot >= s.potions.len() {
                    s.potions.resize(slot + 1, None);
                }
                s.potions[slot] = Some(pot.get("can_use_in_combat").and_then(|v| v.boolean()).unwrap_or(false));
            }
        }
        if let Some(Json::Arr(pets)) = p.get("pets") {
            if let Some(o) = pets.iter().find(|pet| text(pet.get("id")).eq_ignore_ascii_case("osty")) {
                s.osty = Some(Osty {
                    hp: int(o.get("hp")),
                    max_hp: int(o.get("max_hp")),
                    alive: o.get("alive").and_then(|v| v.boolean()).unwrap_or(false),
                });
            }
        }
        // the combat-only fields are there while a fight is on (card choices mid-fight too)
        if p.get("energy").is_some() {
            s.in_combat = true;
            s.energy = int(p.get("energy"));
            s.max_energy = int(p.get("max_energy"));
            s.stars = p.get("stars").and_then(|v| v.int());
            if let Some(Json::Arr(hand)) = p.get("hand") {
                s.hand = hand.iter().map(card).collect();
            }
            if let Some(Json::Arr(orbs)) = p.get("orbs") {
                s.orbs = orbs.iter().filter_map(|o| Orb::from(text(o.get("name")).trim()).or_else(|| Orb::from(text(o.get("id"))))).collect();
            }
            s.orb_slots = p.get("orb_slots").and_then(|v| v.int()).map(|n| n.max(0) as usize).unwrap_or(s.orbs.len());
            // the Sovereign Blade, wherever it is: its damage is the first number in its text
            for pile in ["hand", "draw_pile", "discard_pile", "exhaust_pile"] {
                if let Some(Json::Arr(cards)) = p.get(pile) {
                    for c in cards {
                        let blade = text(c.get("name")).to_ascii_lowercase().starts_with("sovereign blade")
                            || text(c.get("id")).eq_ignore_ascii_case("sovereign_blade");
                        if let Some(n) = first_number(text(c.get("description"))).filter(|_| blade) {
                            s.blade = Some(s.blade.unwrap_or(0).max(n));
                        }
                    }
                }
            }
        }
        Some(s)
    }

    /// The game's `current_run.save`, when it's JSON: character and HP, nothing else.
    pub fn from_save(j: &Json) -> Option<Snapshot> {
        // the player is the first object with HP and a character, however deep it sits
        fn walk(j: &Json, depth: u32) -> Option<(Character, i64, i64)> {
            if depth > 6 {
                return None;
            }
            if let Json::Obj(fields) = j {
                let hp = j.get("current_hp").or_else(|| j.get("hp")).and_then(|v| v.int());
                let max = j.get("max_hp").and_then(|v| v.int());
                let who = ["character_id", "character", "character_class", "class"].iter()
                    .filter_map(|k| j.get(k).and_then(|v| v.str())).map(Character::from).find(|c| *c != Character::Other);
                if let (Some(hp), Some(max), Some(who)) = (hp, max, who) {
                    return Some((who, hp, max));
                }
                return fields.iter().find_map(|(_, v)| walk(v, depth + 1));
            }
            if let Json::Arr(items) = j {
                return items.iter().find_map(|v| walk(v, depth + 1));
            }
            None
        }
        let (character, hp, max_hp) = walk(j, 0)?;
        let mut s = Snapshot::empty();
        s.in_game = true;
        s.character = character;
        s.hp = hp;
        s.max_hp = max_hp;
        Some(s)
    }

    /// Nothing left to do this turn: no energy, or nothing in hand you can play.
    pub fn out_of_moves(&self) -> bool {
        self.in_combat && (self.energy == 0 || !self.hand.iter().any(|c| c.can_play))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Damage,
    BlockGained,
    Heal,
    Victory,
    Death,
    /// the Regent's Sovereign Blade grew, or the Necrobinder summoned or grew Osty
    ForgeOrSummon,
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
        let forged = matches!((prev.blade, cur.blade), (Some(a), Some(b)) if b > a) || (prev.blade.is_none() && cur.blade.is_some());
        let summoned = match (prev.osty, cur.osty) {
            (Some(a), Some(b)) => (b.alive && !a.alive) || (b.alive && b.max_hp > a.max_hp),
            (None, Some(b)) => b.alive,
            _ => false,
        };
        if forged || summoned {
            out.push(Event::ForgeOrSummon);
        }
    }
    if prev.in_combat && !cur.in_combat && cur.hp > 0 && cur.game_over.is_none() {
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
    pub fn update(&mut self, s: Snapshot, now: Instant) {
        if let Some((prev, _)) = &self.last {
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

// ---- sources ----

/// Where a state came from (shown in Settings).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Shm,
    Mcp,
    Save,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Shm => "companion mod",
            Source::Mcp => "STS2MCP",
            Source::Save => "save file",
        }
    }
}

fn modified_within(path: &Path, within: Duration) -> bool {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok()).map(|age| age < within).unwrap_or(false)
}

/// The companion mod's file, while it's being written (changed in the last two seconds).
pub fn read_shm(path: &Path) -> Option<Snapshot> {
    if !modified_within(path, Duration::from_secs(2)) {
        return None;
    }
    Snapshot::from_json(&crate::json::parse(std::fs::read_to_string(path).ok()?.trim())?)
}

/// Ask STS2MCP for the state (GET only; KludgeKit never sends it an action). None when nothing
/// answers, or on a 409 (a multiplayer run, which KludgeKit doesn't follow).
pub fn fetch_mcp(port: u16) -> Option<Json> {
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let mut c = TcpStream::connect_timeout(&addr, Duration::from_millis(200)).ok()?;
    c.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    c.set_write_timeout(Some(Duration::from_secs(1))).ok()?;
    // one write, so the request arrives whole
    let req = format!("GET /api/v1/singleplayer HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", port);
    c.write_all(req.as_bytes()).ok()?;
    let mut raw = Vec::new();
    c.take(4 << 20).read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n")?;
    if !head.starts_with("HTTP/1.") || head.split_whitespace().nth(1) != Some("200") {
        return None;
    }
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { unchunk(body)? } else { body.to_string() };
    crate::json::parse(body.trim())
}

fn unchunk(mut body: &str) -> Option<String> {
    let mut out = String::new();
    loop {
        let (size, rest) = body.split_once("\r\n")?;
        let n = usize::from_str_radix(size.split(';').next()?.trim(), 16).ok()?;
        if n == 0 {
            return Some(out);
        }
        out.push_str(rest.get(..n)?);
        body = rest.get(n..)?.trim_start_matches("\r\n");
    }
}

/// The game's `current_run.save` files: Godot keeps them in ~/.local/share/SlayTheSpire2
/// (natively) or the Proton prefix's AppData\Roaming\SlayTheSpire2.
pub fn save_files(home: &Path) -> Vec<PathBuf> {
    fn find(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() && depth < 5 {
                find(&p, depth + 1, out);
            } else if p.file_name().map(|n| n == "current_run.save").unwrap_or(false) {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    find(&home.join(".local/share/SlayTheSpire2"), 0, &mut out);
    let proton = home.join(".local/share/Steam/steamapps/compatdata/2868840/pfx/drive_c/users/steamuser/AppData/Roaming/SlayTheSpire2");
    find(&proton, 0, &mut out);
    out
}

/// The most recently written run save, read as JSON.
pub fn read_save(home: &Path) -> Option<Snapshot> {
    let newest = save_files(home).into_iter()
        .max_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())?;
    Snapshot::from_save(&crate::json::parse(std::fs::read_to_string(newest).ok()?.trim())?)
}

/// The best source answering right now.
pub fn poll(shm: &Path, port: u16, home: &Path, game_running: bool) -> Option<(Snapshot, Source)> {
    if let Some(s) = read_shm(shm) {
        return Some((s, Source::Shm));
    }
    if let Some(s) = fetch_mcp(port).as_ref().and_then(Snapshot::from_mcp) {
        return Some((s, Source::Mcp));
    }
    if game_running {
        return read_save(home).map(|s| (s, Source::Save));
    }
    None
}

/// A flat-format state for tests, previews and the Settings test buttons.
#[allow(clippy::too_many_arguments)]
pub fn sample(character: &str, room: &str, hp: i64, block: i64, energy: i64, extra: &str, hand: &[(&str, bool)]) -> Snapshot {
    let cards: Vec<String> = hand.iter().map(|(t, p)| format!(r#"{{"type":"{}","can_play":{}}}"#, t, p)).collect();
    let extra = if extra.is_empty() { String::new() } else { format!(",{}", extra) };
    let j = format!(r#"{{"character":"{character}","room_type":"{room}","current_hp":{hp},"max_hp":80,"block":{block},
        "energy":{energy},"max_energy":3,"hand":[{}],"potions":[true,null,false]{extra}}}"#, cards.join(","));
    Snapshot::from_flat(&crate::json::parse(&j).unwrap()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const MCP_EXAMPLE: &str = r#"{"state_type":"monster","battle":{"round":2,"turn":"player","is_play_phase":true,"enemies":[]},
      "run":{"act":1,"floor":3,"ascension":0},
      "player":{"character":"The Regent","hp":61,"max_hp":75,"block":5,"gold":99,"energy":2,"max_energy":3,"stars":2,
        "hand":[{"index":0,"id":"STRIKE_R","name":"Strike","type":"Attack","cost":"1","can_play":true,"description":"Deal 6 damage."},
                {"index":1,"id":"DAZED","name":"Dazed","type":"Status","cost":"0","can_play":false}],
        "draw_pile":[{"name":"Sovereign Blade","cost":"2","description":"Deal 18 damage."}],
        "status":[{"id":"STRENGTH","name":"Strength","amount":3}],
        "potions":[{"id":"SWIFT_POTION","slot":1,"can_use_in_combat":true}],"max_potion_slots":3}}"#;

    #[test]
    fn reads_sts2mcp() {
        let s = Snapshot::from_json(&crate::json::parse(MCP_EXAMPLE).unwrap()).unwrap();
        assert_eq!((s.in_game, s.character, s.room, s.in_combat, s.hp, s.max_hp, s.block, s.energy, s.stars, s.blade),
                   (true, Character::Regent, Room::Combat, true, 61, 75, 5, 2, Some(2), Some(18)));
        assert_eq!(s.hand.iter().map(|c| (c.kind, c.can_play)).collect::<Vec<_>>(),
                   vec![(CardType::Attack, true), (CardType::Status, false)]);
        assert_eq!(s.potions, vec![None, Some(true), None]);
        let parse = |t: &str| Snapshot::from_json(&crate::json::parse(t).unwrap()).unwrap();
        assert!(!parse(r#"{"state_type":"menu"}"#).in_game);
        let map = parse(r#"{"state_type":"map","player":{"character":"The Necrobinder","hp":40,"max_hp":66}}"#);
        assert!(map.in_game && !map.in_combat && map.character == Character::Necrobinder);
        let rest = parse(r#"{"state_type":"rest_site","player":{"character":"The Silent","hp":40,"max_hp":66}}"#);
        assert_eq!(rest.room, Room::Rest);
        assert_eq!(parse(r#"{"state_type":"game_over","player":{"character":"The Silent","hp":0,"max_hp":70}}"#).game_over, Some(false));
        let necro = parse(r#"{"state_type":"elite","player":{"character":"The Necrobinder","hp":30,"max_hp":66,"energy":1,
            "pets":[{"id":"OSTY","alive":true,"hp":12,"max_hp":15}],"orbs":[]}}"#);
        assert_eq!(necro.osty, Some(Osty { hp: 12, max_hp: 15, alive: true }));
        let defect = parse(r#"{"state_type":"boss","player":{"character":"The Defect","hp":30,"max_hp":66,"energy":1,
            "orbs":[{"id":"LIGHTNING","name":"Lightning"},{"id":"PLASMA","name":"Plasma"}],"orb_slots":3}}"#);
        assert_eq!((defect.orbs.clone(), defect.orb_slots, defect.room), (vec![Orb::Lightning, Orb::Plasma], 3, Room::Boss));
    }

    #[test]
    fn reads_the_flat_format() {
        let j = r#"{"character":"THE_NECROBINDER","room_type":"Combat","current_hp":40,"max_hp":66,"block":3,"energy":2,
            "max_energy":3,"osty_hp":9,"osty_alive":true,"orbs":["Frost","Dark","Glass"],"hand":[{"type":"Power","can_play":true}],
            "potions":[true,null,{"can_use":false}]}"#;
        let s = Snapshot::from_json(&crate::json::parse(j).unwrap()).unwrap();
        assert_eq!((s.character, s.room, s.in_combat, s.hp, s.block), (Character::Necrobinder, Room::Combat, true, 40, 3));
        assert_eq!(s.osty, Some(Osty { hp: 9, max_hp: 9, alive: true }));
        assert_eq!(s.orbs, vec![Orb::Frost, Orb::Dark, Orb::Glass]);
        assert_eq!(s.potions, vec![Some(true), None, Some(false)]);
        assert_eq!(Character::from("IRONCLAD"), Character::Ironclad);
        assert_eq!(Character::from("THE_SILENT"), Character::Silent);
        assert_eq!(Character::from("THE_REGENT"), Character::Regent);
        assert_eq!(Room::from("Campfire"), Room::Rest);
    }

    #[test]
    fn reads_a_save_that_holds_the_player_somewhere() {
        let j = r#"{"version":3,"run":{"players":[{"character_id":"CHARACTER.NECROBINDER","current_hp":44,"max_hp":66,"gold":3}]}}"#;
        let s = Snapshot::from_save(&crate::json::parse(j).unwrap()).unwrap();
        assert_eq!((s.character, s.hp, s.max_hp, s.in_combat), (Character::Necrobinder, 44, 66, false));
        let j = r#"{"players":[{"character_id":"NECROBINDER","current_hp":44,"max_hp":66}]}"#;
        assert_eq!(Snapshot::from_save(&crate::json::parse(j).unwrap()).unwrap().character, Character::Necrobinder);
        assert!(Snapshot::from_save(&crate::json::parse(r#"{"x":1}"#).unwrap()).is_none());
    }

    #[test]
    fn events_between_states() {
        let ev = |a: &Snapshot, b: &Snapshot| events(a, b);
        let base = sample("IRONCLAD", "Combat", 60, 0, 3, "", &[("Attack", true)]);
        assert_eq!(ev(&base, &sample("IRONCLAD", "Combat", 50, 0, 3, "", &[("Attack", true)])), vec![Event::Damage]);
        assert_eq!(ev(&base, &sample("IRONCLAD", "Combat", 60, 6, 2, "", &[])), vec![Event::BlockGained]);
        assert_eq!(ev(&base, &sample("IRONCLAD", "Rest", 72, 0, 0, r#""in_combat":false"#, &[])), vec![Event::Heal, Event::Victory]);
        assert_eq!(ev(&base, &sample("IRONCLAD", "Combat", 0, 0, 3, "", &[])), vec![Event::Death]);
        let regent = sample("THE_REGENT", "Combat", 60, 0, 3, r#""sovereign_blade":10"#, &[]);
        assert_eq!(ev(&regent, &sample("THE_REGENT", "Combat", 60, 0, 2, r#""sovereign_blade":16"#, &[])), vec![Event::ForgeOrSummon]);
        let necro = sample("THE_NECROBINDER", "Combat", 60, 0, 3, r#""osty_hp":0,"osty_alive":false"#, &[]);
        assert_eq!(ev(&necro, &sample("THE_NECROBINDER", "Combat", 60, 0, 2, r#""osty_hp":6,"osty_alive":true"#, &[])), vec![Event::ForgeOrSummon]);
        // the tracker remembers death until a new run, and lets go when the source goes quiet
        let t0 = Instant::now();
        let mut tr = Tracker::default();
        tr.update(base.clone(), t0);
        tr.update(sample("IRONCLAD", "Combat", 0, 0, 3, "", &[]), t0);
        assert!(tr.dead_since.is_some() && tr.since(Event::Death, t0, 1.0).is_some());
        assert!(tr.current(t0 + STALE + Duration::from_millis(1)).is_none());
    }

    #[test]
    fn sources_in_order() {
        use std::io::Write as _;
        let dir = std::env::temp_dir().join(format!("kk-sts2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let shm = dir.join("sts2_gsi.json");
        // nothing answers: nothing
        assert!(poll(&shm, 1, &dir, false).is_none());
        // a save, but only while the game runs
        let saves = dir.join(".local/share/SlayTheSpire2/steam/1/profile1/saves");
        std::fs::create_dir_all(&saves).unwrap();
        std::fs::write(saves.join("current_run.save"), r#"{"players":[{"character_id":"DEFECT","current_hp":20,"max_hp":75}]}"#).unwrap();
        assert!(poll(&shm, 1, &dir, false).is_none());
        let (s, src) = poll(&shm, 1, &dir, true).unwrap();
        assert_eq!((s.character, src), (Character::Defect, Source::Save));
        // the companion mod's file wins
        std::fs::File::create(&shm).unwrap().write_all(br#"{"character":"IRONCLAD","current_hp":5,"max_hp":80}"#).unwrap();
        let (s, src) = poll(&shm, 1, &dir, true).unwrap();
        assert_eq!((s.character, src), (Character::Ironclad, Source::Shm));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn asks_a_local_server_and_reads_its_answer() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for reply in 0..3 {
                let (mut c, _) = l.accept().unwrap();
                let mut got = Vec::new();
                let mut buf = [0u8; 1024];
                while !got.ends_with(b"\r\n\r\n") {
                    let n = c.read(&mut buf).unwrap();
                    assert!(n > 0);
                    got.extend_from_slice(&buf[..n]);
                }
                assert!(String::from_utf8_lossy(&got).starts_with("GET /api/v1/singleplayer "));
                let body = MCP_EXAMPLE;
                match reply {
                    0 => write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}", body.len(), body).unwrap(),
                    1 => {
                        let (a, b) = body.split_at(40);
                        write!(c, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{}\r\n{:x}\r\n{}\r\n0\r\n\r\n", a.len(), a, b.len(), b).unwrap();
                    }
                    _ => write!(c, "HTTP/1.1 409 Conflict\r\nContent-Length: 2\r\n\r\n{{}}").unwrap(),
                }
            }
        });
        for _ in 0..2 {
            let j = fetch_mcp(port).expect("an answer");
            assert_eq!(Snapshot::from_mcp(&j).unwrap().character, Character::Regent);
        }
        assert!(fetch_mcp(port).is_none(), "a multiplayer run");
    }
}
