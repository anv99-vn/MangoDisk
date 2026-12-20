//! Native egui rendering for the tray panel surface.
//!
//! Sampling, page ownership, and panel lifecycle stay in `resident::panel`
//! and `runtime`; this module draws the seven resource pages, the tab bar,
//! and the footer actions on a dedicated winit thread.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use super::labels::Labels;
use super::runner::{self, Kind, NativeUi};
use super::surface::Surface;
use super::theme::{self, UiContext};
use crate::resident::panel;
use crate::resident::panel_page::PanelPage as Page;
use crate::resident::runtime::ResidentState;
use mangodisk_core::system_resources::metrics::{MetricReading, MetricStatus};
use mangodisk_core::system_resources::readings::ResourceReadings;
use mangodisk_platform::system_resources::battery::details::{BatteryDetails, ChargeState};

const LABEL: &str = crate::resident::PANEL_LABEL;
const RELEASE_RESULT_TTL: Duration = Duration::from_secs(10);
const TABS: [Page; 7] = [
    Page::Overview,
    Page::Cpu,
    Page::Gpu,
    Page::Memory,
    Page::Disk,
    Page::Network,
    Page::Power,
];

pub fn prepare(app: &AppHandle) -> std::io::Result<()> {
    let ui = PanelUi {
        app: app.clone(),
        context: None,
        release_result: Arc::new(Mutex::new(None)),
        ready_marked: false,
    };
    let handle = runner::spawn(app.clone(), LABEL, Kind::Panel, Box::new(ui))?;
    register(LABEL, Surface::Native(handle));
    log::info!("resident_panel_native_created");
    Ok(())
}

use super::register;

struct PanelUi {
    app: AppHandle,
    context: Option<UiContext>,
    release_result: Arc<Mutex<Option<(String, Instant)>>>,
    ready_marked: bool,
}

impl NativeUi for PanelUi {
    fn update(&mut self, ui: &mut egui::Ui) {
        let app = self.app.clone();
        let mut ui_context = self
            .context
            .take()
            .unwrap_or_else(|| UiContext::new(ui.ctx(), &app));
        ui_context.tick(ui.ctx(), &app);
        let palette = ui_context.palette;
        let labels = ui_context.labels.clone();
        if !self.ready_marked {
            self.ready_marked = true;
            panel::ready(&app);
        }

        let state = app.state::<std::sync::Arc<ResidentState>>();
        let reading = state
            .published_reading
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let page = *state.panel_page.lock().unwrap_or_else(|e| e.into_inner());
        let resources = &reading.resources;

        if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
            panel::hide(&app);
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(palette.window_fill)
                    .inner_margin(egui::Margin::same(0)),
            )
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                self.draw_tabs(ui, &app, &labels, &palette, page, resources);
                ui.separator();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.draw_page(ui, &app, &labels, &palette, page, resources);
                    });
                ui.separator();
                self.draw_footer(ui, &app, &labels, &palette);
            });

        self.context = Some(ui_context);
    }

    fn window_event(&mut self, event: &winit::event::WindowEvent) {
        use winit::event::WindowEvent;
        match event {
            WindowEvent::Focused(false) => {
                let app = self.app.clone();
                if !app
                    .state::<std::sync::Arc<ResidentState>>()
                    .panel_open
                    .load(std::sync::atomic::Ordering::Relaxed)
                {
                    return;
                }
                if panel::tray_owns_focus(&app) {
                    log::info!("resident_panel_blur_deferred reason=entry_interaction");
                    tauri::async_runtime::spawn(async move {
                        // A metric click toggles or refocuses on button-up;
                        // abandoned presses dismiss once the pointer leaves.
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        panel::tray_pointer_left(&app);
                    });
                } else {
                    panel::hide(&app);
                }
            }
            WindowEvent::Focused(true) => {
                panel::focused(&self.app);
            }
            _ => {}
        }
    }

    fn refresh_interval(&self) -> Option<Duration> {
        Some(Duration::from_millis(500))
    }
}

impl PanelUi {
    fn draw_tabs(
        &mut self,
        ui: &mut egui::Ui,
        app: &AppHandle,
        labels: &Labels,
        palette: &theme::Palette,
        page: Page,
        resources: &ResourceReadings,
    ) {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            for candidate in TABS {
                if candidate == Page::Power && resources.battery_present == Some(false) {
                    continue;
                }
                let key = match candidate {
                    Page::Overview => "/systemStatus/overview",
                    Page::Cpu => "/systemStatus/cpuShort",
                    Page::Gpu => "/systemStatus/gpu",
                    Page::Memory => "/systemStatus/memory",
                    Page::Disk => "/systemStatus/disk",
                    Page::Network => "/systemStatus/network",
                    Page::Power => "/power/title",
                };
                let selected = page == candidate;
                let text = egui::RichText::new(labels.text(key))
                    .size(12.0)
                    .color(if selected {
                        palette.primary_text
                    } else {
                        palette.muted_foreground
                    });
                if ui.selectable_label(false, text).clicked() {
                    panel::set_page(app, candidate);
                }
                if selected {
                    let rect = ui.min_rect();
                    ui.painter().hline(
                        rect.x_range(),
                        rect.bottom() + 1.0,
                        egui::Stroke::new(2.0, palette.primary),
                    );
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(8.0);
            });
        });
    }

    fn draw_footer(
        &mut self,
        ui: &mut egui::Ui,
        app: &AppHandle,
        labels: &Labels,
        palette: &theme::Palette,
    ) {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            if ui
                .button(egui::RichText::new(labels.text("/systemStatus/settings")).size(12.0))
                .clicked()
            {
                let callback_app = app.clone();
                let _ = app.run_on_main_thread(move || {
                    let _ = crate::resident::main_window::open(
                        &callback_app,
                        crate::resident::main_window::Destination::DisplaySettings,
                        "tray_panel",
                    );
                });
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(
                        egui::RichText::new(labels.text("/systemStatus/quit"))
                            .size(12.0)
                            .color(palette.destructive),
                    )
                    .clicked()
                {
                    app.exit(0);
                }
            });
        });
        let _ = palette;
    }

    fn draw_page(
        &mut self,
        ui: &mut egui::Ui,
        app: &AppHandle,
        labels: &Labels,
        palette: &theme::Palette,
        page: Page,
        resources: &ResourceReadings,
    ) {
        ui.add_space(8.0);
        match page {
            Page::Overview => self.draw_overview(ui, app, labels, palette, resources),
            Page::Cpu => self.draw_cpu(ui, app, labels, palette, resources),
            Page::Gpu => self.draw_gpu(ui, labels, palette, resources),
            Page::Memory => self.draw_memory(ui, app, labels, palette, resources),
            Page::Network => self.draw_network(ui, labels, palette, resources),
            Page::Disk => self.draw_disk(ui, labels, palette, resources),
            Page::Power => self.draw_power(ui, labels, palette, resources),
        }
        ui.add_space(8.0);
    }

    fn draw_overview(
        &mut self,
        ui: &mut egui::Ui,
        app: &AppHandle,
        labels: &Labels,
        palette: &theme::Palette,
        resources: &ResourceReadings,
    ) {
        let cards: [(&str, String, Page); 5] = [
            (
                "/systemStatus/cpu",
                metric_or_status(labels, &resources.cpu, |v| {
                    format!("{:.0}%", v.used_percent)
                }),
                Page::Cpu,
            ),
            (
                "/systemStatus/gpu",
                metric_or_status(labels, &resources.gpu, |v| {
                    format!("{:.0}%", v.used_percent)
                }),
                Page::Gpu,
            ),
            (
                "/systemStatus/memory",
                metric_or_status(labels, &resources.memory, |v| {
                    format!("{}%", v.memory.used_percent)
                }),
                Page::Memory,
            ),
            (
                "/systemStatus/disk",
                metric_or_status(labels, &resources.disk, |v| {
                    format!("{:.0}%", v.used_percent)
                }),
                Page::Disk,
            ),
            (
                "/systemStatus/network",
                metric_or_status(labels, &resources.network, |v| {
                    format!(
                        "{}/s",
                        format_bytes(
                            (v.received_bytes_per_second + v.transmitted_bytes_per_second).max(0.0)
                                as u64
                        )
                    )
                }),
                Page::Network,
            ),
        ];
        ui.columns(2, |cols| {
            for (index, (key, value, target)) in cards.iter().enumerate() {
                let col = &mut cols[index % 2];
                col.group(|ui| {
                    ui.set_min_width((ui.available_width() - 8.0).max(80.0));
                    let response = ui.add(
                        egui::Button::new(
                            egui::RichText::new(format!("{}\n{}", labels.text(key), value))
                                .size(13.0),
                        )
                        .frame(false),
                    );
                    if response.clicked() {
                        panel::set_page(app, *target);
                    }
                    let _ = palette;
                });
            }
        });
    }

    fn draw_cpu(
        &mut self,
        ui: &mut egui::Ui,
        app: &AppHandle,
        labels: &Labels,
        palette: &theme::Palette,
        resources: &ResourceReadings,
    ) {
        let _ = app;
        big_metric(
            ui,
            labels,
            &resources.cpu,
            |v| format!("{:.0}%", v.used_percent),
            palette,
        );
        let mut rows: Vec<(String, String)> = Vec::new();
        if let Some(freq) = resources
            .cpu_frequency
            .value
            .as_ref()
            .and_then(|f| f.average_mhz)
        {
            rows.push((labels.text("/cpuDetails/average"), format_mhz(freq)));
        }
        if let Some(temp) = metric_value(&resources.cpu_temperature) {
            rows.push((
                labels.text("/cpuTemperature/label"),
                format!("{:.0}°C", temp.celsius),
            ));
        }
        if let Some(power) = metric_value(&resources.cpu_power) {
            rows.push((
                labels.text("/power/systemPower"),
                format!("{:.1} W", power.watts),
            ));
        }
        kv_rows(ui, labels, palette, &rows);
        self.draw_processes(ui, labels, palette, resources, true);
    }

    fn draw_gpu(
        &mut self,
        ui: &mut egui::Ui,
        labels: &Labels,
        palette: &theme::Palette,
        resources: &ResourceReadings,
    ) {
        if let Some(gpu) = metric_value(&resources.gpu) {
            ui.label(
                egui::RichText::new(format!("{} — {:.0}%", gpu.adapter_name, gpu.used_percent))
                    .size(15.0)
                    .color(palette.foreground),
            );
        } else {
            ui.label(
                egui::RichText::new(status_text(labels, &resources.gpu.status))
                    .color(palette.muted_foreground),
            );
        }
        let mut rows: Vec<(String, String)> = Vec::new();
        for device in &resources.gpu_devices {
            if let Some(usage) = device.usage.value.as_ref() {
                rows.push((
                    device.adapter_name.clone(),
                    format!("{:.0}%", usage.used_percent),
                ));
            }
        }
        if let Some(temp) = metric_value(&resources.gpu_temperature) {
            rows.push((
                labels.text("/gpuTemperature/label"),
                format!("{:.0}°C", temp.celsius),
            ));
        }
        if let Some(power) = resources.gpu_power.value.as_ref() {
            rows.push((
                labels.text("/power/systemPower"),
                format!("{:.1} W", power.power.watts),
            ));
        }
        kv_rows(ui, labels, palette, &rows);
    }

    fn draw_memory(
        &mut self,
        ui: &mut egui::Ui,
        app: &AppHandle,
        labels: &Labels,
        palette: &theme::Palette,
        resources: &ResourceReadings,
    ) {
        big_metric(
            ui,
            labels,
            &resources.memory,
            |v| format!("{}%", v.memory.used_percent),
            palette,
        );
        let mut rows: Vec<(String, String)> = Vec::new();
        if let Some(memory) = metric_value(&resources.memory) {
            let m = &memory.memory;
            rows.push((
                labels
                    .text("/monitoring/usedCapacity")
                    .replace("{used}", &format_bytes(m.used_bytes))
                    .replace("{total}", &format_bytes(m.total_bytes)),
                String::new(),
            ));
            rows.push((labels.text("/monitoring/free"), format_bytes(m.free_bytes)));
            rows.push((
                labels.text("/monitoring/swap"),
                format_bytes(m.swap_used_bytes),
            ));
            rows.push((
                labels.text("/monitoring/memoryOptions"),
                pressure_text(labels, m.pressure),
            ));
        }
        kv_rows(ui, labels, palette, &rows);
        self.draw_processes(ui, labels, palette, resources, false);
        self.draw_release_button(ui, app, labels, palette);
    }

    fn draw_network(
        &mut self,
        ui: &mut egui::Ui,
        labels: &Labels,
        palette: &theme::Palette,
        resources: &ResourceReadings,
    ) {
        if let Some(network) = metric_value(&resources.network) {
            ui.label(
                egui::RichText::new(&network.interface.name)
                    .size(15.0)
                    .color(palette.foreground),
            );
            let rows = vec![
                (
                    labels.text("/floatingMonitor/labels/download"),
                    format!("{}/s", format_bytes_rate(network.received_bytes_per_second)),
                ),
                (
                    labels.text("/floatingMonitor/labels/upload"),
                    format!(
                        "{}/s",
                        format_bytes_rate(network.transmitted_bytes_per_second)
                    ),
                ),
                (
                    labels.text("/networkDetails/totalReceived"),
                    format_bytes(network.received_bytes_since_start),
                ),
                (
                    labels.text("/networkDetails/totalTransmitted"),
                    format_bytes(network.transmitted_bytes_since_start),
                ),
            ];
            kv_rows(ui, labels, palette, &rows);
        } else {
            ui.label(
                egui::RichText::new(status_text(labels, &resources.network.status))
                    .color(palette.muted_foreground),
            );
        }
    }

    fn draw_disk(
        &mut self,
        ui: &mut egui::Ui,
        labels: &Labels,
        palette: &theme::Palette,
        resources: &ResourceReadings,
    ) {
        if let Some(disk) = metric_value(&resources.disk) {
            ui.label(
                egui::RichText::new(format!("{} — {:.0}%", disk.volume.name, disk.used_percent))
                    .size(15.0)
                    .color(palette.foreground),
            );
            let mut rows = vec![(
                labels
                    .text("/monitoring/usedCapacity")
                    .replace("{used}", &format_bytes(disk.used_bytes))
                    .replace("{total}", &format_bytes(disk.total_bytes)),
                String::new(),
            )];
            if let Some(io) = metric_value(&resources.disk_io) {
                rows.push((
                    labels.text("/diskDetails/systemRead"),
                    format!("{}/s", format_bytes_rate(io.read_bytes_per_second)),
                ));
                rows.push((
                    labels.text("/diskDetails/systemWritten"),
                    format!("{}/s", format_bytes_rate(io.written_bytes_per_second)),
                ));
            }
            for metric in [
                &resources.disk_temperature,
                &resources.disk_detail_temperature,
            ] {
                if let Some(temp) = metric_value(metric) {
                    rows.push((
                        labels.text("/diskHealth/title"),
                        format!("{:.0}°C", temp.celsius),
                    ));
                    break;
                }
            }
            kv_rows(ui, labels, palette, &rows);
        } else {
            ui.label(
                egui::RichText::new(status_text(labels, &resources.disk.status))
                    .color(palette.muted_foreground),
            );
        }
    }

    fn draw_power(
        &mut self,
        ui: &mut egui::Ui,
        labels: &Labels,
        palette: &theme::Palette,
        resources: &ResourceReadings,
    ) {
        let details = resources.battery_details.value.as_ref();
        let mut rows: Vec<(String, String)> = Vec::new();
        if let Some(details) = details {
            if let Some(percent) = details.charge_percent {
                ui.label(
                    egui::RichText::new(format!("{percent:.0}%"))
                        .size(22.0)
                        .color(palette.foreground),
                );
            }
            rows.push((
                labels.text("/power/title"),
                charge_state_text(labels, details),
            ));
            let duration = details.seconds_to_empty.or(details.seconds_to_full);
            if let Some(seconds) = duration {
                let text = if details.charge_state == ChargeState::Charging
                    || details.charge_state == ChargeState::Finishing
                {
                    labels.format(
                        "/power/untilFull",
                        &[("duration", &format_duration(labels, seconds))],
                    )
                } else {
                    labels.format(
                        "/power/remaining",
                        &[("duration", &format_duration(labels, seconds))],
                    )
                };
                rows.push((String::new(), text));
            }
            if let Some(temp) = metric_value(&resources.battery_temperature) {
                rows.push((
                    labels.text("/power/temperature"),
                    format!("{:.0}°C", temp.celsius),
                ));
            }
            if let Some(power) = resources.battery_power.value.as_ref() {
                rows.push((
                    labels.text("/power/batteryPower"),
                    format!("{:.1} W", power.watts),
                ));
            }
            if let Some(power) = resources.charging_power.value.as_ref() {
                rows.push((
                    labels.text("/power/inputPower"),
                    format!("{:.1} W", power.watts),
                ));
            }
            if let Some(power) = resources.system_power.value.as_ref() {
                rows.push((
                    labels.text("/power/systemPower"),
                    format!("{:.1} W", power.watts),
                ));
            }
            if let Some(health) = details.health_percent {
                rows.push((labels.text("/power/health"), format!("{health:.0}%")));
            }
            if let Some(cycles) = details.cycle_count {
                rows.push((labels.text("/power/cycles"), format!("{cycles}")));
            }
            if let Some(voltage) = details.voltage_volts {
                rows.push((
                    labels.text("/power/batteryVoltage"),
                    format!("{voltage:.1} V"),
                ));
            }
            if let Some(current) = details.current_milliamps {
                rows.push((
                    labels.text("/power/batteryCurrent"),
                    format!("{:.2} A", current / 1000.0),
                ));
            }
        } else {
            ui.label(
                egui::RichText::new(status_text(labels, &resources.battery_details.status))
                    .color(palette.muted_foreground),
            );
        }
        kv_rows(ui, labels, palette, &rows);
    }

    fn draw_processes(
        &mut self,
        ui: &mut egui::Ui,
        labels: &Labels,
        palette: &theme::Palette,
        resources: &ResourceReadings,
        cpu: bool,
    ) {
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(labels.text("/monitoring/topProcesses"))
                .size(12.0)
                .color(palette.muted_foreground),
        );
        if cpu {
            let Some(summary) = resources.cpu_processes.value.as_deref() else {
                ui.label(
                    egui::RichText::new(if resources.cpu_processes.status == MetricStatus::Ready {
                        labels.text("/monitoring/noApplications")
                    } else {
                        status_text(labels, &resources.cpu_processes.status)
                    })
                    .color(palette.muted_foreground),
                );
                return;
            };
            let mut apps: Vec<_> = summary
                .applications
                .iter()
                .filter(|app| app.application.process_count > 0)
                .collect();
            apps.sort_by(|a, b| {
                b.used_percent
                    .partial_cmp(&a.used_percent)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            for app in apps.iter().take(8) {
                process_row(
                    ui,
                    labels,
                    palette,
                    &app.application.name,
                    &format!("{:.0}%", app.used_percent),
                    app.application.can_quit.then(|| app.application.id.clone()),
                    self.app.clone(),
                );
            }
        } else {
            let Some(summary) = resources.memory_processes.value.as_deref() else {
                ui.label(
                    egui::RichText::new(
                        if resources.memory_processes.status == MetricStatus::Ready {
                            labels.text("/monitoring/noApplications")
                        } else {
                            status_text(labels, &resources.memory_processes.status)
                        },
                    )
                    .color(palette.muted_foreground),
                );
                return;
            };
            let mut apps: Vec<_> = summary
                .applications
                .iter()
                .filter(|app| app.application.process_count > 0)
                .collect();
            apps.sort_by_key(|app| std::cmp::Reverse(app.used_bytes.unwrap_or(0)));
            for app in apps.iter().take(8) {
                process_row(
                    ui,
                    labels,
                    palette,
                    &app.application.name,
                    &app.used_bytes
                        .map(format_bytes)
                        .unwrap_or_else(|| "—".into()),
                    app.application.can_quit.then(|| app.application.id.clone()),
                    self.app.clone(),
                );
            }
        }
    }

    fn draw_release_button(
        &mut self,
        ui: &mut egui::Ui,
        app: &AppHandle,
        labels: &Labels,
        palette: &theme::Palette,
    ) {
        ui.add_space(8.0);
        let result = self
            .release_result
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some((text, at)) = result {
            if at.elapsed() < RELEASE_RESULT_TTL {
                ui.label(
                    egui::RichText::new(&text)
                        .size(11.0)
                        .color(palette.muted_foreground),
                );
            }
        }
        if ui
            .button(egui::RichText::new(labels.text("/monitoring/release")).size(12.0))
            .clicked()
        {
            let app = app.clone();
            let labels = labels.clone();
            let release_result = self.release_result.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let result = crate::resident::memory_release::execute_configured(&app, false, None);
                let status = result.status;
                let text = match status {
                    mangodisk_core::system_resources::release::MemoryReleaseStatus::Completed => {
                        match result.observed_reduction_bytes {
                            Some(bytes) if bytes > 0 => labels.format(
                                "/monitoring/releaseObserved",
                                &[("size", &format_bytes(bytes))],
                            ),
                            Some(_) => labels.text("/monitoring/releaseNoChange"),
                            None => labels.text("/monitoring/releaseUnmeasured"),
                        }
                    }
                    mangodisk_core::system_resources::release::MemoryReleaseStatus::Cancelled => {
                        labels.text("/monitoring/releaseCancelled")
                    }
                    mangodisk_core::system_resources::release::MemoryReleaseStatus::Unsupported => {
                        labels.text("/monitoring/releaseUnsupported")
                    }
                    mangodisk_core::system_resources::release::MemoryReleaseStatus::Busy => {
                        labels.text("/monitoring/releaseBusy")
                    }
                    mangodisk_core::system_resources::release::MemoryReleaseStatus::Failed => {
                        labels.text("/monitoring/releaseFailed")
                    }
                };
                *release_result.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some((text, Instant::now()));
            });
        }
    }
}

fn process_row(
    ui: &mut egui::Ui,
    labels: &Labels,
    palette: &theme::Palette,
    name: &str,
    value: &str,
    quit_id: Option<String>,
    app: AppHandle,
) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(name)
                .size(12.0)
                .color(palette.foreground),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut quit = None;
            if quit_id.is_some()
                && ui
                    .button(
                        egui::RichText::new(labels.text("/monitoring/quit"))
                            .size(10.0)
                            .color(palette.primary_text),
                    )
                    .clicked()
            {
                quit = quit_id.clone();
            }
            ui.label(
                egui::RichText::new(value)
                    .size(12.0)
                    .color(palette.muted_foreground),
            );
            if let Some(id) = quit {
                tauri::async_runtime::spawn_blocking(move || {
                    let _ = mangodisk_core::request_running_application_quit(&id);
                    if let Some(state) = app.try_state::<std::sync::Arc<ResidentState>>() {
                        state.refresh_application_processes();
                    }
                });
            }
        });
    });
}

fn big_metric<T>(
    ui: &mut egui::Ui,
    labels: &Labels,
    metric: &MetricReading<T>,
    format: impl FnOnce(&T) -> String,
    palette: &theme::Palette,
) {
    let _ = labels;
    match metric.value.as_ref() {
        Some(value) => {
            ui.label(
                egui::RichText::new(format(value))
                    .size(24.0)
                    .color(palette.foreground),
            );
        }
        None => {
            ui.label(
                egui::RichText::new("—")
                    .size(24.0)
                    .color(palette.muted_foreground),
            );
        }
    }
}

fn metric_value<T>(metric: &MetricReading<T>) -> Option<&T> {
    metric.value.as_ref()
}

fn metric_or_status<T>(
    labels: &Labels,
    metric: &MetricReading<T>,
    format: impl FnOnce(&T) -> String,
) -> String {
    match metric.value.as_ref() {
        Some(value) => format(value),
        None => status_text(labels, &metric.status),
    }
}

fn status_text(labels: &Labels, status: &MetricStatus) -> String {
    let key = match status {
        MetricStatus::Loading => "/systemStatus/loading",
        MetricStatus::Ready => "/systemStatus/ready",
        MetricStatus::Stale => "/systemStatus/stale",
        MetricStatus::Disconnected => "/systemStatus/disconnected",
        MetricStatus::Unsupported => "/systemStatus/unsupported",
        MetricStatus::Failed => "/systemStatus/failed",
    };
    labels.text(key)
}

fn kv_rows(
    ui: &mut egui::Ui,
    labels: &Labels,
    palette: &theme::Palette,
    rows: &[(String, String)],
) {
    let _ = labels;
    for (key, value) in rows.iter() {
        if value.is_empty() {
            ui.label(
                egui::RichText::new(key)
                    .size(11.0)
                    .color(palette.muted_foreground),
            );
            continue;
        }
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(key)
                    .size(11.0)
                    .color(palette.muted_foreground),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(value)
                        .size(12.0)
                        .color(palette.foreground),
                );
            });
        });
    }
}

fn pressure_text(
    labels: &Labels,
    pressure: mangodisk_platform::system_resources::memory::MemoryPressure,
) -> String {
    let key = match pressure {
        mangodisk_platform::system_resources::memory::MemoryPressure::Normal => {
            "/monitoring/pressure/normal"
        }
        mangodisk_platform::system_resources::memory::MemoryPressure::Warning => {
            "/monitoring/pressure/warning"
        }
        mangodisk_platform::system_resources::memory::MemoryPressure::Critical => {
            "/monitoring/pressure/critical"
        }
        mangodisk_platform::system_resources::memory::MemoryPressure::Unavailable => {
            "/monitoring/pressure/unavailable"
        }
        mangodisk_platform::system_resources::memory::MemoryPressure::Unsupported => {
            "/monitoring/pressure/unavailable"
        }
    };
    labels.text(key)
}

fn charge_state_text(labels: &Labels, details: &BatteryDetails) -> String {
    let key = match details.charge_state {
        ChargeState::Charging => "/power/states/charging",
        ChargeState::Finishing => "/power/states/finishing",
        ChargeState::Discharging => "/power/states/discharging",
        ChargeState::Full => "/power/states/full",
        ChargeState::Paused => "/power/states/paused",
        ChargeState::Connected => "/power/states/connected",
        ChargeState::Unknown => "/power/states/unknown",
    };
    labels.text(key)
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} B", bytes)
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn format_bytes_rate(bytes_per_second: f64) -> String {
    format!("{}/s", format_bytes(bytes_per_second.max(0.0) as u64))
}

fn format_mhz(mhz: f64) -> String {
    if mhz >= 1000.0 {
        format!("{:.2} GHz", mhz / 1000.0)
    } else {
        format!("{mhz:.0} MHz")
    }
}

fn format_duration(labels: &Labels, seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    if hours > 0 {
        labels.format(
            "/power/hoursMinutes",
            &[
                ("hours", &hours.to_string()),
                ("minutes", &minutes.to_string()),
            ],
        )
    } else {
        labels.format(
            "/power/minutes",
            &[("minutes", &minutes.max(1).to_string())],
        )
    }
}
