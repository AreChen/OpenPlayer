//! Local shell opens use the per-user IPC transport, but a separate profile and a
//! preview-only package handling. Windows also accepts an explicit, local
//! playlist append. This endpoint never exposes general player or AI tools.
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
    is_package(path) && forwardable_file(path, is_package)
}

fn forwardable_file(path: &Path, allowed: fn(&Path) -> bool) -> bool {
    if path.as_os_str().as_encoded_bytes().starts_with(b"//") || !local_disk_path(path) {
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
            .is_ok_and(|target| local_disk_path(&target) && allowed(&target))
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
    send(sessions, PREVIEW, &paths)
}

fn send(sessions: Vec<Session>, operation: &str, paths: &[PathBuf]) -> bool {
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
                    name: operation.into(),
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
    route_shell(profile, !packages.is_empty(), |sessions| {
        forward(sessions, packages)
    })
}

#[cfg(windows)]
const APPEND: &str = "append-local-media";

#[cfg(windows)]
fn valid_media(paths: &[PathBuf]) -> bool {
    (1..=super::explorer_open::MAX_FILES).contains(&paths.len())
        && paths.iter().all(|p| {
            crate::media_paths::is_supported_media_path(p)
                && forwardable_file(p, crate::media_paths::is_supported_media_path)
        })
}

#[cfg(windows)]
pub(super) fn route_append(
    profile: &Path,
    selection: &[PathBuf],
) -> io::Result<Option<(Server, Receiver<Call>)>> {
    route_shell(profile, true, |mut sessions| {
        super::explorer_open::prefer_front_window(&mut sessions);
        // Expand directories on the launcher side. No running instance is
        // ever asked to enumerate folders or resolve a share on IPC input.
        if selection
            .iter()
            .all(|path| crate::media_paths::is_supported_media_path(path) && !path.is_dir())
        {
            return send(sessions, APPEND, selection);
        }
        let paths = selection
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        let Ok(files) = crate::media_paths::collect_media_files_from_paths(&paths) else {
            return false;
        };
        let paths = files.into_iter().map(PathBuf::from).collect::<Vec<_>>();
        !paths.is_empty() && send(sessions, APPEND, &paths)
    })
}

fn route_shell(
    profile: &Path,
    requested: bool,
    forward: impl FnOnce(Vec<Session>) -> bool,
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
    if !requested || sessions.is_empty() {
        return Server::start(profile).map(Some);
    }
    drop(lock);
    if forward(sessions) {
        return Ok(None);
    }
    Server::start(profile).map(Some)
}

enum Incoming {
    Packages(Vec<PathBuf>),
    #[cfg(windows)]
    Append(Vec<String>),
}

fn incoming(request: Request) -> Option<Incoming> {
    #[cfg(windows)]
    let request = match request {
        Request::Call { name, arguments } if name == APPEND => {
            let files: Vec<PathBuf> = serde_json::from_value(arguments).ok()?;
            return valid_media(&files).then(|| {
                Incoming::Append(
                    files
                        .into_iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect(),
                )
            });
        }
        request => request,
    };
    decode(request).map(Incoming::Packages)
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
            let Some(incoming) = executor.spawn(async move { incoming(request) }).await else {
                let _ = response.send(Err("Invalid local selection".into()));
                continue;
            };
            if response.is_closed() {
                continue;
            }
            if handle
                .update(cx, |player, window, cx| {
                    match incoming {
                        Incoming::Packages(paths) => player.preview_plugin_files(paths, cx),
                        #[cfg(windows)]
                        Incoming::Append(files) => player.append_explorer_selection(files, cx),
                    }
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

    #[cfg(windows)]
    #[test]
    fn explorer_appends_once_in_selection_order_and_never_opens_a_plugin() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("window");
        let media = dir.path().join("media");
        fs::create_dir(&media).unwrap();
        let selected =
            ["05.mp4", "01.mkv", "音乐 02.wav", "03.webm", "04.mov"].map(|name| media.join(name));
        for path in &selected {
            fs::write(path, []).unwrap();
        }
        let package = media.join("untrusted.opplugin");
        fs::write(&package, []).unwrap();
        for args in [
            json!([package]),
            json!([&media]),
            json!([]),
            json!(["--version"]),
            json!([&selected[0], package]),
            json!([r"\\server\share\file.mp4"]),
            json!([r"\\.\pipe\file.mp4"]),
            json!(["http://example.org/file.mp4"]),
        ] {
            assert!(
                incoming(Request::Call {
                    name: APPEND.into(),
                    arguments: args
                })
                .is_none()
            );
        }
        // With no player, the initial invocation becomes the sole listener.
        let (server, mut calls) = route_append(&profile, &selected).unwrap().unwrap();
        let receiver = std::thread::spawn(move || {
            let mut batches = Vec::new();
            for _ in 0..2 {
                let call = calls.blocking_recv().unwrap();
                let Some(Incoming::Append(paths)) = incoming(call.request) else {
                    panic!("Expected one media batch");
                };
                batches.push(paths.into_iter().map(PathBuf::from).collect::<Vec<_>>());
                let _ = call.response.send(Ok(Value::Bool(true)));
            }
            batches
        });
        assert!(route_append(&profile, &selected).unwrap().is_none());
        assert!(route_append(&profile, &[media]).unwrap().is_none());
        let batches = receiver.join().unwrap();
        assert_eq!(batches[0], selected);
        assert_eq!(batches[1].len(), selected.len());
        assert!(selected.iter().all(|p| batches[1].contains(p)));
        assert_eq!(Session::list(&profile).unwrap().len(), 1);
        drop(server);
    }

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
