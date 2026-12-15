//! Family aliases are search terms. For Latin-only faces avoid presenting
//! the same system fallback glyphs as a Chinese preview on every card.
pub(super) struct Family {
    pub name: String,
    pub search: String,
    pub chinese: bool,
    localized: Option<String>,
}
fn han(s: &str) -> bool {
    s.chars().any(|c| matches!(c, '\u{3400}'..='\u{9fff}'))
}
fn valid(s: &str) -> bool {
    !s.starts_with('@')
        && !s.trim().is_empty()
        && s.len() <= 128
        && !s.chars().any(char::is_control)
}
impl Family {
    pub(super) fn fallback(name: String) -> Option<Self> {
        valid(&name).then(|| Self {
            search: name.clone(),
            chinese: han(&name),
            name,
            localized: None,
        })
    }
    pub(super) fn label(&self, zh: bool) -> &str {
        if zh {
            self.localized.as_deref().unwrap_or(&self.name)
        } else {
            &self.name
        }
    }
}
#[cfg(not(windows))]
pub(super) fn system() -> Vec<Family> {
    vec![]
}

#[cfg(windows)]
pub(super) fn system() -> Vec<Family> {
    use windows::Win32::Graphics::DirectWrite::*;
    // SAFETY: all DirectWrite interfaces are created, queried and released
    // on the same background thread. Only owned strings leave this scope.
    unsafe {
        let Ok(factory): windows::core::Result<IDWriteFactory> =
            DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
        else {
            return vec![];
        };
        let mut collection = None;
        if factory
            .GetSystemFontCollection(&mut collection, false)
            .is_err()
        {
            return vec![];
        }
        let Some(collection) = collection else {
            return vec![];
        };
        (0..collection.GetFontFamilyCount())
            .filter_map(|i| {
                let family = collection.GetFontFamily(i).ok()?;
                let names = family.GetFamilyNames().ok()?;
                let aliases = (0..names.GetCount())
                    .filter_map(|idx| {
                        let mut buf = [0u16; 129];
                        let n = names.GetStringLength(idx).ok()? as usize;
                        if n >= buf.len() {
                            return None;
                        }
                        names.GetString(idx, &mut buf).ok()?;
                        String::from_utf16(&buf[..n]).ok().filter(|s| valid(s))
                    })
                    .collect::<Vec<_>>();
                let name = aliases
                    .iter()
                    .find(|s| s.is_ascii())
                    .or_else(|| aliases.first())?
                    .clone();
                let localized = aliases.iter().find(|s| han(s)).cloned();
                let chinese = family
                    .GetFirstMatchingFont(
                        DWRITE_FONT_WEIGHT_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        DWRITE_FONT_STYLE_NORMAL,
                    )
                    .is_ok_and(|face| {
                        "字幕"
                            .chars()
                            .all(|c| face.HasCharacter(c as u32).is_ok_and(|v| v.as_bool()))
                    });
                Some(Family {
                    name,
                    localized,
                    search: aliases.join(" "),
                    chinese,
                })
            })
            .collect()
    }
}
#[cfg(all(windows, test))]
#[test]
fn previews_use_installed_glyphs() {
    let fonts = system();
    assert!(!fonts.is_empty());
    assert!(!fonts.iter().any(|f| f.name == "Arial" && f.chinese));
    if let Some(f) = fonts.iter().find(|f| f.name == "Microsoft YaHei") {
        assert!(f.chinese);
        assert!(crate::player::search::Query::new("wryh").matches(&f.search));
    }
}
