use super::*;
use crate::player::player_view::quick_open::QuickOpenMode;
use gpui::PathPromptOptions;

#[derive(Clone)]
pub(in crate::player::player_view::plugins::views) struct Active {
    pub(super) store: Arc<Store>,
    pub(super) selection: Option<PathBuf>,
    pub(super) network: bool,
    pub(super) frames: bool,
    initial: bool,
}

impl Active {
    pub(in crate::player::player_view::plugins::views) fn new(
        root: &Path,
        manifest: &PluginManifest,
        event: &ViewEvent,
    ) -> Self {
        let selection = match event {
            ViewEvent::BrowserOpen { folder: true, path } => Some(PathBuf::from(path)),
            _ => None,
        };
        Self {
            store: Store::get(root, &manifest.id),
            selection,
            initial: matches!(event, ViewEvent::Open),
            network: manifest.permissions.contains(&Permission::Network),
            frames: manifest.permissions.contains(&Permission::FrameRead),
        }
    }
}

enum Response {
    Page(String),
    Play(Box<playback::PreparedMedia>),
    Locate(PathBuf),
}

impl PlayerView {
    pub(in crate::player::player_view::plugins::views) fn catalog_command(
        &mut self,
        req: CatalogRequest,
        state: String,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        use CatalogAction::*;
        let session = self.plugins.view.as_mut().context("Session closed")?;
        if matches!(req.action, Connect { .. } | SetTmdb { .. }) {
            ensure!(
                !session.inputs.keys().any(|id| session.edited(id, cx)),
                "Connection details changed"
            );
        }
        let catalog = session
            .catalog
            .as_mut()
            .context("Not a catalog workspace")?;
        let initial = std::mem::take(&mut catalog.initial);
        let catalog = catalog.clone();
        let refresh = catalog.clone();
        let work = Arc::new(Work::default());
        let secret = match &req.action {
            Connect { endpoint, .. } => {
                ensure!(
                    session
                        .inputs
                        .get("address")
                        .is_some_and(|input| input.read(cx).text() == endpoint.as_str()),
                    "Server address changed"
                );
                session
                    .inputs
                    .get("catalog-secret")
                    .map(|input| input.read(cx).text().to_owned())
            }
            SetTmdb { .. } => session
                .inputs
                .get("catalog-secret")
                .map(|input| input.read(cx).text().to_owned()),
            _ => None,
        };
        let generation = self.controller.media_generation();
        let lang = locale::resolve_language(&self.ui.language);
        let history = self.controller.plugin_history();
        let private = self.controller.private_session();
        let directory = matches!(req.action, PickFolder | Relocate { .. } | Export { .. })
            || matches!(&req.action,Scan{folder,..} if folder.is_empty());
        let picker = (directory || matches!(req.action, Picture { .. } | Restore)).then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: !directory,
                directories: directory,
                multiple: false,
                prompt: None,
            })
        });
        let start = match &req.action {
            Configure { target, key, value } if target.is_empty() && key == "start" => {
                Some(value.clone())
            }
            _ => None,
        };
        let invalidate = matches!(
            req.action,
            Picture { .. }
                | Match { .. }
                | AutoMatch { .. }
                | ClearCache
                | Restore
                | Relocate { .. }
                | Refresh { .. }
                | ImportRemote { .. }
        );
        let last = matches!(req.action, Read)
            && matches!(
                req.query.section,
                Section::Home
                    | Section::Browse
                    | Section::Sources
                    | Section::Collections
                    | Section::Favorites
                    | Section::Continue
            );
        let plugin = session.plugin.clone();
        let approval = session.approval.clone();
        session.job = Some(work.clone());
        let status = work.clone();
        cx.spawn(async move |this, cx| {
            let mut previous = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(175))
                    .await;
                if this
                    .update(cx, |this, cx| {
                        if !this
                            .plugins
                            .view
                            .as_ref()
                            .and_then(|v| v.job.as_ref())
                            .is_some_and(|job| Arc::ptr_eq(job, &status))
                        {
                            return false;
                        }
                        let progress = status.progress.load(Ordering::Relaxed);
                        if previous != progress {
                            previous = progress;
                            cx.notify();
                        }
                        true
                    })
                    .ok()
                    != Some(true)
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let selected = if let Some(paths) = picker {
                let picked = paths
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .flatten()
                    .and_then(|p| p.into_iter().next());
                if picked.is_none() {
                    work.cancelled.store(true, Ordering::Release);
                }
                picked
            } else {
                catalog.selection.clone()
            };
            let job = work.clone();
            let store = catalog.store.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    ensure!(!job.cancelled.load(Ordering::Acquire), "Cancelled");
                    let selected = selected.map(|p| p.canonicalize()).transpose()?;
                    let scan = super::Scan {
                        store: &store,
                        cancelled: &job.cancelled,
                        progress: &job.progress,
                        history: &history,
                    };
                    let ctx = engine::Request {
                        scan,
                        private,
                        lang,
                        picked: selected.as_deref(),
                        secret: secret.as_deref(),
                        roots: None,
                        network: catalog.network,
                    };
                    match &req.action {
                        PlayGroup { shuffle } => {
                            let ids = store.read()?.queue(&req.query, *shuffle)?;
                            Ok(Response::Play(Box::new(playback::prepare_queue(
                                &store,
                                ids,
                                catalog.network,
                                private,
                            )?)))
                        }
                        Play { id, restart } => {
                            let prepared = playback::prepare(
                                &store,
                                id,
                                *restart,
                                catalog.network,
                                &req.query.source,
                                private,
                            )?;
                            Ok::<_, anyhow::Error>(Response::Play(Box::new(prepared)))
                        }
                        Locate { id } => {
                            let index = store.visible(Some(id))?;
                            let r = index.entry(id)?;
                            let path = index.source(&r.source)?.path(r)?;
                            Ok(Response::Locate(path))
                        }
                        _ => {
                            let guard = tasks::register(&store, &req.action, &job)?;
                            let response = ctx.run(&req);
                            drop(guard);
                            Ok(Response::Page(serde_json::to_string(&response?)?))
                        }
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(view) = this
                    .plugins
                    .view
                    .as_mut()
                    .filter(|s| s.job.as_ref().is_some_and(|w| Arc::ptr_eq(w, &work)))
                else {
                    return;
                };
                view.job = None;
                if this
                    .plugins
                    .registry
                    .as_ref()
                    .and_then(|r| r.approval_key(&plugin))
                    != Some(approval.as_str())
                    || !this.controller.plugin_enabled(&approval, false)
                {
                    this.plugins.view = None;
                    cx.notify();
                    return;
                }
                if work.cancelled.load(Ordering::Acquire) {
                    view.notice = Some(locale::label(lang, "library.cancelled").into());
                } else {
                    let outcome = result.and_then(|result| match result {
                        Response::Page(text) => {
                            if let Some(start) = start {
                                this.controller.save_plugin_preference(
                                    "workspace.start",
                                    format!("{plugin}:{start}"),
                                );
                            }
                            if !private
                                && last
                                && state.len() < 16384
                                && this
                                    .controller
                                    .plugin_preference("workspace.start")
                                    .is_some_and(|s| s == format!("{plugin}:last"))
                            {
                                this.controller.save_plugin_preference(
                                    &format!("workspace.last:{plugin}"),
                                    state.clone(),
                                );
                            }
                            if let Some(view) = &mut this.plugins.view {
                                view.state = state;
                                if invalidate {
                                    for (_, image) in std::mem::take(&mut view.covers) {
                                        cx.defer(move |cx| cx.drop_image(image, None));
                                    }
                                }
                            }
                            this.guest_event(ViewEvent::Completed { text }, cx);
                            if initial && !private {
                                this.refresh_background(refresh, lang, cx);
                            }
                            Ok(())
                        }
                        Response::Play(media) => {
                            ensure!(
                                this.controller.media_generation() == generation,
                                "Playback changed"
                            );
                            this.play_catalog_media(*media, plugin, cx)
                        }
                        Response::Locate(path) => {
                            this.show_quick_open(QuickOpenMode::Open, cx);
                            this.quick_open_directory(
                                path.parent().context("Parent missing")?.into(),
                                cx,
                            );
                            Ok(())
                        }
                    });
                    if let Err(error) = outcome
                        && let Some(view) = &mut this.plugins.view
                    {
                        view.notice = Some(error.to_string());
                    }
                }
                this.next_guest_event(cx);
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }
}
impl PlayerView {
    fn refresh_background(&self, catalog: Active, lang: &'static str, cx: &mut Context<Self>) {
        let history = self.controller.plugin_history();
        let store = catalog.store.clone();
        let work = Arc::new(Work::default());
        let task = cx.background_executor().spawn(async move {
            let sources = {
                let index = store.visible(None)?;
                if !index
                    .config
                    .options
                    .get("refresh")
                    .is_some_and(|s| s == "on")
                {
                    return Ok::<_, anyhow::Error>(false);
                }
                index
                    .config
                    .sources
                    .values()
                    .filter(|s| {
                        !s.connection()
                            && ((s.local() && !s.root.is_empty())
                                || (!s.local() && catalog.network && s.status != "Reconnect"))
                    })
                    .map(|s| s.id.clone())
                    .collect::<Vec<_>>()
            };
            if sources.is_empty() {
                return Ok(false);
            }
            let _guard =
                tasks::register(&store, &CatalogAction::Refresh { id: String::new() }, &work)?;
            let context = engine::Request {
                scan: Scan {
                    store: &store,
                    cancelled: &work.cancelled,
                    progress: &work.progress,
                    history: &history,
                },
                lang,
                private: false,
                picked: None,
                secret: None,
                roots: None,
                network: catalog.network,
            };
            for id in sources {
                context.scan.checkpoint(0)?;
                let _ = context.run(&CatalogRequest {
                    action: CatalogAction::Refresh { id },
                    query: CatalogQuery {
                        section: Section::Sources,
                        ..Default::default()
                    },
                });
            }
            Ok(true)
        });
        cx.spawn(async move |this, cx| {
            if let Ok(true) = task.await {
                let _ = this.update(cx, |this, cx| {
                    if this.plugins.view.as_ref().is_some_and(|s| {
                        !s.working
                            && s.job.is_none()
                            && s.inputs.is_empty()
                            && s.catalog
                                .as_ref()
                                .is_some_and(|c| Arc::ptr_eq(&c.store, &catalog.store))
                    }) {
                        this.guest_event(ViewEvent::Open, cx);
                    }
                });
            }
        })
        .detach();
    }
}
