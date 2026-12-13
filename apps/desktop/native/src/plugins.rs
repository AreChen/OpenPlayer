//! The desktop supplies the bundled catalog. Runtime policy is shared with the CLI.
use openplayer_plugin_runtime::{Builtin, PluginRegistry as Registry};
pub use openplayer_plugin_runtime::{HostAction, PlaybackContext, PluginAction, PluginUpdate};
use std::path::Path;

const BUILTINS: &[Builtin] = &[
    (
        include_bytes!("../assets/plugins/network-stream.opplugin.json"),
        None,
    ),
    (
        include_bytes!("../assets/plugins/capture-tools.opplugin.json"),
        None,
    ),
    (
        include_bytes!("../assets/plugins/subtitle-typography.opplugin.json"),
        Some(include_bytes!("../assets/plugins/subtitle-typography.wasm")),
    ),
    #[cfg(all(windows, target_arch = "x86_64"))]
    (include_bytes!("../assets/plugins/xefg.opplugin.json"), None),
    #[cfg(all(windows, target_arch = "x86_64"))]
    (
        include_bytes!("../assets/plugins/dlssnr.opplugin.json"),
        None,
    ),
];

#[derive(Default)]
pub struct PluginRegistry(Registry);

impl PluginRegistry {
    pub fn load(directory: &Path) -> Self {
        Self(Registry::load(directory, BUILTINS))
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

    const SUBTITLES: &str = "dev.openplayer.subtitle.typography";
    const CAPTURE: &str = "dev.openplayer.capture.tools";

    #[test]
    fn bundled_manifests_dispatch_native_and_rust_wasm_actions() {
        fn thread_safe<T: Send + Sync>() {}
        thread_safe::<PluginRegistry>();
        let tmp = tempdir().unwrap();
        let registry = PluginRegistry::load(&tmp.path().join("missing"));
        assert!(
            registry.diagnostics().is_empty(),
            "{:?}",
            registry.diagnostics()
        );
        assert!(registry.is_bundled(CAPTURE));
        assert_eq!(registry.approval_key(CAPTURE), Some(CAPTURE));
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
    fn a_rescan_preserves_valid_packages_and_rejects_shadowing() {
        let tmp = tempdir().unwrap();
        fs::write(tmp.path().join("broken.opplugin.json"), "{}").unwrap();
        fs::write(tmp.path().join("duplicate.opplugin.json"), BUILTINS[1].0).unwrap();
        let mut manifest = PluginManifest::from_json(BUILTINS[1].0).unwrap();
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
    fn external_module_bytes_are_part_of_the_approved_snapshot() {
        let tmp = tempdir().unwrap();
        let (json, wasm) = BUILTINS[2];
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
        fs::write(&wasm_path, wasm.unwrap()).unwrap();
        let first = PluginRegistry::load(tmp.path());
        let mut replacement = wasm.unwrap().to_vec();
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
