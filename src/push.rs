//! Games that send their own state (rule 1): a UDP listener on 127.0.0.1:41975 for one JSON
//! object per datagram, starting with NVForever (its `NVF_STATE_OUT` switch). Nothing is read
//! from the game; when it stops sending for 2 seconds (closed), its lighting goes away.

use crate::json::Json;
use crate::overlay::Entry;
use crate::spire::{add_flash, Flash};
use std::io::Write;
use std::net::UdpSocket;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PORT: u16 = 41975;

/// When the last message came (ms since the epoch), so the log follower stands aside.
static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// A game is sending its state now.
pub fn receiving() -> bool {
    now_ms().saturating_sub(LAST.load(std::sync::atomic::Ordering::Relaxed)) < STALE.as_millis() as u64
}
const STALE: Duration = Duration::from_secs(2);

/// NVForever's message (docs/design/state-out.md in its repository).
#[derive(Clone, Debug, PartialEq)]
pub struct NvState {
    pub hp: f32,
    pub max_hp: f32,
    pub ap: f32,
    pub max_ap: f32,
    pub rads: f32,
    pub max_rads: f32,
    pub in_vats: bool,
    pub pipboy_open: bool,
    pub dead: bool,
    pub hud_color: [u8; 3],
}

pub const AMBER: [u8; 3] = [255, 182, 66];

fn num(j: &Json, k: &str) -> Option<f32> {
    match j.get(k)? {
        Json::Num(n) if n.is_finite() => Some(*n as f32),
        _ => None,
    }
}

fn flag(j: &Json, k: &str) -> bool {
    j.get(k).and_then(|v| v.boolean()).unwrap_or(false)
}

pub fn parse_nvforever(j: &Json) -> Option<NvState> {
    if j.get("game").and_then(|g| g.str()) != Some("nvforever") {
        return None;
    }
    let hud_color = j.get("hud_color").and_then(|c| c.str()).and_then(crate::store::parse_color).unwrap_or(AMBER);
    Some(NvState {
        hp: num(j, "hp")?.max(0.0),
        max_hp: num(j, "max_hp")?.max(0.0),
        ap: num(j, "ap").unwrap_or(0.0).max(0.0),
        max_ap: num(j, "max_ap").unwrap_or(0.0).max(0.0),
        rads: num(j, "rads").unwrap_or(0.0).max(0.0),
        max_rads: num(j, "max_rads").filter(|m| *m > 0.0).unwrap_or(1000.0),
        in_vats: flag(j, "in_vats"),
        pipboy_open: flag(j, "pipboy_open"),
        dead: flag(j, "dead"),
        hud_color,
    })
}

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    [m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2])]
}

fn bar(out: &mut Vec<Entry>, ids: &[&str], frac: f32, c: [u8; 3]) {
    let lit = frac.clamp(0.0, 1.0) * ids.len() as f32;
    for (i, id) in ids.iter().enumerate() {
        if let Some(k) = crate::protocol::key_by_id(id) {
            out.push((k.led, mix(mix([0, 0, 0], c, 0.12), c, lit - i as f32), 1.0));
        }
    }
}

const RED: [u8; 3] = [230, 0, 0];
const RAD: [u8; 3] = [140, 255, 0];

/// HP on 1–0 in the HUD colour (amber by default), red and pulsing below a quarter; AP on Q–P;
/// rads on A–L; the HUD colour on Esc, -, = and Backspace (breathing while the Pip-Boy is
/// open). The board pulses red while you're dead.
pub fn render_nvforever(s: &NvState, t: f32, flash: Option<Flash>, now: Instant) -> Vec<Entry> {
    let mut out = Vec::new();
    let pulse = |speed: f32| 0.5 + 0.5 * (t * speed).sin();
    if s.dead {
        for k in crate::protocol::layout() {
            out.push((k.led, [200, 0, 0], 0.25 + 0.4 * pulse(2.0)));
        }
        return out;
    }
    if s.max_hp > 0.0 {
        let hp = s.hp / s.max_hp;
        let hp_colour = if hp < 0.25 { mix([60, 0, 0], RED, pulse(6.0)) } else { s.hud_color };
        bar(&mut out, &["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"], hp, hp_colour);
    }
    if s.max_ap > 0.0 {
        bar(&mut out, &["Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P"], s.ap / s.max_ap, s.hud_color);
    }
    // always shown (dim when clean), so you can see the meter is there
    bar(&mut out, &["A", "S", "D", "F", "G", "H", "J", "K", "L"], s.rads / s.max_rads, RAD);
    let hud = if s.pipboy_open { mix(mix([0, 0, 0], s.hud_color, 0.3), s.hud_color, pulse(2.5)) } else { s.hud_color };
    for id in ["Esc", "Minus", "Equal", "Backspace"] {
        if let Some(k) = crate::protocol::key_by_id(id) {
            out.push((k.led, hud, 1.0));
        }
    }
    add_flash(&mut out, flash, now);
    out
}

/// The flash a change calls for: hurt red, healed green, entering V.A.T.S. in the HUD colour.
pub fn flash_for(prev: &NvState, cur: &NvState) -> Option<[u8; 3]> {
    if cur.in_vats && !prev.in_vats {
        return Some(mix(cur.hud_color, [255, 255, 255], 0.3));
    }
    if cur.dead || (cur.max_hp - prev.max_hp).abs() > 0.5 {
        return None;
    }
    if cur.hp < prev.hp - 0.5 {
        Some([255, 0, 0])
    } else if cur.hp > prev.hp + 0.5 {
        Some([0, 255, 80])
    } else {
        None
    }
}

fn status(msg: &str) {
    eprintln!("kludgekit push: {}", msg);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crate::store::config_dir().join("push.log")) {
        let _ = writeln!(f, "{}", msg);
    }
}

/// Runs in the helper: the listener, and a 30 fps sender that clears the lighting 2 s after the
/// last message.
pub fn serve() {
    let sock = match UdpSocket::bind(("127.0.0.1", PORT)) {
        Ok(s) => s,
        Err(e) => {
            status(&format!("can't listen on 127.0.0.1:{}: {}", PORT, e));
            std::thread::sleep(Duration::from_secs(60));
            return;
        }
    };
    let latest: Arc<Mutex<Option<(NvState, Instant)>>> = Arc::new(Mutex::new(None));
    let l2 = latest.clone();
    std::thread::spawn(move || {
        let start = Instant::now();
        let mut sender: Option<crate::overlay::Sender> = None;
        let mut prev: Option<NvState> = None;
        let mut flash: Option<Flash> = None;
        loop {
            let now = Instant::now();
            let cur = l2.lock().unwrap().clone();
            match cur {
                Some((s, at)) if now.saturating_duration_since(at) < STALE => {
                    if sender.is_none() {
                        status("receiving from NVForever");
                        sender = Some(crate::overlay::Sender::new("NVForever"));
                    }
                    if let Some(c) = prev.as_ref().and_then(|p| flash_for(p, &s)) {
                        flash = Some(Flash(c, now));
                    }
                    let layer = render_nvforever(&s, start.elapsed().as_secs_f32(), flash, now);
                    sender.as_ref().unwrap().send(&layer);
                    prev = Some(s);
                }
                _ => {
                    if let Some(s) = sender.take() {
                        s.send(&[]);
                        status("NVForever stopped sending (closed?)");
                    }
                    prev = None;
                }
            }
            std::thread::sleep(Duration::from_millis(33));
        }
    });
    let mut buf = vec![0u8; 65536];
    loop {
        let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
        if !from.ip().is_loopback() {
            continue;
        }
        let Some(j) = std::str::from_utf8(&buf[..n]).ok().and_then(crate::json::parse) else { continue };
        if let Some(s) = parse_nvforever(&j) {
            LAST.store(now_ms(), std::sync::atomic::Ordering::Relaxed);
            *latest.lock().unwrap() = Some((s, Instant::now()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MSG: &str = r##"{"game":"nvforever","v":1,"hp":152,"max_hp":190,"ap":61,"max_ap":85,"rads":213,"max_rads":1000,
        "in_vats":false,"pipboy_open":false,"dead":false,"playing":true,"hud_shown":true,"hud_color":"#FFB642"}"##;

    fn at(l: &[Entry], id: &str) -> Option<[u8; 3]> {
        let led = crate::protocol::key_by_id(id)?.led;
        l.iter().rev().find(|e| e.0 == led).map(|e| e.1)
    }

    #[test]
    fn reads_the_message() {
        let s = parse_nvforever(&crate::json::parse(MSG).unwrap()).unwrap();
        assert_eq!((s.hp, s.max_hp, s.ap, s.max_ap, s.rads), (152.0, 190.0, 61.0, 85.0, 213.0));
        assert_eq!(s.hud_color, AMBER);
        assert!(parse_nvforever(&crate::json::parse(r#"{"game":"other","hp":1,"max_hp":2}"#).unwrap()).is_none());
    }

    #[test]
    fn keys_and_flashes() {
        let s = parse_nvforever(&crate::json::parse(MSG).unwrap()).unwrap();
        let now = Instant::now();
        let l = render_nvforever(&s, 0.0, None, now);
        assert_eq!(at(&l, "1"), Some(AMBER));
        assert_ne!(at(&l, "0"), Some(AMBER)); // 80% of the bar
        assert_eq!(at(&l, "Q"), Some(AMBER));
        assert_eq!(at(&l, "A"), Some(RAD)); // 213 rads: the first two of nine
        assert_ne!(at(&l, "D"), Some(RAD));
        assert_eq!(at(&l, "Esc"), Some(AMBER));
        let low = NvState { hp: 30.0, ..s.clone() };
        assert_ne!(at(&render_nvforever(&low, 0.3, None, now), "1"), Some(AMBER)); // red below a quarter
        assert_eq!(flash_for(&s, &low), Some([255, 0, 0]));
        assert_eq!(flash_for(&low, &s), Some([0, 255, 80]));
        assert!(flash_for(&s, &NvState { in_vats: true, ..s.clone() }).is_some());
        let dead = NvState { dead: true, hp: 0.0, ..s.clone() };
        assert_eq!(render_nvforever(&dead, 0.0, None, now).len(), crate::protocol::layout().len());
    }
}
