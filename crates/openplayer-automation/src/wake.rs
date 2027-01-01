//! User-level launch requests. A fixed argument distinguishes a scheduled
//! wake from opening the player. No plan, media or user text is passed.
use crate::{Data, Result};
use std::{
    env,
    path::Path,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
use time::OffsetDateTime;

const WAKE_ARG: &str = "--automation-wake";

pub(crate) fn id() -> String {
    format!(
        "OpenPlayer-{:032x}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}
pub(crate) fn valid_id(id: &str) -> bool {
    id.strip_prefix("OpenPlayer-")
        .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn execute(cmd: &mut Command) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    if !cmd.output().map_err(|e| e.to_string())?.status.success() {
        return Err("System scheduler rejected the launch request".into());
    }
    Ok(())
}

pub(crate) fn reconcile(old: &Data, new: &Data) -> Result<()> {
    reconcile_with(old, new, register, remove)
}

fn reconcile_with(
    old: &Data,
    new: &Data,
    mut add_job: impl FnMut(&str, OffsetDateTime, &Path) -> Result<()>,
    mut remove_job: impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    fn jobs(data: &Data) -> impl Iterator<Item = (&String, u64)> {
        data.plans
            .values()
            .filter_map(|t| Some((t.registration.as_ref()?, t.due?)))
    }
    // A mutation may add or remove one registration. Editing in place is
    // intentionally excluded so another application's job cannot be replaced.
    for (name, ms) in jobs(new).filter(|job| !jobs(old).any(|other| other == *job)) {
        let due =
            OffsetDateTime::from_unix_timestamp((ms / 1000) as i64).map_err(|e| e.to_string())?;
        add_job(name, due, &env::current_exe().map_err(|e| e.to_string())?)?;
    }
    for (name, _) in jobs(old).filter(|job| !jobs(new).any(|other| other == *job)) {
        remove_job(name)?;
    }
    Ok(())
}

#[cfg(any(windows, target_os = "macos", test))]
fn xml(path: &Path) -> Result<String> {
    let path = path.to_str().ok_or("Expected UTF-8 executable path")?;
    Ok(path
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;"))
}

#[cfg(any(windows, test))]
fn task_xml(due: OffsetDateTime, exe: &Path) -> Result<String> {
    let timestamp = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        due.year(),
        u8::from(due.month()),
        due.day(),
        due.hour(),
        due.minute(),
        due.second()
    );
    let program = xml(exe)?;
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers><TimeTrigger><StartBoundary>{timestamp}</StartBoundary></TimeTrigger></Triggers>
  <Principals><Principal id="User"><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><StartWhenAvailable>true</StartWhenAvailable><ExecutionTimeLimit>PT0S</ExecutionTimeLimit></Settings>
  <Actions Context="User"><Exec><Command>{program}</Command><Arguments>{WAKE_ARG}</Arguments></Exec></Actions>
</Task>"#
    ))
}

#[cfg(windows)]
fn scheduler() -> Command {
    let root = env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    Command::new(Path::new(&root).join(r"System32\schtasks.exe"))
}

#[cfg(windows)]
fn register(name: &str, due: OffsetDateTime, exe: &Path) -> Result<()> {
    use std::io::Write;
    let mut temp = tempfile::Builder::new()
        .suffix(".xml")
        .tempfile()
        .map_err(|e| e.to_string())?;
    temp.write_all(task_xml(due, exe)?.as_bytes())
        .map_err(|e| e.to_string())?;
    let path = temp.into_temp_path();
    execute(
        scheduler()
            .args(["/Create", "/TN", name, "/XML"])
            .arg(&path),
    )
}

#[cfg(windows)]
fn remove(name: &str) -> Result<()> {
    execute(scheduler().args(["/Delete", "/TN", name, "/F"]))
}

#[cfg(target_os = "linux")]
fn register(name: &str, due: OffsetDateTime, exe: &Path) -> Result<()> {
    let calendar = format!(
        "--on-calendar={:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
        due.year(),
        u8::from(due.month()),
        due.day(),
        due.hour(),
        due.minute(),
        due.second()
    );
    execute(
        Command::new("systemd-run")
            .args([
                "--user",
                "--unit",
                name,
                &calendar,
                "--timer-property=AccuracySec=1s",
                "--collect",
                "--",
            ])
            .arg(exe)
            .arg(WAKE_ARG),
    )
}

#[cfg(target_os = "linux")]
fn remove(name: &str) -> Result<()> {
    let unit = format!("{name}.timer");
    let state = Command::new("systemctl")
        .args(["--user", "show", "-p", "LoadState", "--value", &unit])
        .output()
        .map_err(|e| e.to_string())?;
    if state.stdout.starts_with(b"not-found") {
        return Ok(());
    }
    execute(Command::new("systemctl").args(["--user", "stop", &unit]))
}

#[cfg(target_os = "macos")]
fn launch_agent(name: &str) -> Result<(String, std::path::PathBuf)> {
    let id = Command::new("/usr/bin/id")
        .arg("-u")
        .output()
        .map_err(|e| e.to_string())?;
    let uid = String::from_utf8_lossy(&id.stdout)
        .trim()
        .parse::<u32>()
        .map_err(|e| e.to_string())?;
    let dir = env::home_dir()
        .ok_or("Missing home")?
        .join("Library/LaunchAgents");
    Ok((format!("gui/{uid}"), dir.join(format!("{name}.plist"))))
}

#[cfg(target_os = "macos")]
fn register(name: &str, due: OffsetDateTime, exe: &Path) -> Result<()> {
    use std::{fs, io::Write};
    let (domain, path) = launch_agent(name)?;
    let bundle = exe
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .ok_or("Expected .app bundle")?;
    let date = Command::new("/bin/date")
        .args(["-r", &due.unix_timestamp().to_string(), "+%m %d %H %M"])
        .output()
        .map_err(|e| e.to_string())?;
    let fields = String::from_utf8_lossy(&date.stdout)
        .split_whitespace()
        .map(|v| v.parse::<u8>())
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let [month, day, hour, minute] = fields.as_slice() else {
        return Err("Invalid launch date".into());
    };
    let app = xml(bundle)?;
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>Label</key><string>{name}</string>
<key>ProgramArguments</key><array><string>/usr/bin/open</string><string>{app}</string><string>--args</string><string>{WAKE_ARG}</string></array>
<key>StartCalendarInterval</key><dict><key>Month</key><integer>{month}</integer>
<key>Day</key><integer>{day}</integer><key>Hour</key><integer>{hour}</integer>
<key>Minute</key><integer>{minute}</integer></dict></dict></plist>"#
    );
    fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let mut file = fs::File::create_new(&path).map_err(|e| e.to_string())?;
    let result = file
        .write_all(plist.as_bytes())
        .map_err(|e| e.to_string())
        .and_then(|_| {
            execute(
                Command::new("/bin/launchctl")
                    .args(["bootstrap", &domain])
                    .arg(&path),
            )
        });
    if result.is_err() {
        let _ = fs::remove_file(&path);
    }
    result
}

#[cfg(target_os = "macos")]
fn remove(name: &str) -> Result<()> {
    let (domain, path) = launch_agent(name)?;
    execute(
        Command::new("/bin/launchctl")
            .args(["bootout", &domain])
            .arg(&path),
    )?;
    std::fs::remove_file(path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_opted_in_jobs_are_registered_and_removed() {
        let empty = Data::default();
        let mut active = empty.clone();
        let name = id();
        let plan = crate::Plan {
            name: "example".into(),
            wake: true,
            confirmed: true,
            steps: vec![],
            schedule: crate::Schedule::Once { at_ms: 5000 },
        };
        let mut task = crate::Task::new(plan, 0);
        task.registration = Some(name.clone());
        active.plans.insert("example".into(), task);
        let mut ops = vec![];
        reconcile_with(
            &empty,
            &active,
            |job, date, exe| {
                assert_eq!(date.unix_timestamp(), 5);
                assert_eq!(job, name);
                assert!(exe.is_absolute());
                ops.push("add");
                Ok(())
            },
            |_| panic!(),
        )
        .unwrap();
        reconcile_with(&active, &active, |_, _, _| panic!(), |_| panic!()).unwrap();
        reconcile_with(
            &active,
            &empty,
            |_, _, _| panic!(),
            |job| {
                assert_eq!(job, name);
                ops.push("remove");
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(ops, ["add", "remove"]);
    }

    #[test]
    fn windows_launch_is_interactive_and_has_no_user_arguments() {
        assert!(valid_id(&id()));
        assert!(!valid_id("OpenPlayer-../x"));
        let xml = task_xml(OffsetDateTime::UNIX_EPOCH, Path::new("App & Player.exe")).unwrap();
        assert!(xml.contains("1970-01-01T00:00:00Z"));
        assert!(xml.contains("InteractiveToken"));
        assert!(xml.contains(
            "<Command>App &amp; Player.exe</Command><Arguments>--automation-wake</Arguments>"
        ));
        assert_eq!(xml.matches("<Arguments>").count(), 1);
    }
}
