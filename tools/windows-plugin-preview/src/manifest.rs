//! Read only the first local ZIP entry. OpenPlayer writes the manifest first.
//! No seeking, directory extraction, network requests or code loading.
use flate2 as _;
use serde_json::Value;
use std::io::Read;

const LIMIT: u64 = 64 * 1024;

pub fn describe(reader: impl Read, zh: bool) -> Option<String> {
    let mut input = reader.take(2 * LIMIT);
    let file = zip::read::read_zipfile_from_stream(&mut input).ok()??;
    if file.name().ok()? != "plugin.opplugin.json"
        || !file.is_file()
        || file.encrypted()
        || file.size() > LIMIT
        || file.compressed_size() > 2 * LIMIT
    {
        return None;
    }
    let mut content = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut content).ok()?;
    if content.len() as u64 > LIMIT {
        return None;
    }
    let manifest: Value = serde_json::from_slice(&content).ok()?;
    let value = |key: &str| {
        let item = &manifest[key];
        item.as_str().or_else(|| {
            let languages = if zh { ["zhCn", "en"] } else { ["en", "zhCn"] };
            languages.iter().find_map(|locale| item[locale].as_str())
        })
    };
    let [author, host, runtime, permissions, note] = if zh {
        [
            "作者",
            "最低版本",
            "运行环境",
            "声明的权限",
            "仅展示包内声明。请在 OpenPlayer 中核对来源和权限。",
        ]
    } else {
        [
            "Author",
            "Requires",
            "Runtime",
            "Declared permissions",
            "Details come from the package. Verify the source and permissions in OpenPlayer.",
        ]
    };
    let name = text(value("name")?, 100);
    let version = text(value("version")?, 32);
    let id = text(value("id")?, 128);
    if name.is_empty() || version.is_empty() || id.is_empty() {
        return None;
    }
    let description = text(value("description").unwrap_or_default(), 400);
    let mut lines = vec![format!("{name}    v{version}"), id, String::new()];
    if !description.is_empty() {
        lines.extend([description, String::new()]);
    }
    if let Some(by) = value("author") {
        lines.push(format!("{author}    {}", text(by, 100)));
    }
    if let Some(required) = value("minimumHostVersion") {
        lines.push(format!("{host}    OpenPlayer {}", text(required, 32)));
    }
    if let Some(kind) = value("runtime") {
        lines.push(format!("{runtime}    {}", text(kind, 48)));
    }
    if let Some(items) = manifest["permissions"].as_array().filter(|a| !a.is_empty()) {
        lines.push(format!("\r\n{permissions} ({})", items.len()));
        for item in items.iter().take(24).filter_map(Value::as_str) {
            lines.push(format!("•  {}", text(item, 60)));
        }
        if items.len() > 24 {
            lines.push("…".into());
        }
    }
    lines.push(format!("\r\n{note}"));
    Some(lines.join("\r\n"))
}

fn text(raw: &str, max: usize) -> String {
    // Keep untrusted metadata on one line and suppress bidi overrides.
    raw.trim()
        .chars()
        .take(max)
        .map(|c| match c {
            '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => ' ',
            c if c.is_control() => ' ',
            _ => c,
        })
        .collect()
}
