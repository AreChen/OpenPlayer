use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    fs, io,
    path::Path,
};

use sha2::{Digest, Sha256};

use super::{
    PluginGuide,
    change::{self, Change},
    conflict, invalid,
};

pub(crate) type Files = BTreeMap<String, String>;

const INDEX: &str = "openplayer/references/plugins/index.md";
const PLUGIN: &str = "openplayer/references/plugins/plugin-";
const BUNDLE: &[(&str, &str)] = &[
    (
        "openplayer/SKILL.md",
        include_str!("../skills/openplayer/SKILL.md"),
    ),
    (
        "openplayer-plugin-dev/SKILL.md",
        include_str!("../skills/openplayer-plugin-dev/SKILL.md"),
    ),
    (
        "openplayer-plugin-dev/references/sdk.md",
        include_str!("../skills/openplayer-plugin-dev/references/sdk.md"),
    ),
    (
        "openplayer-plugin-dev/references/examples/smart-capture-v3.opplugin.json",
        include_str!("../../openplayer-plugin-sdk/examples/smart-capture-v3.opplugin.json"),
    ),
    (
        "openplayer-plugin-dev/references/examples/smart-capture-skill.md",
        include_str!("../../openplayer-plugin-sdk/examples/skills/smart-capture/SKILL.md"),
    ),
    (
        "openplayer-plugin-dev/references/examples/smart-capture.opplugin.json",
        include_str!("../../openplayer-plugin-sdk/examples/smart-capture.opplugin.json"),
    ),
    (
        "openplayer-plugin-dev/references/examples/smart_capture.rs",
        include_str!("../../openplayer-plugin-sdk/examples/smart_capture.rs"),
    ),
];

fn token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_+".contains(&b))
}

fn allowed(file: &str) -> bool {
    file == INDEX
        || BUNDLE.iter().any(|(name, _)| *name == file)
        || file
            .strip_prefix(PLUGIN)
            .and_then(|s| s.strip_suffix(".md"))
            .is_some_and(token)
}

fn bundle(guides: &[PluginGuide]) -> io::Result<Files> {
    let mut files: Files = BUNDLE
        .iter()
        .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
        .collect();
    let mut index = String::from(
        "# Authorized OpenPlayer plugins\n\nVerify availability and input schemas with the live tool list. Load only the relevant guide.\n\n",
    );
    let mut ids = BTreeSet::new();
    let mut guides = guides.iter().collect::<Vec<_>>();
    guides.sort_by_key(|g| &g.id);
    for g in guides {
        if !token(&g.id)
            || !token(&g.version)
            || !ids.insert(g.id.to_ascii_lowercase())
            || g.markdown.trim().is_empty()
            || g.markdown.len() > 256 * 1024
            || g.markdown.contains('\0')
        {
            return Err(invalid());
        }
        writeln!(index, "- [{}](plugin-{}.md) {}", g.id, g.id, g.version).unwrap();
        files.insert(format!("{PLUGIN}{}.md", g.id), g.markdown.clone());
    }
    if ids.is_empty() {
        index.push_str("No plugin guides are authorized for this client.\n");
    }
    files.insert(INDEX.to_owned(), index);
    Ok(files)
}

fn digest(text: &str) -> String {
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(text.as_bytes()) {
        write!(hex, "{byte:02x}").unwrap();
    }
    hex
}

pub(super) fn check_directory(dir: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dir) {
        #[cfg(windows)]
        Ok(m) if std::os::windows::fs::MetadataExt::file_attributes(&m) & 0x400 != 0 => {
            Err(conflict(dir))
        }
        Ok(m) if m.is_dir() && !m.is_symlink() => Ok(()),
        Ok(_) => Err(conflict(dir)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

pub(super) fn withdraw(
    root: &Path,
    hashes: &mut Files,
    guides: &[PluginGuide],
    changes: &mut Vec<Change>,
) -> io::Result<()> {
    let desired = bundle(guides)?;
    let stale = hashes
        .keys()
        .filter(|k| k.starts_with(PLUGIN) && !desired.contains_key(*k))
        .cloned()
        .collect::<Vec<_>>();
    if stale.is_empty() {
        return Ok(());
    }
    for name in stale {
        if let Ok(before) = current(root, &name, hashes) {
            hashes.remove(&name);
            changes.push(Change {
                path: root.join(name),
                before,
                after: None,
            });
        }
    }
    if let Ok(Some(before)) = current(root, INDEX, hashes) {
        let available = guides
            .iter()
            .filter(|g| hashes.get(&format!("{PLUGIN}{}.md", g.id)) == Some(&digest(&g.markdown)))
            .cloned()
            .collect::<Vec<_>>();
        let after = bundle(&available)?.remove(INDEX).unwrap();
        hashes.insert(INDEX.into(), digest(&after));
        changes.push(Change {
            path: root.join(INDEX),
            before: Some(before),
            after: Some(after),
        });
    }
    Ok(())
}

// Receipt keys come from disk. Restrict them to known resources and one
// filename per plugin before joining paths or attempting a removal.
fn current(root: &Path, name: &str, hashes: &Files) -> io::Result<Option<String>> {
    if !allowed(name) {
        return Err(invalid());
    }
    let path = root.join(name);
    for parent in path.ancestors().skip(1).take_while(|p| p.starts_with(root)) {
        check_directory(parent)?;
    }
    let text = change::read(&path)?;
    if let Some(contents) = &text
        && hashes.get(name) != Some(&digest(contents))
    {
        return Err(conflict(&path));
    }
    Ok(text)
}

pub(super) fn inspect(root: &Path, hashes: &Files) -> io::Result<bool> {
    let mut complete = true;
    let names = hashes
        .keys()
        .map(String::as_str)
        .chain(BUNDLE.iter().map(|(n, _)| *n))
        .chain([INDEX]);
    for name in names.collect::<BTreeSet<_>>() {
        complete &= current(root, name, hashes)?.is_some();
    }
    Ok(complete)
}

pub(super) fn plan(
    root: &Path,
    previous: &Files,
    guides: Option<&[PluginGuide]>,
    changes: &mut Vec<Change>,
) -> io::Result<Files> {
    let mut docs = guides.map(bundle).transpose()?.unwrap_or_default();
    let hashes = docs
        .iter()
        .map(|(name, text)| (name.clone(), digest(text)))
        .collect();
    let paths: BTreeSet<String> = previous.keys().chain(docs.keys()).cloned().collect();
    for name in paths {
        changes.push(Change {
            path: root.join(&name),
            before: current(root, &name, previous)?,
            after: docs.remove(&name),
        });
    }
    Ok(hashes)
}

pub(super) fn tidy(root: &Path) {
    for dir in [
        "openplayer/references/plugins",
        "openplayer/references",
        "openplayer",
        "openplayer-plugin-dev/references/examples",
        "openplayer-plugin-dev/references",
        "openplayer-plugin-dev",
    ] {
        // Only prune empty directories. Keep any user-created files.
        let _ = fs::remove_dir(root.join(dir));
    }
}
