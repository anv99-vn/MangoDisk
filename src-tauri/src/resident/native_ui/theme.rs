//! Color palettes and egui styling approximating the app's Mango and
//! Warm Gray themes. The webview reads oklch tokens; the native surfaces use
//! the closest sRGB equivalents so both renderers stay visually aligned.

use tauri::AppHandle;

use super::labels::Labels;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorTheme {
    Mango,
    WarmGray,
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub background: egui::Color32,
    pub foreground: egui::Color32,
    pub muted_foreground: egui::Color32,
    pub border: egui::Color32,
    pub primary: egui::Color32,
    pub primary_text: egui::Color32,
    pub accent: egui::Color32,
    pub accent_foreground: egui::Color32,
    pub destructive: egui::Color32,
    pub destructive_text: egui::Color32,
    pub card: egui::Color32,
    pub window_fill: egui::Color32,
}

impl Palette {
    fn mango(dark: bool) -> Self {
        if dark {
            Self {
                background: egui::Color32::from_rgb(0x26, 0x22, 0x19),
                foreground: egui::Color32::from_rgb(0xF2, 0xED, 0xE4),
                muted_foreground: egui::Color32::from_rgb(0x9A, 0x90, 0x80),
                border: egui::Color32::from_rgb(0x4A, 0x42, 0x38),
                primary: egui::Color32::from_rgb(0xE8, 0x70, 0x3A),
                primary_text: egui::Color32::from_rgb(0xF2, 0xA8, 0x68),
                accent: egui::Color32::from_rgb(0x38, 0x30, 0x26),
                accent_foreground: egui::Color32::from_rgb(0xF0, 0xC8, 0x98),
                destructive: egui::Color32::from_rgb(0xD8, 0x55, 0x45),
                destructive_text: egui::Color32::from_rgb(0xE8, 0x88, 0x78),
                card: egui::Color32::from_rgb(0x30, 0x2A, 0x22),
                window_fill: egui::Color32::from_rgb(0x26, 0x22, 0x19),
            }
        } else {
            Self {
                background: egui::Color32::from_rgb(0xFA, 0xF6, 0xEF),
                foreground: egui::Color32::from_rgb(0x2E, 0x29, 0x24),
                muted_foreground: egui::Color32::from_rgb(0x8A, 0x7F, 0x70),
                border: egui::Color32::from_rgb(0xE2, 0xDA, 0xC8),
                primary: egui::Color32::from_rgb(0xE2, 0x6A, 0x34),
                primary_text: egui::Color32::from_rgb(0xD8, 0x60, 0x28),
                accent: egui::Color32::from_rgb(0xF0, 0xE4, 0xD2),
                accent_foreground: egui::Color32::from_rgb(0xB8, 0x50, 0x20),
                destructive: egui::Color32::from_rgb(0xC2, 0x48, 0x38),
                destructive_text: egui::Color32::from_rgb(0xB8, 0x40, 0x30),
                card: egui::Color32::from_rgb(0xFF, 0xFC, 0xF7),
                window_fill: egui::Color32::from_rgb(0xFA, 0xF6, 0xEF),
            }
        }
    }

    fn warm_gray(dark: bool) -> Self {
        if dark {
            Self {
                background: egui::Color32::from_rgb(0x24, 0x23, 0x21),
                foreground: egui::Color32::from_rgb(0xEF, 0xEB, 0xE6),
                muted_foreground: egui::Color32::from_rgb(0x9A, 0x95, 0x8E),
                border: egui::Color32::from_rgb(0x44, 0x42, 0x3E),
                primary: egui::Color32::from_rgb(0xD8, 0x72, 0x4A),
                primary_text: egui::Color32::from_rgb(0xE8, 0x9A, 0x72),
                accent: egui::Color32::from_rgb(0x36, 0x34, 0x31),
                accent_foreground: egui::Color32::from_rgb(0xE0, 0xC0, 0xB0),
                destructive: egui::Color32::from_rgb(0xD8, 0x55, 0x45),
                destructive_text: egui::Color32::from_rgb(0xE8, 0x88, 0x78),
                card: egui::Color32::from_rgb(0x2C, 0x2A, 0x28),
                window_fill: egui::Color32::from_rgb(0x24, 0x23, 0x21),
            }
        } else {
            Self {
                background: egui::Color32::from_rgb(0xF7, 0xF6, 0xF4),
                foreground: egui::Color32::from_rgb(0x2B, 0x29, 0x26),
                muted_foreground: egui::Color32::from_rgb(0x7E, 0x7A, 0x73),
                border: egui::Color32::from_rgb(0xD9, 0xD6, 0xD0),
                primary: egui::Color32::from_rgb(0xB8, 0x55, 0x34),
                primary_text: egui::Color32::from_rgb(0xA8, 0x4C, 0x2C),
                accent: egui::Color32::from_rgb(0xEF, 0xEC, 0xE8),
                accent_foreground: egui::Color32::from_rgb(0x8A, 0x40, 0x24),
                destructive: egui::Color32::from_rgb(0xB8, 0x44, 0x34),
                destructive_text: egui::Color32::from_rgb(0xA8, 0x3C, 0x2C),
                card: egui::Color32::from_rgb(0xFF, 0xFF, 0xFF),
                window_fill: egui::Color32::from_rgb(0xF7, 0xF6, 0xF4),
            }
        }
    }
}

/// Shared per-frame context: localized labels, resolved palette, and the
/// throttled reload of settings that can change while surfaces are hidden.
pub struct UiContext {
    pub labels: Labels,
    pub palette: Palette,
    pub dark: bool,
    last_refresh: std::time::Instant,
}

impl UiContext {
    pub fn new(ctx: &egui::Context, app: &AppHandle) -> Self {
        let mut context = Self {
            labels: Labels::load(app),
            palette: Palette::mango(false),
            dark: false,
            last_refresh: std::time::Instant::now() - std::time::Duration::from_secs(60),
        };
        context.refresh(ctx, app);
        context
    }

    /// Reload labels and theme at most every two seconds; store changes are
    /// rare and the surfaces must not hit disk on every frame.
    pub fn tick(&mut self, ctx: &egui::Context, app: &AppHandle) {
        if self.last_refresh.elapsed() >= std::time::Duration::from_secs(2) {
            self.refresh(ctx, app);
        }
    }

    fn refresh(&mut self, ctx: &egui::Context, app: &AppHandle) {
        self.last_refresh = std::time::Instant::now();
        self.labels = Labels::load(app);
        let (dark, color) = theme_settings(app);
        self.dark = dark;
        self.palette = match color {
            ColorTheme::Mango => Palette::mango(dark),
            ColorTheme::WarmGray => Palette::warm_gray(dark),
        };
        apply(ctx, self.palette, self.dark);
        super::fonts::install(ctx, app);
    }
}

fn theme_settings(app: &AppHandle) -> (bool, ColorTheme) {
    use tauri_plugin_store::StoreExt;
    let settings = app
        .store_builder("settings.json")
        .disable_auto_save()
        .build()
        .ok()
        .and_then(|store| store.get("settings"));
    let theme = settings
        .as_ref()
        .and_then(|value| value.get("theme"))
        .and_then(|value| value.as_str())
        .unwrap_or("system");
    let color = settings
        .as_ref()
        .and_then(|value| value.get("colorTheme"))
        .and_then(|value| value.as_str())
        .unwrap_or("mango");
    let dark = match theme {
        "light" => false,
        "dark" => true,
        _ => system_dark(),
    };
    (
        dark,
        if color == "warm-gray" {
            ColorTheme::WarmGray
        } else {
            ColorTheme::Mango
        },
    )
}

/// The frontend resolves `system` through prefers-color-scheme; the native
/// surfaces read the same Windows personalization setting directly.
fn system_dark() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    unsafe {
        let mut value: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            windows_sys::core::w!(
                "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"
            ),
            windows_sys::core::w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut value as *mut u32 as *mut _,
            &mut size,
        );
        if status == 0 {
            return value == 0;
        }
    }
    false
}

pub fn apply(ctx: &egui::Context, palette: Palette, dark: bool) {
    ctx.set_theme(if dark {
        egui::ThemePreference::Dark
    } else {
        egui::ThemePreference::Light
    });
    let theme = if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    let mut style = (*ctx.style_of(theme)).clone();
    style.visuals.dark_mode = palette.background.r() < 128;
    let v = &mut style.visuals;
    v.panel_fill = palette.window_fill;
    v.window_fill = palette.window_fill;
    v.extreme_bg_color = palette.background;
    v.faint_bg_color = palette.card;
    v.override_text_color = Some(palette.foreground);
    v.weak_text_color = Some(palette.muted_foreground);
    v.hyperlink_color = palette.primary_text;
    v.error_fg_color = palette.destructive_text;
    v.warn_fg_color = palette.primary_text;
    v.window_stroke.color = palette.border;
    v.window_corner_radius = egui::CornerRadius::same(6);
    v.window_shadow = egui::Shadow::NONE;
    v.menu_corner_radius = egui::CornerRadius::same(6);
    v.popup_shadow = egui::Shadow::NONE;
    v.widgets.noninteractive.bg_fill = palette.background;
    v.widgets.noninteractive.weak_bg_fill = palette.background;
    v.widgets.noninteractive.bg_stroke.color = palette.border;
    v.widgets.noninteractive.fg_stroke.color = palette.foreground;
    v.widgets.noninteractive.corner_radius = egui::CornerRadius::same(4);
    v.widgets.inactive.bg_fill = palette.card;
    v.widgets.inactive.weak_bg_fill = palette.card;
    v.widgets.inactive.bg_stroke.color = palette.border;
    v.widgets.inactive.fg_stroke.color = palette.foreground;
    v.widgets.inactive.corner_radius = egui::CornerRadius::same(4);
    v.widgets.hovered.bg_fill = palette.accent;
    v.widgets.hovered.weak_bg_fill = palette.accent;
    v.widgets.hovered.bg_stroke.color = palette.border;
    v.widgets.hovered.fg_stroke.color = palette.accent_foreground;
    v.widgets.hovered.corner_radius = egui::CornerRadius::same(4);
    v.widgets.active.bg_fill = palette.accent;
    v.widgets.active.weak_bg_fill = palette.accent;
    v.widgets.active.bg_stroke.color = palette.border;
    v.widgets.active.fg_stroke.color = palette.accent_foreground;
    v.widgets.active.corner_radius = egui::CornerRadius::same(4);
    v.widgets.open.bg_fill = palette.accent;
    v.widgets.open.weak_bg_fill = palette.accent;
    v.widgets.open.bg_stroke.color = palette.border;
    v.widgets.open.fg_stroke.color = palette.accent_foreground;
    v.widgets.open.corner_radius = egui::CornerRadius::same(4);
    v.selection.bg_fill = palette.primary.linear_multiply(0.35);
    v.selection.stroke.color = palette.primary;
    style.spacing.item_spacing = egui::vec2(8.0, 4.0);
    style.spacing.button_padding = egui::vec2(10.0, 4.0);
    ctx.set_style_of(theme, style);
}

/// sRGB clear color for the opaque panel surface.
pub fn clear_color(ctx: &egui::Context, app: &AppHandle) -> [f32; 4] {
    let mut probe = UiContext {
        labels: Labels::load(app),
        palette: Palette::mango(false),
        dark: false,
        last_refresh: std::time::Instant::now(),
    };
    probe.refresh(ctx, app);
    [
        probe.palette.window_fill.r() as f32 / 255.0,
        probe.palette.window_fill.g() as f32 / 255.0,
        probe.palette.window_fill.b() as f32 / 255.0,
        1.0,
    ]
}
