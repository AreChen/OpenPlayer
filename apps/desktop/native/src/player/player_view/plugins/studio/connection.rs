use super::{Options, PlayerView, Studio};
use crate::player::controller::Controller;
use crate::player::player_view::quick_open::address::AddressInput;
use gpui::{App, AppContext, Context, Entity, Subscription};
use reqwest::Url;

impl Studio {
    pub(super) fn change_connection(
        &mut self,
        action: &str,
        controller: &mut Controller,
        cx: &mut Context<PlayerView>,
    ) -> Result<(), &'static str> {
        let mut config = self.config.clone();
        let mut secret = self.secret.clone();
        match action {
            "reset" => {
                config.endpoint.clear();
                config.model.clear();
                secret = None;
            }
            "clear" => secret = None,
            _ => {
                let Some(editor) = &mut self.editor else {
                    return Ok(());
                };
                if !editor.apply(&mut config, &mut secret, cx) {
                    return Ok(());
                }
            }
        }
        let temporary = action == "apply";
        config.saved_key = !temporary && secret.is_some();
        if !temporary {
            #[cfg(windows)]
            {
                let vault = self.vault.as_ref().ok_or("keyError")?;
                let previous: Options = controller
                    .plugin_preference(&format!("service:{}", self.id))
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default();
                let old_key = previous
                    .saved_key
                    .then(|| vault.read(&previous.endpoint).ok().flatten())
                    .flatten();
                if secret.is_some() || previous.saved_key || matches!(action, "reset" | "clear") {
                    vault
                        .save(&config.endpoint, secret.as_deref())
                        .map_err(|err| {
                            if err.kind() == std::io::ErrorKind::InvalidInput {
                                "keySize"
                            } else {
                                "keyError"
                            }
                        })?;
                }
                if controller
                    .save_service_connection(
                        &self.id,
                        &config.endpoint,
                        &config.model,
                        config.saved_key,
                    )
                    .is_err()
                {
                    let _ = vault.save(&previous.endpoint, old_key.as_deref());
                    return Err("keyError");
                }
            }
            #[cfg(not(windows))]
            {
                // No credential vault on these platforms. Never put keys in preferences.
                if secret.is_some() {
                    return Err("noVault");
                }
                controller
                    .save_service_connection(&self.id, &config.endpoint, &config.model, false)
                    .map_err(|_| "keyError")?;
            }
        }
        self.config = config;
        self.secret = secret;
        self.temporary = temporary;
        self.editor = (action == "reset").then(|| Editor::new(&self.config, cx));
        Ok(())
    }
}

pub(super) struct Editor {
    pub base: Entity<AddressInput>,
    pub model: Entity<AddressInput>,
    pub key: Entity<AddressInput>,
    pub error: Option<&'static str>,
    _changes: [Subscription; 3],
}

impl Editor {
    pub fn new(config: &Options, cx: &mut Context<PlayerView>) -> Self {
        let base = cx.new(|cx| AddressInput::new(config.endpoint.clone(), cx));
        let model = cx.new(|cx| AddressInput::new(config.model.clone(), cx));
        let key = cx.new(AddressInput::password);
        // The parent paints these fields inline. Wake it even when video is idle
        // so Windows receives the current input handler on each focus change.
        let changes = [&base, &model, &key].map(|field| cx.observe(field, |_, _, cx| cx.notify()));
        Self {
            base,
            model,
            key,
            error: None,
            _changes: changes,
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
