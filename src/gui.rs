//! The native window (egui 0.38). It never talks to the keyboard directly: device writes go through
//! the worker thread (src/worker.rs) and game detection runs in its own thread; both report back
//! over channels.

use eframe::egui::{self, vec2, Align2, Color32, FontId, Rect, RichText, Sense, Stroke};
use kludgekit::device::Status;
use kludgekit::protocol::{self, Key, MODES};
use kludgekit::presets::{self, Highlights, Orientation, Rgb};
use kludgekit::store::{self as kstore, Profile, Store, MACRO_NAME_MAX, NOTE_MAX};
use kludgekit::macros;
use kludgekit::worker::{self, Cmd, Event, Worker};
use kludgekit::layer::{self, TopRow};
use kludgekit::{games, service};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

const ACCENT: Color32 = Color32::from_rgb(108, 140, 255);
const KEY_BG: Color32 = Color32::from_rgb(42, 46, 56);
const WARN: Color32 = Color32::from_rgb(255, 195, 113);
const NOTE: Color32 = Color32::from_rgb(120, 220, 160);

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Lighting,
    PerKey,
    Keys,
    Macros,
    Game,
    Settings,
}

/// Recording a macro in the window: which slot, and when the last step was added.
struct Recording {
    slot: u8,
    last: std::time::Instant,
    pauses: bool,
}

/// Does the keyboard show the selected profile?
#[derive(PartialEq)]
enum KbState {
    /// Nothing written by KludgeKit yet (or the record was lost).
    Unknown,
    Matches,
    /// Another saved profile's lighting and keys are on the keyboard.
    Shows(String),
    /// Edited since it was last sent (or showing something unsaved, like dimmed lighting).
    Differs,
}

/// What clicking a key on the Per-key tab changes.
#[derive(Clone, Copy, PartialEq)]
enum Layer {
    /// The key's resting colour.
    Base,
    /// What the key does in reactive lighting.
    Reactive,
}

/// In the reactive layer, what a click sets.
#[derive(Clone, Copy, PartialEq)]
enum ReactiveTool {
    Colour,
    /// The style picked next to it (and its cooldown).
    Style,
    Inherit,
    NoTrigger,
}

/// Short label for a style on a key cap.
fn style_tag(s: kludgekit::reactive::Style, cooldown_ms: u32) -> String {
    use kludgekit::reactive::Style;
    match s {
        Style::Flash => "flash".into(),
        Style::Ripple => "ripple".into(),
        Style::Crosshair => "cross".into(),
        Style::Heatmap => "heat".into(),
        Style::Sparkle => "sparkle".into(),
        Style::Latch => "latch".into(),
        Style::Cooldown => format!("{}s", (cooldown_ms as f32 / 1000.0 * 10.0).round() / 10.0),
        Style::Flask => "flask".into(),
        Style::Spotlight => "spot".into(),
    }
}

enum Dialog {
    None,
    New(String),
    Rename(String),
    Delete,
    /// Import a profile from JSON: the text, the last problem, and whether the name is taken.
    Import { text: String, error: String, taken: bool },
}

struct App {
    worker: Worker,
    games_rx: Receiver<Option<String>>,
    layer_rx: Receiver<TopRow>,
    top_row: Option<TopRow>,
    store: Store,
    sel: usize,
    tab: Tab,
    status: Option<Status>,
    message: String,
    error: bool,
    busy: bool,
    dialog: Dialog,
    paint: [u8; 3],
    paint_hex: String,
    map_text: String,
    map_clear_others: bool,
    layer: Layer,
    reactive_tool: ReactiveTool,
    /// The Style tool's style and cooldown (seconds).
    key_style: kludgekit::reactive::Style,
    key_cooldown_s: f32,
    /// Flask: effect duration and recharge (0 = none), seconds.
    key_duration_s: f32,
    key_recharge_s: f32,
    /// Settings' SoH "Toggle tunic" test: which tunic it showed last.
    soh_test_tunic: usize,
    /// Settings' Slay the Spire tests: the character and stance shown last.
    sts_test_char: usize,
    /// Resident Evil 4 Remake: a folder chooser that's open (its answer comes here).
    re4r_pick: Option<std::sync::mpsc::Receiver<Option<String>>>,
    /// Resident Evil Requiem: the same.
    re9_pick: Option<std::sync::mpsc::Receiver<Option<String>>>,
    deus_ex_pick: Option<std::sync::mpsc::Receiver<Option<String>>>,
    sts_test_stance: usize,
    /// RK keyboards plugged in: (vid, pid, writable), re-read every 2 seconds.
    detected: Vec<(u16, u16, bool)>,
    detected_at: std::time::Instant,
    remap_key: Option<&'static str>,
    /// Fingerprints of what the keyboard last accepted (lighting, keys), re-read every second.
    written: (Option<u64>, Option<u64>),
    written_read: std::time::Instant,
    /// The profile last sent to the keyboard (by anyone), re-read with `written`.
    showing: Option<String>,
    /// What the helper reports about focus switching, re-read every second.
    focus_status: (String, Vec<kludgekit::focus::Seen>),
    /// "show" / "quit" from a second launch or the tray.
    commands: Option<Receiver<String>>,
    /// The settings files as of our last load or save; anything else changing them means reload.
    disk_stamp: u64,
    disk_checked: std::time::Instant,
    focus_read: std::time::Instant,
    note_text: String,
    macro_slot: u8,
    recording: Option<Recording>,
    record_pauses: bool,
    proc_text: String,
    steam_text: String,
    bind_for: usize,
    running_game: Option<String>,
    // preset generator
    tt: [Rgb; 3],
    tt_theme: Option<usize>,
    gr_start: Rgb,
    gr_end: Rgb,
    gr_orient: Orientation,
    gm_base: Rgb,
    gm_bright: u8,
    gm_high: Rgb,
    gm_keys: Highlights,
}

fn spawn_game_watcher(ctx: egui::Context) -> Receiver<Option<String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || loop {
        let st = Store::load();
        let found = games::running_game(&st.profiles, &games::scan()).map(|p| p.name.clone());
        if tx.send(found).is_err() {
            return;
        }
        ctx.request_repaint();
        std::thread::sleep(Duration::from_secs(2));
    });
    rx
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> App {
        let ctx = cc.egui_ctx.clone();
        ctx.set_theme(egui::Theme::Dark);
        // SIGINT/SIGTERM/SIGHUP close the window the normal way (on_exit waits for writes).
        kludgekit::shutdown::install();
        {
            let ctx = ctx.clone();
            kludgekit::shutdown::on_request(move || {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                ctx.request_repaint();
            });
        }
        let repaint = ctx.clone();
        let worker = worker::spawn(move || repaint.request_repaint());
        let games_rx = spawn_game_watcher(ctx.clone());
        let (layer_tx, layer_rx) = mpsc::channel();
        let repaint_layer = ctx.clone();
        layer::watch(layer_tx, move || repaint_layer.request_repaint());
        let store = Store::load();
        let sel = store.profiles.iter().position(|p| p.name == store.settings.active).unwrap_or(0);
        // Starts the helper and adds it to the session's autostart (or removes it), per Settings.
        service::sync_with_settings(&store);
        let mut app = App {
            worker,
            games_rx,
            layer_rx,
            top_row: layer::last_known(),
            store,
            sel,
            tab: Tab::Lighting,
            status: None,
            message: String::new(),
            error: false,
            busy: false,
            dialog: Dialog::None,
            paint: [255, 60, 60],
            paint_hex: kstore::color_hex([255, 60, 60]),
            map_text: String::new(),
            layer: Layer::Base,
            reactive_tool: ReactiveTool::Colour,
            key_style: kludgekit::reactive::Style::Latch,
            key_cooldown_s: 5.0,
            key_duration_s: 4.0,
            key_recharge_s: 0.0,
            soh_test_tunic: 0,
            sts_test_char: 0,
            re4r_pick: None,
            re9_pick: None,
            deus_ex_pick: None,
            sts_test_stance: 0,
            detected: Vec::new(),
            detected_at: std::time::Instant::now() - Duration::from_secs(10),
            map_clear_others: false,
            remap_key: None,
            written: (None, None),
            written_read: std::time::Instant::now() - Duration::from_secs(10),
            showing: None,
            focus_status: (String::new(), Vec::new()),
            commands: None,
            disk_stamp: kstore::disk_stamp(),
            disk_checked: std::time::Instant::now(),
            focus_read: std::time::Instant::now() - Duration::from_secs(10),
            note_text: String::new(),
            macro_slot: 1,
            recording: None,
            record_pauses: false,
            proc_text: String::new(),
            steam_text: String::new(),
            bind_for: usize::MAX,
            running_game: None,
            tt: [presets::THEMES[0].alphas, presets::THEMES[0].modifiers, presets::THEMES[0].accents],
            tt_theme: Some(0),
            gr_start: [0, 200, 255],
            gr_end: [255, 0, 170],
            gr_orient: Orientation::Horizontal,
            gm_base: [255, 255, 255],
            gm_bright: 15,
            gm_high: [255, 40, 40],
            gm_keys: Highlights::default(),
        };
        app.load_bind_text();
        app
    }

    /// Whether the keyboard matches the selected profile, from what it last accepted.
    fn keyboard_state(&mut self) -> KbState {
        if self.written_read.elapsed() > Duration::from_secs(1) {
            self.written = (kludgekit::device::written(protocol::SEC_LIGHT), kludgekit::device::written(protocol::SEC_KEYMAP));
            self.showing = kstore::showing();
            self.written_read = std::time::Instant::now();
        }
        let (Some(light), Some(keys)) = self.written else { return KbState::Unknown };
        if self.profile().hardware_fingerprints() == (light, keys) {
            return KbState::Matches;
        }
        match self.store.profiles.iter().find(|p| p.hardware_fingerprints() == (light, keys)) {
            Some(other) => KbState::Shows(other.name.clone()),
            None => KbState::Differs,
        }
    }

    /// The profile the keyboard shows (last sent by anyone), or the active one if nothing's known.
    fn showing_name(&mut self) -> String {
        let _ = self.keyboard_state(); // refreshes the record
        self.showing.clone().filter(|n| self.store.get(n).is_some()).unwrap_or_else(|| self.store.settings.active.clone())
    }

    /// The header's Apply profile button and its badge, reachable from every tab.
    fn apply_profile_button(&mut self, ui: &mut egui::Ui) {
        let state = self.keyboard_state();
        let name = self.profile().name.clone();
        let showing = self.showing_name();
        if showing != name {
            // Not on the keyboard: Apply only saves, and the keyboard keeps what it shows.
            let b = egui::Button::new(RichText::new("Save changes").strong()).min_size(vec2(120.0, 26.0));
            let tip = format!("Saves your changes. The keyboard keeps showing \u{201c}{}\u{201d}; \u{201c}{}\u{201d} appears when its \
                               game has focus, or when you make it \u{2605} active (double-click it or Use this profile).", showing, name);
            if ui.add_enabled(!self.busy, b).on_hover_text(tip).clicked() {
                self.apply(Cmd::Apply);
            }
            ui.label(RichText::new(format!("Keyboard shows \u{201c}{}\u{201d}", showing)).small().color(Color32::GRAY));
            return;
        }
        let (text, fill, badge, tip): (&str, Option<Color32>, Option<String>, String) = match &state {
            KbState::Matches => ("Applied \u{2713}", None, None, "The keyboard shows this profile as saved. Click to send it again.".into()),
            KbState::Differs | KbState::Shows(_) => ("\u{25CF} Apply changes", Some(ACCENT), Some("Unapplied changes".into()),
                "You've changed lighting or keys since this profile was last sent: send them to the keyboard. Macro scripts apply by themselves.".into()),
            KbState::Unknown => ("Apply changes", None, None, "Send this profile's lighting and keys to the keyboard.".into()),
        };
        let mut b = egui::Button::new(RichText::new(text).strong()).min_size(vec2(120.0, 26.0));
        if let Some(f) = fill {
            b = b.fill(f);
        }
        if ui.add_enabled(!self.busy, b).on_hover_text(tip).clicked() {
            self.apply(Cmd::Apply);
        }
        if let Some(t) = badge {
            ui.label(RichText::new(t).small().color(WARN));
        }
    }

    fn profile(&self) -> &Profile {
        &self.store.profiles[self.sel]
    }

    /// Save settings. False (and nothing written) if they changed elsewhere; they're reloaded.
    fn save(&mut self) -> bool {
        // Never write over changes made elsewhere: pick them up first.
        if kstore::disk_stamp() != self.disk_stamp {
            self.reload_from_disk();
            self.say("Settings were changed outside this window (command line or helper), so they were reloaded. \
                      Please make your last change again.", true);
            return false;
        }
        let ok = match self.store.save() {
            Ok(()) => true,
            Err(e) => {
                self.say(format!("Couldn't save settings: {}", e), true);
                false
            }
        };
        self.disk_stamp = kstore::disk_stamp();
        ok
    }

    /// Load settings and profiles again, keeping the same profile selected if it still exists.
    fn reload_from_disk(&mut self) {
        let name = self.profile().name.clone();
        self.store = Store::load();
        self.sel = self.store.profiles.iter().position(|p| p.name == name).unwrap_or(0);
        self.remap_key = None;
        self.load_bind_text();
        self.disk_stamp = kstore::disk_stamp();
    }

    /// Every second: if the files changed under us, reload so the window shows what's saved.
    fn check_disk(&mut self) {
        if self.disk_checked.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.disk_checked = std::time::Instant::now();
        if kstore::disk_stamp() != self.disk_stamp {
            self.reload_from_disk();
            self.say("Settings changed outside this window; showing the saved version.", false);
        }
    }

    fn say(&mut self, msg: impl Into<String>, error: bool) {
        self.message = msg.into();
        self.error = error;
    }

    fn send(&mut self, cmd: Cmd, what: &str) {
        if self.worker.tx.send(cmd).is_ok() {
            self.busy = true;
            self.say(what.to_string(), false);
        }
    }

    /// Make the selected profile the active one and send (part of) it to the keyboard.
    fn activate(&mut self, cmd: fn(Profile) -> Cmd) {
        self.store.settings.active = self.profile().name.clone();
        if !self.save() {
            return; // reloaded from disk: don't send anything the user hasn't seen
        }
        let p = self.profile().clone();
        self.send(cmd(p), "Sending to the keyboard\u{2026}");
    }

    /// Save (part of) the selected profile, and send it if it's the profile the keyboard shows.
    /// Editing any other profile never changes what's on the keyboard.
    fn apply(&mut self, cmd: fn(Profile) -> Cmd) {
        if !self.save() {
            return;
        }
        let p = self.profile().clone();
        let showing = self.showing_name();
        if p.name == showing {
            self.send(cmd(p), "Sending to the keyboard\u{2026}");
        } else {
            self.say(format!("Saved \u{201c}{}\u{201d}. The keyboard still shows \u{201c}{}\u{201d}; your changes appear when \u{201c}{}\u{201d} is used.",
                             p.name, showing, p.name), false);
        }
    }

    fn load_bind_text(&mut self) {
        let (procs, steam) = (self.profile().processes.join(", "), self.profile().steam_ids.join(", "));
        self.proc_text = procs;
        self.steam_text = steam;
        self.bind_for = self.sel;
    }

    fn handle_events(&mut self) {
        while let Ok(ev) = self.worker.rx.try_recv() {
            match ev {
                Event::Status(s) => self.status = Some(s),
                Event::Done(m) => {
                    self.busy = false;
                    self.say(m, false);
                }
                Event::Failed(m) => {
                    self.busy = false;
                    self.say(m, true);
                }
            }
        }
        while let Ok(g) = self.games_rx.try_recv() {
            self.running_game = g;
        }
        while let Ok(t) = self.layer_rx.try_recv() {
            self.top_row = Some(t);
        }
    }

    // ------------------------------------------------------------ panels

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(RichText::new("KludgeKit").strong());
            ui.add_space(12.0);
            if self.detected_at.elapsed() > Duration::from_secs(2) {
                self.detected = kludgekit::device::detect().iter().map(|d| (d.vid, d.pid, d.family.can_write())).collect();
                self.detected_at = std::time::Instant::now();
            }
            let model = kludgekit::models::current();
            let (green, red, amber) = (Color32::from_rgb(74, 222, 128), Color32::from_rgb(248, 113, 113), Color32::from_rgb(250, 204, 21));
            let (dot, state, hint) = match self.status {
                Some(Status::Ready) => (green, "Connected", None),
                Some(Status::Missing) => (red, "Disconnected", Some("No supported keyboard found: plug in the USB cable. You can still edit profiles.".to_string())),
                Some(Status::Permission) => (amber, "Connected, needs permission", None),
                Some(Status::Unsupported) => (amber, "Not supported yet", Some(kludgekit::device::not_found_message())),
                Some(Status::Simulated) => (Color32::from_rgb(96, 165, 250), "Simulated",
                    Some("No keyboard is touched: changes are saved in a separate settings folder for this simulation. \
                          Start one with KLUDGEKIT_SIMULATE=<layout id> kludgekit (Settings \u{2192} Test a layout).".to_string())),
                None => (Color32::GRAY, "Checking\u{2026}", None),
            };
            let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.5, dot);
            let l = ui.label(state);
            if let Some(h) = &hint {
                l.on_hover_text(h.as_str());
            }
            // which keyboard: the model and its USB ID, and whether its layout is verified
            let (name, usb, known) = match self.status {
                Some(Status::Unsupported) => {
                    let d = self.detected.iter().find(|d| !d.2).copied();
                    ("RK keyboard".to_string(), d.map(|d| (d.0, d.1)), false)
                }
                Some(Status::Ready) | Some(Status::Permission) => {
                    let d = self.detected.iter().find(|d| d.2 && model.usb.contains(&(d.0, d.1))).or(self.detected.iter().find(|d| d.2));
                    (model.name.to_string(), d.map(|d| (d.0, d.1)), true)
                }
                _ => (model.name.to_string(), model.usb.first().copied(), true),
            };
            ui.add_space(6.0);
            let faded = matches!(self.status, Some(Status::Missing) | None);
            ui.label(RichText::new(&name).color(if faded { Color32::GRAY } else { Color32::from_gray(225) }))
                .on_hover_text(if faded { "The layout you're editing" } else { "The keyboard model" });
            if let Some((v, p)) = usb {
                ui.label(RichText::new(format!("{:04x}:{:04x}", v, p)).monospace().small().color(Color32::GRAY))
                    .on_hover_text("USB vendor:product ID");
            }
            if known {
                let (badge, colour, tip) = if model.verified {
                    ("Verified", green, "This layout and protocol have been checked on a real keyboard.")
                } else {
                    ("Experimental", amber, "This layout hasn't been checked on a real keyboard yet. Lighting and key positions may be off; \
                                             try it in a simulation first (Settings \u{2192} Test a layout).")
                };
                egui::Frame::new().fill(colour.gamma_multiply(0.18)).corner_radius(4.0).inner_margin(egui::Margin::symmetric(6, 1))
                    .show(ui, |ui| ui.label(RichText::new(badge).small().color(colour))).response.on_hover_text(tip);
            }
            if layer::SUPPORTED {
                ui.add_space(16.0);
                let text = match self.top_row {
                    Some(t) => format!("Top row: {}", t.label()),
                    None => "Top row: press a number key".to_string(),
                };
                let colour = if self.top_row == Some(TopRow::FKeys) { WARN } else { Color32::from_gray(200) };
                ui.label(RichText::new(text).color(colour)).on_hover_text(
                    "Fn + Left Ctrl swaps the top row between 1\u{2013}0 and F1\u{2013}F12. The keyboard doesn't announce the \
                     switch, so this shows the layer of your last top-row keypress (holding Fn can briefly show the other one).");
            }
            if self.status == Some(Status::Permission)
                && ui.add_enabled(!self.busy, egui::Button::new("Allow access")).clicked()
            {
                self.send(Cmd::Grant, "Waiting for your password\u{2026}");
            }
        });
    }

    fn profiles_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.label(RichText::new("PROFILES").small().color(Color32::GRAY));
        ui.add_space(4.0);
        let mut clicked = None;
        let mut activate = false;
        egui::ScrollArea::vertical().max_height((ui.available_height() - 130.0).max(80.0)).show(ui, |ui| {
            for (i, p) in self.store.profiles.iter().enumerate() {
                let mut text = p.name.clone();
                if p.name == self.store.settings.active {
                    text = format!("\u{2605} {}", text);
                }
                if self.running_game.as_deref() == Some(p.name.as_str()) {
                    text = format!("{}  \u{25B6}", text);
                }
                let mut rt = RichText::new(text);
                if p.is_bound() {
                    rt = rt.color(WARN);
                }
                let r = ui.add_sized([ui.available_width(), 26.0], egui::Button::selectable(i == self.sel, rt))
                    .on_hover_text("Double-click to make it active and send it to the keyboard");
                if r.clicked() {
                    clicked = Some(i);
                }
                if r.double_clicked() {
                    clicked = Some(i);
                    activate = true;
                }
            }
        });
        if let Some(i) = clicked {
            self.sel = i;
            self.remap_key = None;
            self.load_bind_text();
            if activate && !self.busy {
                self.activate(Cmd::Apply);
            }
        }
        ui.add_space(8.0);
        ui.separator();
        let is_default = self.sel == 0;
        ui.horizontal_wrapped(|ui| {
            if ui.button("New").clicked() {
                self.dialog = Dialog::New(String::new());
            }
            if ui.add_enabled(!is_default, egui::Button::new("Rename")).clicked() {
                self.dialog = Dialog::Rename(self.profile().name.clone());
            }
            if ui.add_enabled(!is_default, egui::Button::new("Delete")).clicked() {
                self.dialog = Dialog::Delete;
            }
            if ui.button("Import").on_hover_text("Add a profile from JSON: name, match rules, lighting and key colours").clicked() {
                self.dialog = Dialog::Import { text: String::new(), error: String::new(), taken: false };
            }
        });
        let active = self.profile().name == self.store.settings.active;
        if ui.add_enabled(!self.busy && !active, egui::Button::new("Use this profile").min_size(vec2(ui.available_width(), 28.0))).clicked() {
            self.activate(Cmd::Apply);
        }
        ui.label(RichText::new("\u{2605} active   \u{25B6} game running   orange = linked to a game").small().color(Color32::GRAY));
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let mut close = false;
        let mut action: Option<(String, String)> = None; // (kind, name)
        if matches!(self.dialog, Dialog::Import { .. }) {
            self.import_dialog(ctx);
            return;
        }
        let kind = match &self.dialog {
            Dialog::None | Dialog::Import { .. } => return,
            Dialog::New(_) => 0,
            Dialog::Rename(_) => 1,
            Dialog::Delete => 2,
        };
        if kind < 2 {
            let new = kind == 0;
            let title = if new { "New profile" } else { "Rename profile" };
            let dialog = &mut self.dialog;
            egui::Window::new(title).collapsible(false).resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                    if new {
                        ui.label("It starts as a copy of the selected profile.");
                    }
                    let mut name_copy = String::new();
                    if let Dialog::New(n) | Dialog::Rename(n) = dialog {
                        ui.text_edit_singleline(n).request_focus();
                        name_copy = n.trim().to_string();
                    }
                    ui.horizontal(|ui| {
                        if ui.button(if new { "Create" } else { "Rename" }).clicked()
                            || ui.input(|i| i.key_pressed(egui::Key::Enter))
                        {
                            action = Some((if new { "new" } else { "rename" }.to_string(), name_copy.clone()));
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                });
        } else {
            let name = self.store.profiles[self.sel].name.clone();
            egui::Window::new("Delete profile").collapsible(false).resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                    ui.label(format!("Delete \u{201c}{}\u{201d}? This can't be undone.", name));
                    ui.horizontal(|ui| {
                        if ui.button("Delete").clicked() {
                            action = Some(("delete".to_string(), name.clone()));
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                });
        }
        if let Some((kind, name)) = action {
            match kind.as_str() {
                "new" => {
                    if self.store.name_ok(&name, None) {
                        let mut p = self.profile().clone();
                        p.name = name.clone();
                        p.processes.clear();
                        p.steam_ids.clear();
                        p.windows.clear();
                        self.store.profiles.push(p);
                        self.sel = self.store.profiles.len() - 1;
                        self.load_bind_text();
                        self.save();
                        self.say(format!("Created \u{201c}{}\u{201d}", name), false);
                        close = true;
                    } else {
                        self.say("That name is empty or already used.", true);
                    }
                }
                "rename" => {
                    let old = self.profile().name.clone();
                    if self.store.name_ok(&name, Some(&old)) {
                        self.store.profiles[self.sel].name = name.clone();
                        if self.store.settings.active == old {
                            self.store.settings.active = name.clone();
                        }
                        if kstore::showing().as_deref() == Some(old.as_str()) {
                            kstore::record_showing(&name);
                        }
                        self.save();
                        self.say("Renamed", false);
                        close = true;
                    } else {
                        self.say("That name is empty or already used.", true);
                    }
                }
                _ => {
                    let removed = self.store.profiles.remove(self.sel);
                    self.sel = 0;
                    self.load_bind_text();
                    let was_active = removed.name == self.store.settings.active;
                    if was_active {
                        self.store.settings.active = self.store.profiles[0].name.clone();
                    }
                    self.save();
                    if was_active {
                        self.activate(Cmd::Apply);
                    } else {
                        self.say(format!("Deleted \u{201c}{}\u{201d}", removed.name), false);
                    }
                    close = true;
                }
            }
        }
        if close {
            self.dialog = Dialog::None;
        }
    }

    fn import_dialog(&mut self, ctx: &egui::Context) {
        let Dialog::Import { text, error, taken } = &mut self.dialog else { return };
        let mut action = None; // Some(replace)
        let mut close = false;
        egui::Window::new("Import profile").collapsible(false).resizable(true).default_width(560.0)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label(RichText::new("Paste a profile as JSON. Keys you don't list get lighting.base_color; names like LeftShift, \
                                        CapsLock or KEY_W work. \"match\" links it to a game window (window_class, title_contains), \
                                        program (process) or Steam game (steam_app_id).").small().color(Color32::GRAY));
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    ui.add(egui::TextEdit::multiline(text).font(egui::TextStyle::Monospace).desired_rows(14)
                        .desired_width(f32::INFINITY).hint_text(r##"{"name": "My game", "lighting": {"mode": "per_key", "base_color": "#140905", "keys": {"W": "#FF5A00"}}}"##));
                });
                if !error.is_empty() {
                    egui::ScrollArea::vertical().id_salt("import-errors").max_height(140.0).show(ui, |ui| {
                        for line in error.lines() {
                            ui.label(RichText::new(format!("\u{2022} {}", line)).color(Color32::from_rgb(248, 113, 113)));
                        }
                    });
                }
                ui.horizontal(|ui| {
                    if ui.add_enabled(!text.trim().is_empty(), egui::Button::new("Import")).clicked() {
                        action = Some(false);
                    }
                    if *taken && ui.button("Replace it").on_hover_text("Replaces its lighting, colours, reactive keys and links. Key remaps, notes and macros stay.").clicked() {
                        action = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
        if let Some(replace) = action {
            let text = text.clone();
            let mut store = self.store.clone();
            let result = kludgekit::import::parse(&text).and_then(|i| kludgekit::import::add(&mut store, i, replace));
            match result {
                Err(e) => {
                    if let Dialog::Import { error, taken, .. } = &mut self.dialog {
                        *taken = e.contains("already exists");
                        *error = e;
                    }
                }
                Ok((i, notes)) => {
                    self.store = store;
                    if !self.save() {
                        self.reload_from_disk(); // show what's saved; the dialog stays open to try again
                        return;
                    }
                    self.sel = i;
                    self.remap_key = None;
                    self.load_bind_text();
                    service::sync_with_settings(&self.store);
                    let name = self.profile().name.clone();
                    let mut msg = format!("Imported \u{201c}{}\u{201d}. Double-click it to send it to the keyboard.", name);
                    for n in notes {
                        msg.push(' ');
                        msg.push_str(&n);
                    }
                    self.say(msg, false);
                    close = true;
                }
            }
        }
        if close {
            self.dialog = Dialog::None;
        }
    }

    // ------------------------------------------------------------ tabs

    fn lighting_tab(&mut self, ui: &mut egui::Ui) {
        let busy = self.busy;
        let sel = self.sel;
        let mut apply = false;
        let mut off = false;
        {
            let l = &mut self.store.profiles[sel].light;
            let (uses_color, uses_dir) = MODES.iter().find(|m| m.0 == l.mode).map(|m| (m.1, m.2))
                .unwrap_or((false, false));
            egui::Grid::new("lighting").num_columns(2).spacing([24.0, 12.0]).show(ui, |ui| {
                ui.label("Effect");
                egui::ComboBox::new("effect", "").width(220.0).selected_text(protocol::mode_label(&l.mode))
                    .show_ui(ui, |ui| {
                        for m in MODES.iter() {
                            ui.selectable_value(&mut l.mode, m.0.to_string(), protocol::mode_label(m.0));
                        }
                        ui.separator();
                        ui.selectable_value(&mut l.mode, "custom".to_string(), "Per-key colours");
                        ui.selectable_value(&mut l.mode, "off".to_string(), "Off");
                        ui.separator();
                        for m in kstore::SOFTWARE_MODES {
                            ui.selectable_value(&mut l.mode, m.to_string(), protocol::mode_label(m))
                                .on_hover_text("Drawn by KludgeKit's helper on this computer, over your per-key colours");
                        }
                    });
                ui.end_row();

                ui.label("Colour");
                ui.add_enabled_ui(uses_color, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!l.random, |ui| {
                            ui.color_edit_button_srgb(&mut l.color);
                        });
                        ui.checkbox(&mut l.random, "Random colours");
                    });
                });
                ui.end_row();

                ui.label("Brightness");
                ui.add(egui::Slider::new(&mut l.brightness, 0..=15));
                ui.end_row();

                ui.label("Speed");
                ui.add_enabled_ui(!matches!(l.mode.as_str(), "static" | "off" | "custom" | "audio" | "network"), |ui| {
                    ui.add(egui::Slider::new(&mut l.speed, 0..=15));
                });
                ui.end_row();

                ui.label("Direction");
                ui.add_enabled_ui(uses_dir, |ui| {
                    egui::ComboBox::new("direction", "").selected_text(format!("Direction {}", l.direction + 1))
                        .show_ui(ui, |ui| {
                            for d in 0..4u8 {
                                ui.selectable_value(&mut l.direction, d, format!("Direction {}", d + 1));
                            }
                        });
                });
                ui.end_row();
            });
        }
        match self.store.profiles[sel].light.mode.as_str() {
            "custom" => {
                ui.label(RichText::new("Set the colours in the Per-key colours tab.").color(Color32::GRAY));
            }
            "fire" => {
                ui.label(RichText::new("Flames rise from the bottom row, over your per-key colours (they show where the flames are low). \
                                        Speed sets how fast they move. Drawn by the helper about 30 times a second.").color(Color32::GRAY));
            }
            "audio" => {
                ui.label(RichText::new("A spectrum of whatever this computer is playing, bass on the left, filling up from the bottom row. \
                                        Keys without signal show your per-key colours; silence shows only them. Needs parec or pw-record \
                                        (PipeWire), and the helper running.").color(Color32::GRAY));
            }
            "network" => self.network_panel(ui),
            _ => {}
        }
        ui.add_space(14.0);
        let on_kb = { let s = self.showing_name(); self.profile().name == s };
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, egui::Button::new(RichText::new(if on_kb { "Apply" } else { "Save" }).strong()).fill(ACCENT).min_size(vec2(140.0, 32.0)))
                .on_hover_text(if on_kb { "Save and send to the keyboard" } else { "Save. This profile isn't on the keyboard, so the keyboard doesn't change." })
                .clicked() {
                apply = true;
            }
            if ui.add_enabled(!busy, egui::Button::new("Lights off").min_size(vec2(120.0, 32.0))).clicked() {
                off = true;
            }
        });
        if off {
            self.store.profiles[sel].light.mode = "off".into();
            apply = true;
        }
        if apply {
            self.apply(Cmd::Lighting);
        }
        ui.add_space(18.0);
        self.reactive_panel(ui);
    }

    /// Network mode: where KludgeKit listens for DDP / E1.31, and the LED order.
    fn network_panel(&mut self, ui: &mut egui::Ui) {
        let leds = protocol::layout().len();
        ui.label(RichText::new(format!("Other programs paint the keyboard as a strip of {} LEDs over DDP or E1.31 (any LED tool \
            that can send to a network device). The helper listens while this effect is on; when nothing arrives, your per-key \
            colours show.", leds)).color(Color32::GRAY));
        ui.add_space(4.0);
        let st = &mut self.store.settings;
        let before = (st.net_bind.clone(), st.ddp_port, st.e131_port, st.e131_universe);
        egui::Grid::new("net").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label("Listen on");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut st.net_bind, "127.0.0.1".to_string(), "This computer only");
                ui.selectable_value(&mut st.net_bind, "0.0.0.0".to_string(), "Local network too");
            });
            ui.end_row();
            ui.label("DDP port");
            let mut d = st.ddp_port as u32;
            if ui.add(egui::DragValue::new(&mut d).range(0..=65535)).on_hover_text("0 turns DDP off. Default 4048.").changed() {
                st.ddp_port = d as u16;
            }
            ui.end_row();
            ui.label("E1.31 port, universe");
            ui.horizontal(|ui| {
                let mut e = st.e131_port as u32;
                if ui.add(egui::DragValue::new(&mut e).range(0..=65535)).on_hover_text("0 turns E1.31 off. Default 5568.").changed() {
                    st.e131_port = e as u16;
                }
                let mut u = st.e131_universe as u32;
                if ui.add(egui::DragValue::new(&mut u).range(1..=63999)).on_hover_text("Channels from 1: R, G, B per LED").changed() {
                    st.e131_universe = u as u16;
                }
            });
            ui.end_row();
        });
        if before != (st.net_bind.clone(), st.ddp_port, st.e131_port, st.e131_universe) {
            self.save();
        }
        egui::CollapsingHeader::new("LED order").id_salt("net-order").show(ui, |ui| {
            let order = kludgekit::netlight::strip_order(protocol::layout());
            let grid = kludgekit::effects::Grid::current();
            let mut row = usize::MAX;
            let mut line = String::new();
            let mut first = 0;
            for (i, k) in order.iter().enumerate() {
                let r = grid.keys[&k.led].2;
                if r != row && !line.is_empty() {
                    ui.monospace(format!("{:>2}\u{2013}{:<2} {}", first, i - 1, line));
                    line.clear();
                }
                if line.is_empty() {
                    first = i;
                }
                row = r;
                line.push_str(k.label);
                line.push(' ');
            }
            ui.monospace(format!("{:>2}\u{2013}{:<2} {}", first, order.len() - 1, line));
            ui.label(RichText::new("Rows top to bottom, keys left to right. Test it with: kludgekit net-test (or --e131)").small().color(Color32::GRAY));
        });
    }

    /// Reactive keys: on/off, flash colour, fade. Saved at once; the helper picks it up by itself
    /// (it's software, nothing is written to the keyboard's settings).
    fn reactive_panel(&mut self, ui: &mut egui::Ui) {
        let sel = self.sel;
        let mut r = self.store.profiles[sel].reactive.clone();
        let mode = self.store.profiles[sel].light.mode.clone();
        let supported = kludgekit::reactive::supported_mode(&mode);
        ui.label(RichText::new("Reactive keys").strong());
        ui.add_space(4.0);
        ui.add_enabled_ui(supported, |ui| {
            ui.checkbox(&mut r.enabled, "Light keys up when I press them")
                .on_disabled_hover_text("Works with Static, Per-key colours and Off");
            ui.add_enabled_ui(r.enabled, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Flash colour");
                    ui.color_edit_button_srgb(&mut r.color);
                    let mut hex = kstore::color_hex(r.color);
                    if ui.add(egui::TextEdit::singleline(&mut hex).desired_width(76.0).font(egui::TextStyle::Monospace)).changed() {
                        if let Some(c) = kstore::parse_color(&hex) {
                            r.color = c;
                        }
                    }
                    ui.add_space(12.0);
                    ui.label("Fade");
                    ui.add(egui::Slider::new(&mut r.fade_ms, kludgekit::reactive::FADE_MIN_MS..=kludgekit::reactive::FADE_MAX_MS)
                        .suffix(" ms").logarithmic(true));
                });
                use kludgekit::reactive::Style;
                ui.horizontal(|ui| {
                    ui.label("Style");
                    egui::ComboBox::new("reactive-style", "").width(170.0).selected_text(r.style.label()).show_ui(ui, |ui| {
                        for st in Style::ALL {
                            ui.selectable_value(&mut r.style, st, st.label());
                        }
                    });
                    ui.label(RichText::new(match r.style {
                        Style::Flash => "the key lights up and fades back",
                        Style::Ripple => "a ring of light spreads to the neighbouring keys",
                        Style::Crosshair => "a fading cross along the key's row and column",
                        Style::Heatmap => "repeated presses heat the key up; it cools down over the decay time",
                        Style::Sparkle => "the key and one or two random neighbours light up with a short trail",
                        Style::Latch => "each press turns a lasting highlight on or off",
                        Style::Cooldown => "a press starts a countdown: dim red until ready, then it flashes",
                        Style::Flask => "a press lights the key, draining over its duration (4 s unless the key sets its own)",
                        Style::Spotlight => "while held, the key glows and the rest of the keyboard dims",
                    }).small().color(Color32::GRAY));
                });
                ui.horizontal(|ui| {
                    ui.label("Heat decay");
                    ui.add(egui::Slider::new(&mut r.decay_ms, kludgekit::reactive::DECAY_MIN_MS..=kludgekit::reactive::DECAY_MAX_MS)
                        .suffix(" ms").logarithmic(true)).on_hover_text("Heatmap: how long a fully hot key takes to cool down");
                    ui.add_space(12.0);
                    ui.label("Cooldown");
                    let mut secs = r.cooldown_ms as f32 / 1000.0;
                    if ui.add(egui::DragValue::new(&mut secs).range(0.5..=600.0).speed(0.1).suffix(" s"))
                        .on_hover_text("Cooldown keys without their own time").changed()
                    {
                        r.cooldown_ms = (secs * 1000.0).round() as u32;
                    }
                });
                ui.label(RichText::new("Give single keys their own colour or style (a latch on Caps Lock, a cooldown on an ability key) \
                                        on Per-key colours \u{2192} Editing layer \u{2192} Reactive colour.").small().color(Color32::GRAY));
            });
        });
        let note = if !supported {
            "Works with Static, Per-key colours and Off. The other effects are animated inside the keyboard, and reactive frames would hide them."
        } else if !self.store.settings.start_at_login {
            "The helper is switched off (Settings \u{2192} Start with the computer), so keys won't flash."
        } else {
            "Runs in the helper on this computer, so it works while you're logged in. Changes apply straight away; nothing is saved in the keyboard."
        };
        ui.label(RichText::new(note).small().color(if supported && self.store.settings.start_at_login { Color32::GRAY } else { WARN }));
        if r != self.store.profiles[sel].reactive {
            self.store.profiles[sel].reactive = r;
            self.save();
        }
    }

    /// Draws the RK61 and returns the key that was clicked (and whether it was a right-click).
    /// `look` gives each key's colour, a second line, whether it's selected, and its note.
    fn keyboard(ui: &mut egui::Ui, look: impl Fn(&Key) -> (Color32, Option<String>, bool, Option<String>)) -> Option<(&'static Key, bool)> {
        // drawn at the layout's own size (layout files can be wider or taller than the RK61's)
        let model = kludgekit::models::current();
        let (lw, lh) = (model.width.max(1) as f32, model.height.max(1) as f32);
        let width = ui.available_width().clamp(420.0, 860.0 * lw / 632.0);
        let s = (width / lw).min(ui.available_width() / lw);
        let (area, _) = ui.allocate_exact_size(vec2(lw * s, lh * s), Sense::hover());
        let mut clicked = None;
        for k in protocol::layout().iter() {
            let r = Rect::from_min_size(area.min + vec2(k.x as f32 * s, k.y as f32 * s), vec2(k.w as f32 * s, k.h as f32 * s)).shrink(1.0);
            let resp = ui.interact(r, ui.scope_id().with(k.id), Sense::click());
            let (bg, sub, selected, note) = look(k);
            let stroke = if selected {
                Stroke::new(2.0_f32, ACCENT)
            } else if resp.hovered() {
                Stroke::new(1.0_f32, Color32::from_gray(170))
            } else {
                Stroke::new(1.0_f32, Color32::from_gray(64))
            };
            let painter = ui.painter();
            painter.rect_filled(r, 5.0, bg);
            painter.rect_stroke(r, 5.0, stroke, egui::StrokeKind::Inside);
            let lum = 0.299 * bg.r() as f32 + 0.587 * bg.g() as f32 + 0.114 * bg.b() as f32;
            let fg = if lum > 150.0 { Color32::BLACK } else { Color32::from_gray(230) };
            let size = (11.0 * s).clamp(9.0, 14.0);
            match sub {
                Some(sub) => {
                    painter.text(r.center() - vec2(0.0, size * 0.55), Align2::CENTER_CENTER, k.label, FontId::proportional(size), fg);
                    let sub_fg = if lum > 150.0 { Color32::from_rgb(70, 40, 0) } else { WARN }; // readable on light keys
                    painter.text(r.center() + vec2(0.0, size * 0.6), Align2::CENTER_CENTER, sub, FontId::proportional(size * 0.8), sub_fg);
                }
                None => {
                    painter.text(r.center(), Align2::CENTER_CENTER, k.label, FontId::proportional(size), fg);
                }
            }
            if note.is_some() {
                // small marker in the corner: this key has a note
                // the dark ring keeps it visible on light or green key colours
                let k_s = s.max(0.8);
                painter.circle(
                    r.right_top() + vec2(-5.0 * k_s, 5.0 * k_s),
                    2.5 * k_s,
                    NOTE,
                    Stroke::new(1.25 * k_s, Color32::from_rgb(20, 22, 28)),
                );
            }
            if resp.clicked() {
                clicked = Some((k, false));
            } else if resp.secondary_clicked() {
                clicked = Some((k, true));
            }
            if let Some(n) = note {
                resp.on_hover_text(n);
            }
        }
        clicked
    }

    fn per_key_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Paint colour");
            if ui.color_edit_button_srgb(&mut self.paint).changed() {
                self.paint_hex = kstore::color_hex(self.paint);
            }
            let hex = ui.add(egui::TextEdit::singleline(&mut self.paint_hex).desired_width(76.0)
                .font(egui::TextStyle::Monospace).hint_text("#rrggbb"))
                .on_hover_text("Type or paste an exact colour: #ff8800, ff8800 or #f80");
            let parsed = kstore::parse_color(&self.paint_hex);
            if hex.changed() {
                if let Some(c) = parsed {
                    self.paint = c;
                }
            }
            if hex.lost_focus() {
                self.paint_hex = kstore::color_hex(self.paint); // tidy up, or undo a typo
            } else if parsed.is_none() && !self.paint_hex.trim().is_empty() {
                ui.label(RichText::new("not a colour").small().color(WARN));
            }
        });
        ui.add_space(6.0);
        let sel = self.sel;
        ui.horizontal(|ui| {
            ui.label("Editing layer");
            ui.selectable_value(&mut self.layer, Layer::Base, "Base colour")
                .on_hover_text("The colour each key rests at");
            ui.selectable_value(&mut self.layer, Layer::Reactive, "Reactive colour")
                .on_hover_text("What each key does when pressed, with reactive keys on (Lighting tab)");
            ui.add_space(12.0);
            if self.layer == Layer::Base {
                ui.label(RichText::new("Click a key to paint it, right-click to make it black.").color(Color32::GRAY));
            }
        });
        if self.layer == Layer::Reactive {
            ui.horizontal_wrapped(|ui| {
                ui.label("Click sets");
                ui.radio_value(&mut self.reactive_tool, ReactiveTool::Colour, "its own colour (the paint colour)");
                ui.radio_value(&mut self.reactive_tool, ReactiveTool::Style, "its own style:");
                egui::ComboBox::new("key-style", "").width(150.0).selected_text(self.key_style.label()).show_ui(ui, |ui| {
                    for st in kludgekit::reactive::Style::ALL {
                        if ui.selectable_value(&mut self.key_style, st, st.label()).clicked() {
                            self.reactive_tool = ReactiveTool::Style;
                        }
                    }
                });
                if self.key_style == kludgekit::reactive::Style::Cooldown {
                    ui.add(egui::DragValue::new(&mut self.key_cooldown_s).range(0.5..=600.0).speed(0.1).suffix(" s"))
                        .on_hover_text("How long the countdown lasts");
                }
                if self.key_style == kludgekit::reactive::Style::Flask {
                    ui.add(egui::DragValue::new(&mut self.key_duration_s).range(0.2..=600.0).speed(0.1).prefix("lasts ").suffix(" s"))
                        .on_hover_text("How long the effect lasts (the key drains over this time)");
                    ui.add(egui::DragValue::new(&mut self.key_recharge_s).range(0.0..=600.0).speed(0.1).prefix("recharge ").suffix(" s"))
                        .on_hover_text("Then a cooldown countdown before it can be used again (0 = none)");
                }
            });
            ui.horizontal(|ui| {
                ui.add_space(62.0);
                ui.radio_value(&mut self.reactive_tool, ReactiveTool::Inherit, "profile default");
                ui.radio_value(&mut self.reactive_tool, ReactiveTool::NoTrigger, "disabled / no trigger")
                    .on_hover_text("The key never triggers any reactive style, e.g. Shift or Tab");
            });
            let r = &self.store.profiles[sel].reactive;
            let note = if !r.enabled {
                Some("Reactive keys are off for this profile: turn them on in the Lighting tab.".to_string())
            } else if !kludgekit::reactive::supported_mode(&self.store.profiles[sel].light.mode) {
                Some("Reactive keys don't run over this profile's built-in effect.".to_string())
            } else {
                None
            };
            ui.label(RichText::new(note.unwrap_or_else(|| "Right-click a key to put it back to the profile default. Changes apply straight away.".into()))
                .small().color(if r.enabled { Color32::GRAY } else { WARN }));
        }
        ui.add_space(8.0);
        let colours = self.store.profiles[sel].per_key.clone();
        let notes = self.store.profiles[sel].notes.clone();
        let reactive_keys = self.store.profiles[sel].reactive_keys.clone();
        let default_flash = self.store.profiles[sel].reactive.color;
        let default_cooldown = self.store.profiles[sel].reactive.cooldown_ms;
        let layer = self.layer;
        let hit = Self::keyboard(ui, |k| {
            let note = notes.iter().find(|(id, _)| id == k.id).map(|(_, t)| t.clone());
            if layer == Layer::Reactive {
                let dim = Color32::from_rgb(default_flash[0], default_flash[1], default_flash[2]).gamma_multiply(0.35);
                return match reactive_keys.iter().find(|r| r.id == k.id) {
                    Some(r) if r.off => (Color32::from_gray(28), Some("\u{2298} off".into()), false, note),
                    Some(r) => {
                        let bg = r.color.map(|c| Color32::from_rgb(c[0], c[1], c[2])).unwrap_or(dim);
                        let tag = match r.style {
                            Some(st) => style_tag(st, r.cooldown_ms.unwrap_or(default_cooldown)),
                            None => "own".into(),
                        };
                        (bg, Some(tag), false, note)
                    }
                    // the profile's colour, dimmed so keys with their own settings stand out
                    None => (dim, None, false, note),
                };
            }
            let c = colours.iter().find(|(id, _)| id == k.id).map(|(_, c)| *c);
            (c.map(|c| Color32::from_rgb(c[0], c[1], c[2])).unwrap_or(KEY_BG), None, false, note)
        });
        if let Some((k, right)) = hit {
            if layer == Layer::Reactive {
                use kludgekit::reactive::{KeyReactive, Style};
                let rk = &mut self.store.profiles[sel].reactive_keys;
                // colour and style tools change only their part and keep the other
                let mut cur = rk.iter().find(|r| r.id == k.id).cloned().filter(|r| !r.off)
                    .unwrap_or(KeyReactive { id: k.id.to_string(), ..Default::default() });
                rk.retain(|r| r.id != k.id);
                match (right, self.reactive_tool) {
                    (true, _) | (false, ReactiveTool::Inherit) => {}
                    (false, ReactiveTool::NoTrigger) => rk.push(KeyReactive::off(k.id)),
                    (false, ReactiveTool::Colour) => {
                        cur.color = Some(self.paint);
                        rk.push(cur);
                    }
                    (false, ReactiveTool::Style) => {
                        cur.style = Some(self.key_style);
                        cur.cooldown_ms = match self.key_style {
                            Style::Cooldown => Some((self.key_cooldown_s * 1000.0).round() as u32),
                            Style::Flask if self.key_recharge_s >= 0.5 => Some((self.key_recharge_s * 1000.0).round() as u32),
                            _ => None,
                        };
                        cur.duration_ms = (self.key_style == Style::Flask).then(|| (self.key_duration_s * 1000.0).round() as u32);
                        rk.push(cur);
                    }
                }
            } else {
                let pk = &mut self.store.profiles[sel].per_key;
                pk.retain(|(id, _)| id != k.id);
                if !right {
                    pk.push((k.id.to_string(), self.paint));
                }
            }
            self.save();
        }
        if layer == Layer::Reactive {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let n = self.store.profiles[sel].reactive_keys.len();
                if ui.add_enabled(n > 0, egui::Button::new("All keys to profile default")).clicked() {
                    self.store.profiles[sel].reactive_keys.clear();
                    self.save();
                }
                ui.label(RichText::new(format!("Dim keys use the profile's colour and style; labelled keys have their own; \u{2298} keys never react. {} set individually.", n))
                    .small().color(Color32::GRAY));
            });
            return; // the rest of the tab edits base colours
        }
        ui.add_space(10.0);
        let busy = self.busy;
        let mut apply = false;
        ui.horizontal(|ui| {
            if ui.button("Fill all keys").clicked() {
                let c = self.paint;
                self.store.profiles[sel].per_key = protocol::layout().iter().map(|k| (k.id.to_string(), c)).collect();
                self.save();
            }
            if ui.button("Clear all").clicked() {
                self.store.profiles[sel].per_key.clear();
                self.save();
            }
        });
        ui.add_space(8.0);
        self.color_map_panel(ui);
        ui.add_space(12.0);
        if let Some(pk) = self.preset_panel(ui) {
            self.store.profiles[sel].per_key = pk;
            self.save();
            self.say("Preview updated. Press \u{201c}Apply per-key colours\u{201d} to send it to the keyboard.", false);
        }
        ui.add_space(12.0);
        let on_kb = { let s = self.showing_name(); self.profile().name == s };
        if ui.add_enabled(!busy, egui::Button::new(RichText::new(if on_kb { "Apply per-key colours" } else { "Save per-key colours" }).strong())
            .fill(ACCENT).min_size(vec2(200.0, 32.0))).clicked() {
            apply = true;
        }
        if apply {
            self.store.profiles[sel].light.mode = "custom".into();
            self.apply(Cmd::Lighting);
        }
        ui.label(RichText::new("Brightness comes from the Lighting tab.").small().color(Color32::GRAY));
    }

    /// Static layout generators. They only change the preview (and the profile file); the
    /// keyboard is written only when "Apply per-key colours" is pressed.
    fn preset_panel(&mut self, ui: &mut egui::Ui) -> Option<presets::PerKey> {
        let mut out = None;
        ui.label(RichText::new("Preset generator").strong());
        ui.label(RichText::new("Fills the preview above in one click. You can still click keys to tweak them afterwards.")
            .small().color(Color32::GRAY));

        egui::CollapsingHeader::new("Two-tone keycap split").default_open(true).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Quick theme");
                let current = self.tt_theme.map(|i| presets::THEMES[i].name).unwrap_or("Custom");
                egui::ComboBox::new("tt-theme", "").width(160.0).selected_text(current).show_ui(ui, |ui| {
                    for (i, th) in presets::THEMES.iter().enumerate() {
                        if ui.selectable_label(self.tt_theme == Some(i), th.name).clicked() {
                            self.tt_theme = Some(i);
                            self.tt = [th.alphas, th.modifiers, th.accents];
                            out = Some(presets::two_tone(th.alphas, th.modifiers, th.accents));
                        }
                    }
                });
            });
            ui.horizontal(|ui| {
                for (i, label) in ["Alphas", "Modifiers", "Accents"].iter().enumerate() {
                    ui.label(*label);
                    if ui.color_edit_button_srgb(&mut self.tt[i]).changed() {
                        self.tt_theme = None;
                    }
                    ui.add_space(8.0);
                }
            });
            ui.label(RichText::new("Modifiers: Tab, Caps, Shift, Ctrl, Win, Alt, Menu, Fn, Enter, Backspace. Accents: Esc, Space.")
                .small().color(Color32::GRAY));
            if ui.button("Generate two-tone").clicked() {
                out = Some(presets::two_tone(self.tt[0], self.tt[1], self.tt[2]));
            }
        });

        egui::CollapsingHeader::new("Two-colour gradient").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Start");
                ui.color_edit_button_srgb(&mut self.gr_start);
                ui.add_space(8.0);
                ui.label("End");
                ui.color_edit_button_srgb(&mut self.gr_end);
            });
            ui.horizontal(|ui| {
                ui.label("Orientation");
                egui::ComboBox::new("gr-orient", "").width(240.0).selected_text(self.gr_orient.label()).show_ui(ui, |ui| {
                    for o in Orientation::ALL {
                        ui.selectable_value(&mut self.gr_orient, o, o.label());
                    }
                });
            });
            if ui.button("Generate gradient").clicked() {
                out = Some(presets::gradient(self.gr_start, self.gr_end, self.gr_orient));
            }
        });

        egui::CollapsingHeader::new("Gaming key highlighter").show(ui, |ui| {
            egui::Grid::new("gaming").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                ui.label("Base colour");
                ui.color_edit_button_srgb(&mut self.gm_base);
                ui.end_row();
                ui.label("Base brightness");
                ui.add(egui::Slider::new(&mut self.gm_bright, 0..=100).suffix("%"));
                ui.end_row();
                ui.label("Highlight colour");
                ui.color_edit_button_srgb(&mut self.gm_high);
                ui.end_row();
            });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.gm_keys.wasd, "WASD");
                ui.checkbox(&mut self.gm_keys.numbers, "Number row (1\u{2013}5)");
                ui.checkbox(&mut self.gm_keys.left_mods, "Left modifiers");
                ui.checkbox(&mut self.gm_keys.arrows, "Arrow cluster (RAlt / Menu / RCtrl / RShift)");
            });
            if ui.button("Generate highlights").clicked() {
                out = Some(presets::gaming(self.gm_base, self.gm_bright, self.gm_high, self.gm_keys));
            }
        });
        out
    }

    fn keys_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Click a key to choose what it does, or to give it a note.").color(Color32::GRAY));
        ui.add_space(8.0);
        let sel = self.sel;
        let keys = self.store.profiles[sel].keys.clone();
        let notes = self.store.profiles[sel].notes.clone();
        let current = self.remap_key;
        let hit = Self::keyboard(ui, |k| {
            let t = keys.iter().find(|(id, _)| id == k.id).map(|(_, t)| format!("\u{2192} {}", t));
            let bg = if k.pos.is_none() { Color32::from_gray(30) } else { KEY_BG };
            let note = notes.iter().find(|(id, _)| id == k.id).map(|(_, t)| t.clone());
            (bg, t, current == Some(k.id), note)
        });
        if let Some((k, _)) = hit {
            self.remap_key = Some(k.id);
            self.note_text = self.store.profiles[sel].note(k.id).unwrap_or_default().to_string();
        }
        ui.add_space(10.0);
        if let Some(id) = self.remap_key {
            let label = protocol::key_by_id(id).map(|k| k.label).unwrap_or(id);
            let remappable = protocol::key_by_id(id).map(|k| k.pos.is_some()).unwrap_or(false);
            ui.horizontal(|ui| {
                ui.label(format!("Note on {}:", label));
                let r = ui.add(egui::TextEdit::singleline(&mut self.note_text).char_limit(NOTE_MAX)
                    .hint_text("e.g. grenade, push to talk").desired_width(220.0));
                if r.changed() {
                    let text = self.note_text.trim().to_string();
                    let ns = &mut self.store.profiles[sel].notes;
                    ns.retain(|(k, _)| k != id);
                    if !text.is_empty() {
                        ns.push((id.to_string(), text));
                    }
                    self.save();
                }
                ui.label(RichText::new("Only shown here, not sent to the keyboard.").small().color(Color32::GRAY));
            });
            ui.add_space(4.0);
            if !remappable {
                ui.label(RichText::new(format!("{} can't be remapped.", label)).color(Color32::GRAY));
            }
        }
        if let Some(id) = self.remap_key.filter(|id| protocol::key_by_id(id).map(|k| k.pos.is_some()).unwrap_or(false)) {
            let label = protocol::key_by_id(id).map(|k| k.label).unwrap_or(id);
            let now = self.store.profiles[sel].keys.iter().find(|(k, _)| k == id).map(|(_, t)| t.clone());
            let mut choice = now.clone().unwrap_or_default();
            ui.horizontal(|ui| {
                ui.label(format!("{} does:", label));
                let profile = &self.store.profiles[sel];
                egui::ComboBox::new("target", "").width(220.0)
                    .selected_text(if choice.is_empty() { "Normal (default)".to_string() } else { profile.target_label(&choice) })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut choice, String::new(), "Normal (default)");
                        let mut group = "";
                        for (name, g, _) in protocol::all_targets() {
                            if g != group {
                                ui.label(RichText::new(g).small().color(Color32::GRAY));
                                group = g;
                            }
                            let shown = profile.target_label(&name);
                            ui.selectable_value(&mut choice, name.clone(), shown);
                        }
                    });
            });
            if choice != now.unwrap_or_default() {
                let ks = &mut self.store.profiles[sel].keys;
                ks.retain(|(k, _)| k != id);
                if !choice.is_empty() {
                    ks.push((id.to_string(), choice));
                }
                self.save();
            }
        }
        ui.add_space(12.0);
        let busy = self.busy;
        let mut apply = false;
        let mut reset = false;
        let on_kb = { let s = self.showing_name(); self.profile().name == s };
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, egui::Button::new(RichText::new(if on_kb { "Apply keys" } else { "Save keys" }).strong())
                .fill(ACCENT).min_size(vec2(140.0, 32.0))).clicked() {
                apply = true;
            }
            if ui.add_enabled(!busy, egui::Button::new("Reset all keys").min_size(vec2(140.0, 32.0)))
                .on_hover_text("Puts every key back to normal and removes all key notes")
                .clicked()
            {
                reset = true;
            }
        });
        if reset {
            self.store.profiles[sel].reset_keys();
            self.remap_key = None;
            self.note_text.clear();
            apply = true;
        }
        if apply {
            self.apply(Cmd::Keys);
        }
        ui.label(RichText::new("Fn can't be remapped, so the Fn layer always keeps working.").small().color(Color32::GRAY));
    }

    /// Focus switching: what the helper is doing, and recently focused windows to link.
    fn focus_panel(&mut self, ui: &mut egui::Ui) {
        if self.focus_read.elapsed() > Duration::from_secs(1) {
            self.focus_status = kludgekit::focus::read_status();
            self.focus_read = std::time::Instant::now();
        }
        let (state, recent) = self.focus_status.clone();
        ui.add_space(6.0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            let (colour, text) = if !service::is_running() {
                (WARN, "The helper isn't running. Turn on Settings \u{2192} Start with the computer.".to_string())
            } else if state.is_empty() {
                (Color32::GRAY, "Starting\u{2026}".to_string())
            } else if state.starts_with("Watching") {
                (Color32::from_rgb(74, 222, 128), state.clone())
            } else {
                (WARN, state.clone())
            };
            ui.label(RichText::new(text).color(colour));
            if recent.is_empty() {
                ui.label(RichText::new("Click into your game, then come back here: it will show up below.").small().color(Color32::GRAY));
                return;
            }
            ui.label(RichText::new("Recently focused windows").small().color(Color32::GRAY));
            let sel = self.sel;
            let this = self.profile().name.clone();
            let mut link = None;
            egui::Grid::new("focused").num_columns(3).spacing([12.0, 4.0]).show(ui, |ui| {
                for w in &recent {
                    let title = if w.caption.is_empty() { w.class.clone() } else { format!("{}  ({})", w.caption, w.class) };
                    ui.label(title).on_hover_text(format!("Process: {}", w.names.join(", ")));
                    match &w.profile {
                        Some(p) => ui.label(RichText::new(format!("\u{2192} {}", p)).color(Color32::from_rgb(74, 222, 128))),
                        None => ui.label(RichText::new("\u{2192} \u{2605} active profile").color(Color32::GRAY)),
                    };
                    let target = match w.link() {
                        kludgekit::focus::Link::Steam(id) => format!("Steam {}", id),
                        kludgekit::focus::Link::Program(n) => n,
                    };
                    let enabled = sel != 0 && w.profile.as_deref() != Some(this.as_str());
                    if ui.add_enabled(enabled, egui::Button::new(format!("Link to \u{201c}{}\u{201d}", this)))
                        .on_hover_text(format!("Adds {} to this profile's links", target))
                        .on_disabled_hover_text(if sel == 0 { "The default profile is for everything else; pick a game profile on the left." } else { "Already linked" })
                        .clicked()
                    {
                        link = Some(w.link());
                    }
                    ui.end_row();
                }
            });
            if let Some(l) = link {
                let p = &mut self.store.profiles[sel];
                match l {
                    kludgekit::focus::Link::Steam(id) if !p.steam_ids.contains(&id) => p.steam_ids.push(id),
                    kludgekit::focus::Link::Program(n) if !p.processes.iter().any(|x| x.eq_ignore_ascii_case(&n)) => p.processes.push(n),
                    _ => {}
                }
                self.save();
                self.load_bind_text();
                self.say(format!("Linked. Focusing that window now switches to \u{201c}{}\u{201d}.", this), false);
            }
        });
        ui.add_space(4.0);
    }

    fn game_tab(&mut self, ui: &mut egui::Ui) {
        if self.bind_for != self.sel {
            self.load_bind_text();
        }
        let mut auto = self.store.settings.auto_switch;
        if ui.checkbox(&mut auto, "Switch profiles automatically when a linked game starts").changed() {
            self.store.settings.auto_switch = auto;
            self.save();
            service::sync_with_settings(&self.store);
            self.say(if auto { "Automatic switching on" } else { "Automatic switching off" }, false);
        }
        ui.add_enabled_ui(auto, |ui| {
            let mut focus = self.store.settings.switch_on_focus;
            let before = focus;
            ui.horizontal(|ui| {
                ui.radio_value(&mut focus, false, "while the game is running");
                ui.radio_value(&mut focus, true, "while its window has focus (KDE Plasma)")
                    .on_hover_text("Alt-tab out and the \u{2605} active profile comes back. Uses a small KWin script that tells KludgeKit which window has focus.");
            });
            if focus != before {
                self.store.settings.switch_on_focus = focus;
                self.save();
            }
        });
        if auto && self.store.settings.switch_on_focus {
            self.focus_panel(ui);
        }
        ui.label(RichText::new(if self.store.settings.switch_on_focus {
            "Macros switch the moment the window gets focus. Lighting and keys follow within a few seconds: each switch is written to the keyboard's memory, so quick alt-tabs are combined."
        } else {
            "A small background helper watches for games (it starts with your computer while this is on) and goes back to the \u{2605} active profile when the game closes."
        }).small().color(Color32::GRAY));
        if cfg!(windows) {
            ui.label(RichText::new("Automatic switching currently works on Linux only.").color(WARN));
        }
        ui.add_space(12.0);
        ui.separator();
        ui.add_space(8.0);
        if self.sel == 0 {
            ui.label("The default profile is used whenever no linked game is running. Select another profile to link it to a game.");
            return;
        }
        ui.label(RichText::new(format!("Link \u{201c}{}\u{201d} to a game", self.profile().name)).strong());
        ui.add_space(6.0);
        let mut changed = false;
        egui::Grid::new("bind").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
            ui.label("Program names");
            let r = ui.add(egui::TextEdit::singleline(&mut self.proc_text).hint_text("e.g. eldenring.exe, hl2_linux").desired_width(320.0));
            changed |= r.lost_focus();
            ui.end_row();
            ui.label("Steam AppIDs");
            let r = ui.add(egui::TextEdit::singleline(&mut self.steam_text).hint_text("e.g. 1245620").desired_width(320.0));
            changed |= r.lost_focus();
            ui.end_row();
        });
        if ui.button("Save link").clicked() {
            changed = true;
        }
        if changed {
            let split = |s: &str| s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect::<Vec<_>>();
            let sel = self.sel;
            self.store.profiles[sel].processes = split(&self.proc_text);
            self.store.profiles[sel].steam_ids = split(&self.steam_text);
            self.save();
        }
        let windows = self.profile().windows.clone();
        if !windows.is_empty() {
            ui.add_space(8.0);
            ui.label("Window rules (from an imported profile; used when switching by the focused window)");
            let mut remove = None;
            for (i, w) in windows.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(format!("\u{2022} {}", w.describe()));
                    if ui.small_button("Remove").clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                let sel = self.sel;
                self.store.profiles[sel].windows.remove(i);
                self.save();
            }
            if !self.store.settings.switch_on_focus {
                ui.label(RichText::new("These only work with \u{201c}while its window has focus\u{201d} above.").small().color(WARN));
            }
        }
        ui.add_space(8.0);
        ui.label(RichText::new("Program names are matched against running processes, including Windows .exe names under Proton. The Steam AppID is the number in the game's store page address.")
            .small().color(Color32::GRAY));
        ui.add_space(12.0);
        match &self.running_game {
            Some(g) => ui.label(format!("Running now: \u{201c}{}\u{201d}", g)),
            None => ui.label(RichText::new("No linked game is running right now.").color(Color32::GRAY)),
        };
    }


    /// Paste or copy exact per-key colours as JSON: {"Esc": "#ff0000", "Q": "#00ff88"}.
    fn color_map_panel(&mut self, ui: &mut egui::Ui) {
        let sel = self.sel;
        egui::CollapsingHeader::new("Exact colours: paste or copy a colour map (JSON)").id_salt("colour-map").show(ui, |ui| {
            ui.label(RichText::new("Key names or keycap labels with hex colours, e.g. {\"Esc\": \"#ff0000\", \"Q\": \"#00ff88\", \"Space\": [0, 128, 255]}. \
                                    A whole profile file works too.").small().color(Color32::GRAY));
            ui.add(egui::TextEdit::multiline(&mut self.map_text).font(egui::TextStyle::Monospace)
                .desired_rows(5).desired_width(f32::INFINITY).hint_text("{\"Esc\": \"#ff0000\"}"));
            ui.horizontal(|ui| {
                let import = ui.add_enabled(!self.map_text.trim().is_empty(), egui::Button::new("Import into preview"));
                ui.checkbox(&mut self.map_clear_others, "Clear keys not in the map");
                if ui.button("Copy current colours").on_hover_text("Fills the box and copies it to the clipboard").clicked() {
                    self.map_text = kstore::color_map_json(&self.store.profiles[sel].per_key);
                    ui.ctx().copy_text(self.map_text.clone());
                    self.say("Colour map copied to the clipboard.", false);
                }
                if import.clicked() {
                    match kstore::parse_color_map(&self.map_text) {
                        Ok((colours, unknown)) => {
                            let pk = &mut self.store.profiles[sel].per_key;
                            if self.map_clear_others && !colours.is_empty() { // never wipe for an empty map
                                pk.clear();
                            }
                            for (id, c) in &colours {
                                pk.retain(|(k, _)| k != id);
                                pk.push((id.clone(), *c));
                            }
                            self.save();
                            let (msg, error) = kstore::import_message(colours.len(), &unknown);
                            self.say(msg, error);
                        }
                        Err(e) => self.say(e, true),
                    }
                }
            });
        });
    }

    fn macros_tab(&mut self, ui: &mut egui::Ui) {
        let sel = self.sel;
        ui.label(RichText::new("Macros type text and key combinations for you. Give a key \u{201c}Macro 1\u{201d}\u{2013}\u{201c}Macro 7\u{201d} on the Keys tab, \
                                then press Apply keys. KludgeKit types them on this computer, so they work while its helper runs.")
            .color(Color32::GRAY));
        ui.add_space(6.0);
        if !self.store.settings.start_at_login {
            ui.colored_label(WARN, "The helper is switched off (Settings \u{2192} Start with the computer), so macro keys do nothing.");
        }
        if let Err(e) = kludgekit::perm::uinput_access() {
            ui.horizontal(|ui| {
                let fixable = e.contains("permission"); // a missing kernel module isn't something the rule fixes
                ui.colored_label(WARN, e);
                if fixable && ui.add_enabled(!self.busy, egui::Button::new("Allow access")).clicked() {
                    self.send(Cmd::Grant, "Waiting for your password\u{2026}");
                }
            });
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            for slot in 1..=macros::SLOTS {
                let m = self.store.profiles[sel].macro_slot(slot);
                let label = match m.filter(|m| !m.name.is_empty()) {
                    Some(m) => format!("{}: {}", slot, m.name),
                    None if m.is_some() => format!("Macro {}", slot),
                    None => format!("{} (empty)", slot),
                };
                if ui.selectable_label(self.macro_slot == slot, label).clicked() && self.recording.is_none() {
                    self.macro_slot = slot;
                }
            }
        });
        ui.separator();
        let slot = self.macro_slot;
        let (mut name, mut script) = self.store.profiles[sel].macro_slot(slot)
            .map(|m| (m.name.clone(), m.script.clone())).unwrap_or_default();
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label(format!("Macro {} name", slot));
            changed |= ui.add(egui::TextEdit::singleline(&mut name).char_limit(MACRO_NAME_MAX)
                .hint_text("e.g. Build order").desired_width(220.0)).changed();
        });
        ui.add_space(4.0);
        changed |= ui.add(egui::TextEdit::multiline(&mut script).font(egui::TextStyle::Monospace).desired_rows(7)
            .desired_width(f32::INFINITY).interactive(self.recording.is_none())
            .hint_text("text gg wp\nkeys ctrl+shift+t\nwait 200\nkeys enter")).changed();
        if changed {
            self.store.profiles[sel].set_macro(slot, &name, &script);
            self.save();
        }
        if let Some(m) = self.store.profiles[sel].macro_slot(slot).cloned() {
            let (mut mode, mut every) = (m.mode, m.repeat_ms);
            ui.horizontal(|ui| {
                ui.label("When the key is pressed");
                egui::ComboBox::new("macro-mode", "").width(180.0).selected_text(mode.label()).show_ui(ui, |ui| {
                    for md in [macros::Mode::Once, macros::Mode::Hold, macros::Mode::Toggle] {
                        ui.selectable_value(&mut mode, md, md.label());
                    }
                });
                if mode != macros::Mode::Once {
                    ui.label("pause between rounds");
                    ui.add(egui::DragValue::new(&mut every).range(macros::REPEAT_MIN..=macros::REPEAT_MAX).suffix(" ms").speed(5));
                }
            });
            let hint = match mode {
                macros::Mode::Once => "Plays once. Pressing any macro key while it plays stops it.",
                macros::Mode::Hold => "Plays over and over while you hold the key, and stops when you let go.",
                macros::Mode::Toggle => "The first press starts a loop; the next press of any macro key stops it.",
            };
            ui.label(RichText::new(hint).small().color(Color32::GRAY));
            if (mode, every) != (m.mode, m.repeat_ms) {
                self.store.profiles[sel].set_macro_mode(slot, mode, every);
                self.save();
            }
        }
        match macros::parse(&script) {
            Ok(steps) if steps.is_empty() => {}
            Ok(_) => { ui.label(RichText::new(format!("\u{2713} {}", macros::summary(&script))).small().color(Color32::from_rgb(74, 222, 128))); }
            Err(e) => { ui.colored_label(WARN, e); }
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if let Some(rec_slot) = self.recording.as_ref().map(|r| r.slot) {
                if ui.add(egui::Button::new(RichText::new("\u{23f9} Stop recording").strong()).fill(Color32::from_rgb(190, 50, 50))).clicked() {
                    self.recording = None;
                }
                ui.label(RichText::new(format!("Recording into macro {}: type here; keys and text are added as steps.", rec_slot)).color(WARN));
            } else {
                if ui.button("\u{23fa} Record").on_hover_text("Adds what you type in this window to the end of the macro").clicked() {
                    ui.ctx().memory_mut(|m| m.stop_text_input());
                    self.recording = Some(Recording { slot, last: std::time::Instant::now(), pauses: self.record_pauses });
                }
                ui.checkbox(&mut self.record_pauses, "Record pauses");
                if ui.button("Clear").clicked() {
                    self.store.profiles[sel].set_macro(slot, &name, "");
                    self.save();
                }
            }
        });
        ui.add_space(8.0);
        let target = format!("Macro {}", slot);
        let on_keys: Vec<&str> = self.store.profiles[sel].keys.iter().filter(|(_, t)| *t == target)
            .filter_map(|(id, _)| protocol::key_by_id(id).map(|k| k.label)).collect();
        if on_keys.is_empty() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Not on a key yet. On the Keys tab, pick a key and choose \u{201c}{}\u{201d}.", target)).color(Color32::GRAY));
                if ui.small_button("Go to Keys").clicked() {
                    self.tab = Tab::Keys;
                }
            });
        } else {
            ui.label(format!("Played by: {} (the key sends {}).", on_keys.join(", "), macros::trigger_name(slot)));
        }
        ui.add_space(8.0);
        egui::CollapsingHeader::new("Script help").id_salt("macro-help").show(ui, |ui| {
            ui.label(RichText::new("text Hello there!   types the text (US keyboard layout)\n\
                                    keys ctrl+shift+t   key combinations; several may follow on one line\n\
                                    wait 250            pause in milliseconds (up to 10000)\n\
                                    # comment           ignored\n\n\
                                    Key names: a\u{2013}z, 0\u{2013}9, f1\u{2013}f24, enter, esc, tab, space, backspace, delete, insert, home, end,\n\
                                    pageup, pagedown, up, down, left, right, menu, printscreen, volumeup, volumedown, mute, playpause.\n\
                                    Modifiers: ctrl, shift, alt, super.\n\n\
                                    From a script or desktop shortcut: kludgekit macro play 1").monospace().small());
        });
    }

    /// Turn key events into macro steps while recording.
    fn record(&mut self, events: &[egui::Event]) {
        let Some(rec) = &mut self.recording else { return };
        let mut lines: Vec<String> = Vec::new();
        let gap = |rec: &mut Recording, lines: &mut Vec<String>| {
            let ms = rec.last.elapsed().as_millis() as u32;
            if rec.pauses && ms >= 300 {
                lines.push(format!("wait {}", (ms.min(10_000) / 50) * 50));
            }
            rec.last = std::time::Instant::now();
        };
        for e in events {
            match e {
                egui::Event::Text(t) => {
                    let t: String = t.chars().filter(|c| macros::char_key(*c).is_some()).collect();
                    if !t.is_empty() {
                        gap(rec, &mut lines);
                        lines.push(format!("text {}", t));
                    }
                }
                egui::Event::Copy => { gap(rec, &mut lines); lines.push("keys ctrl+c".into()); }
                egui::Event::Cut => { gap(rec, &mut lines); lines.push("keys ctrl+x".into()); }
                egui::Event::Paste(_) => { gap(rec, &mut lines); lines.push("keys ctrl+v".into()); }
                egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } => {
                    let Some(name) = macros::script_key_name(key.name()) else { continue };
                    let with_mods = modifiers.ctrl || modifiers.alt || modifiers.mac_cmd;
                    let makes_text = name.len() == 1 || name == "space";
                    if makes_text && !with_mods {
                        continue; // arrives as a Text event
                    }
                    let mut combo = String::new();
                    for (on, m) in [(modifiers.ctrl, "ctrl"), (modifiers.shift, "shift"), (modifiers.alt, "alt"), (modifiers.mac_cmd, "super")] {
                        if on {
                            combo.push_str(m);
                            combo.push('+');
                        }
                    }
                    combo.push_str(&name);
                    gap(rec, &mut lines);
                    lines.push(format!("keys {}", combo));
                }
                _ => {}
            }
        }
        if lines.is_empty() {
            return;
        }
        let slot = rec.slot;
        let sel = self.sel;
        let (name, mut script) = self.store.profiles[sel].macro_slot(slot)
            .map(|m| (m.name.clone(), m.script.clone())).unwrap_or_default();
        for l in lines {
            // Merge runs of typed characters into one text step.
            let last = script.lines().last().unwrap_or("").to_string();
            if let (Some(prev), Some(add)) = (last.strip_prefix("text "), l.strip_prefix("text ")) {
                let cut = script.len() - last.len();
                script.truncate(cut);
                script.push_str(&format!("text {}{}", prev, add));
            } else {
                if !script.is_empty() && !script.ends_with('\n') {
                    script.push('\n');
                }
                script.push_str(&l);
            }
        }
        self.store.profiles[sel].set_macro(slot, &name, &script);
        self.save();
    }

    fn settings_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Start with the computer").strong());
        ui.add_space(4.0);
        let mut start = self.store.settings.start_at_login;
        if ui.checkbox(&mut start, "Run the KludgeKit helper when I log in")
            .on_hover_text("Applies your profile when you log in and whenever the keyboard is plugged in. \
                            Macros, game profiles, idle dimming and the tray icon need it.")
            .changed()
        {
            self.store.settings.start_at_login = start;
            self.save();
            service::sync_with_settings(&self.store);
        }
        ui.label(RichText::new("Applies your profile at login and when the keyboard is plugged in; needed for macros, game profiles, dimming and the tray icon.")
            .small().color(Color32::GRAY));
        ui.add_space(16.0);
        ui.label(RichText::new("Dim when I stop typing").strong());
        ui.add_space(4.0);
        let mut idle = self.store.settings.idle.clone();
        let mut changed = ui.checkbox(&mut idle.enabled, "Dim the lights after a break").changed();
        ui.add_enabled_ui(idle.enabled, |ui| {
            egui::Grid::new("idle").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                ui.label("After");
                egui::ComboBox::new("idle-minutes", "").selected_text(format!("{} minutes", idle.minutes))
                    .show_ui(ui, |ui| {
                        for m in [2u32, 3, 5, 10, 15, 30] {
                            changed |= ui.selectable_value(&mut idle.minutes, m, format!("{} minutes", m)).changed();
                        }
                    });
                ui.end_row();
                ui.label("Dimmed brightness");
                changed |= ui.add(egui::Slider::new(&mut idle.brightness, 0..=15)).drag_stopped();
                ui.end_row();
            });
        });
        if changed {
            self.store.settings.idle = idle;
            self.save();
            service::sync_with_settings(&self.store);
        }

        ui.add_space(16.0);
        ui.label(RichText::new("Tray icon").strong());
        ui.add_space(4.0);
        let mut tray = self.store.settings.tray;
        if ui.checkbox(&mut tray, "Show an icon in the system tray while the helper runs")
            .on_hover_text("Click it to open this window; right-click to switch profiles. On GNOME this needs the AppIndicator extension.")
            .changed()
        {
            self.store.settings.tray = tray;
            self.save();
            service::sync_with_settings(&self.store);
        }
        ui.label(RichText::new("You can close this window: the helper keeps running macros, game switching and dimming in the background. \
                                Open the window again from the tray icon or your app menu.").small().color(Color32::GRAY));

        ui.add_space(16.0);
        ui.label(RichText::new("Game data").strong());
        ui.add_space(4.0);
        if ui.checkbox(&mut self.store.settings.game_data, "Show game data on the keys")
            .on_hover_text("While a supported game runs, its lighting comes on by itself over whichever profile is on, and \
                goes when the game closes. Reactive keys stay on top.")
            .changed()
        {
            self.save();
        }
        // reading games' memory (Ship of Harkinian, Resident Evil 4)
        if kludgekit::perm::game_read_allowed() {
            ui.label(RichText::new("\u{2713} KludgeKit can read games however you start them (Steam, a shortcut, a terminal).")
                .small().color(Color32::from_rgb(74, 222, 128)));
        } else {
            ui.label(RichText::new("Ship of Harkinian and Resident Evil 4 are read from the running game, which Linux only allows \
                for games KludgeKit started itself. Allow it once so they're found however you start them:").small().color(WARN));
            ui.horizontal(|ui| {
                if ui.button("Allow KludgeKit to read games").on_hover_text(
                    "Gives only this KludgeKit program the permission (setcap cap_sys_ptrace). Asks for your password. \
                     Needed again after you replace KludgeKit with a new build.").clicked()
                {
                    let (ok, msg) = kludgekit::perm::grant_game_read();
                    if ok {
                        service::restart_helper();
                    }
                    self.say(msg, !ok);
                }
                if ui.button("Allow for all programs").on_hover_text(
                    "Turns the restriction off for every program, also after reboots (kernel.yama.ptrace_scope = 0). \
                     Survives KludgeKit updates, but any program could then read others' memory.").clicked()
                {
                    let (ok, msg) = kludgekit::perm::allow_all_ptrace();
                    if ok {
                        service::restart_helper();
                    }
                    self.say(msg, !ok);
                }
            });
        }
        ui.add_space(4.0);
        let last = |file: &str, none: &str| {
            let full = std::fs::read_to_string(kstore::config_dir().join(file)).ok()
                .and_then(|t| t.lines().last().map(String::from)).unwrap_or_else(|| none.to_string());
            let warn = ["isn't allowed", "won't let", "couldn't", "Couldn't"].iter().any(|w| full.contains(w));
            let short = if full.chars().count() > 70 { format!("{}\u{2026}", full.chars().take(68).collect::<String>()) } else { full.clone() };
            (short, full, warn)
        };
        let status_line = |ui: &mut egui::Ui, (short, full, warn): (String, String, bool)| {
            ui.label(RichText::new(format!("Last: {}", short)).small().color(if warn { WARN } else { Color32::GRAY })).on_hover_text(full);
        };
        let help = |ui: &mut egui::Ui, text: &str| {
            ui.label(RichText::new(text).small().color(Color32::GRAY));
        };

        egui::CollapsingHeader::new("Slay the Spire").id_salt("game-spire").show(ui, |ui| {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1)); // the live readout
            help(ui, "In a fight the board takes your character's colour (Ironclad crimson, Silent emerald, Defect \
                sapphire, Watcher violet); outside fights a warm campfire gold. The Watcher's stances have their own effects: Calm a slow blue tide, Wrath flickering \
                fire, Divinity golden rays turning around the middle, each with a burst of its colour as you enter it. Your hand on 1\u{2013}0 by card type (red attack, cyan skill, gold power, purple status and \
                curse; dim when unplayable), E pulsing when you're out of moves, Q W R your usable potions. A shield wave \
                rises when you gain block, the edges bleed red when you're hit and pulse under a quarter HP, an emerald wash \
                rises when you heal, a golden fanfare when you win a fight, the board fades red when you die.");
            let (text, good) = match kludgekit::spire::read_status() {
                Some((j, age)) if age < 600 && j.get("in_game").and_then(|v| v.boolean()).unwrap_or(false) => {
                    let n = |k: &str| j.get(k).and_then(|v| v.int()).unwrap_or(0);
                    let s = |k: &str| j.get(k).and_then(|v| v.str()).unwrap_or("").to_string();
                    let fight = if j.get("in_combat").and_then(|v| v.boolean()).unwrap_or(false) {
                        format!(" \u{00b7} block {} \u{00b7} energy {} \u{00b7} {}", n("block"), n("energy"), s("stance"))
                    } else {
                        String::new()
                    };
                    (format!("\u{25cf} {} \u{00b7} {}/{} HP{}", s("character"), n("hp"), n("max_hp"), fight), true)
                }
                _ => (String::new(), false),
            };
            if good {
                ui.label(RichText::new(text).small().color(Color32::from_rgb(74, 222, 128)));
            }
            ui.horizontal(|ui| {
                if ui.button("Set up").on_hover_text("Makes CommunicationMod start KludgeKit with the game").clicked() {
                    match kludgekit::spire::setup() {
                        Ok(paths) => self.say(format!("CommunicationMod will start KludgeKit with Slay the Spire ({}).", paths.join(", ")), false),
                        Err(e) => self.say(format!("Couldn't set up Slay the Spire: {}", e), true),
                    }
                }
                status_line(ui, last("spire.log", "Not started yet"));
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Test:").small());
                let play = |scene: &str, secs: f32| {
                    kludgekit::profiles::play_test("Slay the Spire test", kludgekit::profiles::sts::preview, scene.to_string(), secs);
                };
                if ui.small_button("Switch character").clicked() {
                    self.sts_test_char = (self.sts_test_char + 1) % 4;
                    play(["ironclad", "silent", "defect", "watcher"][self.sts_test_char], 3.0);
                }
                if ui.small_button("Watcher stances").clicked() {
                    self.sts_test_stance = (self.sts_test_stance + 1) % 3;
                    play(["calm", "wrath", "divinity"][self.sts_test_stance], 3.0);
                }
                for (label, scene, secs) in [("Gain block", "block", 1.5), ("Take damage", "damage", 1.5),
                                             ("No moves left", "no-moves", 3.0), ("Victory", "victory", 2.5)] {
                    if ui.small_button(label).clicked() {
                        play(scene, secs);
                    }
                }
            });
            egui::CollapsingHeader::new(RichText::new("Setup and the data KludgeKit reads").small()).id_salt("spire-guide").show(ui, |ui| {
                help(ui, "1. Subscribe to ModTheSpire, BaseMod and CommunicationMod on the Steam Workshop. 2. Press Set up above \
                    (it points CommunicationMod's config at KludgeKit). 3. Start Slay the Spire with mods and tick BaseMod and \
                    CommunicationMod. CommunicationMod then starts KludgeKit and sends it one JSON state per line whenever the \
                    game waits for you; the lighting ends when the game closes. KludgeKit only ever asks it for \"state\".");
                ui.label(RichText::new(kludgekit::spire::EXAMPLE_STATE).monospace().small());
                help(ui, "CommunicationMod doesn't send the Watcher's stance, so KludgeKit follows it from the cards you play \
                    (Eruption, Tantrum, Crescendo and Indignation into Wrath; Vigilance, Tranquility, Meditate and Inner Peace \
                    into Calm; the Empty cards out; Blasphemy or ten Mantra into Divinity until your next turn). A \"stance\" \
                    on the player is used instead when one is sent.");
            });
        });

        egui::CollapsingHeader::new("Slay the Spire 2").id_salt("game-sts2").show(ui, |ui| {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1)); // the live readout
            help(ui, "In a fight the board moves slowly in your character's colours: Ironclad forged crimson-charcoal, \
                Silent deep forest emerald, Defect electric sapphire-cyan, Regent royal blue with twinkling gold stars, \
                Necrobinder bone-violet drifting into teal; at a campfire or in a shop, warm amber-gold. Your hand on \
                1\u{2013}0 by card type (dim when unplayable), E pulsing when you're out of moves, Q W R your usable \
                potions. The Regent's Stars light Y U I O gold, the Defect's orbs light Y U I O P in their colours, and Tab \
                breathes teal while Osty is alive. Shield wave, hit bleed and low-HP pulse, heal wash, a golden fanfare \
                along the home row when you win a fight, gold sparks when the Regent forges, a teal ring when Osty is \
                summoned, and the crimson fade when you die.");
            match kludgekit::sts2::read_status() {
                Some((j, age)) if age < 3 && j.get("in_game").and_then(|v| v.boolean()).unwrap_or(false) => {
                    let n = |k: &str| j.get(k).and_then(|v| v.int()).unwrap_or(0);
                    let s = |k: &str| j.get(k).and_then(|v| v.str()).unwrap_or("").to_string();
                    let mut text = format!("\u{25cf} {} \u{00b7} {}/{} HP", s("character"), n("hp"), n("max_hp"));
                    if j.get("in_combat").and_then(|v| v.boolean()).unwrap_or(false) {
                        text += &format!(" \u{00b7} block {} \u{00b7} energy {}/{}", n("block"), n("energy"), n("max_energy"));
                    }
                    if j.get("stars").is_some() {
                        text += &format!(" \u{00b7} {} stars", n("stars"));
                    }
                    if j.get("osty").is_some() {
                        text += &format!(" \u{00b7} Osty {}", s("osty"));
                    }
                    if j.get("orbs").is_some() {
                        text += &format!(" \u{00b7} orbs {}", s("orbs"));
                    }
                    text += &format!("  (from the {})", s("source"));
                    ui.label(RichText::new(text).small().color(Color32::from_rgb(74, 222, 128)));
                }
                Some((_, age)) if age < 3 => {
                    ui.label(RichText::new("\u{25cf} Connected \u{2014} on the main menu").small().color(Color32::from_rgb(74, 222, 128)));
                }
                _ => {
                    ui.label(RichText::new("Not seen yet").small().color(Color32::GRAY));
                }
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Test:").small());
                for scene in kludgekit::profiles::sts2::SCENES {
                    let secs = match scene { "block" | "damage" | "heal" | "forge" | "summon" => 1.5, "victory" => 2.5, _ => 3.0 };
                    let label: String = match scene {
                        "no-moves" => "No moves".into(),
                        "low-hp" => "Low HP".into(),
                        other => {
                            let mut c = other.chars();
                            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
                        }
                    };
                    if ui.small_button(label).clicked() {
                        kludgekit::profiles::play_test("Slay the Spire 2 test", kludgekit::profiles::sts2::preview, scene.to_string(), secs);
                    }
                }
            });
            egui::CollapsingHeader::new(RichText::new("Setup and the data KludgeKit reads").small()).id_salt("sts2-guide").show(ui, |ui| {
                help(ui, "Nothing to set up in KludgeKit: the helper looks for the game every few seconds and uses the first of \
                    these that answers. 1. A companion mod writing /dev/shm/sts2_gsi.json (format below), used while the \
                    file keeps changing. 2. The STS2MCP mod (github.com/Gennadiyev/STS2MCP) on 127.0.0.1:15526: install it \
                    and enable it in the game's mod settings. KludgeKit only reads it and never sends an action; \
                    single-player runs only. 3. With neither, while the game runs: the run's current_run.save, which only \
                    gives the character and HP between rooms. The board goes back to your profile five seconds after the \
                    game stops answering.");
                ui.label(RichText::new(kludgekit::sts2::FLAT_EXAMPLE).monospace().small());
            });
        });

        egui::CollapsingHeader::new("Ship of Harkinian").id_salt("game-soh").show(ui, |ui| {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1)); // the live readout
            help(ui, "Read from the game's save data while it runs. The board takes your tunic's colour (Kokiri green, \
                Goron red, Zora blue), warmer by day and twilight blue at night on the overworld, violet in dungeons and \
                darker in boss rooms. WASD white; J K L your C-left, C-down, C-right items in their colours (dim without \
                ammo or magic); at two hearts or less the outer keys beat crimson. A golden fanfare rises on a new item, \
                the edges bleed red when you're hit, a fairy wash rises when you heal, the board fades red when Link falls.");
            let (text, good) = match kludgekit::soh::read_status() {
                Some((j, age)) if age < 3 => {
                    let n = |k: &str| j.get(k).and_then(|v| match v { kludgekit::json::Json::Num(n) => Some(*n), _ => None }).unwrap_or(0.0);
                    let s = |k: &str| j.get(k).and_then(|v| v.str()).unwrap_or("").to_string();
                    (format!("\u{25cf} Reading the game \u{2014} {} of {} hearts \u{00b7} {} tunic \u{00b7} {}",
                             n("hearts"), n("max_hearts"), s("tunic"), s("scene")), true)
                }
                _ => (last("soh.log", "Not seen yet").1, false),
            };
            ui.label(RichText::new(text).small().color(if good { Color32::from_rgb(74, 222, 128) } else { Color32::GRAY }));
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Test:").small());
                let test = |ui: &mut egui::Ui, label: &str, scene: &str, secs: f32| {
                    if ui.small_button(label).clicked() {
                        kludgekit::profiles::play_test("Ship of Harkinian test", kludgekit::profiles::soh::preview, scene.to_string(), secs);
                    }
                };
                if ui.small_button("Toggle tunic").clicked() {
                    self.soh_test_tunic = (self.soh_test_tunic + 1) % 3;
                    let scene = ["kokiri-day", "goron-day", "zora-day"][self.soh_test_tunic];
                    kludgekit::profiles::play_test("Ship of Harkinian test", kludgekit::profiles::soh::preview, scene.to_string(), 3.0);
                }
                test(ui, "Low hearts", "low-hearts", 4.0);
                test(ui, "Item get", "item-get", 2.5);
                test(ui, "Damage", "damage", 1.5);
                test(ui, "Heal", "heal", 2.0);
                test(ui, "Death", "death", 5.0);
            });
            if !kludgekit::perm::game_read_allowed() {
                help(ui, "Without the permission above, start the game from here:");
                ui.horizontal(|ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut self.store.settings.soh_path).desired_width(260.0)
                        .hint_text("/path/to/soh.appimage"));
                    if r.lost_focus() {
                        self.save();
                    }
                    let path = self.store.settings.soh_path.trim().to_string();
                    if ui.add_enabled(!path.is_empty(), egui::Button::new("Launch")).clicked() {
                        self.save();
                        match service::launch_soh(&path) {
                            Ok(()) => self.say("Starting Ship of Harkinian\u{2026} its hearts, magic and rupees show once a save is loaded.", false),
                            Err(e) => self.say(format!("Couldn't start Ship of Harkinian: {}", e), true),
                        }
                    }
                    if ui.add_enabled(!path.is_empty(), egui::Button::new("Add to app menu"))
                        .on_hover_text("Adds \u{201c}Ship of Harkinian (KludgeKit)\u{201d} to your app launcher").clicked()
                    {
                        self.save();
                        match kludgekit::soh::write_shortcut(&path) {
                            Ok(p) => self.say(format!("Added \u{201c}Ship of Harkinian (KludgeKit)\u{201d} to your app menu ({}).", p), false),
                            Err(e) => self.say(format!("Couldn't add the shortcut: {}", e), true),
                        }
                    }
                });
            }
        });

        egui::CollapsingHeader::new("Counter-Strike 2 (official game state)").id_salt("game-cs2").show(ui, |ui| {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1)); // the live status
            help(ui, "CS2 sends its state to KludgeKit on this computer (Valve's game state integration, safe online). \
                The board takes your team colour (steel blue CT, amber T, breathing in freeze time); WASD white, R pulsing \
                red under a quarter magazine, E cyan with a defuse kit, 4 your grenade; the C4 timer pulses from the middle \
                (cyan with a kit while you can still defuse, solid red when it's too late), white when flashed, fire on the \
                bottom row, a ripple on a kill, a crosshair on a headshot, a team-colour wave when your team wins the round.");
            ui.horizontal(|ui| {
                if ui.checkbox(&mut self.store.settings.gsi_cs2, "CS2 lighting").changed() && self.save() {
                    service::restart_helper();
                }
                ui.label("Port");
                let mut port = self.store.settings.gsi_port;
                let r = ui.add(egui::DragValue::new(&mut port).range(1024..=65535))
                    .on_hover_text("Where KludgeKit listens on 127.0.0.1. After changing it, write the config again.");
                if port != self.store.settings.gsi_port {
                    self.store.settings.gsi_port = port;
                }
                if r.lost_focus() || r.drag_stopped() {
                    if self.save() {
                        service::restart_helper();
                    }
                }
            });
            // live status, from the helper
            let port = self.store.settings.gsi_port;
            let (text, good) = match kludgekit::gsi::read_status() {
                Some((j, age)) if age < 15 && j.get("game").and_then(|g| g.str()) == Some("Counter-Strike 2") => {
                    let team = j.get("team").and_then(|v| v.str()).unwrap_or("");
                    let hp = j.get("health").and_then(|v| v.int()).unwrap_or(0);
                    let map = j.get("map").and_then(|v| v.str()).unwrap_or("");
                    let own = j.get("own").and_then(|v| v.boolean()).unwrap_or(false);
                    let who = if team.is_empty() { "in the menu".to_string() }
                              else if own { format!("{} \u{00b7} {} HP", team, hp) }
                              else { format!("{} \u{00b7} spectating", team) };
                    (format!("\u{25cf} Connected \u{2014} {} {}", map, who), true)
                }
                Some((_, age)) => (format!("Listening on 127.0.0.1:{}; last data {} ago", port,
                    if age < 120 { format!("{} s", age) } else { format!("{} min", age / 60) }), false),
                None => (format!("Listening on 127.0.0.1:{}; nothing received yet", port), false),
            };
            ui.label(RichText::new(text).small().color(if good { Color32::from_rgb(74, 222, 128) } else { Color32::GRAY }));
            ui.horizontal(|ui| {
                if ui.button("Write config to CS2").on_hover_text(
                    "Writes gamestate_integration_kludgekit.cfg into CS2's game/csgo/cfg folder; restart CS2 after").clicked()
                {
                    match kludgekit::gsi::setup_cs2() {
                        Ok(p) => self.say(format!("Wrote {}. Restart CS2 to pick it up.", p.display()), false),
                        Err(e) => self.say(e, true),
                    }
                }
                if ui.button("Copy config text").on_hover_text("To paste into the file yourself").clicked() {
                    ui.ctx().copy_text(kludgekit::gsi::cs2_config_text());
                    self.say("Copied. Save it as gamestate_integration_kludgekit.cfg in CS2's game/csgo/cfg folder.", false);
                }
            });
        });

        egui::CollapsingHeader::new("Dota 2 (official game state)").id_salt("game-dota").show(ui, |ui| {
            help(ui, "Health on 1\u{2013}0, mana on the Z row, abilities on Q W E D F R (teal ready, red on cooldown). Press \
                Set up once, add -gamestateintegration to Dota 2's Steam launch options, then restart the game.");
            ui.horizontal(|ui| {
                if ui.button("Set up").on_hover_text("Writes gamestate_integration_kludgekit.cfg into the game's cfg folder").clicked() {
                    let done: Vec<String> = kludgekit::gsi::setup().into_iter().map(|(g, r)| match r {
                        Ok(_) => format!("{}: ready", g.name()),
                        Err(e) => format!("{}: {}", g.name(), e),
                    }).collect();
                    let any = done.iter().any(|d| d.ends_with("ready"));
                    self.say(format!("{}. Restart the game to pick it up.", done.join("; ")), !any);
                }
                status_line(ui, last("gsi.log", "Nothing received yet"));
            });
        });

        egui::CollapsingHeader::new("NVForever (Fallout: New Vegas)").id_salt("game-nvforever").show(ui, |ui| {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1)); // the live readout
            help(ui, "The board in your HUD colour (Pip-Boy amber or phosphor green) at about a quarter; brighter with a \
                rolling scanline while the Pip-Boy is open; when sneaking, dim olive when [HIDDEN], pulsing yellow on \
                [CAUTION], crimson on [DANGER]. WASD white, Tab Pip-Boy glow, your assigned hotkeys on 1\u{2013}8, V pulsing \
                when you have half your AP, V and the middle keys flooding green in V.A.T.S., R strobing when your gun is \
                empty or reloading. Crimson edges when hit and a heartbeat under a quarter HP, lime speckles in the upper \
                right above 400 rads, a healing wash from the space bar, a Vault-Tec gold-and-blue sweep on a level up, a \
                white flash on a critical or a kill, and a slow crimson fade when you die.");
            match kludgekit::nvforever::read_status() {
                Some((j, age)) if age < 3 => {
                    let n = |k: &str| j.get(k).and_then(|v| v.int()).unwrap_or(0);
                    let s = |k: &str| j.get(k).and_then(|v| v.str()).unwrap_or("").to_string();
                    let b = |k: &str| j.get(k).and_then(|v| v.boolean()).unwrap_or(false);
                    let bar = |v: &str, m: &str| if j.get(m).is_some() { format!("{}/{}", n(v), n(m)) } else { "full".to_string() };
                    let mut text = format!("\u{25cf} HP {} \u{00b7} AP {} \u{00b7} {} rads \u{00b7} HUD {}",
                                           bar("hp", "max_hp"), bar("ap", "max_ap"), n("rads"), s("hud"));
                    if b("in_vats") {
                        text += " \u{00b7} V.A.T.S.";
                    }
                    if b("pipboy_open") {
                        text += " \u{00b7} Pip-Boy open";
                    }
                    if j.get("stealth").is_some() {
                        text += &format!(" \u{00b7} {}", s("stealth"));
                    }
                    if j.get("clip").is_some() {
                        text += &format!(" \u{00b7} clip {}", s("clip"));
                    }
                    if j.get("level").is_some() {
                        text += &format!(" \u{00b7} level {}", n("level"));
                    }
                    if b("dead") {
                        text += " \u{00b7} dead";
                    }
                    text += &format!("  (from the {})", s("source"));
                    ui.label(RichText::new(text).small().color(Color32::from_rgb(74, 222, 128)));
                }
                _ => status_line(ui, last("nvforever.log", "Not seen yet")),
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Test:").small());
                for scene in kludgekit::profiles::nvforever::SCENES {
                    let (label, secs) = match scene {
                        "amber" => ("Amber HUD", 3.0),
                        "green" => ("Green HUD", 3.0),
                        "pipboy" => ("Pip-Boy", 3.0),
                        "vats" => ("V.A.T.S.", 3.0),
                        "danger-stealth" => ("Danger stealth", 3.0),
                        "low-ammo" => ("Low ammo", 3.0),
                        "rads" => ("Rads", 4.0),
                        "damage" => ("Damage", 1.5),
                        "low-hp" => ("Low HP", 3.0),
                        "heal" => ("Heal", 2.0),
                        "level-up" => ("Level up", 3.0),
                        "crit" => ("Critical / kill", 1.5),
                        _ => ("Death", 4.0),
                    };
                    if ui.small_button(label).clicked() {
                        kludgekit::profiles::play_test("NVForever test", kludgekit::profiles::nvforever::preview, scene.to_string(), secs);
                    }
                }
            });
            egui::CollapsingHeader::new(RichText::new("Setup and the data KludgeKit reads").small()).id_salt("nvf-guide").show(ui, |ui| {
                help(ui, "With no setup, KludgeKit follows NVForever's own log while the engine runs: HP, AP, rads, \
                    V.A.T.S., the Pip-Boy and the HUD colour. Stealth, the weapon's magazine, hotkeys, level and kills need \
                    NVForever or a code mod to send state packets. Send each one as JSON to any of these and it wins over \
                    the log; when they stop for two seconds the board goes back to the log or your profile:");
                ui.label(RichText::new(format!("UDP datagrams to 127.0.0.1:{}\nUnix datagrams to {}\nthe file {} (rewritten as it changes)",
                    kludgekit::gsi::nvforever::UDP_PORT, kludgekit::nvforever::socket_path().display(),
                    kludgekit::gsi::nvforever::SHM_PATH)).monospace().small());
                help(ui, "Every field is optional except current_hp. hud_color is Amber, Green, Blue, White, \"#rrggbb\" or \
                    [r, g, b]; hidden_status is Hidden, Caution or Danger; rads run 0\u{2013}1000; hotkeys are 1\u{2013}8 in order. A \
                    rise in level, kills or crits (or \"crit\": true / \"kill\": true) plays its effect.");
                ui.label(RichText::new(kludgekit::gsi::nvforever::EXAMPLE).monospace().small());
            });
        });

        egui::CollapsingHeader::new("Deus Ex (2000)").id_salt("game-deusex").show(ui, |ui| {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1)); // the live readout
            help(ui, "Through KludgeKitGSI, a small UnrealScript package you compile once: it sends JC's state to KludgeKit \
                (nothing is read from the game's memory). UNATCO steel-blue at about a quarter; shimmering indigo while \
                cloaked, a pulsing amber when enemies search, crimson when they're hostile, terminal cyan-green in a \
                conversation or the data vault. Your belt on 1\u{2013}0 (white-blue weapons, amber tools, emerald medkits, \
                orange-red grenades), Q E Z X pulsing cyan while augmentations run (amber under 15 energy), R strobing \
                crimson on an empty clip or a reload. A crimson bleed when hit, a heartbeat on the edges while your head or \
                torso is under a quarter, the bottom row red for crippled legs, a toxic drift when poisoned or gassed, an \
                emerald heal wash, a cyan surge when you recharge, a gold-cyan sweep on a skill upgrade and a crimson fade \
                on death. Without the package, a running game (DeusEx.exe or Port Ex Machina) still shows the UNATCO base.");
            match kludgekit::deus_ex::read_status() {
                Some((j, age)) if age < 3 && j.get("head").is_some() => {
                    let n = |k: &str| j.get(k).and_then(|v| v.int()).unwrap_or(0);
                    let s = |k: &str| j.get(k).and_then(|v| v.str()).unwrap_or("").to_string();
                    let b = |k: &str| j.get(k).and_then(|v| v.boolean()).unwrap_or(false);
                    let mut text = format!("\u{25cf} Head {} \u{00b7} Torso {} \u{00b7} Legs {} \u{00b7} Bio {}/{} \u{00b7} {}",
                                           n("head"), n("torso"), n("legs"), n("bio"), n("max_bio"), s("alert"));
                    if b("cloaked") {
                        text += " \u{00b7} cloaked";
                    }
                    if b("menu") {
                        text += " \u{00b7} conversation / data vault";
                    }
                    if b("poisoned") {
                        text += " \u{00b7} poisoned";
                    }
                    if n("augs") > 0 {
                        text += &format!(" \u{00b7} {} aug{} on", n("augs"), if n("augs") == 1 { "" } else { "s" });
                    }
                    if j.get("ammo").is_some() {
                        text += &format!(" \u{00b7} clip {}", n("ammo"));
                    }
                    if b("dead") {
                        text += " \u{00b7} dead";
                    }
                    text += &format!("  (from the {})", s("source"));
                    ui.label(RichText::new(text).small().color(Color32::from_rgb(74, 222, 128)));
                    if let Some(kludgekit::json::Json::Arr(belt)) = j.get("belt") {
                        let short = |v: &kludgekit::json::Json| match v.str().unwrap_or("") {
                            "Weapon" => "W", "Tool" => "T", "Medkit" => "M", "Grenade" => "G", _ => "\u{00b7}",
                        };
                        let row: Vec<String> = belt.iter().enumerate()
                            .map(|(i, v)| format!("{}:{}", (i + 1) % 10, short(v))).collect();
                        ui.label(RichText::new(format!("Toolbelt  {}", row.join("  "))).monospace().small());
                    }
                }
                Some((_, age)) if age < 3 => {
                    ui.label(RichText::new("\u{25cf} The game is running (from its log; compile and turn on KludgeKitGSI for the rest)")
                        .small().color(Color32::from_rgb(74, 222, 128)));
                }
                _ => status_line(ui, last("deusex.log", "Not seen yet")),
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Test:").small());
                for scene in kludgekit::profiles::deus_ex::SCENES {
                    let (label, secs) = match scene {
                        "unatco" => ("UNATCO", 3.0),
                        "cloaked" => ("Cloaked", 3.0),
                        "searching" => ("Searching", 3.0),
                        "hostile" => ("Hostile", 3.0),
                        "datavault" => ("Data vault", 3.0),
                        "low-energy" => ("Low energy", 3.0),
                        "empty-clip" => ("Empty clip", 3.0),
                        "poisoned" => ("Poisoned", 4.0),
                        "damaged" => ("Damage", 1.5),
                        "low-hp" => ("Low HP", 3.0),
                        "bio-recharge" => ("Bio recharge", 2.0),
                        "skill-upgrade" => ("Skill upgrade", 2.5),
                        _ => ("Death", 4.0),
                    };
                    if ui.small_button(label).clicked() {
                        kludgekit::profiles::play_test("Deus Ex test", kludgekit::profiles::deus_ex::preview, scene.to_string(), secs);
                    }
                }
            });
            if let Some(rx) = &self.deus_ex_pick {
                if let Ok(answer) = rx.try_recv() {
                    self.deus_ex_pick = None;
                    match answer {
                        Some(dir) => {
                            self.store.settings.deus_ex_dir = dir;
                            self.save();
                        }
                        None => self.say("No folder chooser found (kdialog or zenity); type the game's folder instead.", true),
                    }
                }
            }
            let found = kludgekit::deus_ex::game_dir(&self.store.settings.deus_ex_dir);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Game folder:").small());
                let hint = kludgekit::deus_ex::game_dir("").map(|p| p.display().to_string())
                    .unwrap_or_else(|| "\u{2026}/steamapps/common/Deus Ex".into());
                let r = ui.add(egui::TextEdit::singleline(&mut self.store.settings.deus_ex_dir).desired_width(300.0).hint_text(hint));
                if r.lost_focus() {
                    self.save();
                }
                if ui.add_enabled(self.deus_ex_pick.is_none(), egui::Button::new("Choose\u{2026}")).clicked() {
                    self.deus_ex_pick = Some(choose_folder(ui.ctx(), "Deus Ex's folder"));
                }
            });
            ui.horizontal(|ui| {
                if ui.add_enabled(found.is_some(), egui::Button::new("Copy UnrealScript sources"))
                    .on_hover_text("Writes KludgeKitGSI.uc and KludgeKitLink.uc into the game's KludgeKitGSI/Classes folder, ready for ucc make").clicked()
                {
                    match kludgekit::deus_ex::install_sources(found.as_ref().unwrap()) {
                        Ok(p) => self.say(format!("Copied the sources to {}. Add EditPackages=KludgeKitGSI to DeusEx.ini and run ucc make (see the setup notes).", p.display()), false),
                        Err(e) => self.say(format!("Couldn't copy the sources: {}", e), true),
                    }
                }
                if let Some(g) = &found {
                    let step = match kludgekit::deus_ex::setup(g) {
                        kludgekit::deus_ex::Setup::NoSources => "not set up",
                        kludgekit::deus_ex::Setup::NotCompiled => "sources copied, not compiled yet",
                        kludgekit::deus_ex::Setup::NotTurnedOn => "compiled; DefaultGame in DeusEx.ini not set yet",
                        kludgekit::deus_ex::Setup::Ready => "compiled and turned on",
                    };
                    ui.label(RichText::new(format!("KludgeKitGSI: {}", step)).small());
                }
            });
            egui::CollapsingHeader::new(RichText::new("Setup and the data KludgeKit reads").small()).id_salt("deusex-guide").show(ui, |ui| {
                help(ui, "Works with the original DeusEx.exe and with Port Ex Machina (DXEngine), the native Linux port. \
                    1. Install the Deus Ex SDK (or the Community Update's editing pack); its ucc.exe compiles the package \
                    for either. 2. Copy the sources with the button above. 3. In System/DeusEx.ini under \
                    [Editor.EditorEngine] add EditPackages=KludgeKitGSI, then run ucc make in the System folder (through \
                    Wine or Proton). 4. Under [Engine.Engine] change DefaultGame to the line below (it was \
                    DeusEx.DeusExGameInfo; put that back to turn it off, and keep KludgeKitGSI.u while you have saves made \
                    with it). The package hasn't been tested in the game yet; tell me what the log says if it fails.");
                ui.label(RichText::new("DefaultGame=KludgeKitGSI.KKGame").monospace().small());
                help(ui, "It sends JSON to the address below, or writes it to the game's log (DeusEx.log, or Port Ex \
                    Machina's ~/.config/DXEngine/DXE-Log-LastRun.txt) as KKGSI: lines when it can't open \
                    a socket. Anything else may also send packets or write the file; when they stop for two seconds the \
                    board goes back to your profile.");
                ui.label(RichText::new(format!("UDP datagrams to 127.0.0.1:{}\nthe file {} (rewritten as it changes)",
                    kludgekit::gsi::deus_ex::UDP_PORT, kludgekit::gsi::deus_ex::SHM_PATH)).monospace().small());
                ui.label(RichText::new(kludgekit::gsi::deus_ex::EXAMPLE).monospace().small());
            });
        });

        egui::CollapsingHeader::new("Resident Evil 4 (2023 remake)").id_salt("game-re4r").show(ui, |ui| {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1)); // the live readout
            help(ui, "Through a small REFramework script KludgeKit installs into the game: it writes Leon's state to a file \
                and KludgeKit reads it (nothing is read from the game's memory). The board in the zone's mood (village \
                slate-blue, castle crimson-amber, island steel; violet and flame at the merchant or typewriter), WASD \
                white, your quick-select slots on 1\u{2013}8, Space your knife (emerald-cyan as sharp as it is, red when \
                broken), R strobing crimson on an empty magazine. A green, amber or pulsing crimson border for Fine, \
                Caution and Danger; a crimson flash when hit, a herb-green wash when you heal, sparks on a parry, a \
                crimson fade when Leon dies.");
            match kludgekit::re4r::read_status() {
                Some((j, age)) if age < 4 && j.get("in_game").and_then(|v| v.boolean()).unwrap_or(false) => {
                    let n = |k: &str| j.get(k).and_then(|v| v.int()).unwrap_or(0);
                    let s = |k: &str| j.get(k).and_then(|v| v.str()).unwrap_or("").to_string();
                    let who = s("who");
                    let mut text = format!("\u{25cf} {} HP {}/{} ({})", if who.is_empty() { "Leon".into() } else { who }, n("hp"), n("max_hp"), s("health"));
                    if j.get("ammo").is_some() {
                        text += &format!(" \u{00b7} ammo {}", s("ammo"));
                    }
                    if j.get("knife").is_some() {
                        text += &format!(" \u{00b7} knife {}%", n("knife"));
                    }
                    text += &format!(" \u{00b7} {}", s("zone"));
                    if j.get("chapter").is_some() {
                        text += &format!(", chapter {}", n("chapter"));
                    }
                    if j.get("merchant").and_then(|v| v.boolean()).unwrap_or(false) {
                        text += " \u{00b7} at the merchant";
                    }
                    if j.get("mercenaries").is_some() {
                        text += " \u{00b7} Mercenaries";
                        if j.get("merc_time").is_some() {
                            let t = n("merc_time");
                            text += &format!(" {}:{:02} left", t / 60, t % 60);
                        }
                        if j.get("merc_combo").is_some() {
                            text += &format!(", combo {}", n("merc_combo"));
                        }
                        if j.get("merc_kills").is_some() {
                            text += &format!(", {} kills", n("merc_kills"));
                        }
                        if j.get("mayhem_on").is_some() {
                            text += ", MAYHEM";
                        } else if j.get("mayhem").is_some() {
                            text += &format!(", Mayhem {}%", n("mayhem"));
                        }
                    }
                    if j.get("paused").and_then(|v| v.boolean()).unwrap_or(false) {
                        text += " \u{00b7} paused / cutscene";
                    }
                    ui.label(RichText::new(text).small().color(Color32::from_rgb(74, 222, 128)));
                }
                Some((_, age)) if age < 4 => {
                    ui.label(RichText::new("\u{25cf} Connected \u{2014} on the title screen").small().color(Color32::from_rgb(74, 222, 128)));
                }
                _ => status_line(ui, last("re4r.log", "Not seen yet")),
            }
            // the game folder: chosen, or found in the Steam libraries
            if let Some(rx) = &self.re4r_pick {
                if let Ok(answer) = rx.try_recv() {
                    self.re4r_pick = None;
                    match answer {
                        Some(dir) => {
                            self.store.settings.re4r_dir = dir;
                            self.save();
                        }
                        None => self.say("No folder chooser found (kdialog or zenity); type the game's folder instead.", true),
                    }
                }
            }
            let found = kludgekit::gsi::re4r::game_dir(&self.store.settings.re4r_dir);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Game folder:").small());
                let hint = kludgekit::gsi::re4r::game_dir("").map(|p| p.display().to_string())
                    .unwrap_or_else(|| "\u{2026}/steamapps/common/RESIDENT EVIL 4  BIOHAZARD RE4".into());
                let r = ui.add(egui::TextEdit::singleline(&mut self.store.settings.re4r_dir).desired_width(300.0).hint_text(hint));
                if r.lost_focus() {
                    self.save();
                }
                if ui.add_enabled(self.re4r_pick.is_none(), egui::Button::new("Choose\u{2026}")).clicked() {
                    self.re4r_pick = Some(choose_folder(ui.ctx(), "Resident Evil 4's folder"));
                }
            });
            ui.horizontal(|ui| {
                if ui.add_enabled(found.is_some(), egui::Button::new("Install Lua script"))
                    .on_hover_text("Copies kludgekit_re4r.lua into the game's reframework/autorun folder").clicked()
                {
                    match kludgekit::gsi::re4r::install_script(found.as_ref().unwrap()) {
                        Ok(kludgekit::gsi::re4r::Install::Done(p)) => self.say(format!("Installed {}. Start the game; the keys light once Leon is in control.", p.display()), false),
                        Ok(kludgekit::gsi::re4r::Install::NeedsReframework(p)) => self.say(format!("Installed {}, but REFramework isn't in the game folder yet: put its dinput8.dll there, and add the Steam launch option WINEDLLOVERRIDES=\"dinput8.dll=n,b\" %command%", p.display()), true),
                        Err(e) => self.say(format!("Couldn't install the script: {}", e), true),
                    }
                }
                let text = match &found {
                    Some(p) if p.join("dinput8.dll").exists() => format!("REFramework found in {}", p.display()),
                    Some(p) => format!("{} (REFramework not installed yet)", p.display()),
                    None => "Game folder not found; choose it above".to_string(),
                };
                ui.label(RichText::new(text).small().color(Color32::GRAY));
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Test:").small());
                for scene in kludgekit::profiles::re4r::SCENES {
                    let (label, secs) = match scene {
                        "village" => ("Village", 3.0),
                        "castle" => ("Castle", 3.0),
                        "island" => ("Island", 3.0),
                        "merchant" => ("Merchant", 3.0),
                        "ada" => ("Ada", 3.0),
                        "caution" => ("Caution", 3.0),
                        "danger" => ("Danger", 3.0),
                        "empty-mag" => ("Empty magazine", 3.0),
                        "knife-broken" => ("Knife broken", 3.0),
                        "damage" => ("Damage", 1.5),
                        "heal" => ("Heal", 2.0),
                        "parry" => ("Knife use", 1.5),
                        "mercs-docks" => ("Mercenaries", 3.0),
                        "mercs-last-seconds" => ("Last seconds", 3.0),
                        "mercs-time-bonus" => ("Time bonus", 1.5),
                        "mercs-combo" => ("Combo x10", 1.5),
                        "mercs-mayhem-ready" => ("Mayhem ready", 3.0),
                        "mercs-mayhem" => ("Mayhem Mode", 3.0),
                        _ => ("Death", 4.0),
                    };
                    if ui.small_button(label).clicked() {
                        kludgekit::profiles::play_test("Resident Evil 4 Remake test", kludgekit::profiles::re4r::preview, scene.to_string(), secs);
                    }
                }
            });
            egui::CollapsingHeader::new(RichText::new("Setup and the data KludgeKit reads").small()).id_salt("re4r-guide").show(ui, |ui| {
                help(ui, "1. Put REFramework's dinput8.dll in the game folder, and add the Steam launch option \
                    WINEDLLOVERRIDES=\"dinput8.dll=n,b\" %command% (Proton). 2. Press Install Lua script. 3. Play: the script \
                    writes reframework/data/kludgekit_re4r.json whenever something changes (up to 25 times a second, and \
                    once a second anyway), and KludgeKit lets go three seconds after it stops. In the game, REFramework's \
                    menu (Insert) \u{2192} Script Generated UI \u{2192} KludgeKit shows what the script could read; anything it \
                    couldn't find (the magazine size, reloading, quick-select slots, the typewriter) is left out and those \
                    keys stay off.");
                ui.label(RichText::new(kludgekit::gsi::re4r::EXAMPLE).monospace().small());
            });
        });

        egui::CollapsingHeader::new("Resident Evil Requiem").id_salt("game-re9").show(ui, |ui| {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1)); // the live readout
            help(ui, "Through a small REFramework script KludgeKit installs into the game, as for the RE4 remake. Grace's \
                cold blue-teal, breathing faster as her health drops, or Leon's warm amber-steel; WASD white, R crimson on \
                an empty magazine, amber when low, green after a reload; the health border, a crimson flash when hit, a \
                green wash when you heal, the crimson fade when you die. Cutscenes, menus and the pause dim the board.");
            match kludgekit::re4r::read_status_of(&kludgekit::re4r::RE9) {
                Some((j, age)) if age < 4 && j.get("in_game").and_then(|v| v.boolean()).unwrap_or(false) => {
                    let n = |k: &str| j.get(k).and_then(|v| v.int()).unwrap_or(0);
                    let s = |k: &str| j.get(k).and_then(|v| v.str()).unwrap_or("").to_string();
                    let who = match s("who").as_str() { "Other" => "Playing".to_string(), w => w.to_string() };
                    let mut text = format!("\u{25cf} {} \u{00b7} HP {}/{} ({})", who, n("hp"), n("max_hp"), s("health"));
                    if j.get("ammo").is_some() {
                        text += &format!(" \u{00b7} ammo {}", s("ammo"));
                    }
                    if j.get("paused").and_then(|v| v.boolean()).unwrap_or(false) {
                        text += " \u{00b7} paused / cutscene";
                    }
                    ui.label(RichText::new(text).small().color(Color32::from_rgb(74, 222, 128)));
                }
                Some((_, age)) if age < 4 => {
                    ui.label(RichText::new("\u{25cf} Connected \u{2014} on the title screen").small().color(Color32::from_rgb(74, 222, 128)));
                }
                _ => status_line(ui, last("re9.log", "Not seen yet")),
            }
            if let Some(rx) = &self.re9_pick {
                if let Ok(answer) = rx.try_recv() {
                    self.re9_pick = None;
                    match answer {
                        Some(dir) => {
                            self.store.settings.re9_dir = dir;
                            self.save();
                        }
                        None => self.say("No folder chooser found (kdialog or zenity); type the game's folder instead.", true),
                    }
                }
            }
            let game = &kludgekit::gsi::re4r::RE9;
            let found = game.game_dir(&self.store.settings.re9_dir);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Game folder:").small());
                let hint = game.game_dir("").map(|p| p.display().to_string())
                    .unwrap_or_else(|| "\u{2026}/steamapps/common/RESIDENT EVIL REQUIEM BIOHAZARD REQUIEM".into());
                let r = ui.add(egui::TextEdit::singleline(&mut self.store.settings.re9_dir).desired_width(300.0).hint_text(hint));
                if r.lost_focus() {
                    self.save();
                }
                if ui.add_enabled(self.re9_pick.is_none(), egui::Button::new("Choose\u{2026}")).clicked() {
                    self.re9_pick = Some(choose_folder(ui.ctx(), "Resident Evil Requiem's folder"));
                }
            });
            ui.horizontal(|ui| {
                if ui.add_enabled(found.is_some(), egui::Button::new("Install Lua script"))
                    .on_hover_text("Copies kludgekit_re9.lua into the game's reframework/autorun folder").clicked()
                {
                    match game.install_script(found.as_ref().unwrap()) {
                        Ok(kludgekit::gsi::re4r::Install::Done(p)) => self.say(format!("Installed {}. Start the game; the keys light once you're in control.", p.display()), false),
                        Ok(kludgekit::gsi::re4r::Install::NeedsReframework(p)) => self.say(format!("Installed {}, but REFramework isn't in the game folder yet: put its dinput8.dll there, and add the Steam launch option WINEDLLOVERRIDES=\"dinput8.dll=n,b\" %command%", p.display()), true),
                        Err(e) => self.say(format!("Couldn't install the script: {}", e), true),
                    }
                }
                let text = match &found {
                    Some(p) if p.join("dinput8.dll").exists() => format!("REFramework found in {}", p.display()),
                    Some(p) => format!("{} (REFramework not installed yet)", p.display()),
                    None => "Game folder not found; choose it above".to_string(),
                };
                ui.label(RichText::new(text).small().color(Color32::GRAY));
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Test:").small());
                for scene in kludgekit::profiles::re4r::SCENES_RE9 {
                    let (label, secs) = match scene {
                        "grace" => ("Grace", 3.0),
                        "leon" => ("Leon", 3.0),
                        "caution" => ("Caution", 3.0),
                        "danger" => ("Danger", 3.0),
                        "empty-mag" => ("Empty magazine", 3.0),
                        "reload" => ("Reload", 1.5),
                        "damage" => ("Damage", 1.5),
                        "heal" => ("Heal", 2.0),
                        _ => ("Death", 4.0),
                    };
                    if ui.small_button(label).clicked() {
                        kludgekit::profiles::play_test("Resident Evil Requiem test", kludgekit::profiles::re4r::preview_re9, scene.to_string(), secs);
                    }
                }
            });
            help(ui, "The script reads health and death, the loaded magazine, the pause, scene changes and cutscenes. Who's \
                playing is a guess until it's seen working: REFramework's menu (Insert) \u{2192} Script Generated UI \u{2192} \
                KludgeKit shows what it found, and reframework/data/kludgekit_re9_fields.txt lists the names to put it \
                right.");
        });

        egui::CollapsingHeader::new("Resident Evil 4 (2005)").id_salt("game-re4").show(ui, |ui| {
            help(ui, "The same board as the remake, read from the running game (nothing to install; start it from Steam as \
                usual). The area's mood (village slate-blue, castle crimson-amber, island steel; violet and flame at the \
                merchant or typewriter), dimmed in cutscenes and menus. WASD white, Space Ashley's health in the game's \
                green, amber or red while she's with you, R crimson on an empty magazine, amber when it's low and green after \
                a reload. A green, amber or pulsing crimson border for Leon's Fine, Caution and Danger; a crimson flash when \
                hit, a herb-green wash when you heal, a crimson fade when Leon dies.");
            status_line(ui, last("re4.log", "Not seen yet"));
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Test:").small());
                for scene in kludgekit::profiles::re4r::SCENES_2005 {
                    let (label, secs) = match scene {
                        "village" => ("Village", 3.0),
                        "castle" => ("Castle", 3.0),
                        "island" => ("Island", 3.0),
                        "merchant" => ("Merchant", 3.0),
                        "ada" => ("Ada", 3.0),
                        "caution" => ("Caution", 3.0),
                        "danger" => ("Danger", 3.0),
                        "low-ammo" => ("Low ammo", 3.0),
                        "empty-mag" => ("Empty magazine", 3.0),
                        "reload" => ("Reload", 1.5),
                        "ashley" => ("Ashley in danger", 3.0),
                        "damage" => ("Damage", 1.5),
                        "heal" => ("Heal", 2.0),
                        _ => ("Death", 4.0),
                    };
                    if ui.small_button(label).clicked() {
                        kludgekit::profiles::play_test("Resident Evil 4 test", kludgekit::profiles::re4r::preview_2005, scene.to_string(), secs);
                    }
                }
            });
        });

        ui.add_space(16.0);
        ui.label(RichText::new("Test a layout").strong());
        ui.add_space(4.0);
        ui.label(RichText::new(format!("Opens a second window that simulates a keyboard: you can edit and \u{201c}apply\u{201d} \
            profiles without hardware, in a separate settings folder. Add your own layout files to {} (see README).",
            kludgekit::models::user_dir().display())).small().color(Color32::GRAY));
        let mut open = None;
        ui.horizontal_wrapped(|ui| {
            for m in kludgekit::models::all() {
                let label = format!("{}{}", m.name, if m.verified { "" } else { " (experimental)" });
                if ui.button(label).on_hover_text(format!("Layout \u{201c}{}\u{201d}, {} keys", m.id, m.keys.len())).clicked() {
                    open = Some(m.id);
                }
            }
        });
        for w in kludgekit::models::warnings() {
            ui.label(RichText::new(w).small().color(WARN));
        }
        if let Some(id) = open {
            match service::open_simulation(id) {
                Ok(()) => self.say(format!("Opening a simulated {} window.", id), false),
                Err(e) => self.say(format!("Couldn't open the simulation: {}", e), true),
            }
        }
    }

}

impl eframe::App for App {
    /// Closing (or SIGTERM): don't cut a lighting or key-map write off half way.
    fn on_exit(&mut self) {
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while self.busy && std::time::Instant::now() < until {
            match self.worker.rx.recv_timeout(Duration::from_millis(100)) {
                Ok(Event::Done(_)) | Ok(Event::Failed(_)) => self.busy = false,
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        kludgekit::device::exclusive(|| ()); // and any other KludgeKit write on this computer
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.handle_events();
        self.check_disk();
        let cmds: Vec<String> = self.commands.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for c in cmds {
            let ctx = ui.ctx();
            match c.as_str() {
                "show" => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    // Wayland may refuse to raise a window by itself; this at least flags it.
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
                }
                "quit" => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                _ => {}
            }
        }
        if self.recording.is_some() {
            let events = ui.ctx().input(|i| i.events.clone());
            self.record(&events);
        }

        egui::Panel::top("top").show(ui, |ui| {
            ui.add_space(6.0);
            self.top_bar(ui);
            ui.add_space(6.0);
        });
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                if self.busy {
                    ui.spinner();
                }
                let colour = if self.error { Color32::from_rgb(248, 113, 113) } else { Color32::GRAY };
                ui.label(RichText::new(&self.message).color(colour));
            });
        });
        egui::Panel::left("profiles").resizable(false).exact_size(210.0).show(ui, |ui| {
            self.profiles_panel(ui);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&self.store.profiles[self.sel].name).heading());
                ui.add_space(8.0);
                self.apply_profile_button(ui);
                ui.add_space(12.0);
                for (tab, label) in [(Tab::Lighting, "Lighting"), (Tab::PerKey, "Per-key colours"), (Tab::Keys, "Keys"),
                                     (Tab::Macros, "Macros"), (Tab::Game, "Game"), (Tab::Settings, "Settings")] {
                    ui.selectable_value(&mut self.tab, tab, label);
                }
            });
            ui.separator();
            ui.add_space(8.0);
            egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                Tab::Lighting => self.lighting_tab(ui),
                Tab::PerKey => self.per_key_tab(ui),
                Tab::Keys => self.keys_tab(ui),
                Tab::Macros => self.macros_tab(ui),
                Tab::Game => self.game_tab(ui),
                Tab::Settings => self.settings_tab(ui),
            });
        });
        let ctx = ui.ctx().clone();
        self.dialogs(&ctx);
        // keep the connection dot fresh even without input
        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

pub fn run() -> i32 {
    if kludgekit::store::simulating().is_some() {
        return run_window(None); // a simulation opens next to the real window
    }
    // One window only: if KludgeKit is already open, bring it forward instead.
    let Some(listener) = service::window_listen() else {
        if service::tell_window("show") {
            return 0;
        }
        eprintln!("Another program is using KludgeKit's window port {}; opening anyway.", service::WINDOW_PORT);
        return run_window(None);
    };
    run_window(Some(listener))
}

/// Commands from other KludgeKit processes ("show", "quit"), read on their own thread.
fn listen_for_commands(listener: std::net::TcpListener, ctx: egui::Context) -> Receiver<String> {
    use std::io::{BufRead, BufReader};
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let _ = conn.set_read_timeout(Some(Duration::from_millis(500)));
            let mut line = String::new();
            if BufReader::new(conn).read_line(&mut line).is_ok() && tx.send(line.trim().to_string()).is_err() {
                return;
            }
            ctx.request_repaint();
        }
    });
    rx
}

fn run_window(listener: Option<std::net::TcpListener>) -> i32 {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(match kludgekit::store::simulating() {
                Some(id) => format!("KludgeKit (simulating {})", id),
                None => "KludgeKit".to_string(),
            })
            .with_app_id("kludgekit")
            .with_inner_size([980.0, 660.0])
            .with_min_inner_size([780.0, 540.0]),
        ..Default::default()
    };
    match eframe::run_native("KludgeKit", options, Box::new(move |cc| {
        let mut app = App::new(cc);
        app.commands = listener.map(|l| listen_for_commands(l, cc.egui_ctx.clone()));
        Ok(Box::new(app))
    })) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("Couldn't open the window: {}", e);
            1
        }
    }
}


/// A folder chooser (kdialog, else zenity) on its own thread: the answer comes through the
/// receiver (None: no chooser found; a cancelled choice sends nothing).
fn choose_folder(ctx: &egui::Context, title: &str) -> std::sync::mpsc::Receiver<Option<String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    let title = title.to_string();
    std::thread::spawn(move || {
        let tries: [(&str, Vec<String>); 2] = [
            ("kdialog", vec!["--getexistingdirectory".into(), "~".into(), "--title".into(), title.clone()]),
            ("zenity", vec!["--file-selection".into(), "--directory".into(), format!("--title={}", title)]),
        ];
        let mut answer = None;
        for (prog, args) in tries {
            if let Ok(out) = std::process::Command::new(prog).args(&args).output() {
                let dir = String::from_utf8_lossy(&out.stdout).trim().to_string();
                answer = Some(if out.status.success() { dir } else { String::new() });
                break;
            }
        }
        let _ = tx.send(match answer {
            Some(d) if d.is_empty() => return, // cancelled
            other => other,
        });
        ctx.request_repaint();
    });
    rx
}
