//! One approval surface for Explorer, desktop opens and drag-and-drop.
//! Never retain a batch of decoded modules, or trust a path after the review.
use super::{
    PlayerView, PluginManifest, PluginRegistry, compatibility, icon, permission_label, text_button,
};
use crate::player::{locale::resolve_language, plugin_open::is_package, widgets::disabled};
use anyhow::{Result, ensure};
use gpui::{Context, Div, FontWeight, Task, Window, div, prelude::*, px, rgba};
use openplayer_plugin_runtime::{MAX_USER_PACKAGES, catalog::LocalPackage};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(super) struct Queue {
    rows: Vec<Entry>,
    pending: VecDeque<PathBuf>,
    active: Option<Task<()>>,
    skipped: usize,
    installing: bool,
    remaining: usize,
    jobs: usize,
    recent: usize,
    finished: bool,
}
struct Entry {
    sample: Option<Box<(crate::player::theme::Palette, &'static str)>>,
    path: PathBuf,
    plugin: Option<(Box<PluginManifest>, String)>,
    status: Status,
}
enum Status {
    Ready,
    Failed(String),
    Duplicate,
    Installed,
    Changed,
}

fn label(value: &str) -> String {
    value
        .chars()
        .map(|c| match c {
            '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => ' ',
            c if c.is_control() => ' ',
            _ => c,
        })
        .collect()
}

fn read(path: &Path) -> Result<LocalPackage> {
    ensure!(path.is_file(), "Not a regular file");
    LocalPackage::read(path)
}
impl Entry {
    fn inspect(path: PathBuf) -> Self {
        let mut sample = None;
        let result = read(&path).and_then(|pkg| {
            if let Some(bundle) = pkg.theme()? {
                use openplayer_plugin_sdk::theme::ThemeKind;
                let label = match bundle.theme.kind {
                    ThemeKind::Complete => "design.complete",
                    ThemeKind::Colors => "design.colors",
                    ThemeKind::Mixed => "design.mixed",
                    ThemeKind::Icons => "design.icons",
                };
                sample = Some(Box::new((
                    crate::player::theme::design::palette(&bundle),
                    label,
                )));
            }
            Ok((Box::new(pkg.manifest().clone()), pkg.review()?))
        });
        let (plugin, status) = match result {
            Ok(p) => (Some(p), Status::Ready),
            Err(e) => (None, Status::Failed(format!("{e:#}"))),
        };
        Self {
            path,
            sample,
            plugin,
            status,
        }
    }
    fn candidate(&self) -> Option<&PluginManifest> {
        self.plugin.as_ref().map(|(m, _)| m.as_ref())
    }
    fn ready(&self, registry: &PluginRegistry) -> bool {
        matches!(self.status, Status::Ready)
            && self
                .candidate()
                .is_some_and(|m| registry.check_local_update(m).is_ok())
    }
}
impl Queue {
    fn enqueue(&mut self, paths: Vec<PathBuf>) {
        if self.finished {
            let pending = std::mem::take(&mut self.pending);
            *self = Self {
                pending,
                ..Self::default()
            };
        }
        if !self.installing && self.active.is_none() {
            self.recent = self.rows.len();
        }
        for path in paths {
            if !is_package(&path)
                || self.pending.contains(&path)
                || self.rows.iter().any(|r| r.path == path)
                || self.pending.len() + self.rows.len() >= MAX_USER_PACKAGES
            {
                self.skipped += 1;
                continue;
            }
            self.pending.push_back(path);
        }
    }

    // Bind approval to exactly the entries rendered on this button, even if
    // Explorer forwards more files between pointer down and pointer up.
    fn selection(&self, registry: &PluginRegistry) -> Vec<(usize, String)> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, e)| e.ready(registry))
            .filter_map(|(idx, e)| Some((idx, e.plugin.as_ref()?.1.clone())))
            .collect()
    }

    fn append(&mut self, mut entry: Entry) {
        if let Some(plugin) = entry.candidate()
            && self
                .rows
                .iter()
                .filter_map(Entry::candidate)
                .any(|p| p.id == plugin.id)
        {
            entry.status = Status::Duplicate;
        }
        self.rows.push(entry);
    }
}

impl PlayerView {
    pub(in crate::player) fn preview_plugin_files(
        &mut self,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if !paths.iter().any(|p| is_package(p)) {
            return;
        }
        self.restore_quick_focus = true;
        self.plugins.center.local.enqueue(paths);
        self.inspect_next(cx);
        cx.notify();
    }

    fn inspect_next(&mut self, cx: &mut Context<Self>) {
        let q = &mut self.plugins.center.local;
        if q.installing || q.active.is_some() {
            return;
        }
        let Some(path) = q.pending.front().cloned() else {
            return;
        };
        let work = cx
            .background_executor()
            .spawn(async move { Entry::inspect(path) });
        q.active = Some(cx.spawn(async move |owner, cx| {
            let entry = work.await;
            let _ = owner.update(cx, |v, cx| {
                let q = &mut v.plugins.center.local;
                q.pending.pop_front();
                q.append(entry);
                q.active = None;
                v.inspect_next(cx);
                cx.notify();
            });
        }));
    }

    pub(in crate::player::player_view) fn package_review_open(&self) -> bool {
        let q = &self.plugins.center.local;
        !q.pending.is_empty() || !q.rows.is_empty()
    }

    #[cfg(all(test, windows))]
    pub(in crate::player::player_view::plugins) fn checking_packages(&self) -> bool {
        self.plugins.center.local.active.is_some()
    }

    pub(in crate::player::player_view) fn close_package_review(&mut self, cx: &mut Context<Self>) {
        if !self.plugins.center.local.installing {
            let incoming = if self.plugins.center.local.finished {
                std::mem::take(&mut self.plugins.center.local.pending)
            } else {
                VecDeque::new()
            };
            self.plugins.center.local = Queue {
                pending: incoming,
                ..Default::default()
            };
            self.inspect_next(cx);
            cx.notify();
        }
    }

    #[cfg(all(test, windows))]
    pub(in crate::player::player_view::plugins) fn install_reviewed_packages(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if let Some(registry) = self.plugins.registry.as_deref() {
            self.install_selection(&self.plugins.center.local.selection(registry), cx);
        }
    }

    fn install_selection(&mut self, approved: &[(usize, String)], cx: &mut Context<Self>) {
        let Some(registry) = self.plugins.registry.clone() else {
            return;
        };
        let q = &mut self.plugins.center.local;
        if self.plugins.busy
            || q.active.is_some()
            || q.finished
            || self.controller.recording_plugin().is_some()
        {
            return;
        }
        if q.selection(&registry) != approved {
            return;
        }
        let jobs: Vec<_> = approved
            .iter()
            .filter_map(|(i, fingerprint)| {
                let e = &q.rows[*i];
                Some((
                    *i,
                    e.path.clone(),
                    e.candidate()?.id.clone(),
                    fingerprint.clone(),
                ))
            })
            .collect();
        if jobs.is_empty() {
            return;
        }
        q.installing = true;
        q.jobs = jobs.len();
        q.remaining = q.jobs;
        self.plugins.busy = true;
        let root = self.controller.plugin_directory();
        cx.spawn(async move |owner, cx| {
            let mut installed = Vec::new();
            for (idx, path, id, expected) in jobs {
                let base = root.clone();
                let reg = registry.clone();
                let key = expected.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let pkg = read(&path)?;
                        if pkg.review()? != key {
                            return Ok::<_, anyhow::Error>(false);
                        }
                        reg.install_local(&base, pkg)?;
                        Ok(true)
                    })
                    .await;
                if owner
                    .update(cx, |v, cx| {
                        v.plugins.center.local.remaining -= 1;
                        v.plugins.center.local.rows[idx].status = match result {
                            Ok(true) => {
                                installed.push((idx, id, expected));
                                Status::Installed
                            }
                            Ok(false) => Status::Changed,
                            Err(e) => Status::Failed(format!("{e:#}")),
                        };
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let loaded = cx
                .background_executor()
                .spawn(async move { PluginRegistry::load(&root) })
                .await;
            let _ = owner.update(cx, |v, cx| {
                let q = &mut v.plugins.center.local;
                for (i, id, expected) in installed {
                    if loaded.approval_key(&id) != Some(&expected) {
                        q.rows[i].status = Status::Changed;
                    } else if registry.plugin(&id).is_none()
                        || loaded.theme(&id).is_some() && v.ui.themes.iter().any(|t| t.id == id)
                    {
                        v.controller.set_plugin_enabled(&expected, true);
                    }
                }
                q.installing = false;
                q.finished = true;
                v.plugins.busy = false;
                v.plugins.updates.clear();
                v.replace_plugin_registry(loaded, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
impl PlayerView {
    pub(in crate::player::player_view) fn package_overlay(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let p = self.palette;
        let tr = |key: &str| self.ui.label(&format!("center.{key}")).to_string();
        let cover = div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x0000006b))
            .flex()
            .items_center()
            .justify_center()
            .p_3();
        if let Some(drag) = &self.external_drag
            && drag.package_count > 0
        {
            let count = drag.package_count;
            let hint = div()
                .relative()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .p_5()
                .bg(p.surface)
                .rounded(px(14.))
                .border_1()
                .border_color(p.accent_border)
                .child(icon("download", p.accent, 27.))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_size(px(17.))
                        .child(tr("release").replace("{count}", &count.to_string())),
                )
                .child(div().text_color(p.muted).text_sm().child(tr("reviewHint")));
            #[cfg(all(test, windows))]
            let hint =
                hint.child(crate::player::player_view::cadence_probe::package_drop::marker("hint"));
            return Some(cover.child(hint));
        }
        if !self.package_review_open() {
            return None;
        }
        let q = &self.plugins.center.local;
        let reg = self.plugins.registry.as_deref();
        let language = resolve_language(&self.ui.language);
        let selected = reg.map(|r| q.selection(r)).unwrap_or_default();
        let count = selected.len();
        let done = q
            .rows
            .iter()
            .filter(|e| matches!(e.status, Status::Installed))
            .count();
        let total = q.rows.len() + q.pending.len();
        let title = if q.finished {
            tr("summary").replace("{count}", &done.to_string())
        } else if q.installing {
            format!("{} · {}/{}", tr("installing"), q.jobs - q.remaining, q.jobs)
        } else if q.active.is_some() {
            format!("{} · {}/{total}", tr("checking"), q.rows.len())
        } else {
            format!("{} · {total}", tr("review"))
        };
        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .child(icon("plugin", p.accent, 18.))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(17.))
                    .child(title),
            );
        let (prior, latest) = q.rows.split_at(q.recent);
        let rows = latest.iter().chain(prior).map(|e| {
            let filename = label(&e.path.file_name().unwrap_or_default().to_string_lossy());
            let mut card = div()
                .flex_none()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .bg(p.control)
                .rounded(px(9.));
            if let Some(m) = e.candidate() {
                let old = reg.and_then(|r| r.plugin(&m.id));
                let name = format!("{}  ·  v{}", label(m.name.for_locale(language)), m.version);
                let line = div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .when_some(old.filter(|_| !q.finished), |el, current| {
                        el.child(div().text_color(p.muted).text_xs().child(format!(
                            "{} v{}",
                            tr("installed"),
                            current.version
                        )))
                    });
                card = card.child(line).child(
                    div()
                        .text_color(p.muted)
                        .text_xs()
                        .truncate()
                        .child(format!("{}   ·   {filename}", m.id)),
                );
                if let Some((palette, label)) = e.sample.as_deref() {
                    card = card.child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(self.ui.label(label)),
                    );
                    if *label != "design.icons" {
                        card = card.child(crate::player::settings::themes::sample(*palette));
                    }
                }
                if !q.finished {
                    let perms = m
                        .permissions
                        .iter()
                        .map(|&r| self.ui.label(permission_label(r)).to_string())
                        .collect::<Vec<_>>()
                        .join(" · ");
                    card = card
                        .child(div().text_color(p.muted).text_xs().child(compatibility(m)))
                        .children(self.ai_tool_badge(m))
                        .when(!perms.is_empty(), |el| {
                            el.child(div().text_sm().child(perms))
                        });
                }
            } else {
                card = card.child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .child(filename),
                );
            }
            let status = match &e.status {
                Status::Ready => e.candidate().and_then(|m| {
                    let r = reg?;
                    let old = r.plugin(&m.id)?;
                    r.check_local_update(m).err().map(|_| {
                        (
                            p.muted,
                            if old.version == m.version {
                                tr("sameVersion")
                            } else {
                                tr("incompatibleUpdate")
                            },
                        )
                    })
                }),
                Status::Duplicate => Some((p.muted, tr("duplicate"))),
                Status::Installed => Some((p.accent, tr("installed"))),
                Status::Changed => Some((p.danger, tr("changed"))),
                Status::Failed(error) => Some((
                    p.danger,
                    format!(
                        "{} · {}",
                        tr("rejected"),
                        super::super::settings::plugin_diagnostic(&self.ui.language, error)
                    ),
                )),
            };
            card.when_some(status, |el, (color, label)| {
                el.child(div().text_sm().text_color(color).child(label))
            })
        });
        let size = window.viewport_size();
        let mut list = div()
            .id(("local-package-files", q.recent))
            .overflow_y_scroll()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .children(rows);
        if q.skipped > 0 {
            list = list.child(
                div()
                    .flex_none()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr("skipped").replace("{count}", &q.skipped.to_string())),
            );
        }
        let warning = (!q.finished && !q.installing).then(|| {
            div()
                .flex_none()
                .text_sm()
                .text_color(p.muted)
                .child(tr("localWarning"))
        });
        let mut footer = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .justify_end();
        if !q.installing {
            let cancel = text_button(
                "package-cancel",
                tr(if q.finished {
                    "dismiss"
                } else {
                    "cancelImport"
                }),
                p,
                false,
            )
            .relative()
            .on_click(cx.listener(|v, _, _, cx| v.close_package_review(cx)));
            #[cfg(all(test, windows))]
            let cancel =
                cancel.child(
                    crate::player::player_view::cadence_probe::package_drop::marker(
                        if q.finished { "dismiss" } else { "close" },
                    ),
                );
            footer = footer.child(cancel);
            if !q.finished && q.active.is_none() {
                let recording = self.controller.recording_plugin().is_some();
                if recording || self.plugins.busy {
                    list = list.child(
                        div()
                            .flex_none()
                            .text_color(p.accent)
                            .child(tr(if recording { "recording" } else { "loading" })),
                    );
                }
                if count > 0 {
                    let button = text_button(
                        ("package-install", q.rows.len()),
                        tr("installBatch").replace("{count}", &count.to_string()),
                        p,
                        true,
                    )
                    .relative();
                    let button = if self.plugins.busy || recording {
                        disabled(button)
                    } else {
                        button.on_click(
                            cx.listener(move |v, _, _, cx| v.install_selection(&selected, cx)),
                        )
                    };
                    #[cfg(all(test, windows))]
                    let button = button.child(
                        crate::player::player_view::cadence_probe::package_drop::marker("install"),
                    );
                    footer = footer.child(button);
                }
            }
        }
        Some(
            cover.child(
                div()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .gap_3()
                    .p_4()
                    .w((size.width - px(32.)).max(px(0.)).min(px(590.)))
                    .max_h((size.height - px(36.)).max(px(0.)).min(px(620.)))
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.line)
                    .rounded(px(15.))
                    .child(header)
                    .child(list)
                    .children(warning)
                    .child(footer),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiple_drops_filter_repeats_and_preserve_files_queued_while_installing() {
        let mut q = Queue::default();
        q.enqueue(
            ["a.opplugin", "clip.mp4", "a.opplugin", "b.OPPLUGIN"]
                .map(PathBuf::from)
                .to_vec(),
        );
        assert_eq!(q.skipped, 2);
        assert_eq!(q.pending.len(), 2);
        q.installing = true;
        q.enqueue(vec!["c.opplugin".into()]);
        q.installing = false;
        q.finished = true;
        q.enqueue(vec!["d.opplugin".into()]);
        assert_eq!(q.pending.len(), 4);
        assert_eq!(q.pending.back().unwrap(), Path::new("d.opplugin"));
        assert_eq!(label("A\u{202e}txt\u{2066}B"), "A txt B");
    }

    #[test]
    fn reviewed_selection_does_not_cover_later_packages() {
        let temp = tempfile::tempdir().unwrap();
        let reg = PluginRegistry::load(temp.path());
        let row = |id: &str| Entry {
            path: format!("{id}.opplugin").into(),
            plugin: Some((
                Box::new(PluginManifest {
                    id: id.to_string(),
                    ..Default::default()
                }),
                format!("digest:{id}"),
            )),
            sample: None,
            status: Status::Ready,
        };
        let mut q = Queue::default();
        q.append(row("one"));
        let first = q.selection(&reg);
        assert_eq!(first.len(), 1);
        q.append(row("one"));
        assert!(matches!(q.rows[1].status, Status::Duplicate));
        q.append(Entry::inspect(temp.path().join("missing.opplugin")));
        assert!(matches!(q.rows[2].status, Status::Failed(_)));
        assert_eq!(q.selection(&reg), first);
        q.append(row("two"));
        assert_ne!(q.selection(&reg), first);
        assert_eq!(q.selection(&reg).len(), 2);
    }
}
