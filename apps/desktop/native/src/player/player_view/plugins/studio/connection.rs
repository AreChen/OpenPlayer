use super::Options;
use crate::player::player_view::quick_open::address::AddressInput;
use gpui::{App, AppContext, Entity};
use reqwest::Url;

pub(super) struct Editor {
    pub base: Entity<AddressInput>,
    pub model: Entity<AddressInput>,
    pub key: Entity<AddressInput>,
    pub error: Option<&'static str>,
}

impl Editor {
    pub fn new(config: &Options, cx: &mut App) -> Self {
        Self {
            base: cx.new(|cx| AddressInput::new(config.endpoint.clone(), cx)),
            model: cx.new(|cx| AddressInput::new(config.model.clone(), cx)),
            key: cx.new(AddressInput::password),
            error: None,
        }
    }
    pub fn apply(&mut self, cfg: &mut Options, secret: &mut Option<String>, cx: &App) -> bool {
        let result = validate(
            self.base.read(cx).text(),
            self.model.read(cx).text(),
            self.key.read(cx).text(),
        );
        match result {
            Ok((base, model, key)) => {
                if base != cfg.endpoint || key.is_some() {
                    *secret = key;
                }
                cfg.endpoint = base;
                cfg.model = model;
                true
            }
            Err(message) => {
                self.error = Some(message);
                false
            }
        }
    }
}

pub(super) fn validate(
    base: &str,
    model: &str,
    key: &str,
) -> Result<(String, String, Option<String>), &'static str> {
    let base = base.trim().trim_end_matches('/');
    let base = base
        .strip_suffix("/responses")
        .unwrap_or(base)
        .trim_end_matches('/');
    let url = Url::parse(base).map_err(|_| "invalidUrl")?;
    if base.len() > 512
        || base.contains(['?', '#', '@', '\\'])
        || base.contains(char::is_whitespace)
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || !(url.scheme() == "https"
            || url.scheme() == "http"
                && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
    {
        return Err("invalidUrl");
    }
    let model = model.trim();
    if model.is_empty()
        || model.len() > 128
        || model.starts_with("sk-")
        || model.contains(char::is_whitespace)
        || model.contains("://")
    {
        return Err("invalidModel");
    }
    let key = key.trim();
    if key.len() > 4096 || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("invalidKey");
    }
    Ok((
        url.as_str().trim_end_matches('/').to_owned(),
        model.to_owned(),
        (!key.is_empty()).then(|| key.to_owned()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blank_by_default_and_legacy_presets_are_ignored() {
        let cfg: Options = serde_json::from_str(
            r#"{"endpoint":"https://example.invalid","model":"legacy","bilingual":false}"#,
        )
        .unwrap();
        assert!(cfg.endpoint.is_empty() && cfg.model.is_empty() && !cfg.bilingual);
        assert!(Options::default().endpoint.is_empty());
        assert!(Options::default().model.is_empty());
    }
    #[test]
    fn accepts_base_or_complete_responses_url_and_rejects_unsafe_input() {
        let (url, _, secret) =
            validate(" https://example.org/v1/responses/ ", "custom", "").unwrap();
        assert_eq!(url, "https://example.org/v1");
        assert!(secret.is_none());
        assert!(validate("http://127.0.0.1:8888/v1", "custom", "").is_ok());
        for invalid in [
            "",
            "http://example.net",
            "https://host/path?key=x",
            "https://name:pass@host",
            "https://host/#abc",
        ] {
            assert_eq!(validate(invalid, "custom", "").unwrap_err(), "invalidUrl");
        }
        assert!(validate("https://example.org", "", "").is_err());
        assert!(validate("https://example.org", "custom", "two tokens").is_err());
    }
}
