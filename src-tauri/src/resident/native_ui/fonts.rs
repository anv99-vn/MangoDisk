//! Font loading for the native surfaces.
//!
//! egui's bundled fonts cover basic Latin only. Windows installs broad
//! system fonts, so the surfaces add Segoe UI for Latin extensions and
//! Cyrillic, plus the locale-appropriate CJK collection (TTC-aware via the
//! font face index) so every supported locale renders without tofu.

use std::sync::{Arc, Mutex, OnceLock};

use tauri::AppHandle;

static APPLIED: OnceLock<Mutex<String>> = OnceLock::new();

fn applied() -> &'static Mutex<String> {
    APPLIED.get_or_init(|| Mutex::new(String::new()))
}

/// Reload fonts when the active locale changes. Cheap to call per frame:
/// the common path compares one string and returns.
pub fn install(ctx: &egui::Context, app: &AppHandle) {
    let locale = crate::services::native_labels::NativeLabels::load(app).locale;
    {
        let mut current = applied().lock().unwrap_or_else(|e| e.into_inner());
        if *current == locale {
            return;
        }
        *current = locale.clone();
    }
    let mut definitions = egui::FontDefinitions::default();
    let fonts_dir = std::path::Path::new(r"C:\Windows\Fonts");
    let mut cjk: Option<egui::FontData> = None;
    match locale.as_str() {
        "zh-CN" | "zh-TW" => {
            cjk = read_font(fonts_dir, "msyh.ttc");
        }
        "ja-JP" => {
            for name in ["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc"] {
                cjk = read_font(fonts_dir, name);
                if cjk.is_some() {
                    break;
                }
            }
        }
        "ko-KR" => {
            cjk = read_font(fonts_dir, "malgun.ttf");
        }
        _ => {}
    }
    if let Some(data) = read_font(fonts_dir, "segoeui.ttf") {
        definitions
            .font_data
            .insert("mango_segoe".into(), Arc::new(data));
    }
    if let Some(data) = cjk {
        definitions
            .font_data
            .insert("mango_cjk".into(), Arc::new(data));
    }
    let proportional = definitions
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default();
    // CJK first so its wider coverage wins for shared codepoints; Segoe UI
    // then covers Latin extensions and Cyrillic before egui's defaults.
    if definitions.font_data.contains_key("mango_cjk") {
        proportional.insert(0, "mango_cjk".into());
    }
    if definitions.font_data.contains_key("mango_segoe") {
        proportional.insert(0, "mango_segoe".into());
    }
    ctx.set_fonts(definitions);
    log::info!("native_ui_fonts locale={locale}");
}

fn read_font(dir: &std::path::Path, name: &str) -> Option<egui::FontData> {
    let bytes = std::fs::read(dir.join(name)).ok()?;
    Some(egui::FontData::from_blob(Arc::new(bytes), 0))
}
