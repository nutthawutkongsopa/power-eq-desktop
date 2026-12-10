//! Power EQ for desktop: the Power EQ Android app (github.com/nutthawutkongsopa/power-eq-android)
//! as a system-wide equalizer, with the same curves, band layout and processing formulas.
//!
//!   power-eq                     run the equalizer (or show the window of the running one)
//!   power-eq --output <name>     play to this device (default: the current default output)
//!   power-eq --input <name>      Windows: listen to this capture device (default: VB-Cable's CABLE Output)
//!   power-eq --quit              stop the running Power EQ
//!   power-eq --screenshot a.png  draw ~120 frames without audio, save the window picture, exit

// A GUI app on Windows: no console window next to it.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod audio;
mod dsp;
mod engine;
mod presets;
mod tray;

use dsp::*;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const BG: Color32 = Color32::from_rgb(0x07, 0x09, 0x0B);
const SURFACE: Color32 = Color32::from_rgb(0x10, 0x14, 0x18);
const TRACK: Color32 = Color32::from_rgb(0x1A, 0x20, 0x26);
const ACCENT: Color32 = Color32::from_rgb(0x22, 0xC3, 0xE6);
const SECOND: Color32 = Color32::from_rgb(0xFF, 0x8A, 0x3D);
const TEXT: Color32 = Color32::from_rgb(0xE8, 0xEC, 0xEF);
const DIM: Color32 = Color32::from_rgb(0x8A, 0x94, 0x9C);
const DANGER: Color32 = Color32::from_rgb(0xFF, 0x6B, 0x6B);

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    Slider(usize),
    HSlider(usize),
    Knob(usize, f32, f32), // which, start y, start value
    Point(usize),
}

enum Action {
    Preset(usize),
    Picker,
    Power,
    Eq,
    Tone,
    Limit,
    Compr,
    Tab(usize),
    Quit,
    SavePreset,
    DeletePreset,
    PlayOn(String),
    ListenTo(String),
    Bind(String),
    Unbind(String),
    ResetCompr,
    Mode,
    Bands(usize),
    SelectBand(usize),
    AddBand,
    DeleteBand,
    CycleType,
}

struct App {
    s: Settings,
    presets: Vec<Preset>,
    /// The Presets page while it's open (Android PresetsScreen).
    picker: Option<Picker>,
    selected: usize,
    drag: Drag,
    shot: Option<PathBuf>,
    frames: u32,
    shot_requested: bool,
    shot_done: Arc<AtomicBool>,
    shared: Arc<audio::Shared>,
    audio: Result<audio::Backend, String>,
    rate: f64,
    applied: Option<Settings>,
    tab: usize,
    /// Device id -> preset name, loaded when that device becomes the output (Android EqStore.bind).
    bindings: BTreeMap<String, String>,
    outputs: Vec<audio::Output>,
    /// Capture devices to listen to (Windows only; empty on Linux).
    inputs: Vec<audio::Output>,
    /// The input picked in Devices, kept between runs.
    input: Option<String>,
    /// Name typed in the "Save preset" dialog while it's open.
    naming: Option<String>,
    dirty: bool,
    saved_at: Instant,
    polled_at: Instant,
    tray: Option<tray::Tray>,
    /// What the tray shows now: (enabled, preset name).
    tray_state: Option<(bool, String)>,
}

/// Presets page state: the search text and the filter chips (User, Built-in, Graphic, Parametric).
#[derive(Default)]
struct Picker {
    query: String,
    filters: [bool; 4],
    focused: bool,
    /// The user preset whose Delete was clicked once and now asks for a second click.
    confirm: Option<usize>,
}

/// What's kept between runs.
#[derive(serde::Serialize, serde::Deserialize)]
struct State {
    settings: Settings,
    user_presets: Vec<Preset>,
    bindings: BTreeMap<String, String>,
    #[serde(default)]
    input: Option<String>,
}

fn state_path() -> Option<PathBuf> {
    let base = if cfg!(windows) { std::env::var_os("APPDATA").map(PathBuf::from) } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    };
    base.map(|b| b.join("power-eq").join("state.json"))
}

fn load_state() -> Option<State> {
    let path = state_path()?;
    let text = std::fs::read_to_string(&path).ok()?;
    match serde_json::from_str(&text) {
        Ok(st) => Some(st),
        Err(e) => {
            // Keep the unreadable file instead of overwriting the user's presets with defaults.
            eprintln!("{}: {e}; moved aside to state.json.bad", path.display());
            let _ = std::fs::rename(&path, path.with_extension("json.bad"));
            None
        }
    }
}

impl App {
    fn new(shot: Option<PathBuf>, output: Option<String>, input: Option<String>) -> Self {
        let mut presets = presets::all();
        let flat = presets.iter().position(|p| p.name == "Flat").unwrap_or(0);
        let saved = if shot.is_some() { None } else { load_state() };
        let default = Settings {
            enabled: true, eq: true, tone: true, limiter: true, compressor: false,
            band_count: 10, graphic_envelope: true, parametric_envelope: false,
            bass_freq: 90.0, bass_q: 0.8, treble_freq: 10000.0, treble_q: 0.6,
            current: presets[flat].clone(), preset_index: flat, modified: false,
            balance: 0.0, limiter_threshold_db: 0.0, limiter_release_ms: 75.0, compr: Compressor::default(),
        };
        let (mut s, bindings, saved_input) = match saved {
            Some(st) => { presets.extend(st.user_presets); (st.settings, st.bindings, st.input) }
            None => (default, BTreeMap::new(), None),
        };
        // --input applies to this run only, like --output; the Devices choice is what's kept.
        let listen = input.or_else(|| saved_input.clone());
        let input = saved_input;
        s.preset_index = presets.iter().position(|p| p.name == s.current.name).unwrap_or(usize::MAX);
        let shared = Arc::new(audio::Shared::new(Arc::new(engine::Params::new(&s, 48000.0))));
        let audio = if shot.is_some() { Err("audio off in screenshot mode".into()) } else { audio::start(shared.clone(), output, listen) };
        let rate = audio.as_ref().map(|a| a.rate).unwrap_or(48000.0);
        let mut app = App {
            s, presets, picker: None, selected: 0, drag: Drag::None,
            shot, frames: 0, shot_requested: false, shot_done: Arc::new(AtomicBool::new(false)),
            shared, audio, rate, applied: None, tab: 0,
            bindings, outputs: audio::outputs(), inputs: audio::inputs(), input, naming: None, dirty: false, saved_at: Instant::now(), polled_at: Instant::now(),
            tray: None, tray_state: None,
        };
        if app.shot.is_none() { app.tray = tray::start(); }
        if let Ok(t) = app.audio.as_ref().map(|a| a.target.clone()) { app.on_device(&t); }
        app
    }

    /// The output changed: load the preset bound to it (Android EqStore.onDeviceChanged).
    fn on_device(&mut self, id: &str) {
        if let Some(i) = self.bindings.get(id).and_then(|n| self.presets.iter().position(|p| &p.name == n)) { self.act(Action::Preset(i)); }
    }

    fn label(&self, id: &str) -> String {
        self.outputs.iter().find(|o| o.0 == id).map(|o| o.1.clone()).unwrap_or_else(|| id.to_string())
    }

    fn save_state(&mut self) {
        let Some(path) = state_path() else { return };
        let st = State { settings: self.s.clone(), user_presets: self.presets.iter().filter(|p| !p.built_in).cloned().collect(), bindings: self.bindings.clone(), input: self.input.clone() };
        let _ = std::fs::create_dir_all(path.parent().unwrap());
        // Write then rename, so a crash mid-write can't leave a half file.
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, serde_json::to_string_pretty(&st).unwrap()).and_then(|_| std::fs::rename(&tmp, &path)).is_err() {
            eprintln!("could not save {}", path.display());
        }
        self.dirty = false;
        self.saved_at = Instant::now();
    }

    /// Remove user preset `i` and its device assignments; built-in presets stay.
    /// Deleting the current preset keeps its sound as an unsaved ("*") working copy.
    fn delete_preset(&mut self, i: usize) {
        let Some(p) = self.presets.get(i).filter(|p| !p.built_in) else { return };
        let name = p.name.clone();
        self.presets.remove(i);
        self.bindings.retain(|_, v| *v != name);
        if i == self.s.preset_index {
            self.s.preset_index = usize::MAX;
            self.s.modified = true;
        } else if i < self.s.preset_index && self.s.preset_index != usize::MAX {
            self.s.preset_index -= 1;
        }
        self.dirty = true;
    }

    /// Save the working preset as a user preset (Android EqStore.saveCurrentAs); same name overwrites.
    fn save_preset(&mut self, name: &str) {
        let mut name = name.trim().to_string();
        if name.is_empty() { return; }
        if self.presets.iter().any(|p| p.built_in && p.name == name) { name += " (my)"; }
        let p = Preset { name: name.clone(), built_in: false, ..self.s.current.clone() };
        let i = match self.presets.iter().position(|q| !q.built_in && q.name == name) {
            Some(i) => { self.presets[i] = p.clone(); i }
            None => { self.presets.push(p.clone()); self.presets.len() - 1 }
        };
        self.s.current = p;
        self.s.preset_index = i;
        self.s.modified = false;
        self.dirty = true;
    }

    /// Recompute the processor's band gains when the settings change (EqEngine.apply).
    fn sync_audio(&mut self) {
        if self.applied.as_ref() == Some(&self.s) { return; }
        *self.shared.params.lock().unwrap() = Arc::new(engine::Params::new(&self.s, self.rate));
        self.applied = Some(self.s.clone());
        self.dirty = true;
    }

    fn set_hslider(&mut self, id: usize, rows: &[(Rect, usize)], x: f32) {
        if let Some((r, _)) = rows.iter().find(|(_, i)| *i == id) {
            let (_, mn, mx) = VOL[id];
            vol_set(&mut self.s, id, mn + ((x - r.left() - 7.0) / (r.width() - 14.0)).clamp(0.0, 1.0) * (mx - mn));
        }
    }

    fn audio_status(&self) -> String {
        if let Some(e) = self.shared.error.lock().unwrap().clone() { return format!("Audio: {e}"); }
        if self.shared.glitched_within(5) { return "Audio glitch (buffer underrun), still playing".into(); }
        match &self.audio { Ok(a) => format!("Playing on {}", self.label(&a.target)), Err(e) => format!("Audio: {e}") }
    }

    fn set_graphic_gain(&mut self, i: usize, g: f32) {
        let layout = self.s.layout();
        let mut gains = self.s.current.gains_on(&layout);
        if i < gains.len() { gains[i] = ((g * 10.0).round() / 10.0).clamp(-GAIN_DB, GAIN_DB); }
        let p = &mut self.s.current;
        p.parametric = false; p.ff = layout; p.gg = gains;
        self.s.modified = true;
    }

    fn toggle_mode(&mut self) {
        let layout = self.s.layout();
        if self.s.current.parametric {
            let mut t = self.s.clone();
            t.tone = false;
            t.current.preamp = 0.0;
            let c = t.display_db(&layout.iter().map(|&f| f as f64).collect::<Vec<_>>());
            let p = &mut self.s.current;
            p.parametric = false; p.gg = c.iter().map(|v| (*v as f32).clamp(-15.0, 15.0)).collect(); p.ff = layout; p.bands.clear();
        } else {
            let q = q_for(&layout);
            let g = self.s.current.gains_on(&layout);
            let p = &mut self.s.current;
            p.parametric = true;
            p.bands = layout.iter().zip(g).map(|(&f, g)| Band::new(BAND_PASS, f.round(), q, g)).collect();
        }
        self.selected = 0;
        self.s.modified = true;
    }

    fn act(&mut self, a: Action) {
        match a {
            Action::Preset(i) => { self.s.current = self.presets[i].clone(); self.s.preset_index = i; self.s.modified = false; self.selected = 0; }
            Action::Picker => self.picker = Some(Picker { filters: [true; 4], ..Default::default() }),
            Action::Power => self.s.enabled = !self.s.enabled,
            Action::Eq => self.s.eq = !self.s.eq,
            Action::Tone => self.s.tone = !self.s.tone,
            Action::Limit => self.s.limiter = !self.s.limiter,
            Action::Compr => self.s.compressor = !self.s.compressor,
            Action::Quit => QUIT.store(true, Ordering::SeqCst),
            Action::Tab(t) => { self.tab = t; if t == 3 { self.outputs = audio::outputs(); self.inputs = audio::inputs(); } }
            Action::SavePreset => {
                let n = &self.s.current.name;
                let user = self.presets.get(self.s.preset_index).is_some_and(|p| !p.built_in);
                self.naming = Some(if user { n.clone() } else { format!("{n} (my)") });
            }
            Action::DeletePreset => self.delete_preset(self.s.preset_index),
            Action::PlayOn(id) => {
                if let Ok(a) = &mut self.audio {
                    match a.set_output(&id) { Ok(()) => self.on_device(&id), Err(e) => *self.shared.error.lock().unwrap() = Some(e) }
                }
            }
            Action::ListenTo(id) => {
                if let Ok(a) = &mut self.audio {
                    match a.set_input(&id) {
                        Ok(()) => {
                            // The input's rate may differ: rebuild the band gains for it.
                            self.rate = a.rate;
                            self.applied = None;
                            self.input = Some(id);
                            self.dirty = true;
                        }
                        Err(e) => *self.shared.error.lock().unwrap() = Some(e),
                    }
                }
            }
            Action::Bind(id) => { self.bindings.insert(id, self.s.current.name.clone()); self.dirty = true; }
            Action::Unbind(id) => { self.bindings.remove(&id); self.dirty = true; }
            Action::ResetCompr => { let on = self.s.compressor; self.s.compr = Compressor::default(); self.s.compressor = on; }
            Action::Mode => self.toggle_mode(),
            Action::Bands(n) => self.s.band_count = n,
            Action::SelectBand(i) => self.selected = i,
            Action::AddBand => {
                if self.s.current.bands.len() < 64 { self.s.current.bands.push(Band::new(PEAKING, 1000.0, 0.707107, 0.0)); }
                self.selected = self.s.current.bands.len() - 1; self.s.modified = true;
            }
            Action::DeleteBand => {
                if self.selected < self.s.current.bands.len() { self.s.current.bands.remove(self.selected); }
                self.selected = self.selected.saturating_sub(1); self.s.modified = true;
            }
            Action::CycleType => {
                if let Some(b) = self.s.current.bands.get_mut(self.selected) { b.kind = (b.kind + 1) % 7; }
                self.s.modified = true;
            }
        }
    }
}

/// Volume tab sliders: label and range as in Android's VolumeTab.
const VOL: [(&str, f32, f32); 14] = [
    ("Preamp", -15.0, 15.0), ("Balance", -1.0, 1.0), ("Threshold", -30.0, 0.0), ("Release", 1.0, 500.0),
    ("Threshold", -90.0, 0.0), ("Ratio", 1.0, 10.0), ("Attack", 1.0, 120.0), ("Release", 1.0, 500.0), ("Knee", 0.0, 20.0),
    ("Expand Ratio", 1.0, 10.0), ("Noise Gate", -90.0, 0.0), ("Pre-gain", 0.0, 45.0), ("Gain", 0.0, 45.0), ("Frequency", 20.0, 20000.0),
];

fn vol_get(s: &Settings, id: usize) -> f32 {
    let c = &s.compr;
    [s.current.preamp, s.balance, s.limiter_threshold_db, s.limiter_release_ms, c.threshold_db, c.ratio, c.attack_ms, c.release_ms,
     c.knee_db, c.expand_ratio, c.noise_gate_db, c.pre_gain_db, c.makeup_db, c.freq][id]
}

fn vol_set(s: &mut Settings, id: usize, v: f32) {
    let c = &mut s.compr;
    match id {
        0 => { s.current.preamp = (v * 10.0).round() / 10.0; s.modified = true; }
        1 => s.balance = if v.abs() < 0.03 { 0.0 } else { v },
        2 => s.limiter_threshold_db = v,
        3 => s.limiter_release_ms = v,
        4 => c.threshold_db = v,
        5 => c.ratio = v,
        6 => c.attack_ms = v,
        7 => c.release_ms = v,
        8 => c.knee_db = v,
        9 => c.expand_ratio = v,
        10 => c.noise_gate_db = v,
        11 => c.pre_gain_db = v,
        12 => c.makeup_db = v,
        _ => c.freq = v.round(),
    }
}

fn vol_text(s: &Settings, id: usize) -> String {
    let v = vol_get(s, id);
    match id {
        0 => format!("{v:+.1} dB"),
        1 => if v < -0.01 { format!("L {}%", (-v * 100.0).round()) } else if v > 0.01 { format!("R {}%", (v * 100.0).round()) } else { "Center".into() },
        3 | 7 => format!("{} ms", v.round()),
        5 | 9 => format!("{v:.1}:1"),
        6 => format!("{v:.1} ms"),
        10 => format!("{v:.0} dB"),
        13 => format!("{} Hz", v.round()),
        _ => format!("{v:.1} dB"),
    }
}

fn hz(f: f32) -> String {
    if f >= 1000.0 {
        let k = f / 1000.0;
        if k >= 10.0 || (k - k.round()).abs() < 0.01 { format!("{}K", k.round() as i32) } else { format!("{:.1}K", k) }
    } else {
        format!("{}", f.round() as i32)
    }
}

/// Everything painted by hand so the preview matches the phone screen; returns clickable areas.
struct Frame<'a> {
    p: &'a egui::Painter,
    hits: Vec<(Rect, Action)>,
    knobs: Vec<(Rect, usize)>,
    sliders: Vec<(Rect, usize, f32, f32)>, // rect, index, mid y, half height
    hsliders: Vec<(Rect, usize)>,          // track rect, VOL index
}

impl<'a> Frame<'a> {
    fn text(&self, pos: Pos2, s: &str, size: f32, c: Color32) -> Rect {
        self.p.text(pos, Align2::LEFT_BOTTOM, s, FontId::proportional(size), c)
    }
    fn centered(&self, pos: Pos2, s: &str, size: f32, c: Color32) {
        self.p.text(pos, Align2::CENTER_BOTTOM, s, FontId::proportional(size), c);
    }
    /// Labelled horizontal slider row (Android SliderRow); returns the next row's y.
    fn hslider(&mut self, x: f32, y: f32, w: f32, id: usize, s: &Settings, enabled: bool) -> f32 {
        let (label, mn, mx) = VOL[id];
        let v = vol_get(s, id);
        self.text(Pos2::new(x, y + 16.0), label, 12.0, if enabled { TEXT } else { DIM });
        self.p.text(Pos2::new(x + w, y + 16.0), Align2::RIGHT_BOTTOM, vol_text(s, id), FontId::proportional(12.0), if enabled { TEXT } else { DIM });
        let ty = y + 28.0;
        let frac = ((v - mn) / (mx - mn)).clamp(0.0, 1.0);
        let kx = x + 7.0 + frac * (w - 14.0);
        let col = if enabled { ACCENT } else { DIM };
        self.p.line_segment([Pos2::new(x + 7.0, ty), Pos2::new(x + w - 7.0, ty)], Stroke::new(4.0, TRACK));
        self.p.line_segment([Pos2::new(x + 7.0, ty), Pos2::new(kx, ty)], Stroke::new(4.0, col));
        self.p.circle_filled(Pos2::new(kx, ty), 7.0, col);
        if enabled { self.hsliders.push((Rect::from_min_max(Pos2::new(x, ty - 10.0), Pos2::new(x + w, ty + 10.0)), id)); }
        y + 42.0
    }
    fn section(&self, x: f32, y: f32, title: &str) -> f32 {
        self.text(Pos2::new(x, y + 18.0), title, 14.0, ACCENT);
        y + 26.0
    }
    /// `s` cut with "..." so it fits in `max_w` at this size.
    fn fit(&self, s: &str, size: f32, max_w: f32) -> String {
        let width = |t: &str| self.p.layout_no_wrap(t.to_string(), FontId::proportional(size), TEXT).size().x;
        if width(s) <= max_w { return s.to_string(); }
        let mut t: Vec<char> = s.chars().collect();
        while !t.is_empty() && width(&format!("{}...", t.iter().collect::<String>())) > max_w { t.pop(); }
        format!("{}...", t.iter().collect::<String>().trim_end())
    }
    /// Section title with a short dim explanation after it; returns the next row's y.
    fn heading(&self, x: f32, y: f32, title: &str, hint: &str) -> f32 {
        let r = self.text(Pos2::new(x, y + 18.0), title, 14.0, ACCENT);
        self.text(Pos2::new(r.right() + 10.0, y + 17.0), hint, 12.0, DIM);
        y + 30.0
    }
    /// A non-clickable marker the size of a button: which device is in use.
    fn badge(&self, x: f32, y: f32, label: &str) -> f32 {
        let galley = self.p.layout_no_wrap(label.to_string(), FontId::proportional(13.0), TEXT);
        let r = Rect::from_min_size(Pos2::new(x, y), Vec2::new(galley.size().x + 34.0, 30.0));
        self.p.rect_filled(r, 15.0, ACCENT.gamma_multiply(0.18));
        self.p.circle_filled(Pos2::new(r.left() + 13.0, r.center().y), 4.0, ACCENT);
        self.p.text(Pos2::new(r.left() + 23.0, r.center().y), Align2::LEFT_CENTER, label, FontId::proportional(13.0), ACCENT);
        r.right() + 8.0
    }
    fn toggle(&mut self, x: f32, y: f32, label: &str, on: bool, a: Action) -> f32 {
        let galley = self.p.layout_no_wrap(label.to_string(), FontId::proportional(13.0), TEXT);
        let w = galley.size().x + 24.0;
        let r = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, 30.0));
        if on { self.p.rect_filled(r, 6.0, ACCENT); }
        self.p.rect_stroke(r, 6.0, Stroke::new(1.0, if on { ACCENT } else { Color32::from_white_alpha(80) }), egui::StrokeKind::Inside);
        self.p.text(r.center(), Align2::CENTER_CENTER, label, FontId::proportional(13.0), if on { Color32::BLACK } else { TEXT });
        self.hits.push((r, a));
        x + w + 8.0
    }
}

fn gx(f: f64, r: Rect) -> f32 { r.left() + ((f / F_MIN).ln() / (F_MAX / F_MIN).ln()) as f32 * r.width() }
fn gy(db: f64, r: Rect) -> f32 { (r.center().y - (db / 15.0) as f32 * r.height() / 2.0).clamp(r.top(), r.bottom()) }

fn arc(center: Pos2, rad: f32, from_deg: f32, sweep_deg: f32) -> Vec<Pos2> {
    let n = 48;
    (0..=n).map(|i| {
        let a = (from_deg + sweep_deg * i as f32 / n as f32).to_radians();
        Pos2::new(center.x + rad * a.cos(), center.y + rad * a.sin())
    }).collect()
}

impl App {
    fn paint(&mut self, ui: &mut egui::Ui) {
        let size = ui.available_size();
        let (resp, painter) = ui.allocate_painter(size, Sense::click_and_drag());
        let full = resp.rect;
        painter.rect_filled(full, 0.0, BG);
        let mut fr = Frame { p: &painter, hits: Vec::new(), knobs: Vec::new(), sliders: Vec::new(), hsliders: Vec::new() };
        let s = self.s.clone();

        // top bar
        let x0 = full.left() + 16.0;
        let w = full.right() - 16.0 - x0;
        let pc = Pos2::new(x0 + 20.0, full.top() + 34.0);
        let pcol = if s.enabled { ACCENT } else { DIM };
        painter.add(Shape::line(arc(pc, 14.0, -60.0, 300.0), Stroke::new(3.5, pcol)));
        painter.line_segment([pc - Vec2::new(0.0, 18.0), pc - Vec2::new(0.0, 4.0)], Stroke::new(3.5, pcol));
        fr.hits.push((Rect::from_center_size(pc, Vec2::splat(40.0)), Action::Power));
        // The preset name opens the Presets page, as on Android (MainScreen's top bar).
        let tr = fr.text(Pos2::new(x0 + 56.0, full.top() + 40.0), &format!("{}{}", s.current.name, if s.modified { " *" } else { "" }), 22.0, TEXT);
        fr.hits.push((Rect::from_min_max(tr.min, Pos2::new(tr.right().max(x0 + 320.0), full.top() + 66.0)), Action::Picker));
        let mode = if s.current.parametric { format!("Parametric · {} bands", s.current.bands.len()) } else { format!("Graphic · {} bands", s.layout().len()) };
        let status = if self.shot.is_some() { String::new() } else { format!(" · {}", self.audio_status()) };
        fr.text(Pos2::new(x0 + 56.0, full.top() + 60.0), &format!("{mode}{status}"), 12.0, DIM);
        let user = self.presets.get(s.preset_index).is_some_and(|p| !p.built_in);
        let mut bx = x0 + w - if user { 310.0 } else { 235.0 };
        bx = fr.toggle(bx, full.top() + 18.0, "Save", false, Action::SavePreset);
        if user { bx = fr.toggle(bx, full.top() + 18.0, "Delete", false, Action::DeletePreset); }
        bx = fr.toggle(bx, full.top() + 18.0, "Devices", self.tab == 3, Action::Tab(3));
        fr.toggle(bx, full.top() + 18.0, "Quit", false, Action::Quit);

        // graph
        let gr = Rect::from_min_size(Pos2::new(x0, full.top() + 72.0), Vec2::new(w, 250.0));
        for db in (-15..=15).step_by(5) {
            let yy = gy(db as f64, gr);
            painter.line_segment([Pos2::new(gr.left(), yy), Pos2::new(gr.right(), yy)], Stroke::new(1.0, Color32::from_white_alpha(if db == 0 { 80 } else { 28 })));
            if db % 10 == 0 { fr.text(Pos2::new(gr.left() + 3.0, yy - 2.0), &format!("{}{}", if db > 0 { "+" } else { "" }, db), 10.0, DIM); }
        }
        for f in [30.0, 60.0, 100.0, 250.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0, 20000.0] {
            let xx = gx(f, gr);
            painter.line_segment([Pos2::new(xx, gr.top()), Pos2::new(xx, gr.bottom())], Stroke::new(1.0, Color32::from_white_alpha(28)));
            fr.text(Pos2::new(xx + 3.0, gr.bottom() - 3.0), &hz(f as f32), 10.0, DIM);
        }
        let freqs = log_freqs(300);
        if s.current.parametric && s.eq {
            for (bi, b) in s.current.bands.iter().enumerate() {
                let e = Eval::of(b);
                let pts: Vec<Pos2> = freqs.iter().map(|&f| Pos2::new(gx(f, gr), gy(e.db(f), gr))).collect();
                let c = if bi == self.selected { SECOND.gamma_multiply(0.8) } else { Color32::from_white_alpha(60) };
                painter.add(Shape::line(pts, Stroke::new(1.5, c)));
            }
        }
        let total = s.display_db(&freqs);
        let pts: Vec<Pos2> = freqs.iter().zip(&total).map(|(&f, &v)| Pos2::new(gx(f, gr), gy(if s.enabled { v } else { 0.0 }, gr))).collect();
        for w2 in pts.windows(2) {
            let mid = gr.center().y;
            let a = w2[0]; let b = w2[1];
            painter.add(Shape::convex_polygon(vec![Pos2::new(a.x, mid), a, b, Pos2::new(b.x, mid)], Color32::from_rgba_unmultiplied(34, 195, 230, 30), Stroke::NONE));
        }
        painter.add(Shape::line(pts, Stroke::new(2.8, if s.enabled { ACCENT } else { DIM })));
        if s.current.parametric {
            for (i, b) in s.current.bands.iter().enumerate() {
                let c = Pos2::new(gx(b.freq as f64, gr), gy(b.gain as f64, gr));
                painter.circle_filled(c, if i == self.selected { 9.0 } else { 6.0 }, if i == self.selected { SECOND } else { ACCENT });
                fr.centered(c - Vec2::new(0.0, 11.0), &format!("{}", i + 1), 11.0, TEXT);
            }
        } else if s.eq {
            for f in s.layout() {
                let i = freqs.iter().position(|&x| x >= f as f64).unwrap_or(0);
                painter.circle_filled(Pos2::new(gx(f as f64, gr), gy(total[i], gr)), 3.5, ACCENT);
            }
        }

        // tabs (Android MainScreen TabRow)
        let tw = w / 3.0;
        for (i, t) in ["Equalizer", "Volume", "Reverb"].iter().enumerate() {
            let r = Rect::from_min_size(Pos2::new(x0 + tw * i as f32, gr.bottom() + 6.0), Vec2::new(tw, 32.0));
            painter.text(r.center(), Align2::CENTER_CENTER, *t, FontId::proportional(14.0), if self.tab == i { ACCENT } else { DIM });
            painter.line_segment([Pos2::new(r.left(), r.bottom()), Pos2::new(r.right(), r.bottom())], Stroke::new(if self.tab == i { 2.5 } else { 1.0 }, if self.tab == i { ACCENT } else { TRACK }));
            fr.hits.push((r, Action::Tab(i)));
        }

        if self.tab == 0 {
            // knobs
            let ky = gr.bottom() + 100.0;
            let knobs = [
                ("Bass", s.current.bass, 0.0, BASS_MAX_DB, format!("{:.1} dB", s.current.bass), s.tone),
                ("Treble", s.current.treble, 0.0, TREBLE_MAX_DB, format!("{:.1} dB", s.current.treble), s.tone),
                ("Preamp", s.current.preamp, -15.0, 15.0, format!("{:+.1} dB", s.current.preamp), true),
            ];
            for (k, (label, v, mn, mx, vt, en)) in knobs.iter().enumerate() {
                let c = Pos2::new(x0 + w * (1.0 + 2.0 * k as f32) / 6.0, ky);
                let col = if *en { ACCENT } else { DIM };
                painter.add(Shape::line(arc(c, 38.0, 135.0, 270.0), Stroke::new(7.0, TRACK)));
                let frac = ((v - mn) / (mx - mn)).clamp(0.0, 1.0);
                if frac > 0.002 { painter.add(Shape::line(arc(c, 38.0, 135.0, 270.0 * frac), Stroke::new(7.0, col))); }
                painter.circle_filled(c, 28.0, Color32::from_rgb(0x1C, 0x22, 0x28));
                let a = (135.0 + 270.0 * frac).to_radians();
                let dir = Vec2::new(a.cos(), a.sin());
                painter.line_segment([c + dir * 8.0, c + dir * 22.0], Stroke::new(3.0, col));
                fr.centered(c + Vec2::new(0.0, 60.0), vt, 13.0, TEXT);
                fr.centered(c + Vec2::new(0.0, 76.0), label, 11.0, DIM);
                fr.knobs.push((Rect::from_center_size(c, Vec2::splat(80.0)), k));
            }

            // toggles
            let ty = ky + 92.0;
            let mut tx = x0;
            tx = fr.toggle(tx, ty, "Equ", s.eq, Action::Eq);
            tx = fr.toggle(tx, ty, "Tone", s.tone, Action::Tone);
            tx = fr.toggle(tx, ty, "Limit", s.limiter, Action::Limit);
            tx = fr.toggle(tx, ty, "Compr", s.compressor, Action::Compr);
            tx = fr.toggle(tx, ty, if s.current.parametric { "Parametric" } else { "Graphic" }, s.current.parametric, Action::Mode);
            tx += 16.0;
            for (n, l) in [(5, "5"), (10, "10 (ISO)"), (15, "15 (ISO)"), (31, "31 (ISO)")] {
                tx = fr.toggle(tx, ty, l, !s.current.parametric && s.band_count == n, Action::Bands(n));
            }

            // graphic sliders or parametric editor
            let by = ty + 50.0;
            if !s.current.parametric {
                let layout = s.layout();
                let gains = s.current.gains_on(&layout);
                let h = (full.bottom() - by - 50.0).max(120.0);
                let step = w / layout.len() as f32;
                for (i, f) in layout.iter().enumerate() {
                    let cx = x0 + step * (i as f32 + 0.5);
                    let top = by + 18.0;
                    let mid = top + h / 2.0;
                    painter.line_segment([Pos2::new(cx, top), Pos2::new(cx, top + h)], Stroke::new(4.0, TRACK));
                    let kyy = mid - gains[i] / 15.0 * h / 2.0;
                    let col = if s.eq { ACCENT } else { DIM };
                    painter.line_segment([Pos2::new(cx, mid), Pos2::new(cx, kyy)], Stroke::new(4.0, col));
                    painter.rect_filled(Rect::from_center_size(Pos2::new(cx, kyy), Vec2::new(22.0, 10.0)), 3.0, col);
                    fr.centered(Pos2::new(cx, by + 10.0), &format!("{}{:.1}", if gains[i] > 0.05 { "+" } else { "" }, gains[i]), 10.0, TEXT);
                    fr.centered(Pos2::new(cx, top + h + 18.0), &hz(*f), 11.0, DIM);
                    fr.sliders.push((Rect::from_min_size(Pos2::new(cx - step / 2.0, top - 6.0), Vec2::new(step, h + 12.0)), i, mid, h / 2.0));
                }
            } else {
                let mut bx = x0;
                for (i, b) in s.current.bands.iter().enumerate() {
                    bx = fr.toggle(bx, by, &format!("{}: {}", i + 1, hz(b.freq)), i == self.selected, Action::SelectBand(i));
                }
                if s.current.bands.len() < 64 { fr.toggle(bx, by, "+ Add band", false, Action::AddBand); }
                if let Some(b) = s.current.bands.get(self.selected) {
                    let card = Rect::from_min_size(Pos2::new(x0, by + 50.0), Vec2::new(w, 130.0));
                    painter.rect_filled(card, 8.0, SURFACE);
                    fr.text(card.min + Vec2::new(14.0, 28.0), &format!("Band {}", self.selected + 1), 15.0, TEXT);
                    let nx = fr.toggle(card.left() + 110.0, card.top() + 8.0, &format!("Type: {}", FILTER_NAMES[b.kind]), false, Action::CycleType);
                    fr.toggle(nx, card.top() + 8.0, "Delete", false, Action::DeleteBand);
                    fr.text(card.min + Vec2::new(14.0, 76.0),
                        &format!("Frequency {} Hz    Gain {:+.1} dB    Q {:.2}    Channels {}", b.freq.round(), b.gain, b.q, ["L+R", "L", "R"][b.channels]), 14.0, TEXT);
                    fr.text(card.min + Vec2::new(14.0, 102.0), "Drag the band's point on the graph to change its frequency and gain.", 12.0, DIM);
                }
            }

        } else if self.tab == 1 {
            // Volume tab (Android VolumeTab), in three columns
            let cw = (w - 48.0) / 3.0;
            let (c1, c2, c3) = (x0, x0 + cw + 24.0, x0 + 2.0 * (cw + 24.0));
            let top = gr.bottom() + 46.0;
            let mut y = fr.section(c1, top, "Preamp & balance");
            y = fr.hslider(c1, y, cw, 0, &s, true);
            y = fr.hslider(c1, y, cw, 1, &s, true);
            y = fr.section(c1, y + 6.0, "Limiter");
            fr.toggle(c1, y + 4.0, "Limiter", s.limiter, Action::Limit);
            y = fr.hslider(c1, y + 40.0, cw, 2, &s, s.limiter);
            fr.hslider(c1, y, cw, 3, &s, s.limiter);
            let y = fr.section(c2, top, "Compressor");
            fr.toggle(c2, y + 4.0, "Dynamic range compression", s.compressor, Action::Compr);
            let mut y = y + 40.0;
            for id in 4..9 { y = fr.hslider(c2, y, cw, id, &s, s.compressor); }
            let mut y = top + 26.0 + 40.0;
            for id in 9..14 { y = fr.hslider(c3, y, cw, id, &s, s.compressor); }
            fr.toggle(c3, y + 4.0, "Reset to defaults", false, Action::ResetCompr);
        } else if self.tab == 3 {
            // Devices (Android DevicesScreen): the bound preset loads when that output becomes active.
            // Two lists, each with one active device marked by a badge: where the sound goes
            // (Output) and, on Windows, where Power EQ picks it up (Input).
            let active = self.audio.as_ref().map(|a| a.target.clone()).unwrap_or_default();
            let col = x0 + w - 380.0; // the buttons' column
            let mut y = fr.heading(x0, gr.bottom() + 46.0, "Output", "where you hear the sound");
            let mut ids: Vec<String> = self.outputs.iter().map(|o| o.0.clone()).collect();
            ids.extend(self.bindings.keys().filter(|k| !ids.contains(k)).cloned().collect::<Vec<_>>());
            for id in ids {
                let connected = self.outputs.iter().any(|o| o.0 == id);
                let on = id == active;
                fr.text(Pos2::new(x0, y + 18.0), &fr.fit(&self.label(&id), 14.0, col - x0 - 12.0), 14.0, if on { ACCENT } else if connected { TEXT } else { DIM });
                let sub = match (self.bindings.get(&id), connected) {
                    (Some(p), true) => format!("Preset: {p}"),
                    (Some(p), false) => format!("Not connected · Preset: {p}"),
                    (None, true) => "No preset assigned".into(),
                    (None, false) => "Not connected".into(),
                };
                fr.text(Pos2::new(x0, y + 35.0), &sub, 12.0, DIM);
                let mut bx = if on {
                    fr.badge(col, y + 6.0, "Playing")
                } else if connected && self.audio.is_ok() {
                    fr.toggle(col, y + 6.0, "Play here", false, Action::PlayOn(id.clone()))
                } else { col + 92.0 };
                bx = bx.max(col + 92.0);
                bx = fr.toggle(bx, y + 6.0, "Assign current preset", false, Action::Bind(id.clone()));
                if self.bindings.contains_key(&id) { fr.toggle(bx, y + 6.0, "Clear", false, Action::Unbind(id.clone())); }
                y += 46.0;
            }
            if !self.inputs.is_empty() {
                let source = self.audio.as_ref().map(|a| a.source.clone()).unwrap_or_default();
                let mut y = fr.heading(x0, y + 12.0, "Input", "where Power EQ picks up the sound apps play");
                for (id, label) in self.inputs.clone() {
                    let on = id == source;
                    fr.text(Pos2::new(x0, y + 22.0), &fr.fit(&label, 14.0, col - x0 - 12.0), 14.0, if on { ACCENT } else { TEXT });
                    if on { fr.badge(col, y + 4.0, "Listening"); }
                    else if self.audio.is_ok() { fr.toggle(col, y + 4.0, "Listen here", false, Action::ListenTo(id)); }
                    y += 38.0;
                }
            }
        } else {
            fr.section(x0, gr.bottom() + 46.0, "Reverb");
            fr.text(Pos2::new(x0, gr.bottom() + 96.0), "Reverb isn't available on desktop yet: Android uses the phone's built-in reverb effect, which has no desktop equivalent.", 13.0, DIM);
        }

        // ---------- input ----------
        let (pressed, down, pos) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.interact_pos()));
        let (pressed, down) = if self.naming.is_some() { (false, false) } else { (pressed, down) };
        let Frame { hits, knobs, sliders, hsliders, .. } = fr;
        if pressed {
            if let Some(p) = pos {
                self.drag = Drag::None;
                if let Some(&(_, id)) = hsliders.iter().find(|(r, _)| r.contains(p)) {
                    self.drag = Drag::HSlider(id);
                    self.set_hslider(id, &hsliders, p.x);
                } else if let Some(&(_, k)) = knobs.iter().find(|(r, _)| r.contains(p)) {
                    let v = [s.current.bass, s.current.treble, s.current.preamp][k];
                    self.drag = Drag::Knob(k, p.y, v);
                } else if let Some(&(_, i, _, _)) = sliders.iter().find(|(r, ..)| r.contains(p)) {
                    self.drag = Drag::Slider(i);
                } else if gr.contains(p) && s.current.parametric && !s.current.bands.is_empty() {
                    let i = (0..s.current.bands.len()).min_by(|&a, &b| {
                        let d = |j: usize| { let bb = &s.current.bands[j]; Pos2::new(gx(bb.freq as f64, gr), gy(bb.gain as f64, gr)).distance_sq(p) };
                        d(a).total_cmp(&d(b))
                    }).unwrap_or(0);
                    self.selected = i;
                    self.drag = Drag::Point(i);
                } else if let Some(idx) = hits.iter().rposition(|(r, _)| r.contains(p)) {
                    let (_, a) = hits.into_iter().nth(idx).unwrap();
                    self.act(a);
                }
            }
        }
        if down {
            if let Some(p) = pos {
                match self.drag {
                    Drag::Slider(i) => {
                        if let Some(&(_, _, mid, half)) = sliders.iter().find(|(_, j, ..)| *j == i) {
                            self.set_graphic_gain(i, (mid - p.y) / half * 15.0);
                        }
                    }
                    Drag::Knob(k, y0, v0) => {
                        let (mn, mx) = [(0.0, BASS_MAX_DB), (0.0, TREBLE_MAX_DB), (-15.0, 15.0)][k];
                        let v = (v0 + (y0 - p.y) / 200.0 * (mx - mn)).clamp(mn, mx);
                        match k { 0 => self.s.current.bass = v, 1 => self.s.current.treble = v, _ => self.s.current.preamp = v }
                        self.s.modified = true;
                    }
                    Drag::Point(i) => {
                        let t = ((p.x - gr.left()) / gr.width()).clamp(0.0, 1.0) as f64;
                        let f = (F_MIN * ((F_MAX / F_MIN).ln() * t).exp()).round() as f32;
                        let g = (((gr.center().y - p.y) / (gr.height() / 2.0)) * 15.0).clamp(-15.0, 15.0);
                        if let Some(b) = self.s.current.bands.get_mut(i) { b.freq = f; b.gain = (g * 10.0).round() / 10.0; }
                        self.s.modified = true;
                    }
                    Drag::HSlider(id) => self.set_hslider(id, &hsliders, p.x),
                    Drag::None => {}
                }
            }
        } else {
            self.drag = Drag::None;
        }
    }
}

impl Drop for App {
    fn drop(&mut self) { if self.dirty && self.shot.is_none() { self.save_state(); } }
}

/// Set by the Quit button or a "quit" message: stop audio and exit instead of running in the background.
static QUIT: AtomicBool = AtomicBool::new(false);
/// Set when Power EQ is launched again while running: show the window.
static SHOW: AtomicBool = AtomicBool::new(false);
/// Local port a second launch uses to reach the running one.
const PORT: u16 = 47391;
const HELLO: &str = "power-eq";

/// Become the running copy, or tell the running copy to show itself. Returns false when another
/// Power EQ took the message (this launch should exit).
fn single_instance() -> bool {
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    match TcpListener::bind(("127.0.0.1", PORT)) {
        Ok(l) => {
            std::thread::spawn(move || for c in l.incoming().flatten() {
                let mut c = c;
                let _ = writeln!(c, "{HELLO}");
                let mut line = String::new();
                let _ = BufReader::new(&c).read_line(&mut line);
                match line.trim() { "show" => SHOW.store(true, Ordering::SeqCst), "quit" => QUIT.store(true, Ordering::SeqCst), _ => {} }
            });
            true
        }
        Err(_) => {
            // Something holds the port: only hand over if it's really Power EQ.
            let Ok(mut c) = TcpStream::connect(("127.0.0.1", PORT)) else { return true };
            let _ = c.set_read_timeout(Some(Duration::from_secs(2)));
            let mut line = String::new();
            if BufReader::new(&c).read_line(&mut line).is_ok() && line.trim() == HELLO {
                let msg = if std::env::args().any(|a| a == "--quit") { "quit" } else { "show" };
                let _ = writeln!(c, "{msg}");
                return false;
            }
            true
        }
    }
}

/// The window: a view of the App, which outlives it while Power EQ runs in the background.
struct Window(Arc<Mutex<App>>);

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) { self.0.lock().unwrap().frame(ui); }
}

impl App {
    /// Background work, run on its own thread (a hidden Wayland window may stop drawing): follow the output device, save.
    fn tick(&mut self) {
        if tray::TOGGLE.swap(false, Ordering::SeqCst) { self.s.enabled = !self.s.enabled; }
        // Settings can change without a window (tray, device presets): apply them here too.
        self.sync_audio();
        let now = (self.s.enabled, format!("{}{}", self.s.current.name, if self.s.modified { " *" } else { "" }));
        if self.tray_state.as_ref() != Some(&now) {
            if let Some(t) = &self.tray { t.set(now.0, &now.1); }
            self.tray_state = Some(now);
        }
        if self.polled_at.elapsed() >= Duration::from_secs(1) {
            self.polled_at = Instant::now();
            if let Some(id) = self.audio.as_mut().ok().and_then(|a| a.poll()) { self.outputs = audio::outputs(); self.on_device(&id); }
            if self.tab == 3 { self.outputs = audio::outputs(); self.inputs = audio::inputs(); }
        }
        if self.dirty && self.shot.is_none() && self.saved_at.elapsed() >= Duration::from_secs(1) { self.save_state(); }
    }

    /// The Presets page (Android PresetsScreen): back arrow and title, a search box, filter chips
    /// (User, Built-in, Graphic, Parametric) and the list. Picking a preset, the back arrow or
    /// Escape returns to the equalizer; Enter picks the first match.
    fn presets_page(&mut self, ui: &mut egui::Ui) {
        let Some(mut pk) = self.picker.take() else { return };
        ui.painter().rect_filled(ui.max_rect(), 0.0, BG);
        let (mut pick, mut keep, mut delete) = (None, true, None);

        // top bar
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            let (r, resp) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
            let c = r.center();
            let col = if resp.hovered() { ACCENT } else { TEXT };
            ui.painter().add(Shape::line(vec![c + Vec2::new(4.0, -8.0), c + Vec2::new(-4.0, 0.0), c + Vec2::new(4.0, 8.0)], Stroke::new(2.5, col)));
            if resp.clicked() { keep = false; }
            ui.label(egui::RichText::new("Presets").size(20.0).color(TEXT));
        });

        // search
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            let r = ui.add(egui::TextEdit::singleline(&mut pk.query).hint_text("Search").font(FontId::proportional(15.0))
                .margin(egui::Margin::symmetric(10, 8)).background_color(SURFACE).desired_width(ui.available_width() - 12.0));
            if !pk.focused { r.request_focus(); pk.focused = true; }
        });

        // filter chips
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.spacing_mut().item_spacing.x = 6.0;
            for (i, label) in ["User", "Built-in", "Graphic", "Parametric"].into_iter().enumerate() {
                let on = pk.filters[i];
                let chip = egui::Button::new(egui::RichText::new(label).size(13.0).color(if on { Color32::BLACK } else { TEXT }))
                    .fill(if on { ACCENT } else { Color32::TRANSPARENT })
                    .stroke(Stroke::new(1.0, if on { ACCENT } else { Color32::from_white_alpha(80) }))
                    .corner_radius(6.0).min_size(Vec2::new(0.0, 30.0));
                if ui.add(chip).clicked() { pk.filters[i] = !on; }
            }
        });

        let q = pk.query.trim().to_lowercase();
        let f = pk.filters;
        let items: Vec<usize> = (0..self.presets.len()).filter(|&i| {
            let p = &self.presets[i];
            (if p.built_in { f[1] } else { f[0] }) && (if p.parametric { f[3] } else { f[2] })
                && (q.is_empty() || p.name.to_lowercase().contains(&q))
        }).collect();
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) { pick = items.first().copied(); }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) { keep = false; }

        // list: name, then "kind · type · assigned: devices", divided rows
        ui.add_space(8.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let w = ui.available_width();
            for &i in &items {
                let p = &self.presets[i];
                let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::click());
                if resp.hovered() { ui.painter().rect_filled(r, 0.0, SURFACE); }
                let on = i == self.s.preset_index;
                let kind = if p.built_in { "Built-in" } else { "User" };
                let ty = if p.parametric { format!("Parametric · {} bands", p.bands.len()) } else { "Graphic".into() };
                let bound: Vec<String> = self.bindings.iter().filter(|(_, n)| **n == p.name).map(|(id, _)| self.label(id)).collect();
                let sub = if bound.is_empty() { format!("{kind} · {ty}") } else { format!("{kind} · {ty} · assigned: {}", bound.join(", ")) };
                ui.painter().text(r.left_top() + Vec2::new(16.0, 8.0), Align2::LEFT_TOP, &p.name, FontId::proportional(15.0), if on { ACCENT } else { TEXT });
                ui.painter().text(r.left_top() + Vec2::new(16.0, 30.0), Align2::LEFT_TOP, sub, FontId::proportional(11.0), DIM);
                ui.painter().line_segment([r.left_bottom(), r.right_bottom()], Stroke::new(1.0, TRACK));
                // User presets can be deleted here: the first click asks, the second deletes.
                if !p.built_in {
                    let asking = pk.confirm == Some(i);
                    let (label, col) = if asking { ("Delete? Click again", DANGER) } else { ("Delete", TEXT) };
                    let galley_w = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.0), col).size().x;
                    let br = Rect::from_min_size(Pos2::new(r.right() - galley_w - 40.0, r.center().y - 15.0), Vec2::new(galley_w + 24.0, 30.0));
                    // Painted and hit-tested in place, so the row keeps its height.
                    let br_resp = ui.interact(br, ui.scope_id().with(("preset-delete", i)), Sense::click());
                    let edge = if asking { DANGER } else if br_resp.hovered() { ACCENT } else { Color32::from_white_alpha(80) };
                    ui.painter().rect_stroke(br, 6.0, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
                    ui.painter().text(br.center(), Align2::CENTER_CENTER, label, FontId::proportional(13.0), col);
                    if br_resp.clicked() { if asking { delete = Some(i); } else { pk.confirm = Some(i); } }
                }
                if resp.clicked() { pick = Some(i); }
            }
        });

        if let Some(i) = delete { self.delete_preset(i); pk.confirm = None; }
        if let Some(i) = pick { self.act(Action::Preset(i)); keep = false; }
        if keep { self.picker = Some(pk); }
    }

    fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if QUIT.load(Ordering::SeqCst) { ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
        if SHOW.swap(false, Ordering::SeqCst) { ctx.send_viewport_cmd(egui::ViewportCommand::Focus); }
        if self.picker.is_some() { self.presets_page(ui); } else { self.paint(ui); }
        self.sync_audio();

        if let Some(mut name) = self.naming.take() {
            let (mut keep, mut save) = (true, false);
            egui::Window::new("Save preset").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(&ctx, |ui| {
                let r = ui.text_edit_singleline(&mut name);
                r.request_focus();
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { save = true; }
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() { save = true; }
                    if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) { keep = false; }
                });
            });
            if save { self.save_preset(&name); } else if keep { self.naming = Some(name); }
        }

        if self.shot.is_none() { ctx.request_repaint_after(Duration::from_secs(1)); }

        // Screenshot mode: draw ~120 frames, save the window picture, exit.
        if let Some(path) = self.shot.clone() {
            self.frames += 1;
            if self.frames >= 120 && !self.shot_requested {
                self.shot_requested = true;
                let done = self.shot_done.clone();
                let ctx2 = ctx.clone();
                ctx.request_screenshot(move |img| {
                    let [w, h] = img.size;
                    let mut buf = Vec::with_capacity(w * h * 4);
                    for p in &img.pixels { buf.extend_from_slice(&[p.r(), p.g(), p.b(), 255]); }
                    if let Some(parent) = path.parent() { let _ = std::fs::create_dir_all(parent); }
                    match image::save_buffer(&path, &buf, w as u32, h as u32, image::ColorType::Rgba8) {
                        Ok(()) => eprintln!("Saved screenshot {} ({w}x{h})", path.display()),
                        Err(e) => eprintln!("Could not save screenshot: {e}"),
                    }
                    done.store(true, Ordering::SeqCst);
                    ctx2.request_repaint();
                });
            }
            if self.shot_done.load(Ordering::SeqCst) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ctx.request_repaint();
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let shot = arg("--screenshot").map(PathBuf::from);
    let output = arg("--output");
    let input = arg("--input");

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([880.0, 760.0])
        .with_min_inner_size([650.0, 700.0])
        .with_title("Power EQ")
        .with_app_id("power-eq") // matches power-eq.desktop, so the desktop shows its icon
        .with_icon(Arc::new(egui::IconData { rgba: tray::icon_rgba(64), width: 64, height: 64 }));
    if shot.is_some() {
        // Don't take focus from whatever the person is doing.
        viewport = viewport.with_active(false);
        #[cfg(windows)]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    #[cfg(target_os = "macos")]
    if shot.is_some() {
        options.event_loop_builder = Some(Box::new(|b| {
            use eframe::winit::platform::macos::EventLoopBuilderExtMacOS;
            b.with_activate_ignoring_other_apps(false);
        }));
    }
    if shot.is_none() && !single_instance() { return; }
    // --quit with no Power EQ running: nothing to stop, so don't start one.
    if args.iter().any(|a| a == "--quit") { return; }
    let background = shot.is_none();
    let app = Arc::new(Mutex::new(App::new(shot, output, input)));
    let ticker = background.then(|| {
        let app = app.clone();
        std::thread::spawn(move || while !QUIT.load(Ordering::SeqCst) {
            app.lock().unwrap().tick();
            std::thread::sleep(Duration::from_millis(250));
        })
    });
    loop {
        let win = app.clone();
        if let Err(e) = eframe::run_native("Power EQ", options.clone(), Box::new(move |_cc| Ok(Box::new(Window(win))))) {
            eprintln!("Power EQ could not open its window: {e}");
            break;
        }
        if !background || QUIT.load(Ordering::SeqCst) { break; }
        // Window closed: keep processing audio until Power EQ is launched again or told to quit.
        while !SHOW.swap(false, Ordering::SeqCst) && !QUIT.load(Ordering::SeqCst) { std::thread::sleep(Duration::from_millis(250)); }
        if QUIT.load(Ordering::SeqCst) { break; }
    }
    QUIT.store(true, Ordering::SeqCst);
    if let Some(t) = ticker { let _ = t.join(); }
    drop(app); // saves and gives the output back
}
