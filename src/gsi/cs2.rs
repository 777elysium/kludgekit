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
    pub team: Option<Team>,
    pub health: i64,
    pub flashed: i64,
    pub burning: i64,
    pub defusekit: bool,
    pub round_kills: i64,
    pub round_killhs: i64,
    /// the weapon in hand: (rounds in the magazine, its size)
    pub ammo: Option<(i64, i64)>,
    pub grenade: Option<Grenade>,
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
        s.own = p.get("activity").and_then(|a| a.str()) == Some("playing") && p.get("steamid").and_then(|v| v.str()) == me && me.is_some();
        if let Some(st) = p.get("state") {
            s.health = int(st.get("health"));
            s.flashed = int(st.get("flashed"));
            s.burning = int(st.get("burning"));
            s.defusekit = st.get("defusekit").and_then(|d| d.boolean()).unwrap_or(false);
            s.round_kills = int(st.get("round_kills"));
            s.round_killhs = int(st.get("round_killhs"));
        }
        if let Some(ws) = p.get("weapons") {
            let mut first_grenade = None;
            for (_, w) in ws.obj() {
                let active = w.get("state").and_then(|v| v.str()) == Some("active");
                let g = w.get("name").and_then(|n| n.str()).and_then(Grenade::from_name);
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

/// Follows the posts: the latest snapshot, recent events and the bomb clock.
#[derive(Default)]
pub struct Tracker {
    pub last: Option<(Snapshot, Instant)>,
    pub bomb_planted_at: Option<Instant>,
    /// events with when they happened, newest last (kept a few seconds for the shaders)
    pub recent: Vec<(Event, Instant)>,
}

impl Tracker {
    pub fn update(&mut self, s: Snapshot, now: Instant) {
        if let Some((prev, _)) = &self.last {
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
}
