#[cfg(windows)]
mod defaults;
#[cfg(windows)]
mod picker;
#[cfg(windows)]
pub(crate) use registration::{AssociationResult, apply_default_formats};
#[cfg(windows)]
mod play_verb;
#[cfg(windows)]
pub(crate) use play_verb::{ExplorerVerb, play_verb_enabled, set_play_verb_enabled};
#[cfg(windows)]
mod registration;
#[cfg(windows)]
mod registry;
#[cfg(windows)]
mod settings;

#[cfg(not(windows))]
use super::formats::{ShellPreviewFormat, ShellPreviewRegistrationSummary};

#[cfg(windows)]
pub(crate) use defaults::{ShellPreviewDefaultStatus, shell_preview_default_status};
#[cfg(windows)]
pub(super) use registration::register_shell_previews;
#[cfg(windows)]
pub(super) use settings::open_default_apps_settings;

#[cfg(windows)]
const OPENPLAYER_PROG_ID: &str = "OpenPlayer.Media";
#[cfg(windows)]
const OPENPLAYER_REGISTERED_APP_NAME: &str = "OpenPlayer";
#[cfg(windows)]
const OPENPLAYER_CAPABILITIES_KEY: &str = "Software\\OpenPlayer\\Capabilities";

#[cfg(not(windows))]
pub(super) fn register_shell_previews(
    _formats: &[ShellPreviewFormat],
) -> Result<ShellPreviewRegistrationSummary, String> {
    Err("Explorer preview registration is only available on Windows".to_string())
}

#[cfg(not(windows))]
pub(super) fn open_default_apps_settings() -> Result<(), String> {
    Err("Windows default apps settings are only available on Windows".to_string())
}

#[cfg(windows)]
fn wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
