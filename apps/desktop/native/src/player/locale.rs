use std::sync::{Arc, LazyLock};

use serde_json::Value;

// One registry for the settings picker, MCP input validation, search and embedded resources.
macro_rules! languages {
    ($($tag:literal),+ $(,)?) => {
        pub(super) const LANGUAGES: &[&str] = &[$($tag),+];

        fn resource(id: &str) -> &'static Arc<Value> {
            match id {
                $($tag => {
                    static DATA: LazyLock<Arc<Value>> = LazyLock::new(|| {
                        Arc::new(serde_json::from_str(include_str!(concat!("locale/", $tag, ".json")))
                            .expect(concat!("valid labels for ", $tag)))
                    });
                    &DATA
                })+
                _ => unreachable!("unresolved language"),
            }
        }
    };
}

languages!(
    "en-US", "zh-CN", "zh-Hant", "ja-JP", "ko-KR", "es-ES", "pt-BR", "fr-FR", "de-DE"
);

pub(super) fn supported(id: &str) -> bool {
    id == "system" || LANGUAGES.contains(&id)
}

fn match_locale(tag: &str) -> Option<&'static str> {
    let mut parts = tag.split(['.', '@']).next()?.split(['-', '_']);
    let language = parts.next()?;
    if language.eq_ignore_ascii_case("zh") {
        for part in parts {
            if ["Hant", "TW", "HK", "MO"]
                .iter()
                .any(|s| part.eq_ignore_ascii_case(s))
            {
                return Some("zh-Hant");
            }
            if part.eq_ignore_ascii_case("Hans") {
                break;
            }
        }
        return Some("zh-CN");
    }
    LANGUAGES.iter().copied().find(|id| {
        id.split_once('-')
            .is_some_and(|(primary, _)| language.eq_ignore_ascii_case(primary))
    })
}

pub(super) fn resolve_language(language: &str) -> &'static str {
    static SYSTEM: LazyLock<&str> = LazyLock::new(|| {
        sys_locale::get_locales()
            .find_map(|tag| match_locale(&tag))
            .unwrap_or("en-US")
    });
    if language == "system" || language.is_empty() {
        return *SYSTEM;
    }
    LANGUAGES
        .iter()
        .copied()
        .find(|id| *id == language)
        .or_else(|| match_locale(language))
        .unwrap_or("en-US")
}

pub(super) fn labels(language: &str) -> Arc<Value> {
    Arc::clone(resource(resolve_language(language)))
}

pub(super) fn label(language: &str, key: &str) -> &'static str {
    key.split('.')
        .try_fold(
            resource(resolve_language(language)).as_ref(),
            |labels, part| labels.get(part),
        )
        .and_then(Value::as_str)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_selection_uses_script_before_region() {
        for (tag, expected) in [
            ("zh_TW.UTF-8", "zh-Hant"),
            ("zh-hk", "zh-Hant"),
            ("zh-MO", "zh-Hant"),
            ("zh-Hant-CN", "zh-Hant"),
            ("zh-Hans-HK", "zh-CN"),
            ("zh-SG", "zh-CN"),
            ("es-MX", "es-ES"),
            ("pt_PT.UTF-8", "pt-BR"),
            ("de-AT", "de-DE"),
            ("ja-JP", "ja-JP"),
            ("ko", "ko-KR"),
            ("fr-CA", "fr-FR"),
            ("esoteric", "en-US"),
            ("C", "en-US"),
        ] {
            assert_eq!(resolve_language(tag), expected);
        }
        let picker = &resource("en-US")["settings"]["appearance"]["languages"];
        assert_eq!(picker.as_object().unwrap().len(), LANGUAGES.len() + 1);
        assert!(!supported("es-MX"));
        assert!(supported("system"));
        for &tag in LANGUAGES {
            assert!(supported(tag));
            assert_eq!(resolve_language(tag), tag);
            assert!(Arc::ptr_eq(&labels(tag), &labels(tag)));
            assert!(!label(tag, &format!("settings.appearance.languages.{tag}")).is_empty());
        }
    }
}
