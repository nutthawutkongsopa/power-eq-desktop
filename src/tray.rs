//! Tray icon: click (or "Show Power EQ") opens the window, "Equalizer on" switches the EQ,
//! "Quit" stops Power EQ. Linux: StatusNotifierItem over D-Bus (KDE, and GNOME with the
//! AppIndicator extension). Windows: notification-area icon on its own message-loop thread.

use std::sync::atomic::{AtomicBool, Ordering};

/// Set by the tray: switch the EQ on/off (the background tick applies it).
pub static TOGGLE: AtomicBool = AtomicBool::new(false);

fn show() { crate::SHOW.store(true, Ordering::SeqCst); }
fn quit() { crate::QUIT.store(true, Ordering::SeqCst); }

/// 32x32 RGBA: four EQ bars in the app's accent colour.
fn rgba() -> (Vec<u8>, u32) {
    const N: u32 = 32;
    let heights = [14, 26, 18, 22];
    let mut px = vec![0u8; (N * N * 4) as usize];
    for (i, h) in heights.iter().enumerate() {
        let x0 = 3 + i as u32 * 7;
        for y in (N - 3 - h)..(N - 3) {
            for x in x0..x0 + 5 {
                let o = ((y * N + x) * 4) as usize;
                px[o..o + 4].copy_from_slice(&[0x22, 0xC3, 0xE6, 0xFF]);
            }
        }
    }
    (px, N)
}

pub use imp::{start, Tray};

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use ksni::blocking::TrayMethods;

    struct Sni { enabled: bool, preset: String }

    impl ksni::Tray for Sni {
        fn id(&self) -> String { "power-eq".into() }
        fn title(&self) -> String { "Power EQ".into() }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            let (px, n) = rgba();
            // ksni wants ARGB.
            let data = px.chunks_exact(4).flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
            vec![ksni::Icon { width: n as i32, height: n as i32, data }]
        }
        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip { title: "Power EQ".into(), description: format!("{} \u{b7} {}", self.preset, if self.enabled { "on" } else { "off" }), ..Default::default() }
        }
        fn activate(&mut self, _x: i32, _y: i32) { show(); }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            use ksni::menu::*;
            vec![
                StandardItem { label: "Show Power EQ".into(), activate: Box::new(|_: &mut Self| show()), ..Default::default() }.into(),
                CheckmarkItem { label: "Equalizer on".into(), checked: self.enabled, activate: Box::new(|_: &mut Self| TOGGLE.store(true, Ordering::SeqCst)), ..Default::default() }.into(),
                MenuItem::Separator,
                StandardItem { label: "Quit".into(), activate: Box::new(|_: &mut Self| quit()), ..Default::default() }.into(),
            ]
        }
    }

    pub struct Tray(ksni::blocking::Handle<Sni>);

    /// None when the desktop has no tray (the window then is the only way in).
    pub fn start() -> Option<Tray> {
        match (Sni { enabled: true, preset: String::new() }).spawn() {
            Ok(h) => Some(Tray(h)),
            Err(e) => { eprintln!("no tray icon: {e}"); None }
        }
    }

    impl Tray {
        pub fn set(&self, enabled: bool, preset: &str) {
            self.0.update(|t| { t.enabled = enabled; t.preset = preset.to_string(); });
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::sync::Mutex;
    use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, TrayIconBuilder, TrayIconEvent};
    use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, SetTimer, TranslateMessage, MSG};

    /// Latest state for the tray thread to show: (enabled, preset).
    static STATE: Mutex<(bool, String)> = Mutex::new((true, String::new()));

    pub struct Tray;

    pub fn start() -> Option<Tray> {
        std::thread::spawn(|| {
            let show_item = MenuItem::new("Show Power EQ", true, None);
            let on_item = CheckMenuItem::new("Equalizer on", true, true, None);
            let quit_item = MenuItem::new("Quit", true, None);
            let menu = Menu::new();
            let _ = menu.append_items(&[&show_item, &on_item, &PredefinedMenuItem::separator(), &quit_item]);
            let (px, n) = rgba();
            let tray = match TrayIconBuilder::new().with_menu(Box::new(menu)).with_tooltip("Power EQ")
                .with_icon(Icon::from_rgba(px, n, n).expect("icon")).build() {
                Ok(t) => t,
                Err(e) => { eprintln!("no tray icon: {e}"); return; }
            };
            let (show_id, on_id, quit_id) = (show_item.id().clone(), on_item.id().clone(), quit_item.id().clone());
            MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
                if e.id == show_id { show() } else if e.id == on_id { TOGGLE.store(true, Ordering::SeqCst) } else if e.id == quit_id { quit() }
            })));
            TrayIconEvent::set_event_handler(Some(|e: TrayIconEvent| {
                if let TrayIconEvent::Click { button: MouseButton::Left, .. } = e { show() }
            }));
            // A thread timer wakes the loop twice a second to refresh the checkmark and tooltip.
            unsafe { SetTimer(std::ptr::null_mut(), 0, 500, None) };
            let mut msg: MSG = unsafe { std::mem::zeroed() };
            while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
                unsafe { TranslateMessage(&msg); DispatchMessageW(&msg); }
                let (on, preset) = STATE.lock().unwrap().clone();
                on_item.set_checked(on);
                let _ = tray.set_tooltip(Some(format!("Power EQ \u{b7} {preset} \u{b7} {}", if on { "on" } else { "off" })));
            }
        });
        Some(Tray)
    }

    impl Tray {
        pub fn set(&self, enabled: bool, preset: &str) { *STATE.lock().unwrap() = (enabled, preset.to_string()); }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    pub struct Tray;
    pub fn start() -> Option<Tray> { None }
    impl Tray { pub fn set(&self, _: bool, _: &str) {} }
}
