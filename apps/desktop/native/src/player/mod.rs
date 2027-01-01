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
#[cfg(windows)]
mod explorer_open;
mod frame_read;
mod interaction;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod isolation;
mod locale;
mod media_info;
mod media_selection;
mod menu;
mod motion;
mod panels;
#[cfg(windows)]
mod picture;
mod player_view;
mod plugin_open;
mod queue_sort;
#[cfg(windows)]
mod remote_gpu;
mod search;
mod settings;
#[cfg(any(windows, target_os = "linux"))]
mod shell_thumbnail;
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
#[cfg(windows)]
mod video_devices;
mod widgets;
#[cfg(windows)]
mod window_corners;
mod window_layout;

use self::{controller::Controller, player_view::PlayerView, video::VideoRenderer};

const WINDOW_TITLE: &str = "OpenPlayer";

#[derive(Default)]
struct Options {
    // Only a direct launch with no arguments may resume the previous queue.
    plain_launch: bool,
    media: Vec<PathBuf>,
    #[cfg(windows)]
    explorer: Option<explorer_open::Action>,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    resume: Option<controller::ResumePlayback>,
    packages: Vec<PathBuf>,
    market: Option<String>,
    adapter: Option<u32>,
    mcp_profile: Option<PathBuf>,
    mcp_request: Option<String>,
    update_smoke: Option<updates::UpdateSmoke>,
}

impl Options {
    fn parse() -> Result<Option<Self>> {
        #[cfg(windows)]
        if let Some(action) = std::env::args_os()
            .nth(1)
            .as_deref()
            .and_then(explorer_open::Action::parse)
        {
            let media = explorer_open::read_selection(
                std::env::args_os().skip(2),
                std::io::stdin().lock(),
            )?;
            return Ok(Some(Self {
                media,
                explorer: Some(action),
                ..Self::default()
            }));
        }
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if std::env::args_os().nth(1).as_deref()
            == Some(std::ffi::OsStr::new("--resume-local-session"))
        {
            let mut args = std::env::args_os().skip(2);
            let adapter = match args.next() {
                None => None,
                Some(flag) if flag == "--adapter" => Some(
                    args.next()
                        .context("Missing GPU index")?
                        .to_string_lossy()
                        .parse()?,
                ),
                _ => bail!("Invalid session arguments"),
            };
            anyhow::ensure!(args.next().is_none(), "Invalid session arguments");
            // A cancelled transfer simply closes the pipe. The permission
            // setting is always read from the profile, never from this data.
            return Ok(
                controller::ResumePlayback::read(std::io::stdin().lock()).map(|resume| Self {
                    resume,
                    adapter,
                    ..Default::default()
                }),
            );
        }
        Self::parse_args(std::env::args_os().skip(1))
    }

    fn parse_args(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<Option<Self>> {
        let Some(first) = args.next() else {
            return Ok(Some(Self {
                plain_launch: true,
                ..Self::default()
            }));
        };
        if first == "--automation-wake" {
            anyhow::ensure!(args.next().is_none(), "Unexpected wake arguments");
            return Ok(Some(Self::default()));
        }
        let mut args = std::iter::once(first).chain(args);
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
                Some("--market-url") => {
                    let url = args.next().context("missing market URL")?;
                    anyhow::ensure!(
                        url.to_str()
                            .is_some_and(|v| v.starts_with("openplayer://market/plugin/"))
                            && args.next().is_none(),
                        "invalid market arguments"
                    );
                    return Self::parse_args(std::iter::once(url));
                }
                Some("--market") => options.market = Some(String::new()),
                Some(url) if url.starts_with("openplayer://") => {
                    let id = url
                        .strip_prefix("openplayer://market/plugin/")
                        .context("invalid market URL")?;
                    anyhow::ensure!(
                        (1..=128).contains(&id.len())
                            && id
                                .bytes()
                                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)),
                        "invalid market plugin"
                    );
                    options.market = Some(id.into());
                }
                Some(flag) if flag.starts_with('-') => bail!("unknown option {flag}"),
                _ if plugin_open::is_package(arg.as_ref()) => options.packages.push(arg.into()),
                _ => options.media.push(arg.into()),
            }
        }
        anyhow::ensure!(
            options.market.is_none()
                || (options.media.is_empty()
                    && options.packages.is_empty()
                    && options.mcp_profile.is_none()
                    && options.update_smoke.is_none()),
            "market links cannot be combined with another action"
        );
        if let Some(smoke) = &mut options.update_smoke {
            smoke.wait_for_playback = !options.media.is_empty();
        }
        Ok(Some(options))
    }
}

pub fn run() {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new(openplayer_isolation::WORKER_ARG))
    {
        if isolation::serve().is_err() {
            std::process::exit(1);
        }
        return;
    }
    #[cfg(target_os = "linux")]
    if let Some(action) = shell_thumbnail::linux_command(std::env::args_os().skip(1)) {
        if let Err(error) = action {
            eprintln!("Thumbnail: {error:#}");
            std::process::exit(1);
        }
        return;
    }
    #[cfg(windows)]
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new("--openplayer-prime-thumbnails"))
    {
        use openplayer_isolation::{AccessMode, Role, Worker, configure_access};
        if configure_access(AccessMode::Sandbox)
            .and_then(|_| Worker::start(Role::Preview, false))
            .is_err()
        {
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
    // Only packages and Explorer's explicit Append can target another
    // window. Opening a group creates one independent playback queue.
    let forward =
        options.media.is_empty() && options.mcp_profile.is_none() && options.update_smoke.is_none();
    let profile = controller::plugin_open_profile();
    let route = || plugin_open::route(&profile, if forward { &options.packages } else { &[] });
    #[cfg(windows)]
    let route = || {
        if options.explorer == Some(explorer_open::Action::Append) {
            plugin_open::route_append(&profile, &options.media)
        } else {
            route()
        }
    };
    let (_preview_server, preview_calls) = match route() {
        Ok(None) => return Ok(()),
        Ok(Some((server, calls))) => (Some(server), Some(calls)),
        Err(_) => (None, None), // No IPC available: still open the local preview.
    };
    let launch_error = Rc::new(RefCell::new(None));
    let result = launch_error.clone();

    // Read the same profile once, before early video preparation can spawn the
    // first worker. A running player never changes its worker policy in place.
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    let (controller, resuming) = {
        #[cfg(windows)]
        openplayer_renderer::Cadence::mark_startup("controller_begin");
        let mut controller = Controller::new(Vec::new());
        controller.configure_media_access()?;
        #[cfg(windows)]
        openplayer_renderer::Cadence::mark_startup("policy_ready");
        if let Some(session) = options.resume {
            controller.resume_after_restart(session)?;
        } else if options.plain_launch
            && let Err(error) = controller.restore_last_queue()
        {
            eprintln!("OpenPlayer queue restore: {error}");
        }
        let resuming = controller.awaiting_playback_core();
        (controller, resuming)
    };
    #[cfg(windows)]
    let preference = remote_gpu::Preference::for_remote_session();
    let stream = startup_stream(&options.media);
    #[cfg(windows)]
    let video_adapter = options.adapter.or_else(|| controller.preferred_adapter());
    #[cfg(not(windows))]
    let video_adapter = options.adapter;
    #[cfg(windows)]
    let preparation = (resuming || !options.media.is_empty()).then(|| {
        let file = if resuming || stream.is_some() {
            None
        } else {
            controller.startup_file(&options.media)
        };
        video::PreparedVideo::start_with_file(
            video_adapter,
            stream.is_none(),
            file,
            controller.preferred_renderer(),
        )
    });
    #[cfg(unix)]
    let preparation = (resuming || !options.media.is_empty())
        .then(|| video::PreparedVideo::start(options.adapter, stream.is_none()));
    let startup_files = (stream.is_none() && !options.media.is_empty()).then(|| {
        let paths = options
            .media
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        #[cfg(windows)]
        if options.explorer.is_some() {
            return player_view::FileRequest::from_selection(paths);
        }
        player_view::FileRequest::start(paths)
    });
    let platform = gpui_platform::current_platform(false);
    #[cfg(windows)]
    openplayer_renderer::Cadence::mark_startup("platform");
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
        #[cfg(windows)]
        openplayer_renderer::Cadence::mark_startup("gui_run");
        // A dropdown fits the viewport. Keep it on its existing swap chain.
        gpui_base::set_popups_beyond_window(false, cx);
        #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
        let controller = Controller::new(Vec::new());
        let launch = window_layout::placement::launch(
            &controller.snapshot().layout,
            stream.is_some() || startup_files.is_some() || controller.awaiting_playback_core(),
            cx,
        );
        #[cfg(windows)]
        let defer_show = startup_files.is_some() || resuming;
        let window = cx.open_window(
            WindowOptions {
                #[cfg(windows)]
                show: !defer_show,
                // A visible video must retain its presentation cadence after focus changes.
                inactive_frame_interval: None,
                window_bounds: Some(launch.bounds),
                display_id: launch.display_id,
                #[cfg(target_os = "linux")]
                window_decorations: Some(gpui::WindowDecorations::Client),
                // Match the desktop entry exported by the active installation.
                #[cfg(target_os = "linux")]
                app_id: Some("dev.openplayer.app".into()),
                #[cfg(target_os = "linux")]
                window_background: gpui::WindowBackgroundAppearance::Transparent,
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
                #[cfg(target_os = "linux")]
                window_layout::placement::settle(&launch, window);
                #[cfg(windows)]
                window_corners::attach_player(window);
                #[cfg(windows)]
                openplayer_renderer::Cadence::mark_startup("window_ready");
                let main_id = gpui::Window::window_handle(window).window_id();
                cx.on_window_closed(move |cx, id| {
                    if id == main_id {
                        cx.quit()
                    }
                })
                .detach();
                cx.new(|cx| {
                    let mut player = PlayerView::new(
                        video_adapter,
                        controller,
                        platform,
                        options.update_smoke,
                        options.mcp_request,
                        window,
                        cx,
                    );
                    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
                    {
                        player.video_preparation = preparation;
                        #[cfg(windows)]
                        openplayer_renderer::Cadence::mark_startup("player_ready");
                        #[cfg(windows)]
                        if resuming {
                            player.begin_file_launch(window, cx);
                        }
                    }
                    #[cfg(unix)]
                    if resuming {
                        player.sync_playback_core(window, cx);
                    }
                    if let Some(address) = stream {
                        player.send("submitStream", serde_json::Value::String(address), cx);
                    } else if let Some(files) = startup_files {
                        player.open_files(files, false, cx);
                        #[cfg(windows)]
                        player.begin_file_launch(window, cx);
                    }
                    if let Some(id) = options.market {
                        let owner = cx.weak_entity();
                        cx.defer(move |cx| {
                            let _ = owner.update(cx, |v, cx| v.open_market_link(id, cx));
                        });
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

    #[cfg(windows)]
    video::finish_render_benchmark();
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
fn only_a_direct_launch_can_restore_the_previous_queue() {
    let parse = |args: &[&str]| Options::parse_args(args.iter().map(std::ffi::OsString::from));
    assert!(parse(&[]).unwrap().unwrap().plain_launch);
    let wake = parse(&["--automation-wake"]).unwrap().unwrap();
    assert!(!wake.plain_launch && wake.media.is_empty());
    for arg in ["clip.mp4", "--market", "example.opplugin"] {
        assert!(!parse(&[arg]).unwrap().unwrap().plain_launch);
        assert!(parse(&["--automation-wake", arg]).is_err());
        assert!(parse(&[arg, "--automation-wake"]).is_err());
    }
}

#[test]
fn market_protocol_is_for_navigation_only() {
    let parse = |args: &[&str]| Options::parse_args(args.iter().map(std::ffi::OsString::from));
    let url = "openplayer://market/plugin/dev.example.blue";
    assert_eq!(
        parse(&["--market-url", url])
            .unwrap()
            .unwrap()
            .market
            .as_deref(),
        Some("dev.example.blue")
    );
    for bad in [
        "openplayer://install/plugin/id",
        "openplayer://market/plugin/a?install=1",
        "openplayer://market/plugin/../file",
        "--help",
        "foo.opplugin",
    ] {
        assert!(parse(&["--market-url", bad]).is_err());
    }
    assert!(parse(&["--market-url", url, "a.opplugin"]).is_err());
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
