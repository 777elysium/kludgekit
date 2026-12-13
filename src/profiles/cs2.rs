//! Counter-Strike 2 on a 60% board, in three layers (drawn about 60 times a second):
//!
//! 1. Team base: the whole board steel blue (CT) or warm amber (T) at about a quarter, breathing
//!    in a slow wave during freeze time.
//! 2. Key states: WASD white; R pulsing red with the magazine under a quarter; E cyan with a
//!    defuse kit; 4 tinted by your grenade (unlit without one); 5 pulsing red-orange while you
//!    carry the C4.
//! 3. Board-wide shaders over (x, y, t): the C4 timer, flashbang white-out, fire on the bottom
//!    row, a ripple on a kill, a crosshair beam on a headshot, a team-colour wave on a round won,
//!    a red edge on damage.
//!
//! Spectating or dead, only the team base, the bomb and round wins show.

use super::{mix, scale, spots, Spot};
use crate::gsi::cs2::{Event, Grenade, Snapshot, Team, Tracker, BOMB_SECONDS};
use crate::overlay::Entry;
use std::time::Instant;

pub const CT_BLUE: [u8; 3] = [70, 130, 180];
pub const T_AMBER: [u8; 3] = [255, 160, 40];
const WHITE: [u8; 3] = [255, 255, 255];
const RED: [u8; 3] = [255, 0, 0];
const CYAN: [u8; 3] = [0, 220, 255];
const FIRE: [u8; 3] = [255, 70, 0];
const BASE_LEVEL: f32 = 0.25;

pub fn team_colour(t: Option<Team>) -> [u8; 3] {
    match t {
        Some(Team::T) => T_AMBER,
        _ => CT_BLUE,
    }
}

fn grenade_colour(g: Grenade) -> [u8; 3] {
    match g {
        Grenade::He => [255, 40, 0],
        Grenade::Flash => [255, 255, 255],
        Grenade::Smoke => [140, 140, 150],
        Grenade::Fire => [255, 110, 0],
        Grenade::Decoy => [0, 200, 60],
    }
}

/// Layer 1.
fn team_base(s: &Snapshot, k: &Spot, t: f32) -> [u8; 3] {
    let c = team_colour(s.team);
    let level = if s.phase.as_deref() == Some("freezetime") {
        // a gentle wave moving across the board
        BASE_LEVEL + 0.12 * (t * 2.2 - k.x * 6.0).sin()
    } else {
        BASE_LEVEL
    };
    scale(c, level)
}

/// Layer 2: a key's own colour, if it has one now.
fn key_state(s: &Snapshot, k: &Spot, t: f32) -> Option<[u8; 3]> {
    if !s.own {
        return None;
    }
    match k.id {
        "W" | "A" | "S" | "D" => Some(WHITE),
        "R" => match s.ammo {
            Some((clip, max)) if max >= 2 && (clip as f32) < max as f32 * 0.25 => {
                Some(mix([50, 0, 0], RED, 0.5 + 0.5 * (t * 9.0).sin()))
            }
            _ => None,
        },
        "E" if s.defusekit => Some(CYAN),
        "4" => s.grenade.map(grenade_colour),
        // the C4 is slot 5: lit while you carry it
        "5" if s.has_bomb => Some(mix([120, 25, 0], [255, 70, 0], 0.5 + 0.5 * (t * 3.0).sin())),
        _ => None,
    }
}

/// The C4 timer: how the board looks at key `k` with `left` seconds to go.
pub fn bomb(k: &Spot, left: f32, kit: bool, t: f32) -> ([u8; 3], f32) {
    let critical = if kit { left < 5.0 } else { left < 10.0 };
    if critical {
        return (RED, 0.9); // too late to defuse: solid red
    }
    let colour = if kit { CYAN } else { [255, 30, 0] };
    let elapsed = BOMB_SECONDS - left;
    // the beeps speed up: from about one a second to four, like the bomb's
    let freq = 0.9 + 3.1 * (elapsed / BOMB_SECONDS);
    let phase = (t * freq).fract();
    let d = ((k.x - 0.5).powi(2) + ((k.y - 0.5) * 0.6).powi(2)).sqrt();
    let reach = 0.62;
    let (ring, cluster) = if left > 10.0 {
        (phase * reach, 0.0) // expanding from the middle
    } else {
        // the last 10 s: rings close in, the middle cluster glows
        ((1.0 - phase) * reach * (left / 10.0).max(0.25), (1.0 - d / 0.22).max(0.0))
    };
    let band = (-((d - ring) / 0.07).powi(2)).exp();
    (colour, (band * 0.9 + cluster * 0.8).min(1.0))
}

/// Seconds since the latest event of a kind, if it was recent.
fn since(tr: &Tracker, e: Event, now: Instant) -> Option<f32> {
    tr.recent.iter().rev().find(|(x, _)| *x == e).map(|(_, at)| now.saturating_duration_since(*at).as_secs_f32())
}

fn over(c: [u8; 3], top: [u8; 3], a: f32) -> [u8; 3] {
    mix(c, top, a)
}

/// How strongly a flash level (0–1) whites out the board: boosted, so a partial flash is
/// already clearly white (40 of 255 is about 70% white) and anything past 100 is full white.
pub fn flash_white(level: f32) -> f32 {
    (level.clamp(0.0, 1.0) * 3.0).min(1.0).sqrt()
}

const CRIMSON: [u8; 3] = [150, 0, 25];
const ASH: [u8; 3] = [22, 20, 24];

/// Dead: a slow crimson pulse rolling up the board over dark grey, fading in over half a second.
pub fn death(k: &Spot, since: f32, t: f32) -> [u8; 3] {
    let wave = 0.5 + 0.5 * (t * 1.3 + k.y * 2.5).sin();
    mix(ASH, mix(ASH, CRIMSON, 0.25 + 0.6 * wave), (since / 0.5).min(1.0))
}

/// `flash` is the smoothed flashbang level, 0–1.
pub fn render(tr: &Tracker, flash: f32, now: Instant, t: f32) -> Vec<Entry> {
    let Some(s) = tr.current(now) else { return Vec::new() };
    if s.team.is_none() && s.map.is_none() {
        return Vec::new(); // the main menu
    }
    let bomb_left = tr.bomb_left(now);
    let kill = since(tr, Event::Kill, now).filter(|a| *a < 0.7);
    let headshot = since(tr, Event::Headshot, now).filter(|a| *a < 0.6);
    let damage = since(tr, Event::Damage, now).filter(|a| *a < 0.35);
    let win = since(tr, Event::RoundWin, now).filter(|a| *a < 1.4);
    let rows: Vec<f32> = {
        let mut ys: Vec<f32> = spots().iter().map(|k| k.y).collect();
        ys.sort_by(|a, b| a.partial_cmp(b).unwrap());
        ys
    };
    let bottom = rows.last().copied().unwrap_or(1.0);
    let dead = tr.dead_since.map(|d| now.saturating_duration_since(d).as_secs_f32());
    spots().iter().map(|k| {
        let mut c = match dead {
            // dead: the death state replaces the team base and key layers
            Some(since) => death(k, since, t),
            None => {
                // 1. team base
                let mut c = team_base(s, k, t);
                // 2. key states
                if let Some(own) = key_state(s, k, t) {
                    c = own;
                }
                c
            }
        };
        // 3. shaders
        if let Some(left) = bomb_left {
            let (bc, a) = bomb(k, left, s.defusekit && s.own, t);
            c = over(c, bc, a);
        }
        if dead.is_none() && s.own && s.burning > 0 && (k.y - bottom).abs() < 0.05 {
            let flicker = 0.55 + 0.25 * (t * 23.0 + k.x * 17.0).sin() + 0.2 * (t * 37.0 + k.x * 5.0).sin();
            c = over(c, mix([200, 0, 0], FIRE, flicker), (s.burning as f32 / 255.0).max(0.4) * flicker.clamp(0.0, 1.0));
        }
        if let Some(age) = kill {
            let d = ((k.x - 0.5).powi(2) + ((k.y - 0.5) * 0.6).powi(2)).sqrt();
            let ring = age / 0.7 * 0.65;
            let a = (-((d - ring) / 0.06).powi(2)).exp() * (1.0 - age / 0.7);
            c = over(c, [255, 230, 160], a);
        }
        if let Some(age) = headshot {
            let on_line = (k.x - 0.5).abs() < 0.04 || (k.y - 0.5).abs() < 0.11;
            if on_line {
                c = over(c, [255, 40, 40], 1.0 - age / 0.6);
            }
        }
        if let Some(age) = win {
            // a band of team colour rising from the bottom row
            let front = 1.0 - age / 1.0;
            let a = (-((k.y - front) / 0.15).powi(2)).exp() * (1.0 - (age - 1.0).max(0.0) / 0.4);
            c = over(c, team_colour(s.team), a);
        }
        if let Some(age) = damage {
            let edge = ((k.x - 0.5).abs() * 2.0).max((k.y - 0.5).abs() * 2.0);
            c = over(c, RED, edge.powi(3) * (1.0 - age / 0.35));
        }
        // the flashbang over everything else
        if dead.is_none() && flash > 0.0 {
            c = over(c, WHITE, flash_white(flash));
        }
        (k.led, c, 1.0)
    }).collect()
}

/// A made-up moment, for `kludgekit gsi preview`: live-ct, freeze-t, low-ammo, bomb, bomb-kit,
/// bomb-late, flashed, burning, kill, headshot, win, damage, dead, bomb-carrier. `at` is seconds into it.
pub fn preview(scene: &str, at: f32) -> Option<Vec<Entry>> {
    let (team, phase, bomb, kit, clip, burning, flashed) = match scene {
        "live-ct" => ("CT", "live", "", true, 30, 0, 0),
        "freeze-t" => ("T", "freezetime", "", false, 30, 0, 0),
        "low-ammo" => ("T", "live", "", false, 4, 0, 0),
        "bomb" => ("T", "live", "planted", false, 30, 0, 0),
        "bomb-kit" | "bomb-late" => ("CT", "live", "planted", true, 30, 0, 0),
        "flashed" => ("CT", "live", "", false, 30, 0, 200),
        "burning" => ("T", "live", "", false, 30, 255, 0),
        "kill" | "headshot" | "win" | "damage" | "dead" => ("CT", "live", "", true, 30, 0, 0),
        "bomb-carrier" => ("T", "live", "", false, 30, 0, 0),
        _ => return None,
    };
    let j = crate::json::parse(&format!(r#"{{"provider":{{"appid":730,"steamid":"1"}},"map":{{"name":"de_dust2"}},
      "round":{{"phase":"{phase}","bomb":"{bomb}"}},
      "player":{{"steamid":"1","team":"{team}","activity":"playing","state":{{"health":100,"flashed":{flashed},"burning":{burning},
        "defusekit":{kit},"round_kills":0,"round_killhs":0}},
        "weapons":{{"weapon_1":{{"name":"weapon_ak47","ammo_clip":{clip},"ammo_clip_max":30,"state":"active"}},
                    "weapon_2":{{"name":"weapon_smokegrenade","state":"holstered"}}{c4}}}}}}}"#,
        c4 = if scene == "bomb-carrier" { r#","weapon_3":{"name":"weapon_c4","state":"holstered"}"# } else { "" }))?;
    let start = Instant::now();
    let mut tr = Tracker::default();
    tr.update(crate::gsi::cs2::parse(&j), start);
    let elapsed = match scene {
        "bomb-kit" => 32.0,  // 8 s left with a kit: still cyan
        "bomb-late" => 36.5, // 3.5 s left: too late even with a kit
        _ => 0.0,
    };
    if elapsed > 0.0 {
        tr.bomb_planted_at = start.checked_sub(std::time::Duration::from_secs_f32(elapsed));
    }
    let ev = match scene {
        "kill" => Some(Event::Kill),
        "headshot" => Some(Event::Headshot),
        "win" => Some(Event::RoundWin),
        "damage" => Some(Event::Damage),
        _ => None,
    };
    if let Some(e) = ev {
        tr.recent.push((e, start));
    }
    let now = start + std::time::Duration::from_secs_f32(at);
    // keep the snapshot fresh at `now`
    if let Some((_, t)) = tr.last.as_mut() {
        *t = now;
    }
    if scene == "dead" {
        tr.dead_since = Some(start);
    }
    if elapsed > 0.0 {
        tr.bomb_planted_at = now.checked_sub(std::time::Duration::from_secs_f32(elapsed));
    }
    Some(render(&tr, flashed as f32 / 255.0, now, at))
}

/// Follows the flashbang level smoothly: up at once, down gently between posts.
pub fn smooth_flash(shown: f32, target: f32, dt: f32) -> f32 {
    if target >= shown {
        target
    } else {
        (shown - dt * 1.5).max(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gsi::cs2::parse;
    use std::time::Duration;

    fn tracker(team: &str, phase: &str, bomb: &str, kit: bool, clip: i64, extra_state: &str) -> Tracker {
        let j = crate::json::parse(&format!(r#"{{"provider":{{"appid":730,"steamid":"1"}},"map":{{"name":"de_mirage"}},
          "round":{{"phase":"{phase}","bomb":"{bomb}"}},
          "player":{{"steamid":"1","team":"{team}","activity":"playing","state":{{"health":100,"flashed":0,"burning":0,
            "defusekit":{kit},"round_kills":0,"round_killhs":0{extra_state}}},
            "weapons":{{"weapon_1":{{"name":"weapon_ak47","ammo_clip":{clip},"ammo_clip_max":30,"state":"active"}},
                        "weapon_2":{{"name":"weapon_hegrenade","state":"holstered"}}}}}}}}"#)).unwrap();
        let mut tr = Tracker::default();
        tr.update(parse(&j), Instant::now());
        tr
    }

    fn at(l: &[Entry], id: &str) -> [u8; 3] {
        let led = crate::protocol::key_by_id(id).unwrap().led;
        l.iter().find(|e| e.0 == led).unwrap().1
    }

    #[test]
    fn layers_one_and_two() {
        let now = Instant::now();
        let tr = tracker("CT", "live", "", true, 30, "");
        let l = render(&tr, 0.0, now, 0.0);
        assert_eq!(l.len(), crate::protocol::layout().len(), "the whole board");
        assert_eq!(at(&l, "F"), scale(CT_BLUE, BASE_LEVEL));
        assert_eq!(at(&l, "W"), WHITE);
        assert_eq!(at(&l, "E"), CYAN);
        assert_eq!(at(&l, "4"), grenade_colour(Grenade::He));
        assert_eq!(at(&l, "R"), scale(CT_BLUE, BASE_LEVEL), "a full magazine: R is base");
        let low = tracker("T", "live", "", false, 5, "");
        let l = render(&low, 0.0, now, 0.0);
        assert_eq!(at(&l, "F"), scale(T_AMBER, BASE_LEVEL));
        assert!(at(&l, "R")[0] > at(&l, "R")[1] + 40, "R pulses red: {:?}", at(&l, "R"));
        assert_eq!(at(&l, "E"), scale(T_AMBER, BASE_LEVEL), "no kit");
        // freeze time breathes
        let ft = tracker("CT", "freezetime", "", false, 30, "");
        assert_ne!(at(&render(&ft, 0.0, now, 0.0), "F"), at(&render(&ft, 0.0, now, 0.7), "F"));
    }

    #[test]
    fn death_covers_the_board_until_freeze_time() {
        let now = Instant::now();
        let mut tr = tracker("CT", "live", "", true, 30, "");
        tr.dead_since = Some(now - Duration::from_secs(1));
        let l = render(&tr, 1.0, now, 0.0);
        let g = at(&l, "G");
        assert!(g[0] > g[1] + 20 && g[0] < 160, "crimson over grey: {:?}", g);
        assert_ne!(at(&l, "W"), WHITE, "no key layer");
        assert_ne!(g, WHITE, "no flash while dead");
        // the bomb still shows over it
        tr.bomb_planted_at = Some(now - Duration::from_secs(37));
        assert_eq!(at(&render(&tr, 0.0, now, 0.0), "G"), mix(at(&l, "G"), RED, 0.9));
    }

    #[test]
    fn the_bomb_shader() {
        let k = Spot { led: 0, id: "G", x: 0.5, y: 0.5 };
        assert_eq!(bomb(&k, 4.0, true, 0.0), (RED, 0.9));
        assert_eq!(bomb(&k, 8.0, false, 0.0), (RED, 0.9));
        assert_eq!(bomb(&k, 8.0, true, 0.0).0, CYAN);
        assert_ne!(bomb(&k, 30.0, false, 0.0).0, RED);
        // the ring moves outward over time early on
        let edge = Spot { led: 1, id: "Esc", x: 0.03, y: 0.1 };
        let a: Vec<f32> = (0..10).map(|i| bomb(&edge, 35.0, false, i as f32 * 0.1).1).collect();
        assert!(a.iter().cloned().fold(0.0, f32::max) > 0.5, "the ring reaches the edge: {:?}", a);
        // the last 10 s keep the middle lit
        assert!(bomb(&k, 9.0, true, 0.0).1 > 0.7);
    }

    #[test]
    fn flash_fire_and_events() {
        let now = Instant::now();
        let tr = tracker("CT", "live", "", false, 30, "");
        assert_eq!(at(&render(&tr, 1.0, now, 0.0), "G"), WHITE);
        let fire = {
            let j = crate::json::parse(r#"{"provider":{"appid":730,"steamid":"1"},"map":{"name":"x"},"round":{"phase":"live"},
              "player":{"steamid":"1","team":"T","activity":"playing","state":{"health":90,"burning":255}}}"#).unwrap();
            let mut t = Tracker::default();
            t.update(parse(&j), now);
            t
        };
        let l = render(&fire, 0.0, now, 0.0);
        assert!(at(&l, "Space")[0] > 150 && at(&l, "Space")[2] < 60, "the bottom row burns: {:?}", at(&l, "Space"));
        assert_eq!(at(&l, "Q"), scale(T_AMBER, BASE_LEVEL), "only the bottom row");
        // a headshot lights the crosshair lines
        let mut hs = tracker("CT", "live", "", false, 30, "");
        hs.recent.push((Event::Headshot, now));
        let l = render(&hs, 0.0, now, 0.0);
        let g = at(&l, "G");
        assert!(g[0] > 200 && g[1] < 80, "{:?}", g);
        assert_eq!(at(&l, "Esc"), scale(CT_BLUE, BASE_LEVEL));
        // stale: nothing
        assert!(render(&tr, 0.0, now + Duration::from_secs(20), 0.0).is_empty());
        assert_eq!(smooth_flash(0.0, 1.0, 0.016), 1.0);
        // a partial flash is clearly white, over the key layer too
        let part = render(&tr, 50.0 / 255.0, now, 0.0);
        assert!(at(&part, "G").iter().all(|v| *v > 100), "{:?}", at(&part, "G"));
        assert!(at(&part, "W") == WHITE && at(&part, "E")[0] > 100);
        assert!(flash_white(40.0 / 255.0) > 0.65 && flash_white(100.0 / 255.0) == 1.0);
        // the C4 carrier's 5
        let carrier = preview("bomb-carrier", 0.2).unwrap();
        let five = at(&carrier, "5");
        assert!(five[0] > 100 && five[2] < 20, "{:?}", five);
        assert_eq!(at(&preview("live-ct", 0.2).unwrap(), "5"), scale(CT_BLUE, BASE_LEVEL));
        assert!(smooth_flash(1.0, 0.0, 0.1) > 0.8);
    }
}
