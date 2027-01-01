//! FileChooser grants live in the app's document portal. Never infer access
//! to the rest of the host directory from an individual file grant.
use gpui::{Context, PathPromptOptions};

use super::{PlayerView, QuickOpenMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Selection {
    Files,
    Directory,
}

impl Selection {
    pub(super) fn options(self) -> PathPromptOptions {
        PathPromptOptions {
            files: self == Self::Files,
            directories: self == Self::Directory,
            multiple: self == Self::Files,
            prompt: None,
        }
    }

    pub(super) fn choices(mode: QuickOpenMode) -> impl Iterator<Item = Self> {
        [Self::Files, Self::Directory]
            .into_iter()
            .filter(move |selection| {
                mode != QuickOpenMode::AppendFolder || *selection == Self::Directory
            })
    }
}

impl PlayerView {
    pub(super) fn request_portal_media(&mut self, selection: Selection, cx: &mut Context<Self>) {
        let Some(picker) = &self.quick_open else {
            return;
        };
        let mode = picker.mode;
        if self.picker_open
            || picker.folder_scan.is_some()
            || !Selection::choices(mode).any(|v| v == selection)
        {
            return;
        }
        self.picker_open = true;
        self.last_stage_click = None;
        let paths = cx.prompt_for_paths(selection.options());
        cx.spawn(async move |view, cx| {
            let result = paths.await;
            let _ = view.update(cx, |view, cx| {
                view.picker_open = false;
                view.activity(cx);
                cx.notify();
                if view
                    .quick_open
                    .as_ref()
                    .is_none_or(|browser| browser.mode != mode)
                {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) if !paths.is_empty() => match selection {
                        Selection::Directory => view.quick_open_directory(paths[0].clone(), cx),
                        Selection::Files => view.accept_quick_paths(mode, paths, cx),
                    },
                    Ok(Err(error)) => {
                        eprintln!("Media chooser failed: {error}");
                        if let Some(browser) = &mut view.quick_open {
                            browser.address_unavailable = true;
                        }
                    }
                    _ => {}
                }
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_requests_distinct_grants_and_preserves_folder_import() {
        use Selection::*;
        let f = Files.options();
        assert!(f.files && f.multiple && !f.directories);
        let d = Directory.options();
        assert!(d.directories && !d.files && !d.multiple);
        for m in [QuickOpenMode::Open, QuickOpenMode::AppendFiles] {
            assert!(Selection::choices(m).eq([Files, Directory]));
        }
        assert!(Selection::choices(QuickOpenMode::AppendFolder).eq([Directory]));
    }
}
