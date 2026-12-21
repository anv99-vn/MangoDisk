//! Native egui rendering for the floating monitor surface.
//!
//! The snapshot, placement, and preference ownership stay in
//! `resident::floating_monitor`; this module only draws the entries, owns
//! pointer interaction, and reports text measurements back through the same
//! validated layout protocol the WebView frontend used.

use std::sync::Mutex;
use std::time::Duration;

use tauri::AppHandle;

use super::labels::Labels;
use super::register;
use super::runner::{self, Kind, NativeHandle, NativeUi};
use super::surface::Surface;
use super::theme::{self, UiContext};
use super::win32;
use crate::resident::floating_monitor::{self, window as floating_window};
use crate::resident::preference_schema::{
    FloatingBackground, FloatingFontSize, FloatingLayout, FloatingPreferences,
};
use crate::resident::tray_display::display_entry::{
    DisplayEntry, DisplayId, FrequencyDisplayState,
};
use crate::resident::tray_display::usage_color::UsageTone;

const LABEL: &str = floating_monitor::LABEL;

/// Match the frontend `FLOATING_FONT_SCALES` multipliers.
fn font_scale(size: FloatingFontSize) -> f64 {
    match size {
        FloatingFontSize::Standard => 1.0,
        FloatingFontSize::Larger => 1.15,
        FloatingFontSize::Large => 1.3,
        FloatingFontSize::ExtraLarge => 1.5,
    }
}

/// Locale key suffix for each floating metric, mirroring FLOATING_LABEL_KEYS.
fn label_key(id: DisplayId) -> Option<&'static str> {
    Some(match id {
        DisplayId::Cpu => "cpu",
        DisplayId::CpuFrequency => "cpuFrequency",
        DisplayId::CpuEfficiencyFrequency => "cpuEfficiencyFrequency",
        DisplayId::CpuPerformanceFrequency => "cpuPerformanceFrequency",
        DisplayId::CpuSuperFrequency => "cpuSuperFrequency",
        DisplayId::Gpu => "gpu",
        DisplayId::GpuTemperature => "gpuTemperature",
        DisplayId::GpuPower => "gpuPower",
        DisplayId::Memory => "memory",
        DisplayId::Upload => "upload",
        DisplayId::Download => "download",
        DisplayId::Disk => "disk",
        DisplayId::DiskTemperature => "diskTemperature",
        DisplayId::BatteryTemperature => "batteryTemperature",
        DisplayId::ChargingPower => "chargingPower",
        DisplayId::BatteryPower => "batteryPower",
        DisplayId::SystemPower => "systemPower",
        DisplayId::FanSpeed => "fanSpeed",
        DisplayId::CpuTemperature => "cpuTemperature",
        DisplayId::CpuPower => "cpuPower",
        DisplayId::App => return None,
    })
}

fn metric_label(labels: &Labels, entry: &DisplayEntry, multi: bool, interactive: bool) -> String {
    if multi {
        if let Some(device) = &entry.gpu_device {
            return device.label.clone();
        }
    }
    let Some(key) = label_key(entry.id) else {
        return entry.text.clone();
    };
    if entry.id == DisplayId::FanSpeed && !interactive {
        return labels.text("/floatingMonitor/labels/fan");
    }
    let label = labels.text(&format!("/floatingMonitor/labels/{key}"));
    if entry.id == DisplayId::GpuPower {
        if let Some(device) = &entry.gpu_device {
            if device.label != "GPU" {
                return format!("{label} · {}", device.label);
            }
        }
    }
    label
}

fn digits_active(entry: &DisplayEntry) -> bool {
    entry.digits != "—"
        && !entry
            .frequency
            .as_ref()
            .is_some_and(|f| !matches!(f.state, FrequencyDisplayState::Active))
}

/// Port of `floatingValue` from floating-metric.ts.
fn metric_value(entry: &DisplayEntry) -> String {
    if entry.id == DisplayId::FanSpeed
        && entry.digits.len() >= 5
        && entry.digits.bytes().all(|b| b.is_ascii_digit())
    {
        if let Ok(rpm) = entry.digits.parse::<f64>() {
            let mut text = format!("{:.1}", rpm / 1000.0);
            if text.ends_with(".0") {
                text.truncate(text.len() - 2);
            }
            return format!("{text}k");
        }
    }
    if !digits_active(entry) {
        return entry.digits.clone();
    }
    match entry.id {
        DisplayId::Upload | DisplayId::Download => {
            // Native rate markers use a direction followed by B/K/M/G/T.
            let unit: String = entry.marker.chars().skip(1).collect();
            if unit == "B" {
                format!("{}B/s", entry.digits)
            } else {
                format!("{}{unit}B/s", entry.digits)
            }
        }
        DisplayId::CpuFrequency
        | DisplayId::CpuEfficiencyFrequency
        | DisplayId::CpuPerformanceFrequency
        | DisplayId::CpuSuperFrequency => format!("{}GHz", entry.digits),
        DisplayId::Cpu | DisplayId::Gpu | DisplayId::Memory | DisplayId::Disk => {
            format!("{}%", entry.digits)
        }
        DisplayId::CpuTemperature
        | DisplayId::GpuTemperature
        | DisplayId::DiskTemperature
        | DisplayId::BatteryTemperature => format!("{}°C", entry.digits),
        DisplayId::ChargingPower
        | DisplayId::BatteryPower
        | DisplayId::CpuPower
        | DisplayId::GpuPower
        | DisplayId::SystemPower => format!("{}W", entry.digits),
        _ => entry.digits.clone(),
    }
}

fn tone_color(tone: UsageTone, foreground: egui::Color32) -> egui::Color32 {
    let [r, g, b] = tone.rgb([foreground.r(), foreground.g(), foreground.b()]);
    egui::Color32::from_rgb(r, g, b)
}

fn background_fill(prefs: &FloatingPreferences, palette: &theme::Palette) -> egui::Color32 {
    let (r, g, b) = match prefs.background {
        FloatingBackground::Default => {
            let c = palette.window_fill;
            (c.r(), c.g(), c.b())
        }
        FloatingBackground::DarkGray => (0x26, 0x28, 0x2C),
        FloatingBackground::InkBlue => (0x17, 0x2B, 0x42),
        FloatingBackground::WarmWhite => (0xFF, 0xF8, 0xED),
        FloatingBackground::LightGray => (0xE8, 0xED, 0xF2),
        FloatingBackground::Black => (0x00, 0x00, 0x00),
        FloatingBackground::White => (0xFF, 0xFF, 0xFF),
    };
    let alpha = (prefs.background_opacity as u32 * 255 / 100) as u8;
    egui::Color32::from_rgba_unmultiplied(r, g, b, alpha)
}

fn foreground_for(prefs: &FloatingPreferences, palette: &theme::Palette) -> egui::Color32 {
    match prefs.background {
        FloatingBackground::WarmWhite => egui::Color32::from_rgb(0x29, 0x25, 0x1F),
        FloatingBackground::LightGray => egui::Color32::from_rgb(0x20, 0x2A, 0x35),
        FloatingBackground::White => egui::Color32::from_rgb(0x20, 0x20, 0x20),
        FloatingBackground::Black => egui::Color32::from_rgb(0xF5, 0xF5, 0xF5),
        _ => palette.foreground,
    }
}

fn border_for(prefs: &FloatingPreferences) -> egui::Color32 {
    match prefs.background {
        FloatingBackground::DarkGray => egui::Color32::from_rgb(0x65, 0x6A, 0x74),
        FloatingBackground::InkBlue => egui::Color32::from_rgb(0x53, 0x6E, 0x8D),
        FloatingBackground::WarmWhite => egui::Color32::from_rgb(0xD9, 0xC9, 0xB3),
        FloatingBackground::LightGray => egui::Color32::from_rgb(0xB0, 0xBD, 0xC9),
        FloatingBackground::Black => egui::Color32::from_rgb(0x59, 0x59, 0x59),
        FloatingBackground::White => egui::Color32::from_rgb(0xC8, 0xC8, 0xC8),
        FloatingBackground::Default => egui::Color32::from_gray(120),
    }
}

fn font_size_id(size: FloatingFontSize) -> &'static str {
    match size {
        FloatingFontSize::Standard => "standard",
        FloatingFontSize::Larger => "larger",
        FloatingFontSize::Large => "large",
        FloatingFontSize::ExtraLarge => "extraLarge",
    }
}

fn background_id(background: FloatingBackground) -> &'static str {
    match background {
        FloatingBackground::Default => "default",
        FloatingBackground::DarkGray => "darkGray",
        FloatingBackground::InkBlue => "inkBlue",
        FloatingBackground::WarmWhite => "warmWhite",
        FloatingBackground::LightGray => "lightGray",
        FloatingBackground::Black => "black",
        FloatingBackground::White => "white",
    }
}

pub fn prepare(app: &AppHandle) -> std::io::Result<()> {
    let ui = MonitorUi {
        app: app.clone(),
        handle: Mutex::new(None),
        context: None,
        menu_open: false,
        drag: None,
        measured: Mutex::new(None),
        columns: Mutex::new(None),
    };
    let handle = runner::spawn(app.clone(), LABEL, Kind::Monitor, Box::new(ui))?;
    register(LABEL, Surface::Native(handle));
    log::info!("resident_floating_native_created");
    Ok(())
}

struct MonitorUi {
    app: AppHandle,
    handle: Mutex<Option<NativeHandle>>,
    context: Option<UiContext>,
    menu_open: bool,
    drag: Option<DragState>,
    measured: Mutex<Option<String>>,
    /// Last negotiated column widths; the snapshot only carries them after
    /// placement runs, so a brief None must not collapse the grid.
    columns: Mutex<Option<Vec<f64>>>,
}

struct DragState {
    start_cursor: (i32, i32),
    start_window: (i32, i32),
    moved: bool,
}

impl MonitorUi {
    fn native_handle(&self, ctx: &egui::Context) -> Option<NativeHandle> {
        {
            let guard = self.handle.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(handle) = guard.as_ref() {
                return Some(handle.clone());
            }
        }
        let found = ctx
            .data_mut(|d| d.get_temp::<NativeHandle>(egui::Id::unique("mangodisk_native_handle")));
        if let Some(handle) = found.as_ref() {
            *self.handle.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle.clone());
        }
        found
    }

    /// Shared drag tracking for the surface background and metric cells.
    /// The frontend begins a move from any point on the strip.
    fn update_drag(&mut self, response: &egui::Response, locked: bool) {
        if response.drag_started() && !locked {
            let handle = self
                .handle
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            self.drag = Some(DragState {
                start_cursor: win32::cursor_position(),
                start_window: handle.as_ref().map(|h| h.position()).unwrap_or((0, 0)),
                moved: false,
            });
        }
        if let Some(drag) = &mut self.drag {
            if response.dragged() {
                let (cx, cy) = win32::cursor_position();
                let dx = cx - drag.start_cursor.0;
                let dy = cy - drag.start_cursor.1;
                if dx != 0 || dy != 0 {
                    drag.moved = true;
                }
                let handle = self
                    .handle
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                if let Some(handle) = handle {
                    handle.set_position(drag.start_window.0 + dx, drag.start_window.1 + dy);
                }
            } else if response.drag_stopped() {
                let moved = drag.moved;
                self.drag = None;
                if moved {
                    floating_window::finish_drag(&self.app);
                }
            }
        }
    }
}

impl NativeUi for MonitorUi {
    fn update(&mut self, ui: &mut egui::Ui) {
        let app = self.app.clone();
        self.native_handle(ui.ctx());
        let mut ui_context = self
            .context
            .take()
            .unwrap_or_else(|| UiContext::new(ui.ctx(), &app));
        ui_context.tick(ui.ctx(), &app);
        let palette = ui_context.palette;
        let labels = ui_context.labels.clone();

        let snapshot = floating_window::snapshot(&app);
        let Some(mut snapshot) = snapshot else {
            self.context = Some(ui_context);
            return;
        };
        if let Some(columns) = &snapshot.columns {
            *self.columns.lock().unwrap_or_else(|e| e.into_inner()) = Some(columns.clone());
        } else if let Some(columns) = self
            .columns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            snapshot.columns = Some(columns);
        }
        let prefs = snapshot.preferences.clone();
        let interactive = snapshot.interactive;
        let foreground = foreground_for(&prefs, &palette);
        let scale = font_scale(prefs.font_size);
        let row_h = prefs.font_size.row_height() as f32;

        self.report_measurements(ui.ctx(), &snapshot, &labels, scale);

        let fill = background_fill(&prefs, &palette);
        let border = border_for(&prefs);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(fill)
                    .stroke(egui::Stroke::new(1.0, border)),
            )
            .show(ui, |ui| {
                let rect = ui.max_rect();
                let surface = ui.interact(
                    rect,
                    ui.scope_id().with("surface"),
                    egui::Sense::click_and_drag(),
                );
                self.update_drag(&surface, prefs.locked);

                if snapshot.entries.is_empty() {
                    ui.vertical_centered(|ui| {
                        ui.add_space((row_h - 12.0).max(0.0) / 2.0);
                        ui.label(
                            egui::RichText::new(labels.text("/floatingMonitor/chooseMetrics"))
                                .color(foreground.gamma_multiply(0.6))
                                .size(10.0 * scale as f32),
                        );
                    });
                } else {
                    self.draw_entries(
                        ui,
                        &app,
                        &snapshot,
                        &labels,
                        &palette,
                        foreground,
                        scale,
                        row_h,
                        interactive,
                        &prefs,
                    );
                }
            });

        // The context menu uses raw secondary-click input so presses that land
        // on metric cells still open it, matching the WebView context menu.
        let secondary = ui
            .ctx()
            .input(|i| i.pointer.secondary_clicked() && snapshot.context_menu);
        if secondary {
            self.menu_open = !self.menu_open;
        }
        if self.menu_open {
            self.draw_menu(ui.ctx(), &app, &labels, &prefs);
        }

        self.context = Some(ui_context);
    }

    fn refresh_interval(&self) -> Option<Duration> {
        Some(Duration::from_millis(500))
    }
}

impl MonitorUi {
    #[allow(clippy::too_many_arguments)]
    fn draw_entries(
        &mut self,
        ui: &mut egui::Ui,
        app: &AppHandle,
        snapshot: &floating_monitor::Snapshot,
        labels: &Labels,
        palette: &theme::Palette,
        foreground: egui::Color32,
        scale: f64,
        row_h: f32,
        interactive: bool,
        prefs: &FloatingPreferences,
    ) {
        let mut counts: std::collections::HashMap<DisplayId, usize> = Default::default();
        for entry in &snapshot.entries {
            *counts.entry(entry.id).or_default() += 1;
        }
        let columns = snapshot.columns.clone().unwrap_or_default();
        let column_count = if prefs.layout == FloatingLayout::Vertical {
            1
        } else {
            columns.len().max(1)
        };
        let available_w = ui.available_width();

        let mut index = 0usize;
        while index < snapshot.entries.len() {
            ui.horizontal_top(|ui| {
                for col in 0..column_count {
                    let width = if prefs.layout == FloatingLayout::Vertical {
                        available_w
                    } else {
                        columns.get(col).copied().unwrap_or(80.0) as f32
                    };
                    if index >= snapshot.entries.len() {
                        // Trailing empty cell preserves the CSS grid alignment.
                        ui.allocate_space(egui::vec2(width.max(1.0), row_h));
                        continue;
                    }
                    let entry = &snapshot.entries[index];
                    let multi = counts.get(&entry.id).copied().unwrap_or(0) > 1;
                    self.draw_cell(
                        ui,
                        app,
                        entry,
                        labels,
                        palette,
                        foreground,
                        scale,
                        row_h,
                        width.max(1.0),
                        interactive,
                        multi,
                        prefs,
                        index,
                        col,
                        column_count,
                    );
                    index += 1;
                }
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_cell(
        &mut self,
        ui: &mut egui::Ui,
        app: &AppHandle,
        entry: &DisplayEntry,
        labels: &Labels,
        palette: &theme::Palette,
        foreground: egui::Color32,
        scale: f64,
        row_h: f32,
        width: f32,
        interactive: bool,
        multi: bool,
        prefs: &FloatingPreferences,
        index: usize,
        col: usize,
        column_count: usize,
    ) {
        let sense = if interactive {
            egui::Sense::click_and_drag()
        } else {
            egui::Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(egui::vec2(width, row_h), sense);
        if interactive {
            self.update_drag(&response, prefs.locked);
        }

        if prefs.dividers {
            let painter = ui.painter();
            let divider = egui::Color32::from_rgba_unmultiplied(
                foreground.r(),
                foreground.g(),
                foreground.b(),
                56,
            );
            if prefs.layout == FloatingLayout::Vertical {
                if index > 0 {
                    painter.hline(rect.x_range(), rect.top(), egui::Stroke::new(1.0, divider));
                }
            } else {
                if col > 0 {
                    painter.vline(rect.left(), rect.y_range(), egui::Stroke::new(1.0, divider));
                }
                if index >= column_count {
                    painter.hline(rect.x_range(), rect.top(), egui::Stroke::new(1.0, divider));
                }
            }
        }

        let label = metric_label(labels, entry, multi, interactive);
        let value = metric_value(entry);
        let label_size = 10.0 * scale as f32;
        let value_size = 13.0 * scale as f32;
        let active = digits_active(entry);
        let value_color = if active {
            tone_color(entry.tone, foreground)
        } else {
            foreground.gamma_multiply(0.6)
        };

        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |ui| {
                ui.label(
                    egui::RichText::new(&label)
                        .color(foreground.gamma_multiply(0.75))
                        .size(label_size),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(&value)
                            .color(value_color)
                            .size(value_size),
                    );
                });
            },
        );

        if interactive {
            response.clone().on_hover_text(entry.tooltip.clone());
            if response.clicked() {
                if let Some(page) = entry.id.page() {
                    let _ = floating_monitor::toggle_page(app, page);
                }
            }
        }
        let _ = palette;
    }

    /// Context menu rendered with egui; closes itself on selection or outside click.
    fn draw_menu(
        &mut self,
        ctx: &egui::Context,
        app: &AppHandle,
        labels: &Labels,
        prefs: &FloatingPreferences,
    ) {
        let pos = ctx
            .input(|i| i.pointer.interact_pos())
            .unwrap_or(egui::pos2(8.0, 8.0));
        let mut open = true;
        egui::Area::new(egui::Id::unique("floating-menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                let inner = egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(200.0);
                    self.menu_items(ui, app, labels, prefs, &mut open);
                });
                if ctx.input(|i| i.pointer.any_click()) {
                    if let Some(pointer) = ctx.input(|i| i.pointer.interact_pos()) {
                        if !inner.response.rect.contains(pointer) && !inner.response.hovered() {
                            open = false;
                        }
                    }
                }
            });
        self.menu_open = open;
    }

    fn menu_items(
        &mut self,
        ui: &mut egui::Ui,
        app: &AppHandle,
        labels: &Labels,
        prefs: &FloatingPreferences,
        open: &mut bool,
    ) {
        enum Pick {
            Action(String),
            Settings,
            Reset,
        }
        let mut pick: Option<Pick> = None;
        {
            let mut item = |ui: &mut egui::Ui, action: String, key: String, selected: bool| {
                if ui.selectable_label(selected, key).clicked() {
                    pick = Some(Pick::Action(action));
                }
            };
            item(
                ui,
                "floating-horizontal".into(),
                labels.text("/floatingMonitor/horizontal"),
                prefs.layout == FloatingLayout::Horizontal,
            );
            item(
                ui,
                "floating-vertical".into(),
                labels.text("/floatingMonitor/vertical"),
                prefs.layout == FloatingLayout::Vertical,
            );
            ui.separator();
            item(
                ui,
                "floating-top".into(),
                labels.text("/floatingMonitor/alwaysOnTop"),
                prefs.always_on_top,
            );
            item(
                ui,
                "floating-lock".into(),
                labels.text("/floatingMonitor/locked"),
                prefs.locked,
            );
            item(
                ui,
                "floating-snap".into(),
                labels.text("/floatingMonitor/snapToEdges"),
                prefs.snap_to_edges,
            );
            item(
                ui,
                "floating-fullscreen".into(),
                labels.text("/floatingMonitor/hideOnFullscreen"),
                prefs.hide_on_fullscreen,
            );
            ui.separator();
            item(
                ui,
                "floating-bold".into(),
                labels.text("/floatingMonitor/bold"),
                prefs.bold,
            );
            item(
                ui,
                "floating-dividers".into(),
                labels.text("/floatingMonitor/dividers"),
                prefs.dividers,
            );
            for (id, _) in floating_monitor::menu_preferences::FONT_SIZES {
                item(
                    ui,
                    format!("floating-font-{id}"),
                    labels.text(&format!("/floatingMonitor/fontSizes/{id}")),
                    font_size_id(prefs.font_size) == id,
                );
            }
            for (id, _) in floating_monitor::menu_preferences::BACKGROUNDS {
                item(
                    ui,
                    format!("floating-background-{id}"),
                    labels.text(&format!("/floatingMonitor/backgrounds/{id}")),
                    background_id(prefs.background) == id,
                );
            }
            for value in floating_monitor::menu_preferences::OPACITIES {
                item(
                    ui,
                    format!("floating-opacity-{value}"),
                    format!("{value}%"),
                    prefs.background_opacity == value,
                );
            }
            ui.separator();
            if ui
                .selectable_label(false, labels.text("/systemStatus/configureAction"))
                .clicked()
            {
                pick = Some(Pick::Settings);
            }
            if ui
                .selectable_label(false, labels.text("/floatingMonitor/resetPosition"))
                .clicked()
            {
                pick = Some(Pick::Reset);
            }
        }
        match pick {
            Some(Pick::Action(action)) => {
                apply_menu_action(app, &action);
                *open = false;
            }
            Some(Pick::Settings) => {
                let _ = crate::resident::main_window::open(
                    app,
                    crate::resident::main_window::Destination::DisplaySettings,
                    LABEL,
                );
                *open = false;
            }
            Some(Pick::Reset) => {
                floating_window::reset(app);
                *open = false;
            }
            None => {}
        }
    }

    /// Measure label/value text with egui's fonts and feed the validated
    /// `LayoutMeasurement` protocol so placement math stays identical.
    fn report_measurements(
        &self,
        ctx: &egui::Context,
        snapshot: &floating_monitor::Snapshot,
        labels: &Labels,
        scale: f64,
    ) {
        let prefs = &snapshot.preferences;
        let interactive = snapshot.interactive;
        let mut counts: std::collections::HashMap<DisplayId, usize> = Default::default();
        for entry in &snapshot.entries {
            *counts.entry(entry.id).or_default() += 1;
        }
        let key = format!(
            "{}|{}|{}|",
            labels.locale(),
            font_size_id(prefs.font_size),
            prefs.bold as u8,
        ) + &snapshot
            .entries
            .iter()
            .map(|e| {
                format!(
                    "{:?}:{};",
                    e.id,
                    e.gpu_device.as_ref().map(|d| d.id.as_str()).unwrap_or("")
                )
            })
            .collect::<String>();
        {
            let measured = self.measured.lock().unwrap_or_else(|e| e.into_inner());
            if measured.as_deref() == Some(key.as_str()) {
                return;
            }
        }
        let mut items = Vec::with_capacity(snapshot.entries.len());
        for entry in &snapshot.entries {
            let label = metric_label(
                labels,
                entry,
                counts.get(&entry.id).copied().unwrap_or(0) > 1,
                interactive,
            );
            let value = metric_value(entry);
            let label_width = measure_text(ctx, &label, 10.0 * scale as f32);
            let value_width = measure_text(ctx, &value, 13.0 * scale as f32);
            items.push(floating_monitor::ItemMeasurement {
                id: entry.id,
                gpu_device_id: entry.gpu_device.as_ref().map(|d| d.id.clone()),
                label_width: (label_width as f64 + 8.0).clamp(1.0, 240.0),
                value_width: (value_width as f64 + 8.0).clamp(1.0, 120.0),
            });
        }
        let measurement = floating_monitor::LayoutMeasurement {
            font_size: prefs.font_size,
            bold: prefs.bold,
            items: Some(items),
        };
        if floating_window::set_layout(&self.app, measurement) {
            *self.measured.lock().unwrap_or_else(|e| e.into_inner()) = Some(key);
        }
    }
}

/// Apply one native-menu action string through the same retrying preference
/// transaction the WebView menu used.
fn apply_menu_action(app: &AppHandle, action: &str) {
    let app = app.clone();
    let action = action.to_string();
    tauri::async_runtime::spawn(async move {
        if let Err(error) = floating_monitor::menu::act(&app, &action) {
            crate::resident::diagnostics::Failure::record("floating_menu", &error);
        }
    });
}

fn measure_text(ctx: &egui::Context, text: &str, size: f32) -> f32 {
    ctx.fonts_mut(|f| {
        f.layout_no_wrap(
            text.to_string(),
            egui::FontId::proportional(size),
            egui::Color32::WHITE,
        )
        .size()
        .x
    })
}
