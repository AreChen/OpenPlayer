//! LSFG4's existing ABI looks up Steam itself. Resolve its one data file in
//! the broker without granting Steam, registry, or library access to a worker.
use anyhow::{Result, ensure};
use openplayer_video_effects::ApprovedModule;
use std::{
    fs::File,
    io::{self, Read},
    path::{Component, Path, PathBuf, Prefix},
};
use tempfile::TempDir;

const NAME: &str = "Lossless.dll";
const MAX_LIBRARY: u64 = 64 * 1024 * 1024;

fn local(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
}

fn find_steam_file() -> Option<PathBuf> {
    let root = PathBuf::from(
        windows_registry::CURRENT_USER
            .open(r"Software\Valve\Steam")
            .ok()?
            .get_string("SteamPath")
            .ok()?,
    );
    if !local(&root) {
        return None;
    }
    let mut list = String::new();
    if let Ok(f) = File::open(root.join("steamapps/libraryfolders.vdf")) {
        let _ = f.take(1024 * 1024).read_to_string(&mut list);
    }
    let libraries = list.lines().filter_map(|l| {
        let mut fields = l.split('"');
        if fields.nth(1)? != "path" {
            return None;
        }
        let path = PathBuf::from(fields.nth(1)?.replace("\\\\", "\\"));
        local(&path).then_some(path)
    });
    std::iter::once(root)
        .chain(libraries)
        .map(|p| p.join("steamapps/common/Lossless Scaling").join(NAME))
        .find(|p| p.is_file())
}

pub(in crate::player) fn prepare(module: Option<&mut ApprovedModule>) -> Result<Option<TempDir>> {
    let Some(module) = module else {
        return Ok(None);
    };
    let dir = module.directory();
    if dir.file_name().is_none_or(|s| s != "dev.openplayer.lsfg4") || dir.join(NAME).is_file() {
        return Ok(None);
    }
    let Some(path) = find_steam_file() else {
        return Ok(None);
    };
    let mut input = File::open(&path)?.take(MAX_LIBRARY + 1);
    let temp = tempfile::Builder::new()
        .prefix("openplayer-effect-")
        .tempdir()?;
    let mut file = File::create_new(temp.path().join(NAME))?;
    ensure!(
        io::copy(&mut input, &mut file)? <= MAX_LIBRARY,
        "Unexpected LSFG4 library size"
    );
    module.use_runtime(temp.path())?;
    Ok(Some(temp))
}
