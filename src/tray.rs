//! System tray icon with a context menu.
//!
//! The tray is available on Windows and macOS.  On Linux, `TrayState::new()`
//! always returns `None` — the rest of the app functions normally without it.
//! Linux support requires GTK3 + libappindicator system libraries and is
//! deferred until those can be added to the CI build matrix.

/// Actions the GUI should take in response to tray events.
pub enum TrayAction {
    ShowWindow,
    StartProxy,
    StopProxy,
    RestartProxy,
    Quit,
}

// ---------------------------------------------------------------------------
// Windows + macOS: real implementation
// ---------------------------------------------------------------------------

#[cfg(any(target_os = "windows", target_os = "macos"))]
mod platform {
    use tray_icon::{
        menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
        Icon, TrayIcon, TrayIconBuilder, TrayIconEvent,
    };

    pub struct InnerTray {
        _icon: TrayIcon,
        id_show: tray_icon::menu::MenuId,
        id_start: tray_icon::menu::MenuId,
        id_stop: tray_icon::menu::MenuId,
        id_restart: tray_icon::menu::MenuId,
        id_quit: tray_icon::menu::MenuId,
    }

    impl InnerTray {
        pub fn build() -> anyhow::Result<Self> {
            let show = MenuItem::new("Show Window", true, None);
            let start = MenuItem::new("Start Proxy", true, None);
            let stop = MenuItem::new("Stop Proxy", true, None);
            let restart = MenuItem::new("Restart Proxy", true, None);
            let quit = MenuItem::new("Quit", true, None);

            let id_show = show.id().clone();
            let id_start = start.id().clone();
            let id_stop = stop.id().clone();
            let id_restart = restart.id().clone();
            let id_quit = quit.id().clone();

            let menu = Menu::new();
            menu.append_items(&[
                &show,
                &PredefinedMenuItem::separator(),
                &start,
                &stop,
                &restart,
                &PredefinedMenuItem::separator(),
                &quit,
            ])?;

            let icon = grey_icon();
            let tray = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_tooltip("llm-manager — Stopped")
                .with_icon(icon)
                .build()?;

            Ok(Self {
                _icon: tray,
                id_show,
                id_start,
                id_stop,
                id_restart,
                id_quit,
            })
        }

        pub fn poll(&self) -> Vec<super::TrayAction> {
            let mut out = Vec::new();

            while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
                if matches!(ev, TrayIconEvent::Click { .. }) {
                    out.push(super::TrayAction::ShowWindow);
                }
            }

            while let Ok(ev) = MenuEvent::receiver().try_recv() {
                let id = &ev.id;
                if id == &self.id_show {
                    out.push(super::TrayAction::ShowWindow);
                } else if id == &self.id_start {
                    out.push(super::TrayAction::StartProxy);
                } else if id == &self.id_stop {
                    out.push(super::TrayAction::StopProxy);
                } else if id == &self.id_restart {
                    out.push(super::TrayAction::RestartProxy);
                } else if id == &self.id_quit {
                    out.push(super::TrayAction::Quit);
                }
            }

            out
        }

        pub fn update(&self, running: bool, model_count: usize) {
            let icon = if running { green_icon() } else { grey_icon() };
            let _ = self._icon.set_icon(Some(icon));
            let tooltip = if running {
                format!("llm-manager — Running ({model_count} model{})", if model_count == 1 { "" } else { "s" })
            } else {
                "llm-manager — Stopped".to_string()
            };
            let _ = self._icon.set_tooltip(Some(tooltip));
        }
    }

    fn green_icon() -> Icon {
        circle_icon(0x00, 0xC0, 0x50)
    }

    fn grey_icon() -> Icon {
        circle_icon(0x80, 0x80, 0x80)
    }

    fn circle_icon(r: u8, g: u8, b: u8) -> Icon {
        const SIZE: usize = 16;
        let center = SIZE as f32 / 2.0;
        let radius = center - 1.5;
        let mut rgba = vec![0u8; SIZE * SIZE * 4];
        for y in 0..SIZE {
            for x in 0..SIZE {
                let dx = x as f32 + 0.5 - center;
                let dy = y as f32 + 0.5 - center;
                let dist = (dx * dx + dy * dy).sqrt();
                let alpha = if dist < radius - 0.5 {
                    255u8
                } else if dist < radius + 0.5 {
                    ((radius + 0.5 - dist) * 255.0) as u8
                } else {
                    0
                };
                let i = (y * SIZE + x) * 4;
                rgba[i] = r;
                rgba[i + 1] = g;
                rgba[i + 2] = b;
                rgba[i + 3] = alpha;
            }
        }
        Icon::from_rgba(rgba, SIZE as u32, SIZE as u32).expect("valid icon dimensions")
    }
}

// ---------------------------------------------------------------------------
// Public uniform wrapper
// ---------------------------------------------------------------------------

/// Manages the system tray icon and its context menu.
///
/// On Linux this is a zero-sized no-op; `new()` always returns `None`.
pub struct TrayState(
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    platform::InnerTray,
    // On Linux: unit tuple field keeps the struct non-zero-sized for clarity
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    (),
);

impl TrayState {
    /// Attempt to create the system tray icon.  Returns `None` on unsupported
    /// platforms or if tray creation fails (e.g. no system tray available).
    pub fn new() -> Option<Self> {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            platform::InnerTray::build().ok().map(Self)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        None
    }

    /// Drain pending tray and menu events, returning actions for the GUI.
    pub fn poll(&self) -> Vec<TrayAction> {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            self.0.poll()
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        Vec::new()
    }

    /// Update the tray icon color and tooltip to reflect proxy state.
    pub fn update(&self, running: bool, model_count: usize) {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            self.0.update(running, model_count);
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let _ = (running, model_count);
        }
    }
}
