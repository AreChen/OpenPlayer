use std::sync::LazyLock;

use serde_json::Value;
#[cfg(windows)]
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;

static ENGLISH: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("locale/en-US.json")).expect("valid native English labels")
});
static SPANISH: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("locale/es-ES.json")).expect("valid native Spanish labels")
});
static CHINESE: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("locale/zh-CN.json")).expect("valid native Chinese labels")
});

pub(super) fn resolve_language(language: &str) -> &'static str {
    match language {
        "zh-CN" => "zh-CN",
        "es-ES" => "es-ES",
        "en-US" => "en-US",
        #[cfg(unix)]
        _ => {
            let name = ["LC_ALL", "LC_MESSAGES", "LANG"]
                .iter()
                .filter_map(std::env::var_os)
                .find(|value| !value.is_empty());
            if let Some(value) = name {
                let value = value.to_string_lossy().to_ascii_lowercase();
                if value.starts_with("zh") {
                    "zh-CN"
                } else if value.starts_with("es") {
                    "es-ES"
                } else {
                    "en-US"
                }
            } else {
                "en-US"
            }
        }
        #[cfg(windows)]
        _ => {
            const PRIMARY_LANGUAGE_MASK: u16 = 0x03ff;
            const LANG_CHINESE: u16 = 0x04;
            const LANG_SPANISH: u16 = 0x0a;
            let ui_language = unsafe { GetUserDefaultUILanguage() };
            match ui_language & PRIMARY_LANGUAGE_MASK {
                LANG_CHINESE => "zh-CN",
                LANG_SPANISH => "es-ES",
                _ => "en-US",
            }
        }
    }
}

pub(super) fn labels(language: &str) -> &'static Value {
    match resolve_language(language) {
        "zh-CN" => &CHINESE,
        "es-ES" => &SPANISH,
        _ => &ENGLISH,
    }
}

pub(super) fn label(language: &str, key: &str) -> &'static str {
    key.split('.')
        .try_fold(labels(language), |labels, part| labels.get(part))
        .and_then(Value::as_str)
        .unwrap_or_default()
}
