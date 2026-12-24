//! Read only the first local ZIP entry. OpenPlayer writes the manifest first.
//! No seeking, directory extraction, network requests or code loading.
use flate2 as _;
use serde_json::Value;
use std::io::Read;

const LIMIT: u64 = 64 * 1024;

pub fn describe(reader: impl Read, language: u16) -> Option<String> {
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
    let [locale, author, host, runtime, permissions, note] = match language & 0x03ff {
        4 if matches!(language, 0x0404 | 0x0c04 | 0x1404 | 0x7c04) => [
            "zhHant",
            "作者",
            "最低版本",
            "執行環境",
            "宣告的權限",
            "僅顯示套件內的聲明。請在 OpenPlayer 中確認來源與權限。",
        ],
        4 => [
            "zhCn",
            "作者",
            "最低版本",
            "运行环境",
            "声明的权限",
            "仅展示包内声明。请在 OpenPlayer 中核对来源和权限。",
        ],
        0x11 => [
            "ja",
            "作者",
            "必要なバージョン",
            "実行環境",
            "宣言された権限",
            "パッケージの情報です。OpenPlayer で提供元と権限を確認してください。",
        ],
        0x12 => [
            "ko",
            "작성자",
            "필요한 버전",
            "런타임",
            "선언된 권한",
            "패키지에 명시된 정보입니다. OpenPlayer에서 출처와 권한을 확인하세요.",
        ],
        0x0a => [
            "es",
            "Autor",
            "Requiere",
            "Entorno",
            "Permisos declarados",
            "Información del paquete. Verifica el origen y los permisos en OpenPlayer.",
        ],
        0x16 => [
            "ptBr",
            "Autor",
            "Requer",
            "Ambiente",
            "Permissões declaradas",
            "Dados do pacote. Confira a origem e as permissões no OpenPlayer.",
        ],
        0x0c => [
            "fr",
            "Auteur",
            "Version requise",
            "Environnement",
            "Autorisations déclarées",
            "Informations du paquet. Vérifiez la source et les autorisations dans OpenPlayer.",
        ],
        7 => [
            "de",
            "Autor",
            "Erfordert",
            "Laufzeitumgebung",
            "Angegebene Berechtigungen",
            "Angaben aus dem Paket. Prüfen Sie Quelle und Berechtigungen in OpenPlayer.",
        ],
        _ => [
            "en",
            "Author",
            "Requires",
            "Runtime",
            "Declared permissions",
            "Details come from the package. Verify the source and permissions in OpenPlayer.",
        ],
    };
    let value = |key: &str| {
        let item = &manifest[key];
        item.as_str().or_else(|| {
            let fallback = match locale {
                "zhHant" => "zhCn",
                "zhCn" => "zhHant",
                _ => "en",
            };
            [
                locale, fallback, "en", "zhCn", "zhHant", "ja", "ko", "es", "ptBr", "fr", "de",
            ]
            .iter()
            .find_map(|lang| item[lang].as_str().filter(|s| !s.trim().is_empty()))
        })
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
