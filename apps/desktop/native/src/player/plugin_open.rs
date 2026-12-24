//! Local shell opens use the per-user IPC transport, but a separate profile and a
//! single preview-only operation. This endpoint never exposes player or AI tools.
use super::PlayerView;
use crate::media_paths::local_disk_path;
use gpui::{App, WindowHandle};
use openplayer_control::{Call, Request, Server, Session};
use openplayer_plugin_runtime::MAX_USER_PACKAGES;
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::sync::mpsc::Receiver;

const PREVIEW: &str = "preview-local-packages";

pub(super) fn is_package(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("opplugin"))
}

// Keep the wire format stricter than a normal shell open. In particular, never
// ask a running player to resolve a relative path, visit a share or open a device.
fn forwardable(path: &Path) -> bool {
    if !is_package(path)
        || path.as_os_str().as_encoded_bytes().starts_with(b"//")
        || !local_disk_path(path)
    {
        return false;
    }
    #[cfg(windows)]
    {
        use std::{os::windows::fs::MetadataExt, path::Component};
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        // Check the path from the drive root down so a directory junction
        // cannot redirect the first metadata lookup to a network share.
        let mut cursor = PathBuf::new();
        for part in path.components() {
            cursor.push(part);
            if let Component::Normal(name) = part
                && (name.as_encoded_bytes().contains(&b':')
                    || !cursor.symlink_metadata().is_ok_and(|metadata| {
                        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
                    }))
            {
                return false;
            }
        }
    }
    path.symlink_metadata().is_ok_and(|m| m.is_file())
        && path
            .canonicalize()
            .is_ok_and(|target| local_disk_path(&target) && is_package(&target))
}

fn decode(request: Request) -> Option<Vec<PathBuf>> {
    let Request::Call { name, arguments } = request else {
        return None;
    };
    if name != PREVIEW {
        return None;
    }
    let paths = serde_json::from_value::<Vec<PathBuf>>(arguments).ok()?;
    ((1..=MAX_USER_PACKAGES).contains(&paths.len()) && paths.iter().all(|path| forwardable(path)))
        .then_some(paths)
}

fn forward(sessions: Vec<Session>, packages: &[PathBuf]) -> bool {
    if !(1..=MAX_USER_PACKAGES).contains(&packages.len()) {
        return false;
    }
    let Ok(paths) = packages
        .iter()
        .map(std::path::absolute)
        .collect::<io::Result<Vec<_>>>()
    else {
        return false;
    };
    if !paths.iter().all(|path| forwardable(path)) {
        return false;
    }
    let Ok(arguments) = serde_json::to_value(paths) else {
        return false;
    };
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return false;
    };
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(3), async {
            for session in sessions {
                let request = Request::Call {
                    name: PREVIEW.into(),
                    arguments: arguments.clone(),
                };
                #[cfg(windows)]
                if (1..u32::MAX).contains(&session.pid()) {
                    // A launcher in the foreground can let the existing player
                    // restore its window even after the launcher has exited.
                    unsafe {
                        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
                            session.pid(),
                        );
                    }
                }
                if matches!(session.exchange(request).await, Ok(Ok(Value::Bool(true)))) {
                    return true;
                }
            }
            false
        })
        .await
        .unwrap_or(false)
    })
}

/// None means an existing window accepted the preview. Keep the returned
/// server alive until the GPUI loop exits, including while the window opens.
pub(super) fn route(
    profile: &Path,
    packages: &[PathBuf],
) -> io::Result<Option<(Server, Receiver<Call>)>> {
    fs::create_dir_all(profile)?;
    // Explorer can start multiple processes for one selection. Serialize
    // discovery and the first registration, never waiting on UI under the lock.
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(profile.join("startup.lock"))?;
    lock.lock()?;
    let sessions = Session::list(profile)?;
    if packages.is_empty() || sessions.is_empty() {
        return Server::start(profile).map(Some);
    }
    drop(lock);
    if forward(sessions, packages) {
        return Ok(None);
    }
    Server::start(profile).map(Some)
}

pub(super) fn listen(handle: WindowHandle<PlayerView>, mut calls: Receiver<Call>, app: &mut App) {
    let executor = app.background_executor().clone();
    app.spawn(async move |cx| {
        while let Some(Call {
            request, response, ..
        }) = calls.recv().await
        {
            if response.is_closed() {
                continue;
            }
            let Some(paths) = executor.spawn(async move { decode(request) }).await else {
                let _ = response.send(Err("Expected local plugin packages".into()));
                continue;
            };
            if response.is_closed() {
                continue;
            }
            if handle
                .update(cx, |player, window, cx| {
                    player.preview_plugin_files(paths, cx);
                    window.activate_window();
                })
                .is_err()
            {
                break;
            }
            let _ = response.send(Ok(Value::Bool(true)));
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::{Options, startup_stream};
    use serde_json::json;

    #[test]
    fn startup_separates_packages_without_reordering_or_masking_a_stream() {
        let parsed = Options::parse_args(
            ["first.opplugin", "1.mp4", "测试 2.OPPLUGIN", "2.mkv"]
                .into_iter()
                .map(Into::into),
        )
        .unwrap()
        .unwrap();
        assert_eq!(parsed.media, [Path::new("1.mp4"), Path::new("2.mkv")]);
        assert_eq!(
            parsed.packages,
            [Path::new("first.opplugin"), Path::new("测试 2.OPPLUGIN")]
        );
        assert!(!is_package(Path::new("manifest.opplugin.json")));
        let url = "https://example.org/live.m3u8";
        let parsed = Options::parse_args([url, "again.opplugin"].into_iter().map(Into::into))
            .unwrap()
            .unwrap();
        assert_eq!(startup_stream(&parsed.media).as_deref(), Some(url));
        assert_eq!(parsed.packages.len(), 1);
        assert!(Options::parse_args(["--unknown.opplugin".into()].into_iter()).is_err());
    }

    #[test]
    fn only_absolute_local_package_files_can_be_forwarded() {
        let dir = tempfile::tempdir().unwrap();
        let package = dir.path().join("本地.opplugin");
        let media = dir.path().join("not-a-package.mp4");
        let folder = dir.path().join("folder.opplugin");
        fs::write(&package, []).unwrap();
        fs::write(&media, []).unwrap();
        fs::create_dir(&folder).unwrap();
        let request = |name: &str, arguments| Request::Call {
            name: name.into(),
            arguments,
        };
        assert_eq!(
            decode(request(PREVIEW, json!([package]))),
            Some(vec![package.clone()])
        );
        assert!(decode(Request::List).is_none());
        assert!(decode(request("plugin_install", json!([package]))).is_none());
        for arguments in [
            json!([]),
            json!({"path": package}),
            json!(["relative.opplugin"]),
            json!(["https://example.org/file.opplugin"]),
            json!(["file:///file.opplugin"]),
            json!([package, media]),
            json!([folder]),
            json!(vec![package.clone(); MAX_USER_PACKAGES + 1]),
            json!([dir.path().join("missing.opplugin")]),
        ] {
            assert!(decode(request(PREVIEW, arguments)).is_none());
        }
        #[cfg(windows)]
        for path in [
            r"\\server\share\file.opplugin",
            r"\\?\UNC\server\share\file.opplugin",
            r"\\.\pipe\file.opplugin",
            r"C:\file.txt:stream.opplugin",
        ] {
            assert!(!forwardable(Path::new(path)));
        }
    }

    #[test]
    fn preview_round_trip_is_profile_scoped_and_independent_of_ai() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("plugin-open");
        let paths = [
            dir.path().join("first.opplugin"),
            dir.path().join("测试 2.OPPLUGIN"),
        ];
        for file in &paths {
            fs::write(file, b"untrusted package contents").unwrap();
        }
        let (server, mut calls) = route(&profile, &paths).unwrap().unwrap();
        assert!(!openplayer_control::launch_enabled(dir.path()));
        assert!(Session::list(dir.path()).unwrap().is_empty());
        assert_eq!(Session::list(&profile).unwrap().len(), 1);
        let other = route(&dir.path().join("other-profile"), &paths).unwrap();
        assert!(other.is_some());
        let receiver = std::thread::spawn(move || {
            let call = calls.blocking_recv()?;
            let decoded = decode(call.request);
            let _ = call.response.send(Ok(Value::Bool(decoded.is_some())));
            decoded
        });
        let forwarded = route(&profile, &paths).unwrap();
        drop(server);
        assert_eq!(receiver.join().unwrap().unwrap(), paths);
        assert!(forwarded.is_none());
        assert!(Session::list(&profile).unwrap().is_empty());
    }
}
