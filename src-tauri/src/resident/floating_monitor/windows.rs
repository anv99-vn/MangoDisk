//! Native Windows visibility and foreground-fullscreen detection.

use crate::resident::native_ui::Surface;

pub(super) fn set_visible(window: &Surface, visible: bool) -> tauri::Result<()> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE};
    match window {
        Surface::Webview(webview) => {
            // Tao's Show activates a previously hidden window even with
            // focused(false). Own both visibility transitions here: its cached
            // visibility stays hidden, so Tao's Hide would otherwise skip
            // hiding a natively shown monitor.
            unsafe {
                ShowWindow(
                    webview.hwnd()?.0.cast(),
                    if visible { SW_SHOWNOACTIVATE } else { SW_HIDE },
                );
            }
        }
        #[cfg(windows)]
        Surface::Native(_) => {
            if visible {
                window.show_no_activate()?;
            } else {
                window.hide()?;
            }
        }
    }
    if window.is_visible()? != visible {
        return Err(std::io::Error::other("floating window visibility was not applied").into());
    }
    Ok(())
}

pub(super) fn fullscreen(window: &Surface) -> bool {
    let monitor = window.current_monitor().ok().flatten();
    crate::resident::native_ui::win32::foreground_fullscreen(monitor.as_ref())
}

pub(super) fn dragging() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    unsafe { GetAsyncKeyState(VK_LBUTTON as i32) < 0 }
}
