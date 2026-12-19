//! An optional per-user Explorer command. SystemFileAssociations keeps it
//! available even when another application owns the extension's open verb.
use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE};

use super::registry::notify_shell_association_changed;
use crate::media_paths::SUPPORTED_MEDIA_EXTENSIONS;

// Keep the verb and path marker in sync with openplayer-windows.nsi.
const OWNER: &str = "OpenPlayerPath";

fn verb_path(extension: &str) -> String {
    format!(r"Software\Classes\SystemFileAssociations\.{extension}\shell\OpenPlayer.Play")
}

fn command(exe: &str) -> String {
    format!(r#""{exe}" "%1""#)
}

fn enabled(user: &Key, exe: &str) -> bool {
    let expected = command(exe);
    SUPPORTED_MEDIA_EXTENSIONS.iter().all(|ext| {
        user.open(verb_path(ext)).is_ok_and(|verb| {
            verb.get_string(OWNER).is_ok_and(|path| path == exe)
                && verb
                    .open("command")
                    .and_then(|key| key.get_string(""))
                    .is_ok_and(|cmd| cmd == expected)
        })
    })
}

pub(crate) fn play_verb_enabled() -> bool {
    std::env::current_exe()
        .is_ok_and(|path| path.to_str().is_some_and(|exe| enabled(CURRENT_USER, exe)))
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
    key.create("command")
        .and_then(|k| k.set_string("", command(&value.exe)))
        .map_err(|e| e.to_string())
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

fn configure(user: &Key, machine: &Key, exe: &str, label: Option<&str>) -> Result<(), String> {
    let target = label.map(|label| Verb {
        exe: exe.into(),
        label: label.into(),
    });
    let mut changes = Vec::new();
    for ext in SUPPORTED_MEDIA_EXTENSIONS {
        let path = verb_path(ext);
        let previous = if let Some(key) = optional(user.open(&path))? {
            let owner = optional(key.get_string(OWNER))?;
            let current = optional(key.open("command").and_then(|k| k.get_string("")))?;
            let Some(old) =
                owner.filter(|old| current.as_ref().is_some_and(|cmd| cmd == &command(old)))
            else {
                if target.is_none() {
                    continue;
                }
                return Err(format!(".{ext}: OpenPlayer.Play is already in use"));
            };
            Some(Verb {
                exe: old,
                label: key.get_string("").map_err(|e| e.to_string())?,
            })
        } else {
            if target.is_some() && optional(machine.open(&path))?.is_some() {
                return Err(format!(".{ext}: OpenPlayer.Play is already in use"));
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

pub(crate) fn set_play_verb_enabled(enabled: bool, label: &str) -> Result<(), String> {
    let path = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = path.to_str().ok_or("Invalid OpenPlayer executable path")?;
    if enabled && (label.trim().is_empty() || label.contains('\0')) {
        return Err("Invalid Explorer command label".into());
    }
    configure(CURRENT_USER, LOCAL_MACHINE, exe, enabled.then_some(label))?;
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
    fn isolated_explorer_verbs_install_move_rollback_and_leave_other_commands_intact() {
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
        let moved = r"D:\New Player\openplayer-desktop.exe";
        let first = verb_path(SUPPORTED_MEDIA_EXTENSIONS[0]);
        let last = verb_path(SUPPORTED_MEDIA_EXTENSIONS.last().unwrap());
        let conflict = machine.create(&last).unwrap();
        conflict.set_string("", "Third party").unwrap();
        assert!(configure(&user, &machine, exe, Some("Play")).is_err());
        assert!(
            user.open(&first).is_err(),
            "earlier changes should roll back"
        );
        assert_eq!(conflict.get_string("").unwrap(), "Third party");
        drop(conflict);
        machine.remove_tree(&last).unwrap();
        for path in [exe, exe, moved] {
            configure(&user, &machine, path, Some("用 OpenPlayer 播放")).unwrap();
            assert!(enabled(&user, path));
        }
        assert!(!enabled(&user, exe));
        let verb = user.open(&first).unwrap();
        assert_eq!(verb.get_string("NeverDefault").unwrap(), "");
        assert_eq!(verb.get_string("").unwrap(), "用 OpenPlayer 播放");
        assert_eq!(
            verb.get_string("Icon").unwrap(),
            r#""D:\New Player\openplayer-desktop.exe",0"#
        );
        assert_eq!(
            verb.open("command").unwrap().get_string("").unwrap(),
            r#""D:\New Player\openplayer-desktop.exe" "%1""#
        );
        drop(verb);
        let foreign = user.create(format!(r"{last}\command")).unwrap();
        foreign.set_string("", "Other command").unwrap();
        assert!(!enabled(&user, moved));
        assert!(configure(&user, &machine, moved, Some("New label")).is_err());
        assert_eq!(
            user.open(&first).unwrap().get_string("").unwrap(),
            "用 OpenPlayer 播放"
        );
        for _ in 0..2 {
            configure(&user, &machine, moved, None).unwrap();
            assert!(user.open(&first).is_err());
            assert_eq!(foreign.get_string("").unwrap(), "Other command");
        }
    }
}
