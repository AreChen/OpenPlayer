//! The desktop loads only independently installed packages. No plugin has implicit trust.
use openplayer_plugin_runtime::PluginRegistry as Registry;
pub use openplayer_plugin_runtime::{HostAction, PlaybackContext, PluginAction, PluginUpdate};
use std::path::Path;

#[derive(Default)]
pub struct PluginRegistry(Registry);

impl PluginRegistry {
    pub fn load(directory: &Path) -> Self {
        Self(Registry::load(directory, &[]))
    }
}

impl std::ops::Deref for PluginRegistry {
    type Target = Registry;
    fn deref(&self) -> &Registry {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openplayer_plugin_sdk::PluginManifest;
    use openplayer_plugin_sdk::{NativePanel, PanelSlot, PlaybackControlIcon};
    use std::fs;
    use tempfile::tempdir;

    const FIXTURES: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../crates/openplayer-plugin-runtime/tests/fixtures/api2"
    );
    const CAPTURE_JSON: &[u8] = include_bytes!(
        "../../../../crates/openplayer-plugin-runtime/tests/fixtures/api2/capture-tools.opplugin.json"
    );
    const TYPOGRAPHY_JSON: &[u8] = include_bytes!(
        "../../../../crates/openplayer-plugin-runtime/tests/fixtures/api2/subtitle-typography.opplugin.json"
    );
    const TYPOGRAPHY_WASM: &[u8] = include_bytes!(
        "../../../../crates/openplayer-plugin-runtime/tests/fixtures/api2/subtitle-typography.wasm"
    );

    #[test]
    fn clean_install_has_no_plugins() {
        let root = tempdir().unwrap();
        let registry = PluginRegistry::load(root.path());
        assert!(registry.plugins().next().is_none());
        assert!(registry.diagnostics().is_empty());
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn native_approval_covers_manifest_and_dll() -> anyhow::Result<()> {
        let tmp = tempdir()?;
        let id = "example.filter";
        let mut meta: serde_json::Value = serde_json::from_slice(include_bytes!(
            "../../../../crates/openplayer-plugin-runtime/tests/fixtures/api2/dlssnr.opplugin.json"
        ))?;
        meta["id"] = id.into();
        let manifest = tmp.path().join("filter.opplugin.json");
        fs::write(&manifest, serde_json::to_vec(&meta)?)?;
        let dll = tmp.path().join("filter.dll");
        let mut bytes = include_bytes!(
            "../../../../crates/openplayer-plugin-runtime/tests/fixtures/api2/dlssnr.dll"
        )
        .to_vec();
        fs::write(&dll, &bytes)?;
        let first = PluginRegistry::load(tmp.path());
        assert!(first.diagnostics().is_empty(), "{:?}", first.diagnostics());
        let key = first.approval_key(id).unwrap();
        assert_ne!(id, key);
        assert!(first.native_module(id, id).is_none());
        assert_eq!(&*first.native_module(id, key).unwrap(), bytes.as_slice());
        bytes.push(0);
        fs::write(&dll, &bytes)?;
        let second = PluginRegistry::load(tmp.path());
        assert!(second.approval_key(id).is_some());
        assert!(second.native_module(id, key).is_none());
        meta["version"] = "2.2.1".into();
        fs::write(manifest, serde_json::to_vec(&meta)?)?;
        let third = PluginRegistry::load(tmp.path());
        assert!(
            third
                .native_module(id, second.approval_key(id).unwrap())
                .is_none()
        );
        Ok(())
    }

    const SUBTITLES: &str = "dev.openplayer.subtitle.typography";
    const CAPTURE: &str = "dev.openplayer.capture.tools";

    #[test]
    fn independent_packages_dispatch_native_and_rust_wasm_actions() {
        fn thread_safe<T: Send + Sync>() {}
        thread_safe::<PluginRegistry>();
        let registry = PluginRegistry::load(Path::new(FIXTURES));
        #[cfg(all(windows, target_arch = "x86_64"))]
        assert!(
            registry.diagnostics().is_empty(),
            "{:?}",
            registry.diagnostics()
        );
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        {
            let mut diagnostics = registry.diagnostics().to_vec();
            diagnostics.sort();
            assert_eq!(
                diagnostics,
                [
                    "dlssnr.opplugin.json: This runtime requires Windows x64",
                    "xefg.opplugin.json: This runtime requires Windows x64",
                ]
            );
        }
        assert!(!registry.is_bundled(CAPTURE));
        assert_ne!(registry.approval_key(CAPTURE).unwrap(), CAPTURE);
        assert_eq!(
            registry.static_panel(CAPTURE, "open-capture"),
            Some(NativePanel::Capture)
        );
        assert_eq!(registry.static_panel(CAPTURE, "save-screenshot"), None);
        assert_eq!(registry.static_panel(CAPTURE, "undeclared"), None);
        let context = PlaybackContext::default();
        assert_eq!(
            registry.invoke(CAPTURE, "save-screenshot", context),
            Ok(HostAction::CaptureScreenshot)
        );
        assert_eq!(
            registry.invoke(CAPTURE, "open-capture", context),
            Ok(HostAction::OpenPanel {
                panel: NativePanel::Capture
            })
        );
        assert!(
            registry
                .plugin(CAPTURE)
                .unwrap()
                .playback_control
                .as_ref()
                .unwrap()
                .default_visible
        );
        assert_eq!(
            registry.invoke("dev.openplayer.network.stream", "open-stream", context),
            Ok(HostAction::OpenStreamDialog)
        );
        #[cfg(all(windows, target_arch = "x86_64"))]
        assert_eq!(
            registry.invoke("dev.openplayer.xefg", "open-frame-generation", context),
            Ok(HostAction::OpenPanel {
                panel: NativePanel::FrameGeneration
            })
        );
        #[cfg(all(windows, target_arch = "x86_64"))]
        assert_eq!(
            registry.invoke("dev.openplayer.dlssnr", "open-neural-rendering", context),
            Ok(HostAction::OpenPanel {
                panel: NativePanel::NeuralRendering
            })
        );
        let typography = registry.plugin(SUBTITLES).unwrap();
        let contribution = &typography.panel_contributions[0];
        assert_eq!(contribution.slot, PanelSlot::Tracks);
        assert_eq!(contribution.icon, PlaybackControlIcon::Typography);
        // This action looks like a panel, but a guest has to resolve it first.
        assert_eq!(
            registry.static_panel(SUBTITLES, &contribution.actions[0]),
            None
        );
        assert_eq!(
            registry.invoke(SUBTITLES, &contribution.actions[0], context),
            Ok(HostAction::OpenPanel {
                panel: NativePanel::SubtitleStyle
            })
        );
        for (scale, expected) in [(0.8, 1.0), (1.0, 1.25)] {
            let context = PlaybackContext {
                subtitle_scale: scale,
                ..context
            };
            assert_eq!(
                registry.invoke(SUBTITLES, "larger", context),
                Ok(HostAction::SetSubtitleScale { scale: expected })
            );
        }
        assert!(registry.invoke(CAPTURE, "missing", context).is_err());
    }

    #[test]
    fn native_views_dispatch_real_guests_and_support_independent_replacement() -> anyhow::Result<()>
    {
        use openplayer_plugin_sdk::{
            Component, RecordingFormat, ViewCommand, ViewEvent, ViewRequest,
        };
        let directory = tempdir()?;
        let registry = PluginRegistry::load(Path::new(FIXTURES));
        let mut request = ViewRequest {
            action: "open".into(),
            playback: Some(PlaybackContext {
                loaded: true,
                duration_ms: 30000,
                position_ms: 2000,
                ..Default::default()
            }),
            ..Default::default()
        };
        let clip = "dev.openplayer.segment.export";
        let iptv = "dev.openplayer.iptv";
        assert!(matches!(
            registry.invoke(clip, "open", request.playback.unwrap()),
            Ok(HostAction::OpenView { .. })
        ));
        let initial = registry.dispatch_view(clip, request.clone())?;
        assert!(initial.components.iter().any(|item|matches!(item,Component::Input{id,value,..} if id=="start"&&value=="00:00:02.000")));
        request.event = ViewEvent::Click {
            id: "export".into(),
        };
        request.fields.insert("start".into(), "1.250".into());
        request.fields.insert("end".into(), "3".into());
        assert!(matches!(
            registry.dispatch_view(clip, request.clone())?.command,
            Some(ViewCommand::Export {
                start_ms: 1250,
                end_ms: 3000,
                format: RecordingFormat::Mp4
            })
        ));
        request.fields.clear();
        request
            .fields
            .insert("url".into(), "https://example.com/list".into());
        request.event = ViewEvent::Click { id: "load".into() };
        let load = registry.dispatch_view(iptv, request.clone())?;
        assert!(matches!(load.command, Some(ViewCommand::FetchText { .. })));
        request.state = load.state;
        request.event = ViewEvent::Completed {
            text: (0..1000)
                .map(|n| {
                    format!("#EXTINF:-1 group-title=\"TV\",Channel {n}\nhttps://example.com/{n}\n")
                })
                .collect(),
        };
        let list = registry.dispatch_view(iptv, request.clone())?;
        request.state = list.state;
        request.fields.insert("query".into(), "Channel 997".into());
        request.event = ViewEvent::Click {
            id: "search".into(),
        };
        let result = registry.dispatch_view(iptv, request.clone())?;
        assert_eq!(
            result
                .components
                .iter()
                .filter(|c| matches!(c, Component::Row { .. }))
                .count(),
            1
        );
        request.state = result.state;
        request.event = ViewEvent::Click {
            id: "station-997".into(),
        };
        assert!(
            matches!(registry.dispatch_view(iptv,request)?.command,Some(ViewCommand::PlayStream{url}) if url=="https://example.com/997")
        );
        let path = directory.path().join("test.opplugin.json");
        let mut manifest = registry.plugin(clip).unwrap().clone();
        manifest.id = "test.replace".into();
        fs::write(&path, manifest.to_json().unwrap())?;
        let wasm = directory.path().join("test.wasm");
        fs::write(&wasm, TYPOGRAPHY_WASM)?;
        assert!(Registry::check_file(&path).is_err());
        fs::write(
            &wasm,
            include_bytes!(
                "../../../../crates/openplayer-plugin-runtime/tests/fixtures/api2/segment-export.wasm"
            ),
        )?;
        let first = Registry::load_single(&path).unwrap();
        manifest.version = "2.1.1".into();
        fs::write(&path, manifest.to_json().unwrap())?;
        let updated = Registry::load_single(&path).unwrap();
        assert_ne!(
            first.approval_key(&manifest.id),
            updated.approval_key(&manifest.id)
        );
        for version in [first, updated] {
            version.dispatch_view(
                &manifest.id,
                ViewRequest {
                    action: "open".into(),
                    ..Default::default()
                },
            )?;
        }
        if let HostAction::OpenView { view } = &mut manifest.actions[0].command {
            view.minimum_host_version = format!("{}.999.0", env!("CARGO_PKG_VERSION_MAJOR"));
        }
        fs::write(&path, manifest.to_json().unwrap())?;
        assert!(Registry::check_file(&path).is_err());
        Ok(())
    }

    #[test]
    fn a_rescan_preserves_valid_packages_and_rejects_shadowing() {
        let tmp = tempdir().unwrap();
        fs::write(tmp.path().join("broken.opplugin.json"), "{}").unwrap();
        fs::write(tmp.path().join("base.opplugin.json"), CAPTURE_JSON).unwrap();
        fs::write(tmp.path().join("duplicate.opplugin.json"), CAPTURE_JSON).unwrap();
        let mut manifest = PluginManifest::from_json(CAPTURE_JSON).unwrap();
        manifest.id = "example.capture".into();
        let user_file = tmp.path().join("user.opplugin.json");
        fs::write(&user_file, manifest.to_json().unwrap()).unwrap();
        let registry = PluginRegistry::load(tmp.path());
        assert_eq!(registry.diagnostics().len(), 2);
        assert!(!registry.is_bundled(&manifest.id));
        let key = registry.approval_key(&manifest.id).unwrap();
        assert!(key.starts_with("example.capture@"));
        assert_eq!(
            PluginRegistry::load(tmp.path()).approval_key(&manifest.id),
            Some(key)
        );
        manifest.version = "1.0.1".into();
        fs::write(&user_file, manifest.to_json().unwrap()).unwrap();
        assert_ne!(
            PluginRegistry::load(tmp.path()).approval_key(&manifest.id),
            Some(key)
        );
    }

    #[test]
    fn rescan_discovers_wrapped_plugins_and_keeps_root_priority() -> anyhow::Result<()> {
        let tmp = tempdir()?;
        let nested = tmp.path().join("ins");
        let deeper = nested.join("assets");
        fs::create_dir_all(&deeper)?;
        let (json, wasm) = (TYPOGRAPHY_JSON, TYPOGRAPHY_WASM);
        let mut manifest = PluginManifest::from_json(json).unwrap();
        manifest.id = "example.wrapped".into();
        let name = "test.opplugin.json";
        let before = PluginRegistry::load(tmp.path());
        assert!(before.plugin(&manifest.id).is_none());
        fs::write(nested.join(name), manifest.to_json().unwrap())?;
        fs::write(deeper.join("ignored.opplugin.json"), "{}")?;
        fs::write(tmp.path().join("test.wasm"), wasm)?;
        let missing = PluginRegistry::load(tmp.path());
        assert!(missing.plugin(&manifest.id).is_none());
        assert_eq!(missing.diagnostics().len(), 1);
        assert!(missing.diagnostics()[0].contains("ins"));
        fs::write(nested.join("test.wasm"), wasm)?;
        let found = PluginRegistry::load(tmp.path());
        assert!(found.diagnostics().is_empty());
        let key = found.approval_key(&manifest.id).unwrap();
        assert!(!found.is_bundled(&manifest.id));
        fs::write(tmp.path().join(name), manifest.to_json().unwrap())?;
        manifest.version = "9.9.9".into();
        fs::write(nested.join(name), manifest.to_json().unwrap())?;
        let duplicate = PluginRegistry::load(tmp.path());
        assert_eq!(duplicate.approval_key(&manifest.id), Some(key));
        assert_eq!(duplicate.diagnostics().len(), 1);
        assert!(duplicate.diagnostics()[0].contains("duplicate plugin ID"));
        Ok(())
    }

    #[test]
    fn external_module_bytes_are_part_of_the_approved_snapshot() {
        let tmp = tempdir().unwrap();
        let (json, wasm) = (TYPOGRAPHY_JSON, TYPOGRAPHY_WASM);
        let mut manifest = PluginManifest::from_json(json).unwrap();
        manifest.id = "example.subtitles".into();
        fs::write(
            tmp.path().join("custom.opplugin.json"),
            manifest.to_json().unwrap(),
        )
        .unwrap();
        let wasm_path = tmp.path().join("custom.wasm");
        let missing = PluginRegistry::load(tmp.path());
        assert_eq!(missing.diagnostics().len(), 1);
        fs::write(&wasm_path, wasm).unwrap();
        let first = PluginRegistry::load(tmp.path());
        let mut replacement = wasm.to_vec();
        // Append an empty, named custom section; this is a different, valid guest.
        replacement.extend_from_slice(&[0, 2, 1, b'v']);
        fs::write(&wasm_path, replacement).unwrap();
        let second = PluginRegistry::load(tmp.path());
        assert_ne!(
            first.approval_key(&manifest.id),
            second.approval_key(&manifest.id)
        );
        for registry in [&first, &second] {
            assert_eq!(
                registry.invoke(&manifest.id, "larger", PlaybackContext::default()),
                Ok(HostAction::SetSubtitleScale { scale: 1.25 })
            );
        }
    }
}
