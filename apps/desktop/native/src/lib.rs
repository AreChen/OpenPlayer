mod media_paths;
mod playback_store;
mod player;
pub mod plugins;
#[cfg(windows)]
mod shell_preview;
mod store_schema;
#[cfg(unix)]
mod unix_package;
use openplayer_updater as updater;

pub use player::run;
