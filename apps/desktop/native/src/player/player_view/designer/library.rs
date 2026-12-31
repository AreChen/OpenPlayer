//! The library shows source assets, independent of the active theme overrides.
use super::*;
use crate::player::{
    locale,
    search::{Query, SearchIndex},
    ui_state::Theme,
};
use gpui::{AssetSource, UniformListScrollHandle};

pub(super) fn label(key: &str, language: &str) -> String {
    let id = match key {
        "play" | "pause" | "stop" | "restore" | "minimize" | "close" | "openMedia"
        | "exitFullscreen" => format!("controls.{key}"),
        "logo" | "appIcon" | "aboutLogo" | "preview" => format!("design.{key}"),
        "previous" | "next" => format!("controls.{key}Video"),
        "maximize" => "controls.maximizeWindow".into(),
        "volume" => "controls.volume".into(),
        "volumeMuted" => "controls.mute".into(),
        "settings" | "restart" | "fullscreen" => format!("contextMenu.{key}"),
        "list" => "media.playlist".into(),
        "tracks" | "mediaTracks" => "contextMenu.tracksSubtitles".into(),
        "subtitles" | "speed" => format!("media.{key}"),
        "repeat" => "loop.all.label".into(),
        "repeatOne" => "loop.one.label".into(),
        "stopAfter" => "loop.off.label".into(),
        "listPlay" => "loop.through.label".into(),
        "shuffle" => "loop.shuffle".into(),
        "shuffleLoop" | "shuffleOne" | "shuffleStop" => {
            let mode = match key {
                "shuffleLoop" => "repeat",
                "shuffleOne" => "repeatOne",
                _ => "stopAfter",
            };
            return format!("{} · {}", label("shuffle", language), label(mode, language));
        }
        "queueNext" => "playlist.playNext".into(),
        "queueRemove" => "playlist.remove".into(),
        "stream" => "search.stream".into(),
        "folderAdd" => "media.addFolder".into(),
        "sort" | "folder" | "category" | "file" | "gridView" | "listView" => {
            format!("media.quickOpen.{key}")
        }
        "arrowLeft" => "media.quickOpen.back".into(),
        "arrowRight" => "media.quickOpen.forward".into(),
        "arrowUp" => "media.quickOpen.up".into(),
        "plugin" => "contextMenu.plugins".into(),
        "schedule" => "settings.nav.automation".into(),
        _ if key.starts_with("plugin:") => {
            let short = key.strip_prefix("plugin:dev.openplayer.").unwrap_or(key);
            return short.strip_suffix(":icon").unwrap_or(short).to_owned();
        }
        _ => format!("iconNames.{key}"),
    };
    let name = locale::label(language, &id);
    if name.is_empty() {
        key.to_owned()
    } else {
        name.to_owned()
    }
}

struct Entry {
    key: String,
    index: SearchIndex,
    preview: Option<Arc<gpui::RenderImage>>,
}

pub(super) struct Library {
    source: Option<Theme>,
    search: Input,
    _changed: gpui::Subscription,
    query: Query,
    entries: Vec<Entry>,
    matches: Vec<usize>,
    scroll: UniformListScrollHandle,
    task: Option<gpui::Task<()>>,
}

fn builtin(key: &str) -> &str {
    if key == "logo" { theme::LOGO } else { key }
}

pub(super) struct Selection {
    pack: Option<Theme>,
    credit: String,
    key: String,
}

impl Selection {
    pub(super) fn apply(self, out: &mut ThemeBundle, slot: &str) -> Result<()> {
        let key = &self.key;
        if let Some(t) = self.pack {
            let b = &t.bundle;
            let path = &b.theme.icons[key];
            design::credit(out, &self.credit, &b.theme.license);
            if let Some(license) = b.assets.get("LICENSE") {
                design::credit(out, &t.id, &String::from_utf8_lossy(license));
            }
            let ext = path
                .rsplit_once('.')
                .ok_or_else(|| anyhow::anyhow!("Missing icon extension"))?
                .1;
            out.assign_icon(
                slot,
                ext,
                b.assets[path].clone(),
                b.theme.multicolor.contains(key),
            )
        } else {
            let bytes = theme::Assets
                .load(builtin(key))?
                .ok_or_else(|| anyhow::anyhow!("Unknown icon"))?;
            design::credit(out, "OpenPlayer", "GPL-3.0");
            out.assign_icon(slot, "svg", bytes.into_owned().into(), false)
        }
    }
}

impl Library {
    pub(super) fn new(host: &PlayerView, cx: &mut Context<PlayerView>) -> Self {
        let search = AddressInput::inline(String::new(), cx);
        let changed = cx.observe(&search, |v, input, cx| {
            let Some(s) = v.designer.as_mut() else { return };
            if let Some(raw) = input.read(cx).unmarked_text() {
                let query = Query::new(raw);
                if s.library.query != query {
                    s.library.query = query;
                    s.library.filter();
                    cx.notify();
                }
            }
        });
        let mut this = Self {
            source: None,
            search,
            _changed: changed,
            query: Query::default(),
            entries: vec![],
            matches: vec![],
            scroll: UniformListScrollHandle::new(),
            task: None,
        };
        this.populate(&host.ui.language);
        this
    }
    fn populate(&mut self, language: &str) {
        let keys = if let Some(t) = &self.source {
            t.bundle.theme.icons.keys().cloned().collect()
        } else {
            let mut keys = theme::keys();
            keys.sort();
            keys.insert(0, "logo".into());
            keys
        };
        self.entries = keys
            .into_iter()
            .map(|key| {
                let index = SearchIndex::new(
                    &[
                        &key,
                        &label(&key, language),
                        &label(&key, "zh-CN"),
                        &label(&key, "en-US"),
                    ],
                    "",
                );
                Entry {
                    key,
                    index,
                    preview: None,
                }
            })
            .collect();
        self.filter();
    }
    fn filter(&mut self) {
        self.matches = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| self.query.matches_index(&e.index).then_some(i))
            .collect();
        self.scroll = UniformListScrollHandle::new();
    }
    pub(super) fn clear(&mut self, cx: &mut Context<PlayerView>) {
        self.task = None;
        for e in &mut self.entries {
            if let Some(image) = e.preview.take() {
                cx.drop_image(image, None);
            }
        }
    }
}

impl PlayerView {
    pub(super) fn choose_source(&mut self, source: Option<Theme>, cx: &mut Context<Self>) {
        let Some(session) = self.designer.as_mut() else {
            return;
        };
        let lib = &mut session.library;
        lib.clear(cx);
        lib.source = source;
        lib.populate(&self.ui.language);
        cx.notify();
        let Some(pack) = &lib.source else { return };
        let bundle = pack.bundle.clone();
        // Decode bounded batches so switching packs cancels work between batches.
        let keys: Vec<_> = lib.entries.iter().map(|e| e.key.clone()).collect();
        lib.task = Some(cx.spawn(async move |owner, cx| {
            for (batch, chunk) in keys.chunks(12).enumerate() {
                let b = bundle.clone();
                let keys = chunk.to_vec();
                let previews = cx
                    .background_executor()
                    .spawn(async move {
                        let tint = Palette::new(None, 0.7, 0.85).text;
                        keys.into_iter()
                            .map(|key| {
                                let image = b.render(&key, 64).ok()?;
                                let color = (!b.theme.multicolor.contains(&key)).then_some(tint);
                                Some(Arc::new(gpui::RenderImage::new([image::Frame::new(
                                    theme::icons::paint(image, color, true),
                                )])))
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                let ok = owner.update(cx, |v, cx| {
                    let Some(lib) = v.designer.as_mut().map(|s| &mut s.library) else {
                        return false;
                    };
                    if !lib
                        .source
                        .as_ref()
                        .is_some_and(|t| Arc::ptr_eq(&t.bundle, &bundle))
                    {
                        return false;
                    }
                    for (e, preview) in lib.entries.iter_mut().skip(batch * 12).zip(previews) {
                        e.preview = preview;
                    }
                    cx.notify();
                    true
                });
                if !matches!(ok, Ok(true)) {
                    break;
                }
            }
        }));
    }
    fn use_icon(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(s) = self.designer.as_ref().filter(|s| !s.busy && s.tab == 2) else {
            return;
        };
        if !s.library.entries.iter().any(|e| e.key == key) {
            return;
        }
        let pack = s.library.source.clone();
        let credit = pack
            .as_ref()
            .map(|t| {
                self.plugins
                    .registry
                    .as_ref()
                    .and_then(|r| r.plugin(&t.id))
                    .map(|m| {
                        format!(
                            "{} {} {}",
                            t.id,
                            m.version,
                            m.author.as_deref().unwrap_or("")
                        )
                    })
                    .unwrap_or_else(|| t.id.clone())
            })
            .unwrap_or_default();
        self.pick_design_icon(Some(Selection { pack, credit, key }), cx)
    }
}

impl view::View<'_, '_> {
    pub(super) fn browser(&self, width: f32) -> Div {
        let p = self.p;
        let lib = &self.editor.library;
        let packs = self
            .host
            .ui
            .themes
            .iter()
            .filter(|t| !t.bundle.theme.icons.is_empty());
        let filters = div()
            .id("pack-filters")
            .flex()
            .gap_2()
            .flex_none()
            .flex_wrap()
            .child(
                self.button("source", "", self.label("builtins"), lib.source.is_none())
                    .flex_none(),
            )
            .children(packs.map(|t| {
                self.button(
                    "source",
                    &t.id,
                    t.name.clone(),
                    lib.source.as_ref().is_some_and(|a| a.id == t.id),
                )
                .flex_none()
            }));
        let search = super::super::search_box::picker_search(
            &lib.search,
            self.label("iconSearch"),
            p,
            self.cx,
        )
        .flex_none()
        .child(div().text_xs().text_color(p.muted).child(format!(
            "{} / {}",
            lib.matches.len(),
            lib.entries.len()
        )))
        .when(!lib.search.read(self.cx).text().is_empty(), |row| {
            row.child(
                crate::player::widgets::icon_button("clear-icon-search", "close", p, false)
                    .on_click(self.cx.listener(|v, _, w, cx| {
                        if let Some(s) = &v.designer {
                            s.library
                                .search
                                .update(cx, |input, cx| input.clear_search(w, cx));
                        }
                    })),
            )
        })
        .on_key_down(self.cx.listener(|v, event: &gpui::KeyDownEvent, w, cx| {
            let Some(s) = &v.designer else { return };
            let l = &s.library;
            match event.keystroke.key.as_str() {
                "enter" if l.search.read(cx).unmarked_text().is_some() => {
                    if let Some(i) = l.matches.first() {
                        v.use_icon(l.entries[*i].key.clone(), cx);
                    }
                }
                "escape" if !l.query.is_empty() => {
                    l.search.update(cx, |input, cx| input.clear_search(w, cx))
                }
                "escape" => w.blur(cx),
                _ => return,
            }
            cx.stop_propagation();
        }));
        let browser = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap_2()
            .p_3()
            .rounded(px(13.))
            .border_1()
            .border_color(p.line)
            .bg(p.sidebar)
            .child(filters)
            .child(search);
        if lib.matches.is_empty() {
            return browser.child(
                div()
                    .pt_4()
                    .text_center()
                    .text_color(p.muted)
                    .child(self.host.ui.label("search.empty")),
            );
        }
        let cols = (((width - if width > 940. { 590. } else { 500. }) / 94.) as usize).clamp(2, 10);
        browser.child(
            gpui::uniform_list(
                "design-icons",
                lib.matches.len().div_ceil(cols),
                self.cx
                    .processor(move |v, range: std::ops::Range<usize>, _, cx| {
                        let Some(s) = &v.designer else { return vec![] };
                        let lib = &s.library;
                        range
                            .map(|i| {
                                let mut row = div().flex().w_full().gap_1().h(px(80.)).pb_1();
                                for j in 0..cols {
                                    let Some(e) = lib
                                        .matches
                                        .get(i * cols + j)
                                        .and_then(|&n| lib.entries.get(n))
                                    else {
                                        row = row.child(div().flex_1());
                                        continue;
                                    };
                                    let key = e.key.clone();
                                    let glyph = if lib.source.is_none() {
                                        gpui::svg()
                                            .path(SharedString::from(builtin(&key).to_owned()))
                                            .text_color(p.text)
                                            .size(px(26.))
                                            .into_any_element()
                                    } else if let Some(img) = &e.preview {
                                        gpui::img(img.clone())
                                            .size(px(28.))
                                            .object_fit(gpui::ObjectFit::Contain)
                                            .into_any_element()
                                    } else {
                                        div().text_color(p.muted).child("…").into_any_element()
                                    };
                                    let title = label(&key, &v.ui.language);
                                    let tile = div()
                                        .id(item_id("design-tile", &key))
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_center()
                                        .gap_2()
                                        .rounded_md()
                                        .bg(p.control)
                                        .hover(move |d| d.bg(p.hover))
                                        .active(move |d| d.bg(p.selected_control()))
                                        .cursor_pointer()
                                        .child(glyph)
                                        .child(
                                            div()
                                                .w_full()
                                                .px_1()
                                                .text_center()
                                                .text_xs()
                                                .truncate()
                                                .text_color(p.muted)
                                                .child(title),
                                        )
                                        .on_click(cx.listener(move |v, _, _, cx| {
                                            v.use_icon(key.clone(), cx)
                                        }));
                                    row = row.child(tile);
                                }
                                row
                            })
                            .collect::<Vec<_>>()
                    }),
            )
            .track_scroll(&lib.scroll)
            .w_full()
            .flex_1()
            .min_h_0(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn builtin_icons_can_be_embedded_without_active_theme() {
        for key in theme::keys().into_iter().chain(["logo".into()]) {
            for lang in [
                "zh-CN", "zh-Hant", "en-US", "de-DE", "fr-FR", "es-ES", "pt-BR", "ko-KR", "ja-JP",
            ] {
                assert_ne!(label(&key, lang), key, "Untranslated icon {key} in {lang}");
            }
            let mut out = ThemeBundle::default();
            Selection {
                pack: None,
                key,
                credit: String::new(),
            }
            .apply(&mut out, "appIcon")
            .unwrap();
            assert!(out.render("appIcon", 32).is_ok());
        }
    }
    #[test]
    fn copied_icon_retains_notice_tint_and_independent_slot() {
        let mut src = ThemeBundle::default();
        Selection {
            pack: None,
            key: "play".into(),
            credit: String::new(),
        }
        .apply(&mut src, "play")
        .unwrap();
        src.theme.multicolor.push("play".into());
        src.assets
            .insert("LICENSE".into(), b"Example author".as_slice().into());
        let mut out = ThemeBundle::default();
        let slot = "plugin:dev.openplayer.demo:toolbar";
        Selection {
            pack: Some(Theme::new("demo", "Demo", Arc::new(src))),
            key: "play".into(),
            credit: "Demo pack".into(),
        }
        .apply(&mut out, slot)
        .unwrap();
        assert!(out.render(slot, 32).is_ok());
        assert!(String::from_utf8_lossy(&out.assets["LICENSE"]).contains("Example author"));
        assert_eq!(out.theme.multicolor, [slot]);
        assert!(!out.theme.icons.contains_key("play"));
    }
}
