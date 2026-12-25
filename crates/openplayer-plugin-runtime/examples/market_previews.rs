//! Offline renderer for the official repository's trusted preview templates.
use anyhow::{Context, Result, ensure};
use resvg::{tiny_skia, usvg};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::PathBuf};

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let dir = args.next().context("expected template directory")?;
    let out = args.next().context("expected market directory")?;
    fs::create_dir_all(&out)?;
    let mut map = BTreeMap::new();
    for item in dir.read_dir()? {
        let path = item?.path();
        if path.extension().is_none_or(|e| e != "svg") {
            continue;
        }
        let tree = usvg::Tree::from_data(&fs::read(&path)?, &usvg::Options::default())?;
        let mut canvas = tiny_skia::Pixmap::new(800, 400).unwrap();
        resvg::render(
            &tree,
            tiny_skia::Transform::identity(),
            &mut canvas.as_mut(),
        );
        let png = canvas.encode_png()?;
        ensure!(png.len() <= 512 * 1024, "Preview exceeds size budget");
        let hash = hex::encode(Sha256::digest(&png));
        fs::write(out.join(&hash), png)?;
        map.insert(
            path.file_stem().unwrap().to_string_lossy().into_owned(),
            [hash],
        );
    }
    fs::write(out.join("previews.json"), serde_json::to_vec(&map)?)?;
    Ok(())
}
