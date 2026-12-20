//! Raw Win32 helpers for the native egui surfaces.
//!
//! These mirror the contracts the WebView/tao path already relies on:
//! physical-pixel geometry, per-monitor DPI, no-activate visibility,
//! click-through extended styles, and foreground-fullscreen detection.

use super::surface::MonitorInfo;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HMONITOR,
    MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowLongW,
    GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, SetForegroundWindow, SetWindowLongW,
    SetWindowPos, SetWindowTextW, ShowWindow, GWL_EXSTYLE, GWL_STYLE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, WS_CAPTION,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_MAXIMIZE, WS_THICKFRAME,
};

pub type RawHwnd = isize;
pub type Hdc = windows_sys::Win32::Graphics::Gdi::HDC;
pub type Hglrc = windows_sys::Win32::Graphics::OpenGL::HGLRC;

pub fn hwnd(value: RawHwnd) -> HWND {
    value as HWND
}

pub fn get_dc(handle: RawHwnd) -> Hdc {
    unsafe { windows_sys::Win32::Graphics::Gdi::GetDC(hwnd(handle)) }
}

pub fn release_dc(handle: RawHwnd, dc: Hdc) {
    unsafe {
        windows_sys::Win32::Graphics::Gdi::ReleaseDC(hwnd(handle), dc);
    }
}

pub fn swap_buffers(dc: Hdc) {
    unsafe {
        windows_sys::Win32::Graphics::OpenGL::SwapBuffers(dc);
    }
}

/// Upload a top-down premultiplied BGRA bitmap as the layered window's
/// visible surface. `rows` must be exactly width*height*4 bytes.
pub fn update_layered(handle: RawHwnd, width: i32, height: i32, rows: &[u8]) {
    use windows_sys::Win32::Foundation::SIZE;
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteObject, GetDC, ReleaseDC, SelectObject,
        AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
        DIB_RGB_COLORS,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};
    unsafe {
        let width_px = width.max(1);
        let height_px = height.max(1);
        let screen_dc = GetDC(std::ptr::null_mut());
        let memory_dc = CreateCompatibleDC(screen_dc);
        if memory_dc.is_null() {
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return;
        }
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width_px;
        // Negative height selects a top-down DIB, matching read_screen_rgba.
        info.bmiHeader.biHeight = -height_px;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(
            memory_dc,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if bitmap.is_null() || bits.is_null() {
            DeleteObject(bitmap);
            DeleteObject(memory_dc);
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return;
        }
        let stride = width_px as usize * 4;
        for row in 0..height_px as usize {
            let src = &rows[row * stride..(row + 1) * stride];
            std::ptr::copy_nonoverlapping(
                src.as_ptr(),
                (bits as *mut u8).add(row * stride),
                stride,
            );
        }
        let old = SelectObject(memory_dc, bitmap);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let size = SIZE {
            cx: width_px,
            cy: height_px,
        };
        UpdateLayeredWindow(
            hwnd(handle),
            screen_dc,
            std::ptr::null(),
            &size,
            memory_dc,
            std::ptr::null(),
            0,
            &blend,
            ULW_ALPHA,
        );
        SelectObject(memory_dc, old);
        DeleteObject(bitmap);
        DeleteObject(memory_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
    }
}

pub fn cursor_position() -> (i32, i32) {
    let mut point = POINT::default();
    unsafe {
        GetCursorPos(&mut point);
    }
    (point.x, point.y)
}

pub fn show_window(handle: RawHwnd, visible: bool) {
    unsafe {
        ShowWindow(
            hwnd(handle),
            if visible { SW_SHOWNOACTIVATE } else { SW_HIDE },
        );
    }
}

pub fn is_visible(handle: RawHwnd) -> bool {
    unsafe { IsWindowVisible(hwnd(handle)) != 0 }
}

pub fn rect(handle: RawHwnd) -> (i32, i32, i32, i32) {
    let mut rect = RECT::default();
    unsafe {
        GetWindowRect(hwnd(handle), &mut rect);
    }
    (
        rect.left,
        rect.top,
        rect.right - rect.left,
        rect.bottom - rect.top,
    )
}

pub fn set_position_size(handle: RawHwnd, x: i32, y: i32, width: u32, height: u32) {
    unsafe {
        SetWindowPos(
            hwnd(handle),
            std::ptr::null_mut(),
            x,
            y,
            width as i32,
            height as i32,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

pub fn set_always_on_top(handle: RawHwnd, enabled: bool) {
    unsafe {
        let insert_after = if enabled {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        SetWindowPos(
            hwnd(handle),
            insert_after,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_NOTOPMOST, HWND_TOPMOST};

pub fn is_focused(handle: RawHwnd) -> bool {
    unsafe { GetForegroundWindow() == hwnd(handle) }
}

pub fn set_focus(handle: RawHwnd) {
    unsafe {
        // ASFW_ANY (-1) lets a tray-invoked surface take foreground even when
        // the process does not currently own it, matching tao's set_focus.
        AllowSetForegroundWindow(u32::MAX);
        SetForegroundWindow(hwnd(handle));
    }
}

pub fn set_title(handle: RawHwnd, title: &str) {
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        SetWindowTextW(hwnd(handle), wide.as_ptr());
    }
}

/// Toggle WS_EX_TRANSPARENT for click-through. The layered style required
/// for per-pixel alpha is retained; transparency only changes hit testing.
pub fn set_click_through(handle: RawHwnd, enabled: bool) {
    unsafe {
        let style = GetWindowLongW(hwnd(handle), GWL_EXSTYLE) as u32;
        let updated = if enabled {
            style | WS_EX_TRANSPARENT
        } else {
            style & !WS_EX_TRANSPARENT
        };
        SetWindowLongW(hwnd(handle), GWL_EXSTYLE, updated as i32);
        SetWindowPos(
            hwnd(handle),
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

/// Add WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE-style chrome to a
/// freshly created popup. NOACTIVATE keeps the monitor from stealing focus.
pub fn prepare_overlay(handle: RawHwnd) {
    unsafe {
        let style = GetWindowLongW(hwnd(handle), GWL_EXSTYLE) as u32;
        SetWindowLongW(
            hwnd(handle),
            GWL_EXSTYLE,
            (style | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) as i32,
        );
        SetWindowPos(
            hwnd(handle),
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

use windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_NOACTIVATE;

fn monitor_info(handle: HMONITOR) -> Option<MonitorInfo> {
    unsafe {
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(handle, &mut info.monitorInfo) == 0 {
            return None;
        }
        let name = String::from_utf16_lossy(
            &info
                .szDevice
                .iter()
                .take_while(|unit| **unit != 0)
                .copied()
                .collect::<Vec<u16>>(),
        );
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let _ = GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let scale = (dpi_x.max(dpi_y) as f64 / 96.0).max(0.5);
        Some(MonitorInfo {
            name,
            position: (
                info.monitorInfo.rcMonitor.left,
                info.monitorInfo.rcMonitor.top,
            ),
            size: (
                (info.monitorInfo.rcMonitor.right - info.monitorInfo.rcMonitor.left) as u32,
                (info.monitorInfo.rcMonitor.bottom - info.monitorInfo.rcMonitor.top) as u32,
            ),
            work_area: (
                info.monitorInfo.rcWork.left,
                info.monitorInfo.rcWork.top,
                (info.monitorInfo.rcWork.right - info.monitorInfo.rcWork.left) as u32,
                (info.monitorInfo.rcWork.bottom - info.monitorInfo.rcWork.top) as u32,
            ),
            scale_factor: scale,
        })
    }
}

pub fn monitors() -> Vec<MonitorInfo> {
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> windows_sys::core::BOOL {
        let output = &mut *(data as *mut Vec<MonitorInfo>);
        if let Some(info) = monitor_info(monitor) {
            output.push(info);
        }
        1
    }
    let mut collected = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(collect),
            &mut collected as *mut Vec<MonitorInfo> as LPARAM,
        );
    }
    collected
}

use windows_sys::Win32::Foundation::LPARAM;
use windows_sys::Win32::Graphics::Gdi::HDC;

pub fn primary_monitor() -> Option<MonitorInfo> {
    unsafe {
        monitor_info(MonitorFromPoint(
            POINT { x: 0, y: 0 },
            MONITOR_DEFAULTTONEAREST,
        ))
    }
}

pub fn monitor_for_window(handle: RawHwnd) -> Option<MonitorInfo> {
    unsafe { monitor_info(MonitorFromWindow(hwnd(handle), MONITOR_DEFAULTTONEAREST)) }
}

/// Foreground-window fullscreen detection, identical to the WebView path.
pub fn foreground_fullscreen(surface_monitor: Option<&MonitorInfo>) -> bool {
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.is_null() {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(foreground, &mut pid);
        if pid == std::process::id() {
            return false;
        }
        let mut class = [0u16; 128];
        let length = GetClassNameW(foreground, class.as_mut_ptr(), class.len() as i32);
        let class = String::from_utf16_lossy(&class[..length.max(0) as usize]);
        if matches!(
            class.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return false;
        }
        let mut rect = RECT::default();
        if GetWindowRect(foreground, &mut rect) == 0 {
            return false;
        }
        let Some(monitor) = surface_monitor else {
            return false;
        };
        let (mx, my) = monitor.position;
        let (mw, mh) = monitor.size;
        let style = GetWindowLongW(foreground, GWL_STYLE) as u32;
        rect.left <= mx
            && rect.top <= my
            && rect.right >= mx + mw as i32
            && rect.bottom >= my + mh as i32
            && (style & (WS_CAPTION | WS_THICKFRAME) == 0
                || (style & WS_MAXIMIZE == 0
                    && rect.left == mx
                    && rect.top == my
                    && rect.right == mx + mw as i32
                    && rect.bottom == my + mh as i32))
    }
}
