//! Power EQ — desktop preview of the Power EQ Android app (github.com/nutthawutkongsopa/power-eq-android).
//! Same curves, presets and controls as the phone's main screen; no audio processing.
//!
//!   power-eq-desktop                     open the preview
//!   power-eq-desktop --screenshot a.png  draw ~120 frames, save the window picture, exit

mod dsp;
mod presets;

use dsp::*;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const BG: Color32 = Color32::from_rgb(0x07, 0x09, 0x0B);
const SURFACE: Color32 = Color32::from_rgb(0x10, 0x14, 0x18);
const TRACK: Color32 = Color32::from_rgb(0x1A, 0x20, 0x26);
const ACCENT: Color32 = Color32::from_rgb(0x22, 0xC3, 0xE6);
const SECOND: Color32 = Color32::from_rgb(0xFF, 0x8A, 0x3D);
const TEXT: Color32 = Color32::from_rgb(0xE8, 0xEC, 0xEF);
const DIM: Color32 = Color32::from_rgb(0x8A, 0x94, 0x9C);
const SIDE_W: f32 = 250.0;

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    Slider(usize),
    Knob(usize, f32, f32), // which, start y, start value
    Point(usize),
}

enum Action {
    Preset(usize),
    Power,
    Eq,
    Tone,
    Limit,
    Compr,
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
    scroll: usize,
    selected: usize,
    drag: Drag,
    shot: Option<PathBuf>,
    frames: u32,
    shot_requested: bool,
    shot_done: Arc<AtomicBool>,
}

impl App {
    fn new(shot: Option<PathBuf>) -> Self {
        let presets = presets::all();
        let flat = presets.iter().position(|p| p.name == "Flat").unwrap_or(0);
        App {
            s: Settings {
                enabled: true, eq: true, tone: true, limiter: true, compressor: false,
                band_count: 10, graphic_envelope: true, parametric_envelope: false,
                bass_freq: 90.0, bass_q: 0.8, treble_freq: 10000.0, treble_q: 0.6,
                current: presets[flat].clone(), preset_index: flat, modified: false,
            },
            presets, scroll: 0, selected: 0, drag: Drag::None,
            shot, frames: 0, shot_requested: false, shot_done: Arc::new(AtomicBool::new(false)),
        }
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
            Action::Power => self.s.enabled = !self.s.enabled,
            Action::Eq => self.s.eq = !self.s.eq,
            Action::Tone => self.s.tone = !self.s.tone,
            Action::Limit => self.s.limiter = !self.s.limiter,
            Action::Compr => self.s.compressor = !self.s.compressor,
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
}

impl<'a> Frame<'a> {
    fn text(&self, pos: Pos2, s: &str, size: f32, c: Color32) -> Rect {
        self.p.text(pos, Align2::LEFT_BOTTOM, s, FontId::proportional(size), c)
    }
    fn centered(&self, pos: Pos2, s: &str, size: f32, c: Color32) {
        self.p.text(pos, Align2::CENTER_BOTTOM, s, FontId::proportional(size), c);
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
        let mut fr = Frame { p: &painter, hits: Vec::new(), knobs: Vec::new(), sliders: Vec::new() };
        let s = self.s.clone();

        // sidebar with presets
        painter.rect_filled(Rect::from_min_size(full.min, Vec2::new(SIDE_W, full.height())), 0.0, SURFACE);
        fr.text(full.min + Vec2::new(16.0, 40.0), "Presets", 18.0, TEXT);
        let mut y = full.top() + 56.0;
        for (i, p) in self.presets.iter().enumerate().skip(self.scroll) {
            if y + 44.0 > full.bottom() { break; }
            let r = Rect::from_min_size(Pos2::new(full.left(), y), Vec2::new(SIDE_W, 44.0));
            let active = i == s.preset_index;
            if active { painter.rect_filled(r, 0.0, TRACK); }
            fr.text(Pos2::new(16.0, y + 22.0), &p.name, 14.0, if active { ACCENT } else { TEXT });
            fr.text(Pos2::new(16.0, y + 39.0), &format!("Built-in · {}", if p.parametric { "Parametric" } else { "Graphic" }), 11.0, DIM);
            fr.hits.push((r, Action::Preset(i)));
            y += 44.0;
        }

        // top bar
        let x0 = full.left() + SIDE_W + 16.0;
        let w = full.right() - 16.0 - x0;
        let pc = Pos2::new(x0 + 20.0, full.top() + 34.0);
        let pcol = if s.enabled { ACCENT } else { DIM };
        painter.add(Shape::line(arc(pc, 14.0, -60.0, 300.0), Stroke::new(3.5, pcol)));
        painter.line_segment([pc - Vec2::new(0.0, 18.0), pc - Vec2::new(0.0, 4.0)], Stroke::new(3.5, pcol));
        fr.hits.push((Rect::from_center_size(pc, Vec2::splat(40.0)), Action::Power));
        fr.text(Pos2::new(x0 + 56.0, full.top() + 40.0), &format!("{}{}", s.current.name, if s.modified { " *" } else { "" }), 22.0, TEXT);
        let mode = if s.current.parametric { format!("Parametric · {} bands", s.current.bands.len()) } else { format!("Graphic · {} bands", s.layout().len()) };
        fr.text(Pos2::new(x0 + 56.0, full.top() + 60.0), &format!("{mode} · Desktop preview of the Android app"), 12.0, DIM);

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

        // knobs
        let ky = gr.bottom() + 64.0;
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

        // ---------- input ----------
        let (pressed, down, pos, scroll) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.interact_pos(), i.smooth_scroll_delta.y));
        if let Some(p) = pos {
            if p.x < SIDE_W && scroll.abs() > 0.5 {
                let max = self.presets.len().saturating_sub(10);
                self.scroll = if scroll < 0.0 { (self.scroll + 1).min(max) } else { self.scroll.saturating_sub(1) };
            }
        }
        let Frame { hits, knobs, sliders, .. } = fr;
        if pressed {
            if let Some(p) = pos {
                self.drag = Drag::None;
                if let Some(&(_, k)) = knobs.iter().find(|(r, _)| r.contains(p)) {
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
                    Drag::None => {}
                }
            }
        } else {
            self.drag = Drag::None;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.paint(ui);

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
    let shot = args.iter().position(|a| a == "--screenshot").and_then(|i| args.get(i + 1)).map(PathBuf::from);

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1120.0, 760.0])
        .with_min_inner_size([900.0, 640.0])
        .with_title("Power EQ — desktop preview");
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
    if let Err(e) = eframe::run_native("Power EQ", options, Box::new(move |_cc| Ok(Box::new(App::new(shot))))) {
        eprintln!("Power EQ preview could not open its window: {e}");
        std::process::exit(1);
    }
}
