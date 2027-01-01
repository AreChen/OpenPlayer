#![cfg_attr(not(feature = "manifest"), no_std)]

// The host and plugin API have independent major versions. Keep the upper
// bound shared by views, service actions and API 3 tools.
#[cfg(feature = "manifest")]
const MAX_HOST_MAJOR: u64 = 4;

#[cfg(feature = "manifest")]
mod export;
#[cfg(feature = "manifest")]
mod manifest;
#[cfg(feature = "manifest")]
mod media;
#[cfg(feature = "manifest")]
pub use export::*;
#[cfg(feature = "manifest")]
pub use manifest::*;
#[cfg(feature = "manifest")]
pub mod theme;
#[cfg(feature = "manifest")]
pub use media::*;

#[cfg(feature = "manifest")]
mod settings;
#[cfg(feature = "manifest")]
pub use settings::*;
#[cfg(feature = "manifest")]
mod settings_ui;
#[cfg(feature = "manifest")]
pub use settings_ui::*;
#[cfg(feature = "manifest")]
mod controls;
#[cfg(feature = "manifest")]
pub use controls::*;
#[cfg(feature = "manifest")]
mod sessions;
#[cfg(feature = "manifest")]
pub use sessions::*;
#[cfg(feature = "manifest")]
mod view;
#[cfg(feature = "manifest")]
pub use view::*;
#[cfg(feature = "queue")]
mod queue;
#[cfg(feature = "queue")]
pub use queue::*;

#[cfg(feature = "diagnostics")]
mod diagnostics;
#[cfg(feature = "index")]
mod index;
#[cfg(feature = "diagnostics")]
pub use diagnostics::*;
#[cfg(feature = "index")]
pub use index::*;
#[cfg(feature = "media-menu")]
mod media_menu;
#[cfg(feature = "media-menu")]
pub use media_menu::*;

#[cfg(feature = "manifest")]
mod catalog;
#[cfg(feature = "manifest")]
mod pages;
#[cfg(feature = "manifest")]
pub use catalog::*;
#[cfg(feature = "manifest")]
mod source_plan;
#[cfg(feature = "manifest")]
mod sources;
#[cfg(feature = "manifest")]
pub use pages::*;
#[cfg(feature = "manifest")]
pub use source_plan::*;
#[cfg(feature = "manifest")]
pub use sources::*;
#[cfg(feature = "manifest")]
mod tool_schema;
#[cfg(feature = "manifest")]
mod tools;
#[cfg(feature = "manifest")]
pub use tools::*;

#[cfg(feature = "manifest")]
pub mod native;

#[cfg(feature = "manifest")]
pub mod service;

/// Kept for guests that build API 2 manifests.
pub const API_VERSION: u32 = 2;
pub const API_VERSION_3: u32 = 3;

/// Snapshot taken when the user invokes a plugin action.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "manifest", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "manifest", serde(rename_all = "camelCase"))]
pub struct PlaybackContext {
    pub loaded: bool,
    pub paused: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub subtitle_scale: f64,
}

impl Default for PlaybackContext {
    fn default() -> Self {
        Self {
            loaded: false,
            paused: false,
            position_ms: 0,
            duration_ms: 0,
            subtitle_scale: 1.0,
        }
    }
}

impl PlaybackContext {
    #[doc(hidden)]
    pub fn flags(self) -> u32 {
        u32::from(self.loaded) | (u32::from(self.paused) << 1)
    }
}

/// Export the SDK 2 entry point from a Rust `cdylib` targeting
/// `wasm32-unknown-unknown`. The callback receives the manifest action index
/// and playback state, and selects the manifest action whose command will run.
#[macro_export]
macro_rules! export_plugin {
    ($invoke:path) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn openplayer_invoke_v2(
            action: u32,
            flags: u32,
            position_ms: u64,
            duration_ms: u64,
            subtitle_scale: f64,
        ) -> i32 {
            let context = $crate::PlaybackContext {
                loaded: flags & 1 != 0,
                paused: flags & 2 != 0,
                position_ms,
                duration_ms,
                subtitle_scale,
            };
            let selected: Option<u32> = $invoke(action, context);
            selected
                .and_then(|index| i32::try_from(index).ok())
                .unwrap_or(-1)
        }
    };
}
