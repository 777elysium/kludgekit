//! Counter-Strike 2 game state: what each GSI post says, what changed since the last one (kills,
//! headshots, damage, the bomb, a round won), and a bomb clock that runs smoothly between posts.

use crate::json::Json;
use std::time::{Duration, Instant};

/// The C4's fuse in CS2.
pub const BOMB_SECONDS: f32 = 40.0;
/// Nothing for this long (the game sends at least every 10 s heartbeat): the match is over or
/// the game closed, and the lighting goes back to the profile.
pub const STALE: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Team {
    Ct,
    T,
}

impl Team {
    fn from(s: Option<&str>) -> Option<Team> {
        match s? {
            "CT" => Some(Team::Ct),
            "T" => Some(Team::T),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Team::Ct => "CT",
            Team::T => "T",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grenade {
    He,
    Flash,
    Smoke,
    Fire,
    Decoy,
}

impl Grenade {
    fn from_name(n: &str) -> Option<Grenade> {
        Some(match n {
            "weapon_hegrenade" => Grenade::He,
            "weapon_flashbang" => Grenade::Flash,
            "weapon_smokegrenade" => Grenade::Smoke,
            "weapon_molotov" | "weapon_incgrenade" => Grenade::Fire,
            "weapon_decoy" => Grenade::Decoy,
            _ => return None,
        })
    }
}

/// One post, the parts the lighting uses.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub map: Option<String>,
    /// "freezetime", "live" or "over"
    pub phase: Option<String>,
    pub bomb_planted: bool,
    pub bomb_done: bool,
    /// the team that won the round, once it's over
    pub win_team: Option<Team>,
    /// seconds left on the bomb, when the post has phase countdowns
    pub bomb_left: Option<f32>,
    /// your own player (not someone you spectate) in a match
    pub own: bool,
    /// the camera is on another player (`player.steamid` isn't yours)
    pub spectating: bool,
    pub team: Option<Team>,
    pub health: i64,
    /// the post had `player.state` (and `flashed` in it)
    pub state_given: bool,
    pub flashed_given: bool,
    /// how blinded you are, 0–255
    pub flashed: u8,
    /// your deaths this match (`player.match_stats.deaths`), when the post has them
    pub deaths: Option<i64>,
    pub burning: i64,
    pub defusekit: bool,
    pub round_kills: i64,
    pub round_killhs: i64,
    /// the weapon in hand: (rounds in the magazine, its size)
    pub ammo: Option<(i64, i64)>,
    pub grenade: Option<Grenade>,
    /// you're carrying the C4
    pub has_bomb: bool,
}

fn int(j: Option<&Json>) -> i64 {
    j.and_then(|v| v.int()).unwrap_or(0)
}

pub fn parse(j: &Json) -> Snapshot {
    let mut s = Snapshot::default();
    s.map = j.get("map").and_then(|m| m.get("name")).and_then(|n| n.str()).map(String::from);
    if let Some(r) = j.get("round") {
        s.phase = r.get("phase").and_then(|p| p.str()).map(String::from);
        let bomb = r.get("bomb").and_then(|b| b.str());
        s.bomb_planted = bomb == Some("planted");
        s.bomb_done = matches!(bomb, Some("defused") | Some("exploded"));
        s.win_team = Team::from(r.get("win_team").and_then(|w| w.str()));
    }
    if let Some(pc) = j.get("phase_countdowns") {
        if pc.get("phase").and_then(|p| p.str()) == Some("bomb") {
            s.bomb_left = pc.get("phase_ends_in").and_then(|v| match v {
                Json::Str(t) => t.trim().parse::<f32>().ok(),
                Json::Num(n) => Some(*n as f32),
                _ => None,
            });
        }
    }
    let me = j.get("provider").and_then(|p| p.get("steamid")).and_then(|s| s.str());
    if let Some(p) = j.get("player") {
        s.team = Team::from(p.get("team").and_then(|t| t.str()));
        let id = p.get("steamid").and_then(|v| v.str());
        s.own = p.get("activity").and_then(|a| a.str()) == Some("playing") && id == me && me.is_some();
        s.spectating = id.is_some() && me.is_some() && id != me;
        if s.own {
            s.deaths = p.get("match_stats").and_then(|m| m.get("deaths")).and_then(|d| d.int());
        }
        if let Some(st) = p.get("state") {
            s.state_given = true;
            s.health = int(st.get("health"));
            if let Some(f) = st.get("flashed").and_then(|v| v.int()) {
                s.flashed = f.clamp(0, 255) as u8;
                s.flashed_given = true;
            }
            s.burning = int(st.get("burning"));
            s.defusekit = st.get("defusekit").and_then(|d| d.boolean()).unwrap_or(false);
            s.round_kills = int(st.get("round_kills"));
            s.round_killhs = int(st.get("round_killhs"));
        }
        if let Some(ws) = p.get("weapons") {
            let mut first_grenade = None;
            for (_, w) in ws.obj() {
                let active = w.get("state").and_then(|v| v.str()) == Some("active");
                let name = w.get("name").and_then(|n| n.str());
                if name == Some("weapon_c4") {
                    s.has_bomb = true;
                }
                let g = name.and_then(Grenade::from_name);
                if active {
                    if let (Some(c), Some(m)) = (w.get("ammo_clip").and_then(|v| v.int()), w.get("ammo_clip_max").and_then(|v| v.int())) {
                        s.ammo = Some((c, m));
                    }
                    if g.is_some() {
                        s.grenade = g; // the one in hand wins
                    }
                }
                if first_grenade.is_none() {
                    first_grenade = g;
                }
            }
            s.grenade = s.grenade.or(first_grenade);
        }
    }
    s
}

/// One-shot events, found by comparing two posts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Kill,
    Headshot,
    Damage,
    BombPlanted,
    RoundWin,
}

pub fn events(prev: &Snapshot, cur: &Snapshot) -> Vec<Event> {
    let mut out = Vec::new();
    // your own kills and damage, within the same life and round
    if prev.own && cur.own {
        if cur.round_kills > prev.round_kills {
            out.push(Event::Kill);
        }
        if cur.round_killhs > prev.round_killhs {
            out.push(Event::Headshot);
        }
        if cur.health < prev.health && cur.health >= 0 {
            out.push(Event::Damage);
        }
    }
    if cur.bomb_planted && !prev.bomb_planted {
        out.push(Event::BombPlanted);
    }
    if cur.win_team.is_some() && prev.win_team.is_none() && cur.win_team == cur.team {
        out.push(Event::RoundWin);
    }
    out
}

/// Whether this post shows you dead, given the one before (in a live round): your deaths went
/// up, the camera moved to another player, or your state says 0 health or is missing.
pub fn died(prev: Option<&Snapshot>, cur: &Snapshot) -> bool {
    if cur.phase.as_deref() != Some("live") {
        return false;
    }
    let more_deaths = matches!((prev.and_then(|p| p.deaths), cur.deaths), (Some(a), Some(b)) if b > a);
    let no_state = !cur.state_given && (cur.own || cur.spectating);
    more_deaths || cur.spectating || (cur.own && cur.state_given && cur.health == 0) || no_state
}

/// Follows the posts: the latest snapshot, recent events and the bomb clock.
#[derive(Default)]
pub struct Tracker {
    pub last: Option<(Snapshot, Instant)>,
    /// since when you've been dead (until the next freeze time or you're back with health)
    pub dead_since: Option<Instant>,
    pub bomb_planted_at: Option<Instant>,
    /// events with when they happened, newest last (kept a few seconds for the shaders)
    pub recent: Vec<(Event, Instant)>,
}

impl Tracker {
    pub fn update(&mut self, mut s: Snapshot, now: Instant) {
        let prev = self.last.as_ref().map(|(p, _)| p);
        // a post without the flash level keeps the last one (it decays in the renderer)
        if !s.flashed_given {
            s.flashed = prev.map(|p| p.flashed).unwrap_or(0);
        }
        if s.deaths.is_none() && s.own {
            s.deaths = prev.and_then(|p| p.deaths);
        }
        // dead until the next round's freeze time, or until you're back with health
        let alive_again = s.phase.as_deref() == Some("freezetime") || (s.own && s.state_given && s.health > 0 && !died(prev, &s));
        if died(prev, &s) {
            self.dead_since.get_or_insert(now);
        } else if alive_again {
            self.dead_since = None;
        }
        if let Some(prev) = prev {
            for e in events(prev, &s) {
                self.recent.push((e, now));
            }
        }
        // the bomb clock: started when it's planted, kept in step with the game's countdown
        if s.bomb_planted {
            match s.bomb_left {
                Some(left) => {
                    let elapsed = (BOMB_SECONDS - left).clamp(0.0, BOMB_SECONDS);
                    self.bomb_planted_at = now.checked_sub(Duration::from_secs_f32(elapsed));
                }
                None if self.bomb_planted_at.is_none() => self.bomb_planted_at = Some(now),
                None => {}
            }
        } else {
            self.bomb_planted_at = None;
        }
        self.recent.retain(|(_, t)| now.saturating_duration_since(*t) < Duration::from_secs(3));
        self.last = Some((s, now));
    }

    /// The current snapshot, unless the game went quiet.
    pub fn current(&self, now: Instant) -> Option<&Snapshot> {
        self.last.as_ref().filter(|(_, at)| now.saturating_duration_since(*at) < STALE).map(|(s, _)| s)
    }

    pub fn dead(&self) -> bool {
        self.dead_since.is_some()
    }

    /// Seconds left on the bomb (smooth between posts), while it's planted.
    pub fn bomb_left(&self, now: Instant) -> Option<f32> {
        let at = self.bomb_planted_at?;
        Some((BOMB_SECONDS - now.saturating_duration_since(at).as_secs_f32()).max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn post(team: &str, phase: &str, bomb: &str, health: i64, kills: i64, hs: i64, extra: &str) -> Json {
        crate::json::parse(&format!(r#"{{"provider":{{"appid":730,"steamid":"1"}},"map":{{"name":"de_dust2"}},
          "round":{{"phase":"{phase}","bomb":"{bomb}"{extra}}},
          "player":{{"steamid":"1","team":"{team}","activity":"playing","state":{{"health":{health},"flashed":0,"burning":0,
            "defusekit":true,"round_kills":{kills},"round_killhs":{hs}}},
            "weapons":{{"weapon_0":{{"name":"weapon_knife","state":"holstered"}},
                        "weapon_1":{{"name":"weapon_m4a1","ammo_clip":5,"ammo_clip_max":30,"state":"active"}},
                        "weapon_2":{{"name":"weapon_flashbang","state":"holstered"}}}}}}}}"#)).unwrap()
    }

    #[test]
    fn reads_a_post() {
        let s = parse(&post("CT", "live", "", 80, 1, 0, ""));
        assert!(s.own && s.defusekit);
        assert_eq!((s.team, s.health, s.ammo, s.grenade), (Some(Team::Ct), 80, Some((5, 30)), Some(Grenade::Flash)));
        assert_eq!(s.map.as_deref(), Some("de_dust2"));
        assert!(!s.has_bomb);
        let carrier = crate::json::parse(r#"{"provider":{"appid":730,"steamid":"1"},"player":{"steamid":"1","team":"T",
          "activity":"playing","weapons":{"weapon_3":{"name":"weapon_c4","type":"C4","state":"holstered"}}}}"#).unwrap();
        assert!(parse(&carrier).has_bomb);
    }

    #[test]
    fn finds_events_between_posts() {
        let a = parse(&post("CT", "live", "", 100, 0, 0, ""));
        let b = parse(&post("CT", "live", "planted", 70, 1, 1, ""));
        assert_eq!(events(&a, &b), vec![Event::Kill, Event::Headshot, Event::Damage, Event::BombPlanted]);
        let won = parse(&post("CT", "over", "defused", 70, 1, 1, r#","win_team":"CT""#));
        assert_eq!(events(&b, &won), vec![Event::RoundWin]);
        let lost = parse(&post("T", "over", "", 70, 1, 1, r#","win_team":"CT""#));
        assert!(events(&parse(&post("T", "live", "", 70, 1, 1, "")), &lost).is_empty());
    }

    #[test]
    fn the_bomb_clock_runs_between_posts_and_follows_the_countdown() {
        let t0 = Instant::now();
        let mut tr = Tracker::default();
        tr.update(parse(&post("CT", "live", "", 100, 0, 0, "")), t0);
        assert_eq!(tr.bomb_left(t0), None);
        tr.update(parse(&post("CT", "live", "planted", 100, 0, 0, "")), t0);
        let left = tr.bomb_left(t0 + Duration::from_millis(2500)).unwrap();
        assert!((left - 37.5).abs() < 0.05, "{}", left);
        // a post with the game's own countdown puts it right
        let mut j = post("CT", "live", "planted", 100, 0, 0, "");
        if let Json::Obj(fields) = &mut j {
            fields.push(("phase_countdowns".into(), crate::json::parse(r#"{"phase":"bomb","phase_ends_in":"12.0"}"#).unwrap()));
        }
        let t1 = t0 + Duration::from_secs(30);
        tr.update(parse(&j), t1);
        assert!((tr.bomb_left(t1).unwrap() - 12.0).abs() < 0.05);
        tr.update(parse(&post("CT", "over", "defused", 100, 0, 0, "")), t1);
        assert_eq!(tr.bomb_left(t1), None);
        assert!(tr.current(t1 + STALE).is_none(), "goes stale");
    }

    #[test]
    fn the_flash_level_survives_posts_without_it() {
        let t0 = Instant::now();
        let mut tr = Tracker::default();
        let mut j = post("CT", "live", "", 100, 0, 0, "");
        if let Some(Json::Obj(st)) = field(&mut j, "player").and_then(|p| field(p, "state")) {
            st.retain(|(k, _)| k != "flashed");
            st.push(("flashed".into(), Json::Num(200.0)));
        }
        tr.update(parse(&j), t0);
        assert_eq!(tr.last.as_ref().unwrap().0.flashed, 200);
        // the next post has no "flashed" (or no state at all): kept
        let mut partial = post("CT", "live", "", 100, 0, 0, "");
        if let Some(Json::Obj(st)) = field(&mut partial, "player").and_then(|p| field(p, "state")) {
            st.retain(|(k, _)| k != "flashed");
        }
        tr.update(parse(&partial), t0);
        assert_eq!(tr.last.as_ref().unwrap().0.flashed, 200);
        let explicit = post("CT", "live", "", 100, 0, 0, ""); // says 0: cleared
        tr.update(parse(&explicit), t0);
        assert_eq!(tr.last.as_ref().unwrap().0.flashed, 0);
    }

    fn field<'a>(j: &'a mut Json, key: &str) -> Option<&'a mut Json> {
        match j {
            Json::Obj(fields) => fields.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn with_player(mut j: Json, f: impl FnOnce(&mut Vec<(String, Json)>)) -> Json {
        if let Some(Json::Obj(p)) = field(&mut j, "player") {
            f(p);
        }
        j
    }

    #[test]
    fn death_is_seen_three_ways_and_ends_at_freeze_time() {
        let t0 = Instant::now();
        let alive = || with_player(post("CT", "live", "", 100, 0, 0, ""), |p| {
            p.push(("match_stats".into(), crate::json::parse(r#"{"deaths":2}"#).unwrap()))
        });
        // a) deaths went up
        let mut tr = Tracker::default();
        tr.update(parse(&alive()), t0);
        assert!(!tr.dead());
        tr.update(parse(&with_player(post("CT", "live", "", 100, 0, 0, ""), |p| {
            p.push(("match_stats".into(), crate::json::parse(r#"{"deaths":3}"#).unwrap()))
        })), t0);
        assert!(tr.dead(), "deaths went up");
        // b) the camera moved to someone else
        let mut tr = Tracker::default();
        tr.update(parse(&alive()), t0);
        tr.update(parse(&with_player(post("CT", "live", "", 100, 0, 0, ""), |p| {
            for (k, v) in p.iter_mut() {
                if k == "steamid" {
                    *v = Json::Str("someone else".into());
                }
            }
        })), t0);
        assert!(tr.dead(), "spectating");
        // c) 0 health, or no state at all
        let mut tr = Tracker::default();
        tr.update(parse(&alive()), t0);
        tr.update(parse(&post("CT", "live", "", 0, 0, 0, "")), t0);
        assert!(tr.dead(), "0 health");
        let mut tr = Tracker::default();
        tr.update(parse(&alive()), t0);
        tr.update(parse(&with_player(post("CT", "live", "", 100, 0, 0, ""), |p| p.retain(|(k, _)| k != "state"))), t0);
        assert!(tr.dead(), "no state");
        // still dead through the end of the round, alive at the next freeze time
        tr.update(parse(&with_player(post("CT", "over", "", 0, 0, 0, ""), |p| p.retain(|(k, _)| k != "state"))), t0);
        assert!(tr.dead());
        tr.update(parse(&post("CT", "freezetime", "", 100, 0, 0, "")), t0);
        assert!(!tr.dead());
        // not in a live round: no death (warmup, the menu)
        let mut tr = Tracker::default();
        tr.update(parse(&post("CT", "warmup", "", 0, 0, 0, "")), t0);
        assert!(!tr.dead());
    }
}
