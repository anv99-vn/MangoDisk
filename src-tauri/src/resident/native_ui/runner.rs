//! Dedicated winit event loop rendering egui through a WGL/Glow context.
//!
//! Each resident surface owns one thread: winit requires the event loop and
//! its windows to share a thread, and keeping them off the Tauri main loop
//! preserves WebView2's message pump and the existing native integrations.

use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use egui_glow::Painter;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tauri::AppHandle;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId, WindowLevel};

use super::surface::MonitorInfo;
use super::theme;
use super::win32::{self, RawHwnd};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Panel,
    Monitor,
}

/// Thread-safe handle to a live native surface. Geometry and chrome go
/// through Win32 directly; repaints are queued on the surface's own loop.
#[derive(Clone)]
pub struct NativeHandle {
    pub hwnd: RawHwnd,
    pub app: AppHandle,
    proxy: EventLoopProxy<UserEvent>,
}

impl NativeHandle {
    pub fn is_visible(&self) -> bool {
        win32::is_visible(self.hwnd)
    }

    pub fn show_window(&self, visible: bool) {
        win32::show_window(self.hwnd, visible);
        self.request_repaint();
    }

    pub fn set_position(&self, x: i32, y: i32) {
        let (_, _, width, height) = win32::rect(self.hwnd);
        win32::set_position_size(self.hwnd, x, y, width.max(1) as u32, height.max(1) as u32);
        self.request_repaint();
    }

    pub fn set_size(&self, width: u32, height: u32) {
        let (x, y, _, _) = win32::rect(self.hwnd);
        win32::set_position_size(self.hwnd, x, y, width, height);
        self.request_repaint();
    }

    pub fn position(&self) -> (i32, i32) {
        let (x, y, _, _) = win32::rect(self.hwnd);
        (x, y)
    }

    pub fn rect(&self) -> (i32, i32, i32, i32) {
        win32::rect(self.hwnd)
    }

    pub fn set_focus(&self) {
        win32::set_focus(self.hwnd);
    }

    pub fn is_focused(&self) -> bool {
        win32::is_focused(self.hwnd)
    }

    pub fn set_always_on_top(&self, enabled: bool) {
        win32::set_always_on_top(self.hwnd, enabled);
    }

    pub fn set_click_through(&self, enabled: bool) {
        win32::set_click_through(self.hwnd, enabled);
    }

    pub fn set_title(&self, title: &str) {
        win32::set_title(self.hwnd, title);
    }

    pub fn current_monitor(&self) -> Option<MonitorInfo> {
        win32::monitor_for_window(self.hwnd)
    }

    pub fn request_repaint(&self) {
        let _ = self.proxy.send_event(UserEvent::Repaint);
    }
}

#[derive(Debug, Clone, Copy)]
enum UserEvent {
    Repaint,
}

/// UI logic hosted by a native surface. Implementations read shared resident
/// state and queue actions; they never block the event loop on sampling.
pub trait NativeUi: Send {
    /// Called once per egui frame on the surface thread with the root UI.
    fn update(&mut self, ui: &mut egui::Ui);

    /// Raw winit window events the surface cares about beyond egui input.
    fn window_event(&mut self, _event: &WindowEvent) {}

    /// How often to wake for live-data refreshes while the surface is shown.
    fn refresh_interval(&self) -> Option<Duration> {
        None
    }
}

pub fn spawn(
    app: AppHandle,
    label: &'static str,
    kind: Kind,
    ui: Box<dyn NativeUi>,
) -> std::io::Result<NativeHandle> {
    let (tx, rx) = mpsc::channel();
    let thread_label = label.to_string();
    std::thread::Builder::new()
        .name(format!("mangodisk-{thread_label}"))
        .spawn(move || {
            if let Err(error) = run(app, kind, ui, tx) {
                log::warn!("native_ui_surface_failed label={thread_label} error={error}");
            }
            super::unregister(label);
        })?;
    rx.recv_timeout(Duration::from_secs(10))
        .map_err(|error| std::io::Error::other(format!("native surface startup: {error}")))
}

fn run(
    app: AppHandle,
    kind: Kind,
    ui: Box<dyn NativeUi>,
    ready: mpsc::Sender<NativeHandle>,
) -> std::io::Result<()> {
    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    let proxy = event_loop.create_proxy();
    let mut handler = Handler {
        app,
        kind,
        ui,
        proxy,
        window: None,
        window_id: None,
        hwnd: 0,
        gl: None,
        painter: None,
        state: None,
        ready: Some(ready),
        last_frame: Instant::now(),
    };
    event_loop
        .run_app(&mut handler)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    Ok(())
}

struct GlContext {
    hwnd: RawHwnd,
    hdc: win32::Hdc,
    hglrc: win32::Hglrc,
    gl: Arc<glow::Context>,
}

impl Drop for GlContext {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Graphics::OpenGL::wglMakeCurrent(self.hdc, std::ptr::null_mut());
            windows_sys::Win32::Graphics::OpenGL::wglDeleteContext(self.hglrc);
        }
        win32::release_dc(self.hwnd, self.hdc);
    }
}

impl GlContext {
    fn new(hwnd: RawHwnd) -> std::io::Result<Box<Self>> {
        unsafe { gl::create(hwnd) }
    }
}

mod gl {
    use super::*;
    use windows_sys::Win32::Graphics::OpenGL::{
        wglCreateContext, wglGetProcAddress, wglMakeCurrent, ChoosePixelFormat, SetPixelFormat,
        PFD_DOUBLEBUFFER, PFD_DRAW_TO_WINDOW, PFD_MAIN_PLANE, PFD_SUPPORT_OPENGL, PFD_TYPE_RGBA,
        PIXELFORMATDESCRIPTOR,
    };
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

    unsafe fn load_gl() -> Arc<glow::Context> {
        let opengl32 = GetModuleHandleW(windows_sys::core::w!("opengl32.dll"));
        Arc::new(glow::Context::from_loader_function(move |name| {
            let mut buffer = [0u8; 256];
            let len = name.len().min(buffer.len() - 1);
            buffer[..len].copy_from_slice(&name.as_bytes()[..len]);
            buffer[len] = 0;
            let cname = std::ffi::CStr::from_ptr(buffer.as_ptr() as *const i8);
            let ptr = wglGetProcAddress(cname.as_ptr() as *const u8)
                .map(|entry| entry as usize as *const std::ffi::c_void)
                .unwrap_or(std::ptr::null());
            // wglGetProcAddress returns small integers for unimplemented
            // entry points; those must fall back to opengl32 exports.
            if (ptr as usize) < 16 {
                GetProcAddress(opengl32, cname.as_ptr() as *const u8)
                    .map(|entry| entry as usize as *const std::ffi::c_void)
                    .unwrap_or(std::ptr::null_mut())
            } else {
                ptr
            }
        }))
    }

    pub(super) unsafe fn create(hwnd: RawHwnd) -> std::io::Result<Box<GlContext>> {
        let hdc = win32::get_dc(hwnd);
        let mut pfd: PIXELFORMATDESCRIPTOR = std::mem::zeroed();
        pfd.nSize = std::mem::size_of::<PIXELFORMATDESCRIPTOR>() as u16;
        pfd.nVersion = 1;
        pfd.dwFlags = PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER;
        pfd.iPixelType = PFD_TYPE_RGBA;
        pfd.cColorBits = 32;
        pfd.cDepthBits = 24;
        pfd.iLayerType = PFD_MAIN_PLANE as u8;
        let format = ChoosePixelFormat(hdc, &pfd);
        if format == 0 {
            win32::release_dc(hwnd, hdc);
            return Err(std::io::Error::last_os_error());
        }
        if SetPixelFormat(hdc, format, &pfd) == 0 {
            win32::release_dc(hwnd, hdc);
            return Err(std::io::Error::last_os_error());
        }
        let hglrc = wglCreateContext(hdc);
        if hglrc.is_null() {
            win32::release_dc(hwnd, hdc);
            return Err(std::io::Error::last_os_error());
        }
        if wglMakeCurrent(hdc, hglrc) == 0 {
            win32::release_dc(hwnd, hdc);
            return Err(std::io::Error::last_os_error());
        }
        let gl = load_gl();
        Ok(Box::new(GlContext {
            hwnd,
            hdc,
            hglrc,
            gl,
        }))
    }
}

struct Handler {
    app: AppHandle,
    kind: Kind,
    ui: Box<dyn NativeUi>,
    proxy: EventLoopProxy<UserEvent>,
    window: Option<Arc<Window>>,
    window_id: Option<WindowId>,
    hwnd: RawHwnd,
    gl: Option<Box<GlContext>>,
    painter: Option<Painter>,
    state: Option<egui_winit::State>,
    ready: Option<mpsc::Sender<NativeHandle>>,
    last_frame: Instant,
}

impl Handler {
    fn logical_size(&self) -> LogicalSize<f64> {
        match self.kind {
            Kind::Panel => LogicalSize::new(390.0, 610.0),
            Kind::Monitor => LogicalSize::new(114.0, 26.0),
        }
    }

    fn create_window(&mut self, event_loop: &ActiveEventLoop) -> std::io::Result<()> {
        use winit::platform::windows::WindowAttributesExtWindows;

        let mut attributes = Window::default_attributes()
            .with_inner_size(self.logical_size())
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_active(false)
            .with_maximized(false)
            .with_window_level(if self.kind == Kind::Monitor {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            })
            .with_skip_taskbar(true);
        if self.kind == Kind::Monitor {
            attributes = attributes.with_transparent(true);
        }
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(std::io::Error::other)?,
        );
        let window_id = window.id();
        let hwnd = match window
            .window_handle()
            .map_err(std::io::Error::other)?
            .as_raw()
        {
            RawWindowHandle::Win32(handle) => handle.hwnd.get() as RawHwnd,
            _ => {
                return Err(std::io::Error::other(
                    "native surface is not a Win32 window",
                ))
            }
        };
        if self.kind == Kind::Monitor {
            win32::prepare_overlay(hwnd);
        }
        let gl = GlContext::new(hwnd)?;
        let painter = Painter::new(gl.gl.clone(), "", None, false)
            .map_err(|error| std::io::Error::other(format!("{error:?}")))?;
        let egui_ctx = egui::Context::default();
        super::fonts::install(&egui_ctx, &self.app);
        let state = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            event_loop,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(painter.max_texture_side()),
        );
        let handle = NativeHandle {
            hwnd,
            app: self.app.clone(),
            proxy: self.proxy.clone(),
        };
        // Surface implementations reach their own handle through egui temp
        // data; the same value is also returned to the registrant.
        egui_ctx.data_mut(|d| {
            d.insert_temp(egui::Id::unique("mangodisk_native_handle"), handle.clone());
        });
        if let Some(ready) = self.ready.take() {
            let _ = ready.send(handle);
        }
        self.hwnd = hwnd;
        self.gl = Some(gl);
        self.painter = Some(painter);
        self.state = Some(state);
        self.window = Some(window);
        self.window_id = Some(window_id);
        Ok(())
    }

    fn frame(&mut self) {
        let (Some(window), Some(painter), Some(state), Some(gl)) = (
            self.window.clone(),
            self.painter.as_mut(),
            self.state.as_mut(),
            self.gl.as_deref(),
        ) else {
            return;
        };
        let raw_input = state.take_egui_input(&window);
        let egui_ctx = state.egui_ctx().clone();
        let output = egui_ctx.run_pass(raw_input, |ctx| {
            ctx.root_ui(|ui| self.ui.update(ui));
        });
        state.handle_platform_output(&window, output.platform_output);
        let pixels_per_point = output.pixels_per_point;
        let dimensions = [window.inner_size().width, window.inner_size().height];
        let clear_color = match self.kind {
            Kind::Panel => theme::clear_color(&egui_ctx, &self.app),
            Kind::Monitor => [0.0, 0.0, 0.0, 0.0],
        };
        painter.clear(dimensions, clear_color);
        let clipped = egui_ctx.tessellate(output.shapes, pixels_per_point);
        let mut textures_delta = output.textures_delta;
        painter.paint_and_update_textures(
            dimensions,
            pixels_per_point,
            &clipped,
            &mut textures_delta,
        );
        match self.kind {
            Kind::Panel => win32::swap_buffers(gl.hdc),
            Kind::Monitor => unsafe {
                present_layered(self.hwnd, painter, dimensions);
            },
        }
        self.last_frame = Instant::now();
    }
}

impl ApplicationHandler<UserEvent> for Handler {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            if let Err(error) = self.create_window(event_loop) {
                log::warn!("native_ui_window_failed error={error}");
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Repaint => {
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        if Some(window_id) != self.window_id {
            return;
        }
        let Some(window) = self.window.clone() else {
            return;
        };
        if let Some(state) = self.state.as_mut() {
            let _ = state.on_window_event(&window, &event);
        }
        self.ui.window_event(&event);
        if matches!(event, WindowEvent::RedrawRequested) {
            self.frame();
        }
        let _ = event_loop;
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            let repaint = self
                .state
                .as_ref()
                .is_some_and(|state| state.egui_ctx().has_requested_repaint());
            if repaint {
                window.request_redraw();
            }
            match self.ui.refresh_interval() {
                Some(interval) => {
                    let deadline = self.last_frame + interval;
                    if Instant::now() >= deadline {
                        window.request_redraw();
                    }
                    event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
                }
                None => {
                    event_loop.set_control_flow(ControlFlow::Wait);
                }
            }
        }
    }
}

/// Present the GL back buffer through UpdateLayeredWindow so the floating
/// monitor keeps per-pixel alpha over the desktop.
unsafe fn present_layered(hwnd: RawHwnd, painter: &mut Painter, dimensions: [u32; 2]) {
    let image = painter.read_screen_rgba(dimensions);
    let (width, height) = (dimensions[0] as i32, dimensions[1] as i32);
    if width <= 0 || height <= 0 {
        return;
    }
    // read_screen_rgba is already top-down; the DIB is top-down as well.
    // Layered windows want premultiplied BGRA bytes.
    let mut bgra = vec![0u8; (width * height * 4) as usize];
    let src = image.as_raw();
    for py in 0..height as usize {
        let src_row = py * width as usize * 4;
        let dst_row = py * width as usize * 4;
        for px in 0..width as usize {
            let s = src_row + px * 4;
            let (r, g, b, a) = (
                src[s] as u32,
                src[s + 1] as u32,
                src[s + 2] as u32,
                src[s + 3] as u32,
            );
            let d = dst_row + px * 4;
            bgra[d] = ((b * a + 127) / 255) as u8;
            bgra[d + 1] = ((g * a + 127) / 255) as u8;
            bgra[d + 2] = ((r * a + 127) / 255) as u8;
            bgra[d + 3] = a as u8;
        }
    }
    win32::update_layered(hwnd, width, height, &bgra);
}
