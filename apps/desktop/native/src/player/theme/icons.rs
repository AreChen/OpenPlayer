//! A UI thread owns the current window family. All untrusted decoding is done by
//! the background executor. Recolour only the alpha mask when a new tint is used.
use super::{LOGO_SVG, Palette};
use crate::player::{player_view::PlayerView, ui_state::UiState};
use gpui::{Context, RenderImage, Rgba, Window};
use image::{Frame, RgbaImage};
use openplayer_plugin_runtime::theme::ThemeBundle;
use std::{cell::RefCell, collections::HashMap, sync::Arc};

#[derive(Default)]
struct Cache {
    originals: HashMap<String, (RgbaImage, bool)>,
    painted: HashMap<(String, u32), Arc<RenderImage>>,
}
thread_local! {static ICONS:RefCell<Cache>=RefCell::default();}

pub(in crate::player) fn paint(mut image: RgbaImage, tint: Option<Rgba>, bgra: bool) -> RgbaImage {
    for px in image.pixels_mut() {
        if let Some(c) = tint {
            px.0 = [
                (c.r * 255.).round() as u8,
                (c.g * 255.).round() as u8,
                (c.b * 255.).round() as u8,
                (c.a * px.0[3] as f32).round() as u8,
            ];
        }
        if bgra {
            px.0.swap(0, 2);
        }
    }
    image
}

pub(super) fn lookup(key: &str, color: Rgba) -> Option<Arc<RenderImage>> {
    ICONS.with_borrow_mut(|cache| {
        let (image, multi) = cache.originals.get(key)?;
        let tint = (!multi).then_some(color);
        let id = (key.to_owned(), tint.map_or(0, u32::from));
        if let Some(hit) = cache.painted.get(&id) {
            return Some(hit.clone());
        }
        // Animated colours must not grow the atlas without bound.
        if cache.painted.len() >= cache.originals.len() * 8 + 32 {
            return None;
        }
        let render = Arc::new(RenderImage::new([Frame::new(paint(
            image.clone(),
            tint,
            true,
        ))]));
        cache.painted.insert(id, render.clone());
        Some(render)
    })
}

#[derive(Default)]
pub(in crate::player) struct IconState {
    version: u64,
    task: Option<gpui::Task<()>>,
    pending: Option<Option<RgbaImage>>,
    native: super::system_icon::Native,
}
impl IconState {
    pub(in crate::player) fn flush(&mut self, window: &Window) {
        if let Some(image) = self.pending.take() {
            self.native.apply(window, image);
        }
    }
    pub(in crate::player) fn update(
        &mut self,
        state: &UiState,
        palette: Palette,
        cx: &mut Context<PlayerView>,
    ) {
        let Some(active) = state.choice.active(state.system_light, &state.themes) else {
            return;
        };
        let base = state
            .preview_theme
            .clone()
            .unwrap_or_else(|| active.bundle.clone());
        let additional = state
            .choice
            .icons
            .as_ref()
            .and_then(|id| state.themes.iter().find(|t| &t.id == id))
            .map(|t| t.bundle.clone());
        let preview = state.preview_theme.is_some();
        let sync = state.choice.tint_app_icon;
        self.version = self.version.wrapping_add(1);
        let version = self.version;
        self.task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(55))
                .await;
            let (cache, app) = cx
                .background_executor()
                .spawn(async move {
                    let mut cache = Cache::default();
                    let mut winners = HashMap::new();
                    let mut layers = vec![base];
                    if let Some(second) = additional {
                        layers.push(second);
                    }
                    if preview {
                        layers.reverse();
                    }
                    for bundle in &layers {
                        for key in bundle.theme.icons.keys() {
                            winners.insert(key, bundle);
                        }
                    }
                    for (key, bundle) in winners {
                        let size = if matches!(key.as_str(), "logo" | "appIcon" | "aboutLogo") {
                            256
                        } else {
                            64
                        };
                        if let Ok(image) = bundle.render(key, size) {
                            cache.originals.insert(
                                key.clone(),
                                (image, bundle.theme.multicolor.contains(key)),
                            );
                        }
                    }
                    let app = if !sync || preview {
                        None
                    } else if let Some((image, original)) = cache
                        .originals
                        .get("appIcon")
                        .or_else(|| cache.originals.get("logo"))
                    {
                        Some(paint(
                            image.clone(),
                            (!original).then_some(palette.accent),
                            false,
                        ))
                    } else {
                        let mut src = ThemeBundle::default();
                        src.theme
                            .icons
                            .insert("appIcon".into(), "logos/native.svg".into());
                        src.assets
                            .insert("logos/native.svg".into(), LOGO_SVG.into());
                        src.render("appIcon", 128)
                            .ok()
                            .map(|image| paint(image, Some(palette.accent), false))
                    };
                    #[cfg(windows)]
                    if !preview {
                        // Only the installer's icon file. Never enumerate or edit user shortcuts.
                        let _ = super::system_icon::sync_shortcut(app.as_ref());
                    }
                    (cache, app)
                })
                .await;
            let _ = view.update(cx, move |v, cx| {
                if version != v.icons.version {
                    return;
                }
                let old = ICONS.replace(cache);
                for prev in old.painted.into_values() {
                    cx.drop_image(prev, None);
                }
                if !preview {
                    v.icons.pending = Some(app);
                }
                cx.notify();
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn colors_and_alpha_survive_the_gpui_conversion() {
        let input = RgbaImage::from_pixel(1, 1, image::Rgba([4, 7, 9, 128]));
        assert_eq!(paint(input.clone(), None, true)[(0, 0)].0, [9, 7, 4, 128]);
        assert_eq!(
            paint(input, Some(gpui::rgba(0xff330080)), true)[(0, 0)].0,
            [0, 51, 255, 64]
        );
    }
}
