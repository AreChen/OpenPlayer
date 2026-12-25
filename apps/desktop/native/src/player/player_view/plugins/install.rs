//! Direct MCP package operations share the plugin center's package reader,
//! catalog validation, disk lock and registry refresh. Never run from a plan.
use super::{PlayerView, center::OFFICIAL};
use crate::plugins::PluginRegistry;
use gpui::{Context, Task};
use openplayer_control::Reply;
use openplayer_plugin_runtime::catalog::{self, LocalPackage, market};
use openplayer_plugin_sdk::PluginManifest;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    #[serde(default, rename = "acceptRisk")]
    accept_risk: bool,
    #[serde(default)]
    open: bool,
    #[serde(default)]
    testing: bool,
    #[serde(default)]
    page: usize,
    source: Option<String>,
    path: Option<String>,
    id: Option<String>,
    version: Option<String>,
    #[serde(default = "default_enable")]
    enable: bool,
}

fn default_enable() -> bool {
    true
}

fn describe(m: &PluginManifest, registry: &PluginRegistry, risk: bool) -> Value {
    json!({"id":m.id,"version":m.version,"name":m.name,"description":m.description,"requiresRiskAcceptance":risk,"repository":m.repository,"permissions":m.permissions,
        "platforms":m.platforms,"ai":m.ai.as_ref().is_some_and(|a|a.supported),
        "installed":registry.plugin(&m.id).map(|p|&p.version)})
}

impl PlayerView {
    pub(in crate::player::player_view) fn plugin_management(
        &mut self,
        name: &str,
        args: Value,
        generation: Arc<AtomicBool>,
        cancel: Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) -> Task<Reply> {
        let install = name == "plugin_install";
        let Ok(req) = serde_json::from_value::<Request>(args) else {
            return Task::ready(Err("Invalid package request".into()));
        };
        if req.path.is_some() && req.source.is_some() {
            return Task::ready(Err("Choose a catalog or a local package".into()));
        }
        if req.open {
            if install || req.source.is_some() || req.path.is_some() || req.testing {
                return Task::ready(Err("Open the marketplace by id only".into()));
            }
            self.open_market_link(req.id.unwrap_or_default(), cx);
            return Task::ready(Ok(json!({"opened":true})));
        }
        if req.testing && (!market::configured(true) || req.path.is_some() || req.source.is_some())
        {
            return Task::ready(Err("Testing catalog unavailable".into()));
        }
        let source = req.source.unwrap_or_else(|| OFFICIAL.into());
        if source != OFFICIAL && !self.plugins.center.sources.contains(&source) {
            return Task::ready(Err(
                "Unknown source. Configure it in the plugin center first.".into(),
            ));
        }
        let Some(registry) = self.plugins.registry.clone() else {
            return Task::ready(Err("Plugins are loading".into()));
        };
        if self.plugins.busy || (install && self.controller.recording_plugin().is_some()) {
            return Task::ready(Err("Plugin center busy or recording".into()));
        }
        let id = req.id.unwrap_or_default();
        if install && (id.is_empty() || registry.plugin(&id).is_some()) {
            return Task::ready(Err(
                "An uninstalled plugin id is required. Check plugin_list.".into(),
            ));
        }
        let dir = self.controller.plugin_directory();
        let policy = self.control.policy.clone();
        let current = generation.clone();
        let disconnected = cancel.clone();
        let target = id.clone();
        let progress = if install {
            self.begin_install(&id, cx)
        } else {
            Arc::default()
        };
        let worker = cx.background_executor().spawn(async move {
            let valid = |manifest: &PluginManifest, risk:bool| -> Result<(), String> {
                if risk && (!req.accept_risk || req.version.is_none()){
                    return Err("Inspect permissions, obtain user approval, then pin version and set acceptRisk=true".into());
                }
                if manifest.id != target
                    || req.version.as_ref().is_some_and(|v| v != &manifest.version)
                {
                    return Err("Plugin id or version mismatch".into());
                }
                if current.load(Ordering::Acquire) || disconnected.load(Ordering::Acquire) {
                    return Err("Cancelled".into());
                }
                Ok(())
            };
            if let Some(path) = req.path {
                let path = policy.package(&path)?;
                let package =
                    LocalPackage::read(&path).map_err(|_| "Invalid plugin package".to_string())?;
                if !install {
                    return Ok((
                        json!({"plugins":[describe(package.manifest(), &registry,true)]}),
                        None,
                    ));
                }
                valid(package.manifest(),true)?;
                registry
                    .install_local(&dir, package)
                    .map_err(|e| e.to_string())?;
            } else {
                let snap=market::configured(req.testing).then(|| market::Snapshot::open(&dir.with_file_name("market-state"),req.testing)).transpose().map_err(|e|e.to_string())?;
                let entries=if let Some(s)=snap.as_ref().filter(|_|source==OFFICIAL){
                    if !install && target.is_empty(){
                        let cards=s.page(req.page,"en").map_err(|e|e.to_string())?;
                        let items=cards.into_iter().map(|c|json!({"id":c.id,"version":c.version,"name":c.name,"description":c.description,"kind":c.kind,"source":c.source,"state":c.state,"compatible":c.compatible(),"installed":registry.plugin(&c.id).map(|m|&m.version),"requiresRiskAcceptance":c.source!=OFFICIAL})).collect::<Vec<_>>();
                        return Ok((json!({"page":req.page,"pages":s.pages(),"plugins":items}),None))
                    }
                    vec![s.current(&target).map_err(|e|e.to_string())?]
                }else{
                    if req.page!=0 {return Err("Unknown page".into())}
                    let mut list=catalog::discover(&source).map_err(|e|e.to_string())?;
                    list.retain(|e|(target.is_empty() || target==e.manifest.id) && (source==OFFICIAL || !e.manifest.id.starts_with("dev.openplayer.")) && !snap.as_ref().is_some_and(|s|s.revoked(&e.manifest.id)));
                    list
                };
                if !install {
                    let items = entries
                        .iter()
                        .map(|e| describe(&e.manifest, &registry,e.source()!=OFFICIAL))
                        .collect::<Vec<_>>();
                    return Ok((json!({"source":source,"plugins":items}), None));
                }
                let item = entries
                    .iter()
                    .find(|e| e.manifest.id == target)
                    .ok_or("Plugin not in catalog")?;
                if let Some(s)=snap.as_ref().filter(|_|source!=OFFICIAL)
                    && s.find(&target).map_err(|e|e.to_string())?.is_some() { s.check_install(item).map_err(|e|e.to_string())?; }
                valid(&item.manifest,item.source()!=OFFICIAL)?;
                registry
                    .install_with_progress(&dir, item, &progress)
                    .map_err(|e| e.to_string())?;
            }
            Ok::<_, String>((Value::Null, Some(PluginRegistry::load(&dir))))
        });
        // Always finish registry reconciliation even when a client disconnects.
        self.plugins.busy = true;
        let (tx, rx) = tokio::sync::oneshot::channel();
        cx.spawn(async move |owner,cx| {
            let result = worker.await;
            let _ = owner.update(cx, |v,cx| {
                v.plugins.busy=false;
                v.end_install();
                cx.notify();
                let reply = result.and_then(|(info,loaded)| {
                    let active = !generation.load(Ordering::Acquire) && !cancel.load(Ordering::Acquire)
                        && v.control.policy.enabled && !v.controller.control_blocked();
                    let Some(loaded) = loaded else {
                        return if active {Ok(info)} else {Err("Cancelled".into())};
                    };
                    let key = loaded.approval_key(&id).map(str::to_owned);
                    if let Some(key) = &key {
                        v.controller.set_plugin_enabled(key, active && req.enable);
                    }
                    v.plugins.updates.clear();
                    v.replace_plugin_registry(loaded,cx);
                    if !active {return Err("Session changed. Check installed plugins.".into());}
                    let registry = v.plugins.registry.as_ref().ok_or("Registry unavailable")?;
                    let m = registry.plugin(&id).ok_or("Installed package failed to load")?;
                    let enabled = v.is_plugin_enabled(registry,&id);
                    v.plugins.message=Some(v.ui.label("center.done").to_string());
                    Ok(json!({"status":"succeeded","id":m.id,"version":m.version,"enabled":enabled}))
                });
                let _=tx.send(reply);
            });
        }).detach();
        cx.spawn(async move |_, _| rx.await.unwrap_or_else(|_| Err("Window closed".into())))
    }
}

#[cfg(test)]
#[test]
fn install_defaults_to_enabled_and_respects_explicit_disable() {
    let request = |value| serde_json::from_value::<Request>(value).unwrap().enable;
    assert!(request(json!({})));
    assert!(!request(json!({"enable":false})));
}
