//! Theme payloads are data, never guest programs. All entry points (including preview)
//! use the same limits. No archive member is extracted to the filesystem.
use anyhow::{Context, Result, bail, ensure};
use image::{GenericImageView, ImageFormat, ImageReader, RgbaImage};
use openplayer_plugin_sdk::theme::{Theme, valid_asset};
use resvg::tiny_skia;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read, Write},
    path::Path,
    sync::Arc,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

mod vector;
const MIB: usize = 1024 * 1024;
const TOTAL: usize = 64 * MIB;
const SPEC_LIMIT: usize = 256 * 1024;
const MAX_PIXELS: u64 = 32 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeBundle {
    pub theme: Theme,
    pub assets: BTreeMap<String, Arc<[u8]>>,
}

fn icon_dir(key: &str) -> &'static str {
    if matches!(key, "logo" | "appIcon" | "aboutLogo" | "titleLogo") {
        "logos"
    } else {
        "icons"
    }
}

fn limit(path: &str) -> Result<usize> {
    Ok(match path {
        "theme.json" => SPEC_LIMIT,
        "LICENSE" => 64 * 1024,
        "preview.webp" => 4 * MIB,
        p if valid_asset(p) => match (p.ends_with(".svg"), p.starts_with("logos/")) {
            (true, true) => 2 * MIB,
            (true, false) => 512 * 1024,
            _ => 4 * MIB,
        },
        _ => bail!("Invalid theme asset name {path}"),
    })
}

fn bitmap<'a>(bytes: &'a [u8], path: &str) -> Result<ImageReader<Cursor<&'a [u8]>>> {
    let mut r = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let expected = if path.ends_with(".webp") {
        ImageFormat::WebP
    } else {
        ImageFormat::Png
    };
    ensure!(r.format() == Some(expected), "Expected {expected:?} data");
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(96 * MIB as u64);
    r.limits(limits);
    Ok(r)
}

fn inspect(path: &str, bytes: &[u8], pixels: &mut u64) -> Result<()> {
    ensure!(
        !bytes.is_empty() && bytes.len() <= limit(path)?,
        "Asset exceeds size limit or is empty"
    );
    match path {
        "LICENSE" => {
            std::str::from_utf8(bytes)?;
        }
        "theme.json" => bail!("Duplicate theme manifest"),
        _ if path.ends_with(".svg") => {
            vector::parse(bytes)?;
        }
        _ => {
            let (w, h) = bitmap(bytes, path)?.into_dimensions()?;
            ensure!(
                (1..=4096).contains(&w) && (1..=4096).contains(&h),
                "Bitmap dimensions exceed 4096"
            );
            *pixels += u64::from(w) * u64::from(h);
            ensure!(*pixels <= MAX_PIXELS, "Too many decoded theme pixels");
            ensure!(
                bitmap(bytes, path)?.decode()?.dimensions() == (w, h),
                "Invalid bitmap"
            );
        }
    }
    Ok(())
}

impl ThemeBundle {
    /// Read a source theme for the SDK CLI without executing build scripts.
    pub fn from_directory(root: &Path) -> Result<Self> {
        let spec = super::read_file(&root.join("theme.json"), SPEC_LIMIT)?;
        let theme: Theme = serde_json::from_slice(&spec)?;
        theme.validate().map_err(anyhow::Error::msg)?;
        let mut names: BTreeSet<_> = theme.icons.values().cloned().collect();
        for optional in ["LICENSE", "preview.webp"] {
            if root.join(optional).try_exists()? {
                names.insert(optional.into());
            }
        }
        let mut remaining = TOTAL - spec.len();
        let mut assets = BTreeMap::new();
        for name in names {
            let file = root.join(&name);
            if let Some((parent, _)) = name.split_once('/') {
                ensure!(
                    std::fs::symlink_metadata(root.join(parent))?.is_dir(),
                    "Expected local resource directory"
                );
            }
            let bytes = super::read_file(&file, limit(&name)?.min(remaining))?;
            remaining -= bytes.len();
            assets.insert(name, bytes.into());
        }
        let out = Self { theme, assets };
        out.validate()?;
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= super::MAX_SERVICE, "Theme payload too large");
        let mut zip = ZipArchive::new(Cursor::new(bytes))?;
        ensure!(
            (1..=513).contains(&zip.len()),
            "Expected a theme and up to 512 resources"
        );
        let mut files = BTreeMap::new();
        let mut names = BTreeSet::new();
        let mut remaining = TOTAL;
        for i in 0..zip.len() {
            let file = zip.by_index(i)?;
            let path = std::str::from_utf8(file.name_raw())?.to_string();
            let max = limit(&path)?.min(remaining);
            ensure!(
                file.is_file()
                    && !file.is_symlink()
                    && file.size() <= max as u64
                    && names.insert(path.to_ascii_lowercase()),
                "Invalid, duplicate or oversized theme file {path}"
            );
            let mut content = Vec::new();
            file.take(max as u64 + 1).read_to_end(&mut content)?;
            ensure!(content.len() <= max, "Theme file {path} exceeds its limit");
            remaining -= content.len();
            files.insert(path, Arc::<[u8]>::from(content));
        }
        let theme =
            serde_json::from_slice(&files.remove("theme.json").context("Missing theme.json")?)?;
        let bundle = Self {
            theme,
            assets: files,
        };
        bundle.validate()?;
        Ok(bundle)
    }

    pub fn validate(&self) -> Result<()> {
        self.theme.validate().map_err(anyhow::Error::msg)?;
        let spec_size = serde_json::to_vec(&self.theme)?.len();
        ensure!(
            self.assets.len() <= 512 && spec_size <= SPEC_LIMIT,
            "Theme resource limit exceeded"
        );
        let used: BTreeSet<_> = self.theme.icons.values().collect();
        for p in &used {
            ensure!(self.assets.contains_key(*p), "Missing theme icon {p}");
        }
        let mut total = spec_size;
        let mut pixels = 0;
        let mut names = BTreeSet::new();
        for (name, bytes) in &self.assets {
            ensure!(
                names.insert(name.to_ascii_lowercase())
                    && (used.contains(name) || matches!(name.as_str(), "LICENSE" | "preview.webp")),
                "Unexpected theme resource {name}"
            );
            total += bytes.len();
            ensure!(total <= TOTAL, "Theme exceeds decompression budget");
            inspect(name, bytes, &mut pixels)
                .with_context(|| format!("Invalid theme resource {name}"))?;
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("theme.json", opt)?;
        zip.write_all(&serde_json::to_vec(&self.theme)?)?;
        for (path, bytes) in &self.assets {
            zip.start_file(path, opt)?;
            zip.write_all(bytes)?;
        }
        let bytes = zip.finish()?.into_inner();
        ensure!(
            bytes.len() <= super::MAX_SERVICE,
            "Compressed theme exceeds 16 MiB"
        );
        Ok(bytes)
    }

    /// Read a plain file with a byte limit before decoding. The stored path is generated
    /// from the content, never derived from a path supplied by a theme.
    pub fn import_icon(&mut self, key: &str, file: &Path, original_color: bool) -> Result<()> {
        let ext = file
            .extension()
            .and_then(|x| x.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let max = limit(&format!("{}/icon.{ext}", icon_dir(key)))?;
        self.assign_icon(
            key,
            &ext,
            super::read_file(file, max)?.into(),
            original_color,
        )
    }

    /// Embed an icon from a library under a new slot, with the same checks as a file import.
    pub fn assign_icon(
        &mut self,
        key: &str,
        ext: &str,
        bytes: Arc<[u8]>,
        original_color: bool,
    ) -> Result<()> {
        use sha2::{Digest, Sha256};
        ensure!(
            openplayer_plugin_sdk::theme::valid_icon_key(key),
            "Invalid icon key"
        );
        let dir = icon_dir(key);
        ensure!(
            matches!(ext, "svg" | "png" | "webp")
                && bytes.len() <= limit(&format!("{dir}/icon.{ext}"))?,
            "Invalid or oversized icon"
        );
        let name = format!("{dir}/{}.{ext}", hex::encode(Sha256::digest(&bytes)));
        let mut updated = self.clone();
        updated.assets.insert(name.clone(), bytes);
        updated.theme.icons.insert(key.into(), name);
        updated.theme.multicolor.retain(|k| k != key);
        if original_color {
            updated.theme.multicolor.push(key.into());
        }
        updated.prune();
        updated.validate()?;
        *self = updated;
        Ok(())
    }

    pub fn prune(&mut self) {
        self.theme
            .multicolor
            .retain(|k| self.theme.icons.contains_key(k));
        let used: BTreeSet<_> = self.theme.icons.values().collect();
        self.assets
            .retain(|p, _| used.contains(p) || matches!(p.as_str(), "LICENSE" | "preview.webp"));
    }

    /// Rasterize at the requested UI size, independent of the document's canvas size.
    pub fn render(&self, key: &str, size: u32) -> Result<RgbaImage> {
        ensure!((1..=1024).contains(&size), "Invalid icon scale");
        let path = self.theme.icons.get(key).context("Unknown theme icon")?;
        let bytes = self.assets.get(path).context("Missing theme icon")?;
        ensure!(bytes.len() <= limit(path)?, "Icon exceeds size limit");
        if !path.ends_with(".svg") {
            return Ok(bitmap(bytes, path)?
                .decode()?
                .resize(size, size, image::imageops::FilterType::Triangle)
                .to_rgba8());
        }
        let tree = vector::parse(bytes)?;
        let (w, h) = (tree.size().width(), tree.size().height());
        let scale = size as f32 / w.max(h);
        let tr = tiny_skia::Transform::from_row(
            scale,
            0.,
            0.,
            scale,
            (size as f32 - w * scale) / 2.,
            (size as f32 - h * scale) / 2.,
        );
        let mut target = tiny_skia::Pixmap::new(size, size).context("Icon allocation failed")?;
        resvg::render(&tree, tr, &mut target.as_mut());
        let mut image = RgbaImage::new(size, size);
        for (out, pixel) in image.pixels_mut().zip(target.pixels()) {
            let p = pixel.demultiply();
            *out = image::Rgba([p.red(), p.green(), p.blue(), p.alpha()]);
        }
        Ok(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PluginRegistry, catalog::LocalPackage};
    use openplayer_plugin_sdk::PluginManifest;
    use serde_json::json;

    fn manifest(version: &str) -> PluginManifest {
        let raw = json!({"id":"dev.example.ocean","version":version,"name":{"en":"Ocean"},
            "apiVersion":3,"runtime":"theme","minimumHostVersion":"3.7.0","ai":{"supported":false},
            "permissions":[],"actions":[]});
        PluginManifest::from_json(&serde_json::to_vec(&raw).unwrap()).unwrap()
    }

    #[test]
    fn real_logo_round_trip_and_update() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let mut pack = ThemeBundle::default();
        pack.import_icon(
            "logo",
            Path::new(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../apps/desktop/native/icons/openplayer-logo-transparent.svg"
            )),
            true,
        )
        .unwrap();
        let icon = pack.render("logo", 64).unwrap();
        assert!(icon.pixels().any(|p| p.0[3] > 0));
        assert_eq!(ThemeBundle::decode(&pack.encode().unwrap()).unwrap(), pack);
        for ver in ["1.0.0", "1.0.1"] {
            let dest = path.join(format!("{ver}.opplugin"));
            LocalPackage::export_theme(&manifest(ver), &pack, &dest).unwrap();
            let local = LocalPackage::read(&dest).unwrap();
            assert_eq!(local.theme().unwrap().unwrap(), pack);
            PluginRegistry::load(path, &[])
                .install_local(path, local)
                .unwrap();
            let registry = PluginRegistry::load(path, &[]);
            assert_eq!(registry.plugin("dev.example.ocean").unwrap().version, ver);
            assert_eq!(*registry.theme("dev.example.ocean").unwrap(), pack);
        }
        let id = "dev.example.ocean";
        let registry = PluginRegistry::load(path, &[]);
        assert!(registry.check_local_update(&manifest("1.0.1")).is_err());
        registry.rollback(path, id).unwrap();
        let registry = PluginRegistry::load(path, &[]);
        assert_eq!(registry.plugin(id).unwrap().version, "1.0.0");
        registry.uninstall(path, id).unwrap();
        assert!(PluginRegistry::load(path, &[]).theme(id).is_none());
    }

    #[test]
    fn reject_active_external_cyclic_and_mislabeled_assets() {
        let mut m = manifest("1.0.0");
        m.permissions
            .push(openplayer_plugin_sdk::Permission::Network);
        assert!(m.validate().is_err());
        for body in [
            "<script/>",
            "<foreignObject/>",
            "<image href='file.png'/>",
            "<g onclick='x'/>",
            "<use href='#loop' id='loop'/>",
            "<path fill='url(https://example.org/a)'/>",
        ] {
            let svg = format!(
                "<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'><rect width='2' height='2'/>{body}</svg>"
            );
            assert!(vector::parse(svg.as_bytes()).is_err(), "{body}");
        }
        for data in [
            b"not svg".as_slice(),
            b"<html/>",
            b"<!DOCTYPE svg><svg/>",
            b"\x1f\x8b",
        ] {
            assert!(inspect("icons/x.svg", data, &mut 0).is_err());
            assert!(inspect("icons/x.png", data, &mut 0).is_err());
        }
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("large.svg");
        std::fs::File::create(&path)
            .unwrap()
            .set_len(512 * 1024 + 1)
            .unwrap();
        assert!(
            ThemeBundle::default()
                .import_icon("play", &path, false)
                .is_err()
        );
    }
}
