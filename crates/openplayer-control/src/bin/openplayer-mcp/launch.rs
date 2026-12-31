use openplayer_control::{Reply, Request, Session, catalog, launch_enabled};
use serde_json::{Value, json};
use std::{
    env,
    fs::{File, OpenOptions, TryLockError},
    io,
    path::Path,
    process::Stdio,
    time::Duration,
};
use tokio::process::{Child, Command};
use tokio::time::{sleep, timeout};
#[cfg(windows)]
#[path = "desktop_shell.rs"]
mod desktop_shell;

pub const NAME: &str = "player_launch";
const DISABLED: &str =
    "AI access is disabled or the profile is unavailable. Check Settings → AI access.";
const PRIVATE: &str =
    "OpenPlayer is running but control is unavailable. Check private playback and AI access.";
const RETRY: Duration = Duration::from_millis(100);

pub const INSTANCES: &str = "player_instances";
const MULTIPLE: &str =
    "Multiple OpenPlayer instances. Call player_instances and specify instanceId.";
const MISSING: &str =
    "Unknown or closed instanceId. Call player_instances before choosing another target.";

fn sessions(profile: &Path) -> Result<Vec<Session>, String> {
    if !launch_enabled(profile) {
        return Err(DISABLED.into());
    }
    Session::list(profile).map_err(|_| "Cannot verify OpenPlayer sessions".into())
}

pub async fn tools(profile: &Path) -> Value {
    let Ok(active) = sessions(profile) else {
        return json!([]);
    };
    // Harnesses can cache discovery for the whole conversation. Advertise
    // the same core schemas before launch, without starting a desktop.
    let mut tools = catalog::core_tools(true, true);
    if !active.is_empty() {
        // A bridge can outlive several desktop upgrades. Prefer the live
        // player's schemas only for these reserved, first-party queue tools.
        tools.retain(|t| {
            !matches!(
                t["name"].as_str(),
                Some("queue_open" | "queue_list" | "queue_upcoming" | "queue_edit")
            )
        });
        let mut visible = false;
        for session in active {
            if let Ok(Ok(Value::Array(list))) = session.exchange(Request::List).await
                && !list.is_empty()
            {
                visible = true;
                for item in list {
                    if !tools.iter().any(|t| t["name"] == item["name"])
                        && item["inputSchema"]["properties"]
                            .get("instanceId")
                            .is_none()
                    {
                        tools.push(item);
                    }
                }
            }
        }
        if !visible {
            return json!([]);
        }
    }
    for tool in &mut tools {
        let schema = &mut tool["inputSchema"];
        if schema.get("properties").is_none() {
            schema["properties"] = json!({});
        }
        if let Some(props) = schema["properties"].as_object_mut() {
            props.insert("instanceId".into(), json!({"type":"string","description":"From player_launch or player_instances. Required with multiple open players."}));
        }
    }
    tools.push(json!({"name":INSTANCES,"description":"List controllable instances, IDs and playback summaries without launching a player.",
        "inputSchema":{"type":"object","properties":{},"additionalProperties":false}}));
    tools.push(json!({"name":NAME,"description":"Start OpenPlayer or reuse the only instance. Set newInstance=true for another independent player. Use the returned instanceId on subsequent calls.",
        "inputSchema":{"type":"object","properties":{"newInstance":{"type":"boolean","default":false},"window":{"type":"object","properties":catalog::window_properties(),"additionalProperties":false}},"additionalProperties":false}}));
    Value::Array(tools)
}

pub async fn route(profile: &Path, name: &str, mut arguments: Value) -> Reply {
    let active = sessions(profile)?;
    let args = arguments.as_object_mut().ok_or("Expected an object")?;
    if name == INSTANCES {
        if !args.is_empty() {
            return Err("player_instances accepts no arguments".into());
        }
        let mut items = Vec::new();
        for session in active {
            let request = Request::Call {
                name: "player_state".into(),
                arguments: json!({}),
            };
            if let Ok(Ok(state)) = session.exchange(request).await {
                items.push(json!({"instanceId":session.id,"playing":state["playing"],"loaded":state["loaded"],"loading":state["loading"],
                    "position":state["position"],"duration":state["duration"],"mediaGeneration":state["mediaGeneration"],
                    "recording":state["recording"],"queueSize":state["queueSize"],"title":state["title"]}));
            }
        }
        return Ok(json!({"instances":items}));
    }
    let target = match args.remove("instanceId") {
        Some(Value::String(id)) => active.iter().find(|s| s.id == id).ok_or(MISSING)?,
        Some(_) => return Err("Invalid instanceId".into()),
        None => match active.as_slice() {
            [] => return Err(super::UNAVAILABLE.into()),
            [session] => session,
            _ => return Err(MULTIPLE.into()),
        },
    };
    let request = Request::Call {
        name: name.into(),
        arguments,
    };
    let mut result = target
        .exchange(request)
        .await
        .map_err(|_| super::UNAVAILABLE)??;
    if name == "player_state" {
        result["instanceId"] = json!(target.id);
    }
    if name == "player_close" {
        // The desktop only begins shutdown after receiving our reply ACK.
        // Wait for this exact lease to disappear before allowing a relaunch.
        for _ in 0..100 {
            if Session::list(profile).is_ok_and(|s| s.iter().all(|v| v.id != target.id)) {
                return Ok(json!({"closed":true,"instanceId":target.id}));
            }
            sleep(RETRY).await;
        }
        return Err("Close was requested but not confirmed. Check player_instances.".into());
    }
    Ok(result)
}

pub async fn call(profile: &Path, arguments: &Value) -> Reply {
    let args = arguments.as_object().ok_or("Expected an object")?;
    if args
        .keys()
        .any(|k| !matches!(k.as_str(), "newInstance" | "window"))
    {
        return Err("Expected newInstance or window".into());
    }
    if let Some(window) = args.get("window") {
        let props = catalog::window_properties();
        if !window.as_object().is_some_and(|o| {
            o.iter().all(|(k, v)| match k.as_str() {
                "displayId" => v.is_string(),
                "state" => props[k]["enum"].as_array().unwrap().contains(v),
                "width" | "height" => v.as_f64().is_some_and(|v| v > 0.),
                "x" | "y" => v.is_number(),
                _ => false,
            })
        }) {
            return Err("Invalid window layout".into());
        }
    }
    let new_instance = match args.get("newInstance") {
        None => false,
        Some(Value::Bool(flag)) => *flag,
        _ => return Err("newInstance must be a boolean".into()),
    };
    if !launch_enabled(profile) {
        return Err(DISABLED.into());
    }
    let mut result=timeout(Duration::from_secs(20), start(profile,new_instance))
        .await
        .map_err(|_| "OpenPlayer did not become ready within 20 seconds. Check the desktop before retrying.")??;
    if let Some(mut placement) = args.get("window").cloned() {
        placement["instanceId"] = result["instanceId"].clone();
        match route(profile, "window_set", placement).await {
            Ok(window) => result["window"] = window,
            Err(e) => result["windowError"] = json!(e),
        }
    }
    Ok(result)
}

async fn launch_lock(profile: &Path) -> io::Result<File> {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(profile.join("ai-launch.lock"))?;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(TryLockError::WouldBlock) => sleep(RETRY).await,
            Err(TryLockError::Error(e)) => return Err(e),
        }
    }
}

async fn ready(session: &Session, started: bool) -> Reply {
    match session.exchange(Request::List).await {
        Ok(Ok(Value::Array(list))) if !list.is_empty() => {
            Ok(json!({"ready":true,"started":started,"instanceId":session.id}))
        }
        Ok(Ok(_)) => Err(PRIVATE.into()),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(
            "Cannot verify the current OpenPlayer session. Check the desktop before retrying."
                .into(),
        ),
    }
}

fn desktop_present(profile: &Path) -> Result<bool, String> {
    let file = match File::open(profile.join("ai-desktop.lock")) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err("Cannot verify desktop presence".into()),
    };
    match file.try_lock() {
        Ok(()) => Ok(false),
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(_)) => Err("Cannot verify desktop presence".into()),
    }
}

async fn start(profile: &Path, new_instance: bool) -> Reply {
    let _guard = launch_lock(profile)
        .await
        .map_err(|_| "Could not lock the OpenPlayer profile")?;
    let mut active = sessions(profile)?;
    if !new_instance {
        // A manual launch can be ahead of registration. Likewise the previous
        // instance can still be saving preferences after its IPC lease closed.
        while active.is_empty() && desktop_present(profile)? {
            sleep(RETRY).await;
            active = sessions(profile)?;
        }
        match active.as_slice() {
            [session] => return ready(session, false).await,
            [] => {}
            _ => return Err(MULTIPLE.into()),
        }
    } else if !active.is_empty() {
        let mut visible = false;
        for session in &active {
            if ready(session, false).await.is_ok() {
                visible = true;
                break;
            }
        }
        if !visible {
            return Err(PRIVATE.into());
        }
    }
    let mut launch = spawn_player(profile).await?;
    loop {
        let active = sessions(profile)?;
        let matched = match &mut launch {
            Launch::Child(child) => {
                if child
                    .try_wait()
                    .map_err(|_| "Cannot check OpenPlayer startup")?
                    .is_some()
                {
                    return Err("OpenPlayer exited before control was ready. Check the profile and installation.".into());
                }
                active.iter().find(|s| Some(s.pid()) == child.id())
            }
            #[cfg(windows)]
            Launch::Shell(request) => active.iter().find(|s| s.launched_by(request)),
        };
        if let Some(session) = matched {
            return ready(session, true).await;
        }
        sleep(RETRY).await;
    }
}

// On Windows, redirecting the child's standard streams does not exclude
// other inheritable handles. An extra copy of the MCP pipe prevents EOF.
#[cfg(windows)]
fn isolate_stdio() -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{
        HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation,
    };
    for handle in [
        io::stdin().as_raw_handle(),
        io::stdout().as_raw_handle(),
        io::stderr().as_raw_handle(),
    ] {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            continue;
        }
        // SAFETY: only clear inheritance on a borrowed standard handle. The
        // owning stream remains open and usable by this bridge.
        if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

enum Launch {
    Child(Box<Child>),
    #[cfg(windows)]
    Shell(String),
}

async fn spawn_player(profile: &Path) -> Result<Launch, String> {
    #[cfg(windows)]
    if env::var_os("OPENPLAYER_WINDOWS_SMOKE_PROFILE").is_none() {
        let path = profile.to_owned();
        let result = tokio::task::spawn_blocking(move || desktop_shell::launch(&path))
            .await
            .map_err(|_| "Cannot contact the Windows desktop")??;
        if let Some(request) = result {
            return Ok(Launch::Shell(request));
        }
    }
    spawn_child(profile)
        .map(Box::new)
        .map(Launch::Child)
        .map_err(|_| "Cannot launch the bundled OpenPlayer desktop. Check the installation.".into())
}

fn spawn_child(profile: &Path) -> io::Result<Child> {
    let desktop = env::current_exe()?
        .with_file_name(format!("openplayer-desktop{}", env::consts::EXE_SUFFIX));
    let mut command = Command::new(&desktop);
    // A harness started outside a test launcher only inherits --profile.
    // Restore its isolated profile name. The desktop checks the entire path.
    if env::var_os("OPENPLAYER_WINDOWS_SMOKE_PROFILE").is_none()
        && let Some(name) = profile
            .parent()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
    {
        if let Some(suffix) = name.strip_prefix("dev.openplayer.gpui-smoke-") {
            command.env("OPENPLAYER_WINDOWS_SMOKE_PROFILE", suffix);
        } else if name == "dev.openplayer.gpui-smoke" {
            command.env("OPENPLAYER_WINDOWS_SMOKE_PROFILE", "1");
        }
    }
    command
        .arg("--mcp-launch")
        .arg(profile)
        .current_dir(desktop.parent().unwrap())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        isolate_stdio()?;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW for console builds
    }
    #[cfg(unix)]
    command.process_group(0);
    // Dropping the request or the stdio connection must leave the GUI running.
    command.kill_on_drop(false).spawn()
}
