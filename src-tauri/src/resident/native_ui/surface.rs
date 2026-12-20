//! One resident surface handle shared by the WebView and native egui backends.
//!
//! Panel and floating-monitor orchestration stays backend-neutral: callers
//! ask a `Surface` for geometry, visibility, and focus, and each variant
//! forwards to tao/WebView2 or to the dedicated winit/Win32 thread.

use tauri::{Manager, PhysicalPosition, PhysicalSize};

/// A desktop rectangle in physical pixels, matching tao's monitor reports.
#[derive(Debug, Clone)]
pub struct MonitorInfo {
    pub name: String,
    pub position: (i32, i32),
    pub size: (u32, u32),
    pub work_area: (i32, i32, u32, u32),
    pub scale_factor: f64,
}

impl MonitorInfo {}

#[derive(Clone)]
pub enum Surface {
    Webview(Box<tauri::WebviewWindow>),
    #[cfg(windows)]
    Native(super::runner::NativeHandle),
}

impl Surface {
    pub fn app_handle(&self) -> tauri::AppHandle {
        match self {
            Self::Webview(window) => window.app_handle().clone(),
            #[cfg(windows)]
            Self::Native(handle) => handle.app.clone(),
        }
    }

    pub fn is_visible(&self) -> tauri::Result<bool> {
        match self {
            Self::Webview(window) => window.is_visible(),
            #[cfg(windows)]
            Self::Native(handle) => Ok(handle.is_visible()),
        }
    }

    pub fn hide(&self) -> tauri::Result<()> {
        match self {
            Self::Webview(window) => window.hide(),
            #[cfg(windows)]
            Self::Native(handle) => {
                handle.show_window(false);
                Ok(())
            }
        }
    }

    /// Reveal without taking foreground focus, matching SW_SHOWNOACTIVATE.
    pub fn show_no_activate(&self) -> tauri::Result<()> {
        match self {
            Self::Webview(window) => window.show(),
            #[cfg(windows)]
            Self::Native(handle) => {
                handle.show_window(true);
                Ok(())
            }
        }
    }

    pub fn set_position(&self, position: PhysicalPosition<i32>) -> tauri::Result<()> {
        match self {
            Self::Webview(window) => window.set_position(position),
            #[cfg(windows)]
            Self::Native(handle) => {
                handle.set_position(position.x, position.y);
                Ok(())
            }
        }
    }

    pub fn set_size(&self, size: PhysicalSize<u32>) -> tauri::Result<()> {
        match self {
            Self::Webview(window) => window.set_size(size),
            #[cfg(windows)]
            Self::Native(handle) => {
                handle.set_size(size.width, size.height);
                Ok(())
            }
        }
    }

    pub fn outer_position(&self) -> tauri::Result<PhysicalPosition<i32>> {
        match self {
            Self::Webview(window) => window.outer_position(),
            #[cfg(windows)]
            Self::Native(handle) => Ok(PhysicalPosition::new(
                handle.position().0,
                handle.position().1,
            )),
        }
    }

    pub fn outer_size(&self) -> tauri::Result<PhysicalSize<u32>> {
        match self {
            Self::Webview(window) => window.outer_size(),
            #[cfg(windows)]
            Self::Native(handle) => {
                let (_, _, width, height) = handle.rect();
                Ok(PhysicalSize::new(width as u32, height as u32))
            }
        }
    }

    pub fn set_focus(&self) -> tauri::Result<()> {
        match self {
            Self::Webview(window) => window.set_focus(),
            #[cfg(windows)]
            Self::Native(handle) => {
                handle.set_focus();
                Ok(())
            }
        }
    }

    pub fn is_focused(&self) -> bool {
        match self {
            Self::Webview(window) => window.is_focused().unwrap_or(false),
            #[cfg(windows)]
            Self::Native(handle) => handle.is_focused(),
        }
    }

    /// Raw Win32 window handle as an opaque value for the platform helpers.
    /// Only meaningful on Windows; other backends report `None`.
    pub fn hwnd(&self) -> Option<usize> {
        match self {
            Self::Webview(window) => webview_hwnd(window),
            #[cfg(windows)]
            Self::Native(handle) => Some(handle.hwnd as usize),
        }
    }

    pub fn set_always_on_top(&self, enabled: bool) -> tauri::Result<()> {
        match self {
            Self::Webview(window) => window.set_always_on_top(enabled),
            #[cfg(windows)]
            Self::Native(handle) => {
                handle.set_always_on_top(enabled);
                Ok(())
            }
        }
    }

    pub fn set_ignore_cursor_events(&self, ignore: bool) -> tauri::Result<()> {
        match self {
            Self::Webview(window) => window.set_ignore_cursor_events(ignore),
            #[cfg(windows)]
            Self::Native(handle) => {
                handle.set_click_through(ignore);
                Ok(())
            }
        }
    }

    pub fn set_title(&self, title: &str) -> tauri::Result<()> {
        match self {
            Self::Webview(window) => window.set_title(title),
            #[cfg(windows)]
            Self::Native(handle) => {
                handle.set_title(title);
                Ok(())
            }
        }
    }

    pub fn unminimize(&self) -> tauri::Result<()> {
        match self {
            Self::Webview(window) => window.unminimize(),
            #[cfg(windows)]
            Self::Native(handle) => {
                handle.show_window(true);
                Ok(())
            }
        }
    }

    pub fn cursor_position(&self) -> tauri::Result<PhysicalPosition<f64>> {
        match self {
            Self::Webview(window) => window.cursor_position(),
            #[cfg(windows)]
            Self::Native(_) => {
                let (x, y) = super::win32::cursor_position();
                Ok(PhysicalPosition::new(x as f64, y as f64))
            }
        }
    }

    /// Monitor containing this surface, or the primary monitor fallback.
    pub fn current_monitor(&self) -> tauri::Result<Option<MonitorInfo>> {
        match self {
            Self::Webview(window) => Ok(window.current_monitor()?.map(|monitor| {
                let work = monitor.work_area();
                MonitorInfo {
                    name: monitor.name().cloned().unwrap_or_default(),
                    position: (monitor.position().x, monitor.position().y),
                    size: (monitor.size().width, monitor.size().height),
                    work_area: (
                        work.position.x,
                        work.position.y,
                        work.size.width,
                        work.size.height,
                    ),
                    scale_factor: monitor.scale_factor(),
                }
            })),
            #[cfg(windows)]
            Self::Native(handle) => Ok(handle.current_monitor()),
        }
    }

    /// All monitors in the same physical-pixel contract as tao's reports.
    pub fn monitors(&self) -> tauri::Result<Vec<MonitorInfo>> {
        match self {
            Self::Webview(window) => Ok(window
                .available_monitors()?
                .iter()
                .map(|monitor| {
                    let work = monitor.work_area();
                    MonitorInfo {
                        name: monitor.name().cloned().unwrap_or_default(),
                        position: (monitor.position().x, monitor.position().y),
                        size: (monitor.size().width, monitor.size().height),
                        work_area: (
                            work.position.x,
                            work.position.y,
                            work.size.width,
                            work.size.height,
                        ),
                        scale_factor: monitor.scale_factor(),
                    }
                })
                .collect()),
            #[cfg(windows)]
            Self::Native(_) => Ok(super::win32::monitors()),
        }
    }

    pub fn primary_monitor(&self) -> tauri::Result<Option<MonitorInfo>> {
        match self {
            Self::Webview(window) => Ok(window.primary_monitor()?.map(|monitor| {
                let work = monitor.work_area();
                MonitorInfo {
                    name: monitor.name().cloned().unwrap_or_default(),
                    position: (monitor.position().x, monitor.position().y),
                    size: (monitor.size().width, monitor.size().height),
                    work_area: (
                        work.position.x,
                        work.position.y,
                        work.size.width,
                        work.size.height,
                    ),
                    scale_factor: monitor.scale_factor(),
                }
            })),
            #[cfg(windows)]
            Self::Native(_) => Ok(super::win32::primary_monitor()),
        }
    }
}

#[cfg(windows)]
fn webview_hwnd(window: &tauri::WebviewWindow) -> Option<usize> {
    window.hwnd().ok().map(|hwnd| hwnd.0 as usize)
}

#[cfg(not(windows))]
fn webview_hwnd(_window: &tauri::WebviewWindow) -> Option<usize> {
    None
}
