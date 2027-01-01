use crate::shell_preview::formats::{
    ShellPreviewFormat, ShellPreviewRegistrationSummary, filter_preview_formats,
    registration_summary,
};

use super::registry::{
    add_handler_if_missing, notify_shell_association_changed, write_reg_none, write_reg_string,
};
use super::{OPENPLAYER_CAPABILITIES_KEY, OPENPLAYER_PROG_ID, OPENPLAYER_REGISTERED_APP_NAME};
use super::{
    defaults::{DefaultApp, registration_status},
    open_default_apps_settings,
    picker::choose_default_format,
};

const THUMBNAIL_HANDLER_GUID: &str = "{e357fccd-a995-4576-b01f-234630154e96}";
const LEGACY_IMAGE_HANDLER_GUID: &str = "{BB2E617C-0920-11D1-9A0B-00C04FC2D6C1}";
const PROPERTY_THUMBNAIL_HANDLER_CLSID: &str = "{9DBD2C50-62AD-11D0-B806-00C04FD706EC}";

pub(crate) struct AssociationResult {
    pub(crate) changed: usize,
    pub(crate) pending: usize,
    pub(crate) open_error: Option<String>,
}

fn outstanding(
    formats: &[ShellPreviewFormat],
    lookup: impl Fn(&str) -> DefaultApp,
) -> Vec<ShellPreviewFormat> {
    formats
        .iter()
        .copied()
        .filter(|f| !matches!(lookup(f.extension), DefaultApp::OpenPlayer))
        .collect()
}

pub(crate) fn apply_default_formats(
    extensions: Vec<&'static str>,
) -> Result<AssociationResult, String> {
    let names: Vec<_> = extensions.into_iter().map(str::to_owned).collect();
    let formats = filter_preview_formats(&names)?;
    let requested = outstanding(&formats, registration_status);
    if !requested.is_empty() {
        let handler = openplayer_handler_registration()?;
        register_openplayer_handlers(&requested, &handler)?;
        for format in &requested {
            register_playback(format, &handler)?;
            // Only supply a file class for an unclaimed extension. Existing
            // classes and explicit user choices belong to Windows.
            if matches!(
                registration_status(format.extension),
                DefaultApp::Unassigned
            ) {
                add_handler_if_missing(&format!(".{}", format.extension), OPENPLAYER_PROG_ID)?;
            }
        }
        notify_shell_association_changed();
    }
    // Count effective associations, never registry writes. Even a previously
    // unclaimed type can require confirmation on this version of Windows.
    let pending = outstanding(&requested, registration_status);
    let open_error = match pending.as_slice() {
        [] => None,
        [format] => choose_default_format(format.extension).err(),
        _ => open_default_apps_settings().err(),
    };
    Ok(AssociationResult {
        changed: formats.len() - pending.len(),
        pending: pending.len(),
        open_error,
    })
}

pub(in crate::shell_preview) fn register_shell_previews(
    formats: &[ShellPreviewFormat],
) -> Result<ShellPreviewRegistrationSummary, String> {
    let handler = openplayer_handler_registration()?;
    register_openplayer_handlers(formats, &handler)?;

    for format in formats {
        register_preview(format)?;
        register_playback(format, &handler)?;
    }

    notify_shell_association_changed();
    Ok(registration_summary(formats))
}

struct OpenPlayerHandlerRegistration {
    application_key: String,
    executable_name: String,
    icon: String,
    command: String,
}

fn openplayer_handler_registration() -> Result<OpenPlayerHandlerRegistration, String> {
    let executable_path = std::env::current_exe()
        .map_err(|error| format!("failed to resolve OpenPlayer executable: {error}"))?;
    let executable_name = executable_path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "failed to resolve OpenPlayer executable name".to_string())?;
    let executable = executable_path.to_string_lossy().to_string();
    let quoted_executable = format!("\"{executable}\"");

    Ok(OpenPlayerHandlerRegistration {
        application_key: format!("Software\\Classes\\Applications\\{executable_name}"),
        executable_name: executable_name.to_string(),
        icon: format!("{executable},0"),
        command: format!("{quoted_executable} \"%1\""),
    })
}

fn register_openplayer_handlers(
    formats: &[ShellPreviewFormat],
    handler: &OpenPlayerHandlerRegistration,
) -> Result<(), String> {
    write_reg_string(
        "Software\\Classes\\OpenPlayer.Media",
        "",
        "OpenPlayer media file",
    )?;
    write_reg_string(
        "Software\\Classes\\OpenPlayer.Media\\DefaultIcon",
        "",
        &handler.icon,
    )?;
    write_reg_string("Software\\Classes\\OpenPlayer.Media\\shell", "", "open")?;
    // Leave the primary Open verb's localized label and DelegateExecute
    // registration to setup. Do not reintroduce a second "Open with" item.
    write_reg_string(
        "Software\\Classes\\OpenPlayer.Media\\shell\\open\\command",
        "",
        &handler.command,
    )?;
    write_reg_string(
        &handler.application_key,
        "FriendlyAppName",
        OPENPLAYER_REGISTERED_APP_NAME,
    )?;
    write_reg_string(&handler.application_key, "ApplicationIcon", &handler.icon)?;
    write_reg_string(
        &format!("{}\\shell\\open\\command", handler.application_key),
        "",
        &handler.command,
    )?;
    write_reg_string(
        OPENPLAYER_CAPABILITIES_KEY,
        "ApplicationName",
        OPENPLAYER_REGISTERED_APP_NAME,
    )?;
    write_reg_string(
        OPENPLAYER_CAPABILITIES_KEY,
        "ApplicationDescription",
        "High-performance media player",
    )?;
    write_reg_string(
        OPENPLAYER_CAPABILITIES_KEY,
        "ApplicationIcon",
        &handler.icon,
    )?;
    write_reg_string(
        "Software\\RegisteredApplications",
        OPENPLAYER_REGISTERED_APP_NAME,
        OPENPLAYER_CAPABILITIES_KEY,
    )?;

    for format in formats {
        write_reg_string(
            &format!("{}\\SupportedTypes", handler.application_key),
            &format!(".{}", format.extension),
            "",
        )?;
    }

    Ok(())
}

fn register_preview(format: &ShellPreviewFormat) -> Result<(), String> {
    let extension_key = format!("Software\\Classes\\.{}", format.extension);
    write_reg_string(
        &extension_key,
        "PerceivedType",
        format.kind.perceived_type(),
    )?;
    write_reg_string(&extension_key, "Content Type", format.mime)?;
    for guid in [THUMBNAIL_HANDLER_GUID, LEGACY_IMAGE_HANDLER_GUID] {
        add_handler_if_missing(
            &format!(r".{}\ShellEx\{guid}", format.extension),
            PROPERTY_THUMBNAIL_HANDLER_CLSID,
        )?;
    }
    Ok(())
}

fn register_playback(
    format: &ShellPreviewFormat,
    handler: &OpenPlayerHandlerRegistration,
) -> Result<(), String> {
    let extension_key = format!("Software\\Classes\\.{}", format.extension);
    write_reg_none(
        &format!("{extension_key}\\OpenWithProgids"),
        OPENPLAYER_PROG_ID,
    )?;
    write_reg_string(
        &format!("{extension_key}\\OpenWithList\\{}", handler.executable_name),
        "",
        "",
    )?;
    write_reg_string(
        &format!("{OPENPLAYER_CAPABILITIES_KEY}\\FileAssociations"),
        &format!(".{}", format.extension),
        OPENPLAYER_PROG_ID,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unresolved_selected_types_reach_settings() {
        let formats =
            filter_preview_formats(&["mp4".into(), "wav".into(), "mkv".into(), ".MP4".into()])
                .unwrap();
        let requested = outstanding(&formats, |ext| match ext {
            "wav" => DefaultApp::OpenPlayer,
            "mp4" => DefaultApp::Other(None),
            "mkv" => DefaultApp::Unassigned,
            _ => panic!("unselected type"),
        });
        assert_eq!(requested.len(), 2);
        let remaining = outstanding(&requested, |ext| match ext {
            "mkv" => DefaultApp::OpenPlayer,
            "mp4" => DefaultApp::Unknown,
            _ => panic!("already handled"),
        });
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].extension, "mp4");
    }

    #[test]
    fn bad_requests_are_rejected_before_shell_access() {
        assert!(apply_default_formats(vec![]).is_err());
        assert!(apply_default_formats(vec!["mp4", r"\\"]).is_err());
        assert!(apply_default_formats(vec!["mp4", "exe"]).is_err());
    }
}
