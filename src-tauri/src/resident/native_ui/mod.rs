//! Resident surface abstraction shared by the WebView and native egui backends.
//!
//! Panel and floating-monitor orchestration stays backend-neutral: callers
//! ask a `Surface` for geometry, visibility, and focus, and each variant
//! forwards to tao/WebView2 or to the dedicated winit/Win32 thread.

mod surface;

#[cfg(windows)]
mod fonts;
#[cfg(windows)]
mod labels;
#[cfg(windows)]
mod monitor;
#[cfg(windows)]
mod panel;
#[cfg(windows)]
mod runner;
#[cfg(windows)]
mod theme;
#[cfg(windows)]
pub(crate) mod win32;

use tauri::Manager;

pub use surface::{MonitorInfo, Surface};

#[cfg(windows)]
pub(crate) use monitor::prepare as prepare_monitor;
#[cfg(windows)]
pub(crate) use panel::prepare as prepare_panel;

/// Registry of live native surfaces, keyed by their resident labels.
static SURFACES: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<&'static str, Surface>>,
> = std::sync::OnceLock::new();

fn registry() -> &'static std::sync::Mutex<std::collections::HashMap<&'static str, Surface>> {
    SURFACES.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

pub fn register(label: &'static str, surface: Surface) {
    registry()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(label, surface);
}

pub fn unregister(label: &'static str) {
    registry()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .remove(label);
}

/// Resolve a resident surface: the native egui window when it exists,
/// otherwise the WebView window for the same label.
pub fn surface_for(app: &tauri::AppHandle, label: &str) -> Option<Surface> {
    if let Some(surface) = registry()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(label)
        .cloned()
    {
        return Some(surface);
    }
    app.get_webview_window(label)
        .map(|window| Surface::Webview(Box::new(window)))
}
