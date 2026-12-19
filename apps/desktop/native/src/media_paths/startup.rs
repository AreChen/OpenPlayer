use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use super::collect_media_files_from_paths;

#[derive(Clone, Default)]
pub struct StartupMediaState {
    paths: Vec<String>,
}

impl StartupMediaState {
    pub fn from_args<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        let mut paths = Vec::new();
        for arg in args.into_iter().skip(1) {
            let path = PathBuf::from(arg.into());
            if is_flag_like_path(&path) {
                continue;
            }
            paths.push(path.to_string_lossy().into_owned());
        }

        Self {
            paths: collect_media_files_from_paths(&paths).unwrap_or_default(),
        }
    }

    pub fn paths(&self) -> Vec<String> {
        self.paths.clone()
    }
}

fn is_flag_like_path(path: &Path) -> bool {
    path.as_os_str()
        .to_str()
        .map(|text| text.starts_with('-'))
        .unwrap_or(false)
}
