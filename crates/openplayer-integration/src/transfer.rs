//! A test build and a regular install can share one client configuration.
//! Never search for arbitrary profiles or trust a command by its name alone.
use super::{
    Change, Harness, Owner, PluginGuide, Receipt, Target, change, conflict, invalid,
    lock_directory, parse, skill,
};
use std::{io, path::Path};

impl Harness {
    pub(super) fn transfer(self, target: &Target, guides: &[PluginGuide]) -> io::Result<()> {
        let Some(base) = target.profile.parent().and_then(Path::parent) else {
            return Ok(());
        };
        if ![
            "dev.openplayer.app/storage",
            "dev.openplayer.desktop/storage",
        ]
        .iter()
        .any(|dir| base.join(dir) == target.profile)
        {
            return Ok(());
        }
        let config = self.configuration(target, Owner::Transfer, false)?;
        let Some((profile, executable)) = config.previous else {
            return Ok(());
        };
        let Some(folder) = profile.parent() else {
            return Ok(());
        };
        let name = folder
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let test = name == "dev.openplayer.gpui-smoke"
            || name
                .strip_prefix("dev.openplayer.gpui-smoke-")
                .is_some_and(|s| {
                    !s.is_empty()
                        && s.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                });
        if !test
            || folder.parent() != Some(base)
            || profile != folder.join("storage")
            || !executable.is_absolute()
            || !target.executable.is_file()
        {
            return Ok(());
        }

        let old_dir = profile.join("integrations");
        let old_path = old_dir.join(format!("{self:?}.json"));
        for dir in [folder, &profile, &old_dir] {
            skill::check_directory(dir)?;
        }
        if !old_path.try_exists()? {
            return Ok(());
        }
        let _source = lock_directory(&old_dir)?;
        let before = change::read(&old_path)?;
        let Some(old) = parse(before.as_deref())? else {
            return Ok(());
        };
        let skills = self.skills(target);
        if old.config != config.change.path
            || old.skills != skills
            || old.executable != executable
            || !skill::inspect(&skills, &old.hashes)?
        {
            return Err(conflict(&old_path));
        }
        let path = self.receipt_path(target);
        let dir = path.parent().ok_or_else(invalid)?;
        skill::check_directory(dir)?;
        let _destination = lock_directory(dir)?;
        if path.try_exists()? {
            return Err(conflict(&path));
        }
        let mut changes = Vec::new();
        let hashes = skill::plan(&skills, &old.hashes, Some(guides), &mut changes)?;
        let record = Receipt {
            executable: target.executable.clone(),
            config: config.change.path.clone(),
            skills,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            hashes,
        };
        changes.push(config.change);
        changes.push(Change {
            path,
            before: None,
            after: Some(serde_json::to_string_pretty(&record)?),
        });
        changes.push(Change {
            path: old_path,
            before,
            after: None,
        });
        change::commit(changes)
    }
}
