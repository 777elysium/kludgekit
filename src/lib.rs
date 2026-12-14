//! KludgeKit core: keyboard families and layouts, protocol, device access, profiles, game detection and the background
//! helper. The egui window lives in the binary (src/gui.rs).

pub mod cli;
#[cfg(unix)]
pub mod dbus;
pub mod audio;
pub mod device;
pub mod effects;
pub mod family;
pub mod focus;
pub mod games;
pub mod hidwatch;
pub mod gsi;
pub mod import;
pub mod json;
pub mod layer;
pub mod macros;
pub mod models;
pub mod netlight;
pub mod nvlog;
pub mod overlay;
pub mod procmem;
pub mod perm;
pub mod presets;
pub mod profiles;
pub mod protocol;
pub mod nvforever;
pub mod deus_ex;
pub mod re4;
pub mod re4r;
pub mod reactive;
pub mod report;
pub mod service;
pub mod shutdown;
pub mod soh;
pub mod spire;
pub mod sts2;
pub mod store;
#[cfg(target_os = "linux")]
pub mod tray;
pub mod uinput;
pub mod worker;
