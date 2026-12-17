//! The desktop owns permission checks. No IPC client chooses its own scopes.
mod extensions;
mod media;
pub(super) mod plans;
mod tools;
use super::PlayerView;
use gpui::{Context, PathPromptOptions};
use openplayer_control::{Call, Request, Server};
use openplayer_integration::{Harness, PluginGuide, Status, Target};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(in crate::player) struct Policy {
    pub enabled: bool,
    pub scopes: BTreeSet<String>,
    pub roots: Vec<PathBuf>,
    pub plugins: BTreeMap<String, String>,
    pub providers: BTreeMap<String, String>,
}
impl Policy {
    fn save(&self, profile: &Path) -> io::Result<()> {
        fs::create_dir_all(profile)?;
        let mut file = tempfile::NamedTempFile::new_in(profile)?;
        serde_json::to_writer_pretty(file.as_file_mut(), self)?;
        file.as_file().sync_all()?;
        file.persist(profile.join("control.json"))?;
        Ok(())
    }
    fn allows(&self, scope: &str) -> bool {
        self.scopes.contains(scope)
    }
}
pub(in crate::player) struct Control {
    profile: PathBuf,
    pub policy: Policy,
    pub status: [Status; 4],
    pub syncing: bool,
    pub message: Option<&'static str>,
    deferred_sync: bool,
    generation: Arc<AtomicBool>,
    media_busy: bool,
    streams: BTreeMap<String, String>,
    jobs: Vec<std::sync::Weak<AtomicBool>>,
    server: Option<Server>,
}
impl Control {
    pub(super) fn load(profile: PathBuf) -> Self {
        let policy = fs::read(profile.join("control.json"))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        Self {
            profile,
            policy,
            status: Default::default(),
            syncing: false,
            deferred_sync: false,
            message: None,
            generation: Default::default(),
            media_busy: false,
            streams: Default::default(),
            jobs: vec![],
            server: None,
        }
    }
    pub(super) fn invalidate(&mut self) {
        self.streams.clear();
        for job in self.jobs.drain(..).filter_map(|job| job.upgrade()) {
            job.store(true, Ordering::Release)
        }
        self.generation.store(true, Ordering::Release);
        self.generation = Default::default();
    }
}
impl Drop for Control {
    fn drop(&mut self) {
        self.invalidate();
    }
}

impl PlayerView {
    pub(super) fn start_control(&mut self, cx: &mut Context<Self>) {
        if !self.control.policy.enabled {
            self.control.server = None;
            return;
        }
        if self.control.server.is_some() {
            return;
        }
        let Ok((server, mut calls)) = Server::start(&self.control.profile) else {
            self.control.message = Some("settings.ai.unavailable");
            return;
        };
        self.control.server = Some(server);
        cx.spawn(async move |view, cx| {
            while let Some(call) = calls.recv().await {
                if call.response.is_closed() {
                    continue;
                }
                if view
                    .update(cx, |view, cx| view.control_call(call, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
    fn control_call(&mut self, call: Call, cx: &mut Context<Self>) {
        let Call { request, response } = call;
        let blocked = !self.control.policy.enabled || self.controller.control_blocked();
        let result = match request {
            Request::List if blocked => Ok(json!([])),
            Request::List => Ok(Value::Array(self.control_tools())),
            Request::Call { .. } if blocked => Err(
                "Access disabled or private queue. Open a new non-private queue to resume.".into(),
            ),
            Request::Call { name, arguments } => {
                if !arguments.is_object() {
                    Err("Expected tool input object".into())
                } else if name == "automation" {
                    self.plan_call(
                        arguments["action"].as_str().unwrap_or_default(),
                        arguments["args"].clone(),
                        true,
                        cx,
                    )
                } else if extensions::handles(&name) {
                    let cancel = Arc::new(AtomicBool::new(false));
                    let task = self.invoke_tool(&name, arguments, true, cancel.clone(), cx);
                    cx.spawn(async move |_, _| {
                        let mut response = response;
                        tokio::select! {
                            _=response.closed()=>cancel.store(true,Ordering::Release),
                            result=task=>{let _=response.send(result);}
                        }
                    })
                    .detach();
                    return;
                } else if media::is_background(&name) {
                    if self.control.media_busy {
                        Err("Media worker is busy".into())
                    } else {
                        self.control.media_busy = true;
                        let policy = self.control.policy.clone();
                        let revoked = self.control.generation.clone();
                        cx.spawn(async move |view, cx| {
                            let expected = revoked.clone();
                            let (response, result) = cx
                                .background_executor()
                                .spawn(async move {
                                    let cancelled =
                                        || revoked.load(Ordering::Acquire) || response.is_closed();
                                    let result = media::run(&policy, &name, arguments, &cancelled);
                                    (response, result)
                                })
                                .await;
                            let _ = view.update(cx, |view, _| {
                                view.control.media_busy = false;
                                let _ = response.send(
                                    if expected.load(Ordering::Acquire)
                                        || view.controller.control_blocked()
                                        || !view.control.policy.enabled
                                    {
                                        Err("Cancelled".into())
                                    } else {
                                        result
                                    },
                                );
                            });
                        })
                        .detach();
                        return;
                    }
                } else {
                    self.control_command(&name, arguments, cx)
                }
            }
        };
        let _ = response.send(result);
    }

    pub(in crate::player) fn control_plugins(&self) -> Vec<(String, String, String)> {
        let Some(registry) = self.plugins.registry.as_ref() else {
            return vec![];
        };
        registry
            .plugins()
            .filter_map(|m| {
                let key = registry.approval_key(&m.id)?;
                if !self.is_plugin_enabled(registry, &m.id) || !m.ai.as_ref()?.supported {
                    return None;
                }
                Some((
                    m.id.clone(),
                    key.to_string(),
                    m.name.get(self.ui.language == "zh-CN").to_owned(),
                ))
            })
            .collect()
    }
    fn control_guides(&self) -> Vec<PluginGuide> {
        if !self.control.policy.enabled {
            return vec![];
        }
        let Some(registry) = self.plugins.registry.as_ref() else {
            return vec![];
        };
        registry
            .plugins()
            .filter_map(|m| {
                let approved = self.control.policy.plugins.get(&m.id)?;
                if !self.is_plugin_enabled(registry, &m.id) {
                    return None;
                }
                Some(PluginGuide {
                    id: m.id.clone(),
                    version: m.version.clone(),
                    markdown: registry.skill(&m.id, approved)?.to_owned(),
                })
            })
            .collect()
    }
    pub(super) fn refresh_control_plugins(&mut self, cx: &mut Context<Self>) {
        self.control.invalidate();
        if self.control.profile.join("integrations").is_dir() {
            self.update_clients("sync", None, cx)
        }
    }
    pub(super) fn update_clients(
        &mut self,
        op: &'static str,
        selected: Option<Harness>,
        cx: &mut Context<Self>,
    ) {
        if self.control.syncing {
            self.control.deferred_sync |= op == "sync";
            return;
        }
        let Ok(target) = Target::for_desktop(self.control.profile.clone()) else {
            return;
        };
        let guides = self.control_guides();
        self.control.syncing = true;
        cx.spawn(async move |view, cx| {
            let (error, status) = cx
                .background_executor()
                .spawn(async move {
                    let result = match (op, selected) {
                        ("install", Some(client)) => client.install(&target, &guides),
                        ("remove", Some(client)) => client.remove(&target),
                        ("sync", _) => openplayer_integration::sync(&target, &guides),
                        _ => Ok(()),
                    };
                    (
                        result.is_err(),
                        Harness::ALL
                            .map(|client| client.status(&target).unwrap_or(Status::NeedsRepair)),
                    )
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.control.syncing = false;
                view.control.status = status;
                if error {
                    view.control.message = Some("settings.ai.syncError");
                }
                if std::mem::take(&mut view.control.deferred_sync) {
                    view.update_clients("sync", None, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn control_action(&mut self, value: Value, cx: &mut Context<Self>) {
        self.control.message = None;
        let mut policy = self.control.policy.clone();
        let arg = &value[1];
        match value[0].as_str().unwrap_or_default() {
            "enable" => policy.enabled = !policy.enabled,
            "scope" => {
                if let Some(scope) = arg.as_str()
                    && !policy.scopes.remove(scope)
                {
                    policy.scopes.insert(scope.into());
                }
            }
            "provider" => {
                if let (Some(capability), Some(id)) = (arg.as_str(), value[2].as_str()) {
                    policy.providers.insert(capability.into(), id.into());
                }
            }
            "plugin" => {
                if let Some(id) = arg.as_str()
                    && let Some((_, key, _)) =
                        self.control_plugins().into_iter().find(|v| v.0 == id)
                {
                    if policy.plugins.get(id) == Some(&key) {
                        policy.plugins.remove(id);
                    } else {
                        policy.plugins.insert(id.into(), key);
                    }
                }
            }
            "removeRoot" => policy.roots.retain(|root| root.to_str() != arg.as_str()),
            "root" => {
                if let Ok(path) = serde_json::from_value::<PathBuf>(arg.clone())
                    && let Ok(path) = path.canonicalize()
                    && path.is_dir()
                    && !policy.roots.contains(&path)
                {
                    policy.roots.push(path);
                }
            }
            "pick" => {
                let paths = cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: None,
                });
                cx.spawn(async move |view, cx| {
                    if let Ok(Ok(Some(paths))) = paths.await
                        && let Some(path) = paths.first()
                    {
                        let _ = view.update(cx, |view, cx| {
                            view.control_action(json!(["root", path]), cx)
                        });
                    }
                })
                .detach();
                return;
            }
            "install" | "remove" => {
                let client = arg
                    .as_u64()
                    .and_then(|i| Harness::ALL.get(i as usize))
                    .copied();
                self.update_clients(
                    if value[0] == "remove" {
                        "remove"
                    } else {
                        "install"
                    },
                    client,
                    cx,
                );
                cx.notify();
                return;
            }
            _ => return,
        }
        if policy.save(&self.control.profile).is_err() {
            self.control.message = Some("settings.ai.saveError");
            if !policy.enabled {
                self.control.server = None;
            }
        } else {
            self.control.policy = policy;
            self.start_control(cx);
            self.refresh_control_plugins(cx);
        }
        cx.notify();
    }
}
