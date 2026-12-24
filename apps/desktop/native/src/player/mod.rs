use std::{cell::RefCell, path::PathBuf, rc::Rc};

use anyhow::{Context, Result, bail};
#[cfg(windows)]
use gpui::Window;
use gpui::{App, AppContext, TitlebarOptions, WindowOptions};
#[cfg(windows)]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

mod browser_options;
mod capture;
mod controller;
mod frame_read;
mod interaction;
mod locale;
mod media_info;
mod motion;
mod panels;
#[cfg(windows)]
mod picture;
mod player_view;
mod plugin_open;
#[cfg(windows)]
mod remote_gpu;
mod search;
mod settings;
mod subtitle_style;
mod theme;
mod toolbar;
mod transport;
mod ui_state;
#[cfg(unix)]
mod unix_window;
mod updates;
#[cfg(windows)]
mod video;
#[cfg(unix)]
#[path = "video_unix.rs"]
mod video;
mod widgets;
mod window_layout;
mod window_memory;

use self::{controller::Controller, player_view::PlayerView, video::VideoRenderer};

const WINDOW_TITLE: &str = "OpenPlayer";

#[derive(Default)]
struct Options {
    media: Vec<PathBuf>,
    packages: Vec<PathBuf>,
    adapter: Option<u32>,
    mcp_profile: Option<PathBuf>,
    mcp_request: Option<String>,
    update_smoke: Option<updates::UpdateSmoke>,
}

impl Options {
    fn parse() -> Result<Option<Self>> {
        Self::parse_args(std::env::args_os().skip(1))
    }

    fn parse_args(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<Option<Self>> {
        let mut options = Self::default();
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--help" | "-h") => {
                    #[cfg(windows)]
                    println!(
                        "openplayer-desktop [--adapter DXGI_INDEX] [MEDIA ... | URL] [PACKAGE.opplugin ...]"
                    );
                    #[cfg(unix)]
                    println!("openplayer-desktop [MEDIA ... | URL] [PACKAGE.opplugin ...]");
                    return Ok(None);
                }
                Some("--version" | "-V") => {
                    println!("OpenPlayer {}", env!("CARGO_PKG_VERSION"));
                    return Ok(None);
                }
                #[cfg(windows)]
                Some("--adapter") => {
                    let value = args.next().context("--adapter requires a DXGI index")?;
                    options.adapter = Some(
                        value
                            .to_string_lossy()
                            .parse()
                            .context("invalid DXGI index")?,
                    );
                }
                Some("--mcp-launch") => {
                    options.mcp_profile = Some(args.next().context("missing MCP profile")?.into());
                }
                Some("--mcp-request") if options.mcp_profile.is_some() => {
                    let request = args
                        .next()
                        .and_then(|s| s.into_string().ok())
                        .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                        .context("invalid MCP launch request")?;
                    options.mcp_request = Some(request);
                }
                Some("--smoke-update") => {
                    let action = args.next().context("missing smoke update action")?;
                    let status = args.next().context("missing smoke update status path")?;
                    options.update_smoke = Some(updates::UpdateSmoke::new(
                        action.to_str(),
                        PathBuf::from(status),
                    )?);
                }
                Some(flag) if flag.starts_with('-') => bail!("unknown option {flag}"),
                _ if plugin_open::is_package(arg.as_ref()) => options.packages.push(arg.into()),
                _ => options.media.push(arg.into()),
            }
        }
        if let Some(smoke) = &mut options.update_smoke {
            smoke.wait_for_playback = !options.media.is_empty();
        }
        Ok(Some(options))
    }
}

pub fn run() {
    #[cfg(windows)]
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new("--openplayer-offline-video"))
    {
        if let Err(error) = capture::export::offline::process() {
            eprintln!("Offline processing failed: {error:#}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(error) = run_player() {
        eprintln!("OpenPlayer startup failed: {error:#}");
        #[cfg(windows)]
        {
            let message = format!("{error:#}")
                .encode_utf16()
                .chain([0])
                .collect::<Vec<u16>>();
            let title = WINDOW_TITLE.encode_utf16().chain([0]).collect::<Vec<u16>>();
            unsafe {
                use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
                MessageBoxW(
                    std::ptr::null_mut(),
                    message.as_ptr(),
                    title.as_ptr(),
                    MB_ICONERROR,
                );
            }
        }
        std::process::exit(1);
    }
}

// A single stream uses the same validation and private-history rules as
// the Open URL dialog. Never treat it as a filesystem path or local media.
fn startup_stream(media: &[PathBuf]) -> Option<String> {
    let [only] = media else { return None };
    let (address, _) = crate::playback_store::network_stream(only.to_str()?).ok()?;
    Some(address)
}

fn run_player() -> Result<()> {
    let Some(options) = Options::parse()? else {
        return Ok(());
    };
    let _presence = controller::desktop_presence(options.mcp_profile.as_deref());
    if options.mcp_profile.is_some() && _presence.is_none() {
        return Ok(());
    }
    // Only a package-only invocation can be satisfied by another window.
    // A normal media launch must still get its own playback queue.
    let forward =
        options.media.is_empty() && options.mcp_profile.is_none() && options.update_smoke.is_none();
    let (_preview_server, preview_calls) = match plugin_open::route(
        &controller::plugin_open_profile(),
        if forward {
            options.packages.as_slice()
        } else {
            &[]
        },
    ) {
        Ok(None) => return Ok(()),
        Ok(Some((server, calls))) => (Some(server), Some(calls)),
        Err(_) => (None, None), // No IPC available: still open the local preview.
    };
    let launch_error = Rc::new(RefCell::new(None));
    let result = launch_error.clone();

    #[cfg(windows)]
    let preference = remote_gpu::Preference::for_remote_session();
    #[cfg(windows)]
    let preparation =
        (!options.media.is_empty()).then(|| video::PreparedVideo::start(options.adapter));
    let stream = startup_stream(&options.media);
    let startup_files = (stream.is_none() && !options.media.is_empty()).then(|| {
        player_view::FileRequest::start(
            options
                .media
                .into_iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
        )
    });
    let platform = gpui_platform::current_platform(false);
    let app = gpui::Application::with_platform(platform.clone()).with_assets(theme::Assets);
    #[cfg(target_os = "macos")]
    let mut opened_files = {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        app.on_open_urls(move |urls| {
            let paths: Vec<_> = urls
                .iter()
                .filter_map(|value| url::Url::parse(value).ok()?.to_file_path().ok())
                .collect();
            if !paths.is_empty() {
                let _ = tx.send(paths);
            }
        });
        rx
    };
    app.run(move |cx: &mut App| {
        let (launch, saved) = controller::window_memory();
        let (window_bounds, restored) = window_memory::launch_bounds(launch, saved, cx);
        #[cfg(windows)]
        let maximize = matches!(window_bounds, gpui::WindowBounds::Maximized(_));
        let window = cx.open_window(
            WindowOptions {
                // A visible video must retain its presentation cadence after focus changes.
                inactive_frame_interval: None,
                window_bounds: Some(window_bounds),
                #[cfg(target_os = "linux")]
                window_decorations: Some(gpui::WindowDecorations::Client),
                #[cfg(target_os = "macos")]
                app_owns_titlebar_drag: true,
                window_min_size: Some(window_layout::minimum_size()),
                titlebar: Some(TitlebarOptions {
                    title: Some(WINDOW_TITLE.into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                #[cfg(target_os = "macos")]
                window.set_native_titlebar_visibility(false);
                // The first ShowWindow may follow the launcher's show command
                // instead of WS_MAXIMIZE; zoom maximizes on first show.
                #[cfg(windows)]
                if maximize {
                    window.zoom_window();
                }
                let main_id = gpui::Window::window_handle(window).window_id();
                cx.on_window_closed(move |cx, id| {
                    if id == main_id {
                        cx.quit()
                    }
                })
                .detach();
                let controller = Controller::new(Vec::new());
                cx.new(|cx| {
                    let mut player = PlayerView::new(
                        options.adapter,
                        controller,
                        platform,
                        options.update_smoke,
                        options.mcp_request,
                        window,
                        cx,
                    );
                    #[cfg(windows)]
                    {
                        player.video_preparation = preparation;
                    }
                    if restored {
                        player.keep_restored_window_size();
                    }
                    if let Some(address) = stream {
                        player.send("submitStream", serde_json::Value::String(address), cx);
                    } else if let Some(files) = startup_files {
                        player.open_files(files, false, cx);
                    }
                    if !options.packages.is_empty() {
                        player.preview_plugin_files(options.packages, cx);
                    }
                    player
                })
            },
        );

        cx.spawn(async move |cx| {
            let window = window.await;
            #[cfg(windows)]
            drop(preference);
            let handle = match window {
                Ok(handle) => handle,
                Err(error) => {
                    *result.borrow_mut() = Some(error);
                    cx.update(|app| app.quit());
                    return;
                }
            };
            cx.update(|app| {
                app.activate(true);
                if let Some(calls) = preview_calls {
                    plugin_open::listen(handle, calls, app);
                }
            });
            #[cfg(target_os = "macos")]
            while let Some(paths) = opened_files.recv().await {
                let (packages, media): (Vec<_>, Vec<_>) = paths
                    .into_iter()
                    .partition(|path| plugin_open::is_package(path));
                if handle
                    .update(cx, |view, _, cx| {
                        if !media.is_empty() {
                            // A mixed Finder drop must not replace a playing item.
                            let files = media
                                .into_iter()
                                .map(|path| path.to_string_lossy().into_owned())
                                .collect();
                            view.open_files(
                                player_view::FileRequest::start(files),
                                !packages.is_empty(),
                                cx,
                            );
                        }
                        if !packages.is_empty() {
                            view.preview_plugin_files(packages, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    });

    match launch_error.borrow_mut().take() {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

#[cfg(windows)]
fn hwnd(window: &Window) -> Result<isize> {
    let handle = HasWindowHandle::window_handle(window)
        .map_err(|error| anyhow::anyhow!("OpenPlayer window handle is unavailable: {error}"))?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Ok(handle.hwnd.get()),
        _ => bail!("OpenPlayer requires a Win32 window handle"),
    }
}

#[test]
fn startup_routes_only_a_single_supported_stream() {
    let url = "https://example.org/media.mp4?part=1&lang=zh";
    assert_eq!(startup_stream(&[url.into()]).as_deref(), Some(url));
    assert_eq!(
        startup_stream(&["HTTP://127.0.0.1/live".into()]).as_deref(),
        Some("http://127.0.0.1/live")
    );
    assert!(startup_stream(&[]).is_none());
    assert!(startup_stream(&[url.into(), "clip.mp4".into()]).is_none());
    for local in [
        r"C:\media\clip.mp4",
        "movie.mkv",
        "file:///media.mp4",
        "https://",
    ] {
        assert!(startup_stream(&[local.into()]).is_none());
    }
}
