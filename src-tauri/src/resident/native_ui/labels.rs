//! Localized strings for the native surfaces.
//!
//! `NativeLabels` already embeds every supported locale catalog; this adds
//! the `{name}` interpolation the Vue `t()` calls rely on.

use tauri::AppHandle;

use crate::services::native_labels::NativeLabels;

#[derive(Clone)]
pub struct Labels {
    inner: NativeLabels,
}

impl Labels {
    pub fn load(app: &AppHandle) -> Self {
        Self {
            inner: NativeLabels::load(app),
        }
    }

    pub fn locale(&self) -> &str {
        &self.inner.locale
    }

    /// Resolve a catalog key such as `/systemStatus/cpu`.
    pub fn text(&self, key: &str) -> String {
        self.inner.text(key).to_string()
    }

    /// Resolve a key and substitute `{name}` placeholders.
    pub fn format(&self, key: &str, args: &[(&str, &str)]) -> String {
        let mut text = self.text(key);
        for (name, value) in args {
            text = text.replace(&format!("{{{name}}}"), value);
        }
        text
    }
}
