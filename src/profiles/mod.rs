//! Game lighting drawn over the whole board from where each key is (spatial shaders).

pub mod cs2;
pub mod soh;
pub mod sts;
pub mod sts2;
pub mod nvforever;
pub mod re4r;
pub mod deus_ex;

/// Every key with its middle in 0–1 board coordinates (x left to right, y top to bottom).
#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub led: u8,
    pub id: &'static str,
    pub x: f32,
    pub y: f32,
}

pub fn spots() -> Vec<Spot> {
    let keys = crate::protocol::layout();
    let w = keys.iter().map(|k| k.x + k.w).max().unwrap_or(1).max(1) as f32;
    let h = keys.iter().map(|k| k.y + k.h).max().unwrap_or(1).max(1) as f32;
    keys.iter()
        .map(|k| Spot { led: k.led, id: k.id, x: (k.x as f32 + k.w as f32 / 2.0) / w, y: (k.y as f32 + k.h as f32 / 2.0) / h })
        .collect()
}

/// Plays a made-up moment into the game layer for `secs` seconds (Settings' test buttons):
/// `frames(scene, seconds_in)` gives each frame. Runs in its own thread.
pub fn play_test(source: &'static str, frames: fn(&str, f32) -> Option<Vec<crate::overlay::Entry>>, scene: String, secs: f32) {
    std::thread::spawn(move || {
        let sender = crate::overlay::Sender::new(source);
        let start = std::time::Instant::now();
        while start.elapsed().as_secs_f32() < secs {
            if let Some(f) = frames(&scene, start.elapsed().as_secs_f32()) {
                sender.send(&f);
            }
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        sender.send(&[]);
    });
}

pub fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    [m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2])]
}

pub fn scale(c: [u8; 3], f: f32) -> [u8; 3] {
    c.map(|v| (v as f32 * f.clamp(0.0, 1.0)).round() as u8)
}
