//! Resident Evil 4 (2005, the Steam release, bio4.exe under Proton), read from the running game's
//! memory (it's on the allowlist of games without anti-cheat). Nothing is written to the game.
//! The board is the remake's (`profiles::re4r`): this turns what it reads into the same
//! `gsi::re4r::Snapshot` — health, the weapon's magazine, Ashley, the area's stage (village,
//! castle, island), the merchant and typewriter, and cutscenes and menus.
//!
//! The game keeps its state in one big struct (GLOBAL_WK, "pG"). Its address is in a pointer that
//! the game's own code loads, so we find that code by its bytes (the same patterns re4_tweaks uses,
//! which hold across the Steam versions) and read the pointer out of the instruction. No fixed
//! addresses, so a game update that moves things around doesn't need a new KludgeKit.

use crate::overlay::Entry;
use crate::procmem::{self, Error, Mem, Region};
use std::io::Write;
use std::time::{Duration, Instant};

pub const SOURCE: &str = "Resident Evil 4";
pub const PROGRAM: &str = "bio4.exe";

/// `mov eax, [pG]` … (re4_tweaks: "Grab pointer to pG"); the pointer's address is at +1.
const PG_CODE: &str = "A1 ?? ?? ?? ?? B9 FF FF FF 7F 21 48 ?? A1";
/// `mov eax, [pPL]` …: the player object, null outside play (title, menus); address at +1.
const PL_CODE: &str = "A1 ?? ?? ?? ?? D8 CC D8 C9 D8 CA D9 5D ?? D9 45 ??";
/// … `mov edx, [pAS]`: Ashley's object, null when she isn't with you; address at +6.
const AS_CODE: &str = "A8 02 74 16 8B 15";

/// `cmp byte [ecx+4FC0h], 10h; je …; mov ecx, ItemMgr` (re4_tweaks: "ItemMgr"); the item
/// manager object's address is at +0xE. Its +0xC is the equipped weapon (a cItem: id at +0,
/// rounds loaded × 8 at +8).
const ITEMS_CODE: &str = "80 B9 C0 4F 00 00 10 0F 84 ?? ?? ?? ?? B9";

/// Where the read starts inside GLOBAL_WK, and how much: the player block (0x4FA0–0x4FCF) and the
/// STATUS flags (0x501C–0x502B).
const READ_AT: u64 = 0x4FA0;
const READ_LEN: usize = 0x30;
const FLAGS_AT: usize = 0x7C;
const READ_FULL: usize = 0x8C;

pub fn pattern(s: &str) -> Vec<Option<u8>> {
    s.split_whitespace().map(|b| u8::from_str_radix(b, 16).ok()).collect()
}

/// Every offset in `buf` where `pat` matches (None = any byte).
pub fn matches(buf: &[u8], pat: &[Option<u8>]) -> Vec<usize> {
    if pat.is_empty() || buf.len() < pat.len() {
        return Vec::new();
    }
    let first = pat[0];
    (0..=buf.len() - pat.len())
        .filter(|&i| first.map(|f| buf[i] == f).unwrap_or(true)
            && pat.iter().zip(&buf[i..]).all(|(p, b)| p.map(|p| p == *b).unwrap_or(true)))
        .collect()
}

fn scan(mem: &Mem, regions: &[Region], pat: &[Option<u8>]) -> Vec<u64> {
    const CHUNK: u64 = 4 << 20;
    let mut hits = Vec::new();
    for r in regions {
        let mut at = r.start;
        while at < r.end {
            let len = CHUNK.min(r.end - at);
            let extra = (pat.len() as u64 - 1).min(r.end - at - len);
            let mut buf = vec![0u8; (len + extra) as usize];
            if mem.read(at, &mut buf).is_ok() {
                hits.extend(matches(&buf, pat).into_iter().filter(|&i| (i as u64) < len).map(|i| at + i as u64));
            }
            at += len;
        }
    }
    hits
}

/// SizeOfImage from a PE header (the first page of bio4.exe), if it is one.
pub fn pe_image_size(h: &[u8]) -> Option<u64> {
    if h.len() < 0x40 || &h[..2] != b"MZ" {
        return None;
    }
    let pe = u32::from_le_bytes(h[0x3C..0x40].try_into().ok()?) as usize;
    let at = pe + 24 + 56; // signature + file header, then SizeOfImage in the optional header
    if h.len() < at + 4 || &h[pe..pe + 4] != b"PE\0\0" {
        return None;
    }
    let size = u32::from_le_bytes(h[at..at + 4].try_into().ok()?) as u64;
    (size > 0 && size <= 0x1000_0000).then_some(size)
}

/// The game's code. Wine maps only part of bio4.exe from the file (its header) and loads the rest
/// into plain memory, so this is every readable mapping inside the program's image, from where
/// its header is mapped to the size the header gives. Without a header: the mappings of
/// bio4.exe, or executable anonymous memory in the 32-bit range.
pub fn code_regions(pid: i32) -> Result<Vec<Region>, Error> {
    let maps = procmem::mappings(pid)?;
    let own: Vec<Region> = maps.iter()
        .filter(|(_, perms, path)| perms.starts_with('r') && path.to_lowercase().ends_with(PROGRAM))
        .map(|(r, _, _)| *r).collect();
    if let Ok(mem) = Mem::open(pid) {
        for r in &own {
            let mut h = [0u8; 0x400];
            if mem.read(r.start, &mut h).is_err() {
                continue;
            }
            if let Some(size) = pe_image_size(&h) {
                let (lo, hi) = (r.start, r.start + size);
                return Ok(maps.iter()
                    .filter(|(m, perms, _)| perms.starts_with('r') && m.end > lo && m.start < hi)
                    .map(|(m, _, _)| Region { start: m.start.max(lo), end: m.end.min(hi) })
                    .collect());
            }
        }
    }
    if !own.is_empty() {
        return Ok(own);
    }
    Ok(maps.iter()
        .filter(|(r, perms, path)| perms.starts_with('r') && perms.contains('x') && path.is_empty() && r.end <= 0x1_0000_0000)
        .map(|(r, _, _)| *r).collect())
}

/// Addresses of the game's pointer variables.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointers {
    pub global: u64,
    pub player: Option<u64>,
    pub ashley: Option<u64>,
    /// the item manager object itself (not a pointer to it)
    pub items: Option<u64>,
}

fn u32_at(mem: &Mem, addr: u64) -> Result<u32, Error> {
    let mut b = [0u8; 4];
    mem.read(addr, &mut b)?;
    Ok(u32::from_le_bytes(b))
}

/// The pointer a unique code match refers to (the 4 bytes at `at` inside it).
fn pointer_in(mem: &Mem, regions: &[Region], code: &str, at: u64) -> Result<Option<u64>, Error> {
    let hits = scan(mem, regions, &pattern(code));
    // The same code can be in the game more than once (the item manager's is, twice): fine when
    // every copy refers to the same address; different addresses are ambiguous, so no guess.
    let mut found: Option<u64> = None;
    for h in hits {
        let p = u32_at(mem, h + at)? as u64;
        match found {
            None => found = Some(p),
            Some(f) if f == p => {}
            Some(_) => return Ok(None),
        }
    }
    Ok(found.filter(|p| *p >= 0x10000))
}

pub fn locate(mem: &Mem) -> Result<Option<Pointers>, Error> {
    let regions = code_regions(mem.pid)?;
    let Some(global) = pointer_in(mem, &regions, PG_CODE, 1)? else { return Ok(None) };
    Ok(Some(Pointers {
        global,
        player: pointer_in(mem, &regions, PL_CODE, 1)?,
        ashley: pointer_in(mem, &regions, AS_CODE, 6)?,
        items: pointer_in(mem, &regions, ITEMS_CODE, 0xE)?,
    }))
}

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub hp: i16,
    pub hp_max: i16,
    /// Ashley's health, when she's with you.
    pub ashley: Option<(i16, i16)>,
    /// 0 Leon, 1 Ashley, 2 Ada, 3 HUNK, 4 Krauser, 5 Wesker, 6 Leon with Ashley
    pub character: u8,
    pub pesetas: i32,
    /// The equipped weapon: item id and rounds in it.
    pub weapon: Option<(u16, u16)>,
    /// curRoomId's stage: 1 village, 2 castle, 3 island (0 menus; 4+ other modes' maps)
    pub stage: u8,
    /// GLOBAL_WK's STATUS flags (re4_tweaks' Flags_STATUS), when read
    pub flags: [u32; 4],
}

/// STATUS flag numbers (re4_tweaks' Flags_STATUS): bit 31 of word 0 is flag 0.
pub mod sta {
    pub const MOVIE_ON: u32 = 3;
    pub const MOVIE2_ON: u32 = 5;
    pub const EVENT: u32 = 19;
    pub const SUSPEND: u32 = 35;
    pub const INTO_SHOP: u32 = 77;
    pub const TYPEWRITER: u32 = 116;
}

impl State {
    pub fn flag(&self, n: u32) -> bool {
        self.flags.get((n / 32) as usize).map(|w| w & (0x8000_0000 >> (n & 31)) != 0).unwrap_or(false)
    }

    /// As the remake's snapshot, for the shared lighting.
    pub fn snapshot(&self, mag: Option<&Mag>) -> crate::gsi::re4r::Snapshot {
        use crate::gsi::re4r::{Health, Snapshot, Who, Zone};
        let gun = mag.filter(|m| m.full >= 2);
        Snapshot {
            in_game: true,
            hp: self.hp as i64,
            max_hp: self.hp_max as i64,
            health: Health::of(self.hp as i64, self.hp_max as i64),
            ammo: gun.map(|m| m.loaded as i64),
            max_ammo: gun.map(|m| m.full as i64),
            reloading: false,
            knife: None,
            knife_uses: None,
            quick_slots: None,
            weapon_id: self.weapon.map(|(id, _)| id as i64),
            ashley: self.ashley.map(|(a, b)| (a as i64, b as i64)),
            who: match self.character {
                0 => Who::Leon,
                1 => Who::Ashley,
                2 => Who::Ada,
                3 => Who::Hunk,
                4 => Who::Krauser,
                5 => Who::Wesker,
                _ => Who::Leon,
            },
            merchant: self.flag(sta::INTO_SHOP) || self.flag(sta::TYPEWRITER),
            paused: [sta::MOVIE_ON, sta::MOVIE2_ON, sta::EVENT, sta::SUSPEND].iter().any(|f| self.flag(*f)),
            zone: match self.stage {
                1 => Zone::Village,
                2 => Zone::Castle,
                3 => Zone::Island,
                _ => Zone::Unknown,
            },
            chapter: None,
            mercenaries: false,
            merc_time: None,
            merc_combo: None,
            merc_kills: None,
            mayhem: None,
            mayhem_on: false,
            mayhem_stock: None,
            time_bonus: false,
            requiem: false,
        }
    }
}

/// GLOBAL_WK bytes from READ_AT: pesetas +0x08, room +0x0C, player health +0x14/+0x16, Ashley's
/// +0x18/+0x1A, character +0x28, and (in a longer read) the STATUS flags +0x7C.
pub fn parse(b: &[u8], ashley_here: bool) -> Option<State> {
    if b.len() < READ_LEN {
        return None;
    }
    let i16_at = |o: usize| i16::from_le_bytes([b[o], b[o + 1]]);
    let (hp, hp_max, sub, sub_max) = (i16_at(0x14), i16_at(0x16), i16_at(0x18), i16_at(0x1A));
    let character = b[0x28];
    let pesetas = i32::from_le_bytes([b[8], b[9], b[10], b[11]]);
    let sane = (1..=20000).contains(&hp_max) && (0..=hp_max).contains(&hp) && character <= 6 && pesetas >= 0;
    if !sane {
        return None;
    }
    let ashley = (ashley_here && (1..=20000).contains(&sub_max) && (0..=sub_max).contains(&sub) && matches!(character, 0 | 6))
        .then_some((sub, sub_max));
    let stage = b[0x0D]; // curRoomId's high byte
    let mut flags = [0u32; 4];
    if b.len() >= READ_FULL {
        for (i, f) in flags.iter_mut().enumerate() {
            let o = FLAGS_AT + i * 4;
            *f = u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        }
    }
    Some(State { hp, hp_max, ashley, character, pesetas, weapon: None, stage, flags })
}

/// An object pointer that points at a live object (its first word is a vtable address).
fn live(mem: &Mem, var: Option<u64>) -> Result<Option<bool>, Error> {
    let Some(var) = var else { return Ok(None) };
    let obj = u32_at(mem, var)? as u64;
    if obj == 0 {
        return Ok(Some(false));
    }
    Ok(Some(u32_at(mem, obj).map(|v| v >= 0x10000).unwrap_or(false)))
}

/// The current state, or None outside play (title screen, menus, loading).
pub fn read(mem: &Mem, p: &Pointers) -> Result<Option<State>, Error> {
    if live(mem, p.player)? == Some(false) {
        return Ok(None);
    }
    let g = u32_at(mem, p.global)? as u64;
    if g < 0x10000 {
        return Ok(None);
    }
    let mut b = [0u8; READ_FULL];
    if mem.read(g + READ_AT, &mut b).is_err() {
        return Ok(None);
    }
    let ashley = live(mem, p.ashley)?.unwrap_or(false);
    let mut s = parse(&b, ashley);
    if let (Some(st), Some(items)) = (s.as_mut(), p.items) {
        st.weapon = weapon(mem, items);
    }
    Ok(s)
}

/// The equipped weapon (id, rounds loaded), or None with nothing (or the knife) in hand.
fn weapon(mem: &Mem, items: u64) -> Option<(u16, u16)> {
    let item = u32_at(mem, items + 0xC).ok()? as u64;
    if item < 0x10000 {
        return None;
    }
    let mut b = [0u8; 10];
    mem.read(item, &mut b).ok()?;
    let id = u16::from_le_bytes([b[0], b[1]]);
    let loaded = u16::from_le_bytes([b[8], b[9]]) >> 3;
    (id < 0x200).then_some((id, loaded))
}

/// The magazine of the weapon in hand, as the keyboard shows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mag {
    pub loaded: u16,
    /// the most seen in this weapon (full after a reload)
    pub full: u16,
    pub reloaded: Option<Instant>,
}

impl Mag {
    pub fn low(&self) -> bool {
        self.full >= 2 && self.loaded > 0 && self.loaded * 4 <= self.full.max(4)
    }
    pub fn empty(&self) -> bool {
        self.full >= 2 && self.loaded == 0
    }
}

/// Learns each weapon's full magazine from what it holds (weapons are full when you first draw
/// them, and after every reload); a rise in the same weapon is a reload.
#[derive(Default)]
pub struct Magazines {
    full: std::collections::HashMap<u16, u16>,
    last: Option<(u16, u16)>,
    reloaded: Option<Instant>,
}

impl Magazines {
    pub fn update(&mut self, weapon: Option<(u16, u16)>, now: Instant) -> Option<Mag> {
        let Some((id, loaded)) = weapon else {
            self.last = None;
            return None;
        };
        let full = self.full.entry(id).or_insert(0);
        *full = (*full).max(loaded);
        match self.last {
            Some((lid, prev)) if lid == id && loaded > prev => self.reloaded = Some(now),
            Some((lid, _)) if lid != id => self.reloaded = None,
            _ => {}
        }
        self.last = Some((id, loaded));
        Some(Mag { loaded, full: *full, reloaded: self.reloaded })
    }
}

fn status(msg: &str) {
    eprintln!("kludgekit re4: {}", msg);
    let path = crate::store::config_dir().join("re4.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{}", msg);
    }
}

const PERMISSION: &str = "Resident Evil 4 is running, but KludgeKit isn't allowed to read it. Settings \u{2192} Game data \u{2192} \
    Allow KludgeKit to read games (once), then it works however you start the game.";

/// Runs in the helper: finds the game whenever it runs (Steam, a shortcut, a terminal) and shows it.
pub fn watch_in_helper() {
    let mut said = false;
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let Some((pid, _)) = procmem::find(PROGRAM).into_iter().next() else { continue };
        let Ok(mem) = Mem::open(pid) else {
            if !said {
                status(PERMISSION);
                said = true;
            }
            continue;
        };
        said = false;
        status(&format!("reading the running game (pid {})", pid));
        follow(mem);
        status("the game closed");
    }
}

/// `kludgekit re4 watch`: the same in the foreground.
pub fn watch() -> i32 {
    loop {
        match procmem::find(PROGRAM).into_iter().next() {
            None => {
                eprintln!("waiting for {} (start Resident Evil 4)\u{2026}", PROGRAM);
                std::thread::sleep(Duration::from_secs(2));
            }
            Some((pid, _)) => match Mem::open(pid) {
                Ok(mem) => {
                    eprintln!("reading {} (pid {})", PROGRAM, pid);
                    follow(mem);
                    return 0;
                }
                Err(_) => {
                    eprintln!("{}", PERMISSION);
                    return 1;
                }
            },
        }
    }
}

fn follow(mem: Mem) {
    use crate::gsi::re4r::Tracker;
    let sender = crate::overlay::Sender::new(SOURCE);
    let start = Instant::now();
    let mut ptrs: Option<Pointers> = None;
    let mut next_look = Instant::now();
    let mut said_missing = false;
    let mut mags = Magazines::default();
    let mut tracker = Tracker::default();
    let mut fed: Option<crate::gsi::re4r::Snapshot> = None;
    let mut sent: Option<(Vec<Entry>, Instant)> = None;
    loop {
        let now = Instant::now();
        if ptrs.is_none() && now >= next_look {
            next_look = now + Duration::from_secs(2);
            match locate(&mem) {
                Ok(Some(p)) => {
                    status(&format!("found the game's data (pointer at {:#x})", p.global));
                    ptrs = Some(p);
                }
                Ok(None) => {
                    if !said_missing && start.elapsed() > Duration::from_secs(30) {
                        status("couldn't find the game's data in bio4.exe: run `kludgekit re4 doctor` and send the output");
                        said_missing = true;
                    }
                }
                Err(Error::Gone) => break,
                Err(_) => {}
            }
        }
        let mut state = None;
        if let Some(p) = &ptrs {
            match read(&mem, p) {
                Ok(s) => state = s,
                Err(Error::Gone) => break,
                Err(_) => {}
            }
        }
        let mag = mags.update(state.as_ref().and_then(|s| s.weapon), now);
        match state.as_ref().map(|s| s.snapshot(mag.as_ref())) {
            // outside play (title, menus, loading) the board goes back to the profile
            None => {
                tracker = Tracker::default();
                fed = None;
            }
            Some(snap) => {
                if fed.as_ref() != Some(&snap) {
                    tracker.update(snap.clone(), now);
                    fed = Some(snap);
                }
                tracker.touch(now);
            }
        }
        let layer = crate::profiles::re4r::render(&tracker, now, start.elapsed().as_secs_f32());
        let changed = sent.as_ref().map(|(l, _)| l != &layer).unwrap_or(true);
        let stale = sent.as_ref().map(|(_, t)| t.elapsed() > Duration::from_millis(500)).unwrap_or(true);
        if (changed || stale) && (!layer.is_empty() || sent.as_ref().map(|(l, _)| !l.is_empty()).unwrap_or(false)) {
            sender.send(&layer);
            sent = Some((layer, now));
        }
        std::thread::sleep(Duration::from_millis(33));
    }
    if sent.map(|(l, _)| !l.is_empty()).unwrap_or(false) {
        sender.send(&[]); // clear what we showed
    }
    eprintln!("Resident Evil 4: the game closed");
}

pub fn doctor() -> i32 {
    println!("KludgeKit {} (commit {}) - Resident Evil 4 check", env!("CARGO_PKG_VERSION"), env!("KLUDGEKIT_COMMIT"));
    let scope = std::fs::read_to_string("/proc/sys/kernel/yama/ptrace_scope").map(|s| s.trim().to_string()).unwrap_or("(none)".into());
    println!("ptrace_scope: {}   KludgeKit allowed to read games: {}", scope, if crate::perm::game_read_allowed() { "yes" } else { "no" });
    let helper = std::net::UdpSocket::bind(("127.0.0.1", crate::overlay::PORT)).is_err();
    println!("helper listening for game data: {}", if helper { "yes" } else { "NO - start the helper (kludgekit service)" });
    let found = procmem::find(PROGRAM);
    if found.is_empty() {
        let mut near = Vec::new();
        if let Ok(dir) = std::fs::read_dir("/proc") {
            for e in dir.flatten() {
                let Ok(pid) = e.file_name().to_string_lossy().parse::<i32>() else { continue };
                let names = procmem::names_of(pid);
                if names.iter().any(|n| n.contains("bio4") || n.contains("re4")) {
                    near.push(format!("{} {:?}", pid, names));
                }
            }
        }
        println!("No {} process is running. Start the game and load a save, then run this again.", PROGRAM);
        for n in near {
            println!("  similar: {}", n);
        }
        return 1;
    }
    for (pid, _) in found {
        println!("\n{} (pid {}): {:?}", PROGRAM, pid, procmem::names_of(pid));
        let mem = match Mem::open(pid) {
            Ok(m) => {
                println!("  reading allowed: yes");
                m
            }
            Err(Error::Permission) => {
                println!("  reading allowed: NO\n  {}", PERMISSION);
                continue;
            }
            Err(e) => {
                println!("  reading allowed: error {:?}", e);
                continue;
            }
        };
        let regions = code_regions(pid).unwrap_or_default();
        let size: u64 = regions.iter().map(|r| r.end - r.start).sum();
        let named = procmem::mappings(pid).unwrap_or_default().iter().any(|(_, _, p)| p.to_lowercase().ends_with(PROGRAM));
        println!("  game code: {} regions, {} KB ({})", regions.len(), size / 1024,
            if named { "bio4.exe's image" } else { "anonymous memory" });
        for r in regions.iter().take(12) {
            let m = procmem::mappings(pid).unwrap_or_default();
            let what = m.iter().find(|(x, _, _)| x.start <= r.start && r.start < x.end).map(|(_, p, path)| format!("{} {}", p, path)).unwrap_or_default();
            println!("    {:#x}-{:#x} {}", r.start, r.end, what);
        }
        for (name, code) in [("game data", PG_CODE), ("player", PL_CODE), ("Ashley", AS_CODE), ("items", ITEMS_CODE)] {
            let hits = scan(&mem, &regions, &pattern(code));
            println!("  {} code: {} match(es) {:x?}", name, hits.len(), hits.iter().take(4).collect::<Vec<_>>());
        }
        match locate(&mem) {
            Ok(Some(p)) => {
                println!("  pointers: game data {:#x}, player {:?}, Ashley {:?}, items {:?}", p.global, p.player.map(|x| format!("{:#x}", x)),
                    p.ashley.map(|x| format!("{:#x}", x)), p.items.map(|x| format!("{:#x}", x)));
                println!("  in play: {:?}   Ashley with you: {:?}", live(&mem, p.player), live(&mem, p.ashley));
                if let Ok(g) = u32_at(&mem, p.global) {
                    let mut b = [0u8; READ_LEN];
                    if mem.read(g as u64 + READ_AT, &mut b).is_ok() {
                        let hex: Vec<String> = b.iter().map(|x| format!("{:02x}", x)).collect();
                        println!("  data at {:#x}: {}", g as u64 + READ_AT, hex.join(""));
                    }
                }
                match read(&mem, &p) {
                    Ok(Some(s)) => println!("  reads: health {}/{}, Ashley {:?}, character {}, {} pesetas, weapon (id, rounds) {:?} - \
                        the keys should show it", s.hp, s.hp_max, s.ashley, s.character, s.pesetas, s.weapon),
                    Ok(None) => println!("  reads: nothing (not in play? load a save and stand in the game)"),
                    Err(e) => println!("  read failed: {:?}", e),
                }
            }
            Ok(None) => println!("  the game's data pointer wasn't found (the version may differ: send this output)"),
            Err(e) => println!("  search failed: {:?}", e),
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(hp: i16, max: i16, sub: i16, sub_max: i16, who: u8) -> [u8; READ_LEN] {
        let mut b = [0u8; READ_LEN];
        b[8..12].copy_from_slice(&12345i32.to_le_bytes());
        b[0x14..0x16].copy_from_slice(&hp.to_le_bytes());
        b[0x16..0x18].copy_from_slice(&max.to_le_bytes());
        b[0x18..0x1A].copy_from_slice(&sub.to_le_bytes());
        b[0x1A..0x1C].copy_from_slice(&sub_max.to_le_bytes());
        b[0x28] = who;
        b
    }

    #[test]
    fn magazines() {
        let t0 = Instant::now();
        let mut m = Magazines::default();
        let full = m.update(Some((35, 10)), t0).unwrap(); // a handgun, full
        assert!(!full.low() && !full.empty());
        assert!(m.update(Some((35, 2)), t0).unwrap().low());
        assert!(m.update(Some((35, 0)), t0).unwrap().empty());
        // one-shot weapons never warn
        assert!(!m.update(Some((23, 1)), t0).unwrap().low());
        assert!(!m.update(Some((23, 0)), t0).unwrap().empty());
        assert_eq!(m.update(None, t0), None);
    }

    #[test]
    fn pe_header_size() {
        let mut h = vec![0u8; 0x400];
        h[..2].copy_from_slice(b"MZ");
        h[0x3C..0x40].copy_from_slice(&0x100u32.to_le_bytes());
        h[0x100..0x104].copy_from_slice(b"PE\0\0");
        h[0x100 + 80..0x100 + 84].copy_from_slice(&0x0123_4000u32.to_le_bytes());
        assert_eq!(pe_image_size(&h), Some(0x0123_4000));
        h[0x100] = b'X';
        assert_eq!(pe_image_size(&h), None);
        assert_eq!(pe_image_size(b"\x7fELF"), None);
    }

    #[test]
    fn masked_patterns() {
        let p = pattern(PG_CODE);
        assert_eq!(p.len(), 14);
        let mut code = vec![0x90u8; 8];
        code.extend([0xA1, 0x10, 0x20, 0x30, 0x00, 0xB9, 0xFF, 0xFF, 0xFF, 0x7F, 0x21, 0x48, 0x08, 0xA1, 0x90]);
        assert_eq!(matches(&code, &p), vec![8]);
        code[13] = 0x00; // the 7F of the constant changed
        assert!(matches(&code, &p).is_empty());
    }

    #[test]
    fn reads_health_and_ashley() {
        let s = parse(&block(600, 1200, 300, 800, 0), true).unwrap();
        assert_eq!((s.hp, s.hp_max, s.ashley, s.pesetas), (600, 1200, Some((300, 800)), 12345));
        assert_eq!(parse(&block(600, 1200, 300, 800, 0), false).unwrap().ashley, None);
        assert_eq!(parse(&block(600, 1200, 300, 800, 2), true).unwrap().ashley, None); // Ada: no Ashley
        assert!(parse(&block(1300, 1200, 0, 0, 0), true).is_none());
        assert!(parse(&block(10, 0, 0, 0, 0), true).is_none());
        assert!(parse(&block(10, 100, 0, 0, 9), true).is_none());
    }

    #[test]
    fn as_the_remakes_snapshot() {
        use crate::gsi::re4r::{Health, Zone};
        let mut b = block(250, 1200, 800, 800, 0).to_vec();
        b.resize(READ_FULL, 0);
        b[0x0C] = 0x26; // r226: the castle
        b[0x0D] = 0x02;
        let s = parse(&b, true).unwrap();
        let mut m = Magazines::default();
        let t0 = Instant::now();
        m.update(Some((35, 10)), t0);
        let mag = m.update(Some((35, 0)), t0);
        let snap = s.snapshot(mag.as_ref());
        assert_eq!((snap.hp, snap.max_hp, snap.health, snap.zone), (250, 1200, Health::Danger, Zone::Castle));
        assert_eq!((snap.ammo, snap.max_ammo, snap.ashley, snap.merchant, snap.paused), (Some(0), Some(10), Some((800, 800)), false, false));
        assert!(snap.needs_reload());
        // the shop flag (77: word 2, bit 31 - 13) and a cutscene (19: word 0)
        b[FLAGS_AT + 8..FLAGS_AT + 12].copy_from_slice(&(0x8000_0000u32 >> 13).to_le_bytes());
        b[FLAGS_AT..FLAGS_AT + 4].copy_from_slice(&(0x8000_0000u32 >> 19).to_le_bytes());
        let s = parse(&b, true).unwrap();
        assert!(s.flag(sta::INTO_SHOP) && s.flag(sta::EVENT) && !s.flag(sta::TYPEWRITER));
        let snap = s.snapshot(None);
        assert!(snap.merchant && snap.paused && snap.ammo.is_none());
        assert_eq!(parse(&block(600, 1200, 0, 0, 2), true).unwrap().snapshot(None).who, crate::gsi::re4r::Who::Ada);
        // the shorter read still parses (no flags)
        assert_eq!(parse(&block(600, 1200, 0, 0, 0), false).unwrap().flags, [0; 4]);
    }

    #[test]
    fn finds_the_pointers_in_code() {
        // a fake "bio4.exe" code page in our own memory, with the three instructions
        static mut G: u32 = 0;
        let mut code = vec![0xCCu8; 256];
        let g_addr = std::ptr::addr_of!(G) as u64;
        let fits = g_addr < 0x1_0000_0000;
        let g32 = (g_addr as u32).to_le_bytes();
        code[16..30].copy_from_slice(&[0xA1, g32[0], g32[1], g32[2], g32[3], 0xB9, 0xFF, 0xFF, 0xFF, 0x7F, 0x21, 0x48, 0x08, 0xA1]);
        let mem = Mem::open(std::process::id() as i32).unwrap();
        let r = Region { start: code.as_ptr() as u64, end: code.as_ptr() as u64 + code.len() as u64 };
        let hits = scan(&mem, &[r], &pattern(PG_CODE));
        assert_eq!(hits, vec![r.start + 16]);
        if fits {
            assert_eq!(pointer_in(&mem, &[r], PG_CODE, 1).unwrap(), Some(g_addr));
        }
        assert_eq!(pointer_in(&mem, &[r], PL_CODE, 1).unwrap(), None);
        // two copies of the same instruction agree; two that disagree are ambiguous
        let copy = code[16..30].to_vec();
        code[100..114].copy_from_slice(&copy);
        if fits {
            assert_eq!(pointer_in(&mem, &[r], PG_CODE, 1).unwrap(), Some(g_addr));
        }
        code[101] ^= 0x40;
        assert_eq!(pointer_in(&mem, &[r], PG_CODE, 1).unwrap(), None);
    }
}
