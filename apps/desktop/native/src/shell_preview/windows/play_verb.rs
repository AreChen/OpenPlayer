//! Optional per-user Explorer commands. The DelegateExecute classes live in
//! the installed shell DLL. Never register global commands for a portable build.
use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE};

use super::registry::notify_shell_association_changed;
use crate::media_paths::SUPPORTED_MEDIA_EXTENSIONS;

// Keep the verb and path marker in sync with openplayer-windows.nsi.
const OWNER: &str = "OpenPlayerPath";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExplorerVerb {
    Play,
    Append,
}

impl ExplorerVerb {
    fn name(self) -> &'static str {
        match self {
            Self::Play => "OpenPlayer.Play",
            Self::Append => "OpenPlayer.Append",
        }
    }

    fn class(self) -> &'static str {
        match self {
            Self::Play => "{438ADABF-166D-4289-B6AC-1316FA9E9826}",
            Self::Append => "{72127EDA-71DB-4A95-8870-3BE4DC042ABB}",
        }
    }

    fn verb_path(self, extension: &str) -> String {
        let location = if extension.is_empty() {
            "Directory".into()
        } else {
            format!(r"SystemFileAssociations\.{extension}")
        };
        format!(r"Software\Classes\{location}\shell\{}", self.name())
    }

    fn command(self, exe: &str) -> String {
        match self {
            Self::Play => format!(r#""{exe}" "%1""#),
            Self::Append => format!(r#""{exe}" --explorer-append "%1""#),
        }
    }

    fn installed(self, exe: &str) -> bool {
        let key = format!(r"Software\Classes\CLSID\{}\InprocServer32", self.class());
        let Ok(value) = CURRENT_USER.open(key).and_then(|key| key.get_string("")) else {
            return false;
        };
        let path = std::path::Path::new(&value);
        path.parent() == Some(std::path::Path::new(exe).with_file_name("shell").as_path())
            && path.is_file()
    }
}

use ExplorerVerb::{Append, Play};

fn locations() -> impl Iterator<Item = &'static str> {
    std::iter::once("").chain(SUPPORTED_MEDIA_EXTENSIONS.iter().copied())
}

fn enabled(user: &Key, exe: &str, kind: ExplorerVerb) -> Result<bool, String> {
    // A missing entry is editable. A failed read must not offer to overwrite it.
    for ext in locations() {
        let Some(verb) = optional(user.open(kind.verb_path(ext)))? else {
            return Ok(false);
        };
        let Some(owner) = optional(verb.get_string(OWNER))? else {
            return Ok(false);
        };
        if !owner.eq_ignore_ascii_case(exe) {
            return Ok(false);
        }
        let Some(key) = optional(verb.open("command"))? else {
            return Ok(false);
        };
        if optional(key.get_string(""))?.as_deref() != Some(kind.command(&owner).as_str())
            || optional(key.get_string("DelegateExecute"))?.as_deref() != Some(kind.class())
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn play_verb_enabled() -> Result<[bool; 2], String> {
    let path = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = path.to_str().ok_or("Invalid OpenPlayer executable path")?;
    Ok([
        enabled(CURRENT_USER, exe, Play)?,
        enabled(CURRENT_USER, exe, Append)?,
    ])
}

fn optional<T>(result: windows_registry::Result<T>) -> Result<Option<T>, String> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(err) if matches!(err.code().0 as u32, 0x8007_0002 | 0x8007_0003) => Ok(None),
        Err(err) => Err(err.to_string()),
    }
}

#[derive(Debug, PartialEq)]
struct Verb {
    kind: ExplorerVerb,
    delegated: bool,
    exe: String,
    label: String,
}

fn write(user: &Key, path: &str, value: Option<&Verb>) -> Result<(), String> {
    let Some(value) = value else {
        return optional(user.remove_tree(path)).map(|_| ());
    };
    let key = user.create(path).map_err(|e| e.to_string())?;
    let icon = format!(r#""{}",0"#, value.exe);
    for (name, text) in [
        (OWNER, value.exe.as_str()),
        ("", &value.label),
        ("Icon", &icon),
        ("NeverDefault", ""),
        ("MultiSelectModel", "Player"),
    ] {
        key.set_string(name, text).map_err(|e| e.to_string())?;
    }
    let command = key.create("command").map_err(|e| e.to_string())?;
    command
        .set_string("", value.kind.command(&value.exe))
        .map_err(|e| e.to_string())?;
    if value.delegated {
        command
            .set_string("DelegateExecute", value.kind.class())
            .map_err(|e| e.to_string())?;
        if value.kind == Play && !path.contains(r"\Directory\") {
            key.set_string("CommandStateHandler", value.kind.class())
                .map_err(|e| e.to_string())?;
        }
    } else {
        // Restore the pre-upgrade single-file verb on rollback.
        optional(command.remove_value("DelegateExecute"))?;
        optional(key.remove_value("CommandStateHandler"))?;
    }
    Ok(())
}

// Some Windows installations disable registry transactions. Snapshot our
// commands first, then restore every touched entry if a write fails.
fn apply(
    changes: &[(String, Option<Verb>)],
    target: Option<&Verb>,
    mut publish: impl FnMut(&str, Option<&Verb>) -> Result<(), String>,
) -> Result<(), String> {
    for (index, (path, _)) in changes.iter().enumerate() {
        if let Err(mut err) = publish(path, target) {
            let mut rollback = None;
            for (path, old) in changes[..=index].iter().rev() {
                if let Err(failure) = publish(path, old.as_ref()) {
                    rollback.get_or_insert(failure);
                }
            }
            if let Some(reason) = rollback {
                err.push_str(&format!(" (restore: {reason})"));
            }
            return Err(err);
        }
    }
    Ok(())
}

fn configure(
    user: &Key,
    machine: &Key,
    exe: &str,
    kind: ExplorerVerb,
    label: Option<&str>,
) -> Result<(), String> {
    let target = label.map(|label| Verb {
        kind,
        delegated: true,
        exe: exe.into(),
        label: label.into(),
    });
    let mut changes = Vec::new();
    for ext in locations() {
        let path = kind.verb_path(ext);
        let previous = if let Some(key) = optional(user.open(&path))? {
            let owner = optional(key.get_string(OWNER))?;
            let current = optional(key.open("command").and_then(|k| k.get_string("")))?;
            let delegate = optional(
                key.open("command")
                    .and_then(|k| k.get_string("DelegateExecute")),
            )?;
            let Some(old) = owner.filter(|old| {
                old.eq_ignore_ascii_case(exe)
                    && current
                        .as_ref()
                        .is_some_and(|cmd| cmd == &kind.command(old))
                    && delegate.as_ref().is_none_or(|id| id == kind.class())
            }) else {
                if target.is_none() {
                    continue;
                }
                return Err(format!("{path} is already in use"));
            };
            Some(Verb {
                kind,
                delegated: delegate.is_some(),
                exe: old,
                label: key.get_string("").map_err(|e| e.to_string())?,
            })
        } else {
            if target.is_some() && optional(machine.open(&path))?.is_some() {
                return Err(format!("{path} is already in use"));
            }
            None
        };
        if previous != target {
            changes.push((path, previous));
        }
    }
    apply(&changes, target.as_ref(), |path, value| {
        write(user, path, value)
    })
}

pub(crate) fn set_play_verb_enabled(
    kind: ExplorerVerb,
    enabled: bool,
    label: &str,
) -> Result<(), String> {
    let path = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = path.to_str().ok_or("Invalid OpenPlayer executable path")?;
    if enabled && (label.trim().is_empty() || label.contains('\0')) {
        return Err("Invalid Explorer command label".into());
    }
    if enabled && !kind.installed(exe) {
        return Err("Missing Windows Explorer integration".into());
    }
    configure(
        CURRENT_USER,
        LOCAL_MACHINE,
        exe,
        kind,
        enabled.then_some(label),
    )?;
    notify_shell_association_changed();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(String);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = CURRENT_USER.remove_tree(&self.0);
        }
    }

    #[test]
    fn rolls_back_partial_writes_in_reverse_order() {
        let command = Verb {
            kind: Play,
            delegated: true,
            exe: "player".into(),
            label: "Play".into(),
        };
        let pending = [
            ("first".into(), None),
            ("second".into(), None),
            ("third".into(), None),
        ];
        let mut calls = Vec::new();
        let result = apply(&pending, Some(&command), |path, value| {
            calls.push((path.to_string(), value.is_some()));
            if path == "second" && value.is_some() {
                Err("denied".into())
            } else {
                Ok(())
            }
        });
        assert_eq!(result.unwrap_err(), "denied");
        assert_eq!(
            calls,
            [
                ("first".into(), true),
                ("second".into(), true),
                ("second".into(), false),
                ("first".into(), false)
            ]
        );
    }

    #[test]
    fn isolated_explorer_verbs_install_rollback_and_leave_other_commands_intact() {
        // Both simulated hives are under one unique, non-Shell namespace.
        let fixture = Fixture(format!(
            r"Software\OpenPlayerVerbTest-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let root = CURRENT_USER.create(&fixture.0).unwrap();
        let user = root.create("User").unwrap();
        let machine = root.create("Machine").unwrap();
        let exe = r"C:\Program Files\视频\openplayer-desktop.exe";
        let first = Play.verb_path(SUPPORTED_MEDIA_EXTENSIONS[0]);
        let last = Play.verb_path(SUPPORTED_MEDIA_EXTENSIONS.last().unwrap());
        let conflict = machine.create(&last).unwrap();
        conflict.set_string("", "Third party").unwrap();
        assert!(configure(&user, &machine, exe, Play, Some("Play")).is_err());
        assert!(
            user.open(&first).is_err(),
            "earlier changes should roll back"
        );
        assert_eq!(conflict.get_string("").unwrap(), "Third party");
        drop(conflict);
        machine.remove_tree(&last).unwrap();
        for _ in 0..2 {
            configure(&user, &machine, exe, Play, Some("用 OpenPlayer 播放")).unwrap();
            assert_eq!(enabled(&user, exe, Play), Ok(true));
        }
        assert_eq!(enabled(&user, exe, Append), Ok(false));
        configure(&user, &machine, exe, Append, Some("追加到播放列表")).unwrap();
        assert_eq!(enabled(&user, exe, Append), Ok(true));
        assert_eq!(enabled(&user, &exe.to_ascii_uppercase(), Append), Ok(true));
        let malformed = user.create(Append.verb_path("")).unwrap();
        malformed.set_u32(OWNER, 1).unwrap();
        assert!(enabled(&user, exe, Append).is_err());
        malformed.set_string(OWNER, exe).unwrap();
        drop(malformed);
        let folder = user.open(Append.verb_path("")).unwrap();
        assert_eq!(
            folder
                .open("command")
                .unwrap()
                .get_string("DelegateExecute")
                .unwrap(),
            Append.class()
        );
        assert_eq!(
            folder.open("command").unwrap().get_string("").unwrap(),
            Append.command(exe)
        );
        drop(folder);
        configure(&user, &machine, exe, Append, None).unwrap();
        assert_eq!(enabled(&user, exe, Append), Ok(false));
        assert_eq!(enabled(&user, exe, Play), Ok(true));
        let other = r"D:\New Player\openplayer-desktop.exe";
        assert!(configure(&user, &machine, other, Play, Some("Other")).is_err());
        let verb = user.open(&first).unwrap();
        assert_eq!(verb.get_string("NeverDefault").unwrap(), "");
        assert_eq!(verb.get_string("").unwrap(), "用 OpenPlayer 播放");
        assert_eq!(
            verb.get_string("Icon").unwrap(),
            r#""C:\Program Files\视频\openplayer-desktop.exe",0"#
        );
        assert_eq!(
            verb.open("command").unwrap().get_string("").unwrap(),
            r#""C:\Program Files\视频\openplayer-desktop.exe" "%1""#
        );
        drop(verb);
        let foreign = user.create(format!(r"{last}\command")).unwrap();
        foreign.set_string("", "Other command").unwrap();
        assert_eq!(enabled(&user, exe, Play), Ok(false));
        assert!(configure(&user, &machine, exe, Play, Some("New label")).is_err());
        assert_eq!(
            user.open(&first).unwrap().get_string("").unwrap(),
            "用 OpenPlayer 播放"
        );
        for _ in 0..2 {
            configure(&user, &machine, exe, Play, None).unwrap();
            assert!(user.open(&first).is_err());
            assert_eq!(foreign.get_string("").unwrap(), "Other command");
        }
    }
}
