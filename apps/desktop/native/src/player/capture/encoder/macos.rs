use super::export::Input;
use anyhow::{Result, ensure};
use openplayer_isolation::{AccessMode, access_mode};
use std::{path::Path, process::Command};

// External FFmpeg cannot use the private oplocal protocol. Pass canonical
// literals as parameters, never interpolate user paths into the profile.
pub(super) fn command(
    binary: &Path,
    input: Input<'_>,
    output: Option<&Path>,
    subtitle: Option<&Path>,
) -> Result<Command> {
    let Input::Local(input) = input else {
        return Ok(Command::new(binary));
    };
    if access_mode() == AccessMode::FullAccess {
        return Ok(Command::new(binary));
    }
    let binary = binary.canonicalize()?;
    let mut cmd = Command::new("/usr/bin/sandbox-exec");
    cmd.env_clear().env("PATH", "/usr/bin:/bin");
    let mut profile = String::from(
        r#"(version 1)
(deny default)
(import "dyld-support.sb")
(allow file-read-metadata sysctl-read mach-lookup iokit-open ipc-posix-shm*)
(allow signal (target self))
(allow process-exec (literal (param "TOOL")))
(allow file-read* file-map-executable (literal (param "TOOL")) (subpath "/System/Library")
 (subpath "/usr/lib") (subpath "/opt/homebrew/Cellar") (subpath "/usr/local/Cellar"))
(allow file-read* (subpath "/usr/share") (subpath "/Library/Fonts")
 (literal "/dev/null") (literal "/dev/random") (literal "/dev/urandom")
 (literal (param "INPUT")))
"#,
    );
    for (name, path) in [
        ("TOOL", Some(binary.as_path())),
        ("INPUT", Some(input)),
        ("OUTPUT", output),
        ("SUBTITLE", subtitle),
    ] {
        if let Some(path) = path {
            let path = path.canonicalize()?;
            ensure!(path.is_file(), "Expected a regular file for {name}");
            let mut arg = std::ffi::OsString::from(format!("{name}="));
            arg.push(path);
            cmd.arg("-D").arg(arg);
        }
    }
    if output.is_some() {
        profile.push_str(r#"(allow file-read-data file-write-data (literal (param "OUTPUT")))"#);
    }
    if subtitle.is_some() {
        profile.push_str(r#"(allow file-read-data (literal (param "SUBTITLE")))"#);
    }
    cmd.arg("-p").arg(profile).arg(binary);
    Ok(cmd)
}

#[test]
fn local_tool_reads_only_granted_media_and_writes_reserved_output() -> Result<()> {
    use std::{fs, io::Write, process::Stdio};

    let dir = tempfile::tempdir()?;
    let input = dir.path().join("source \"1\".mkv");
    let sub = dir.path().join("cues.ass");
    let output = dir.path().join("output");
    let peer = dir.path().join("other");
    for path in [&input, &sub, &output, &peer] {
        fs::write(path, b"fixture")?;
    }
    let tool = |binary: &str| {
        command(
            Path::new(binary),
            Input::Local(&input),
            Some(&output),
            Some(&sub),
        )
    };
    let read = tool("/bin/cat")?.args([&input, &sub]).output()?;
    assert!(
        read.status.success(),
        "{}",
        String::from_utf8_lossy(&read.stderr)
    );
    assert_eq!(read.stdout, b"fixturefixture");
    assert!(!tool("/bin/cat")?.arg(&peer).output()?.status.success());
    for path in [&output, &input, &sub, &peer, &dir.path().join("new")] {
        let mut child = tool("/usr/bin/tee")?
            .arg(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        child.stdin.take().unwrap().write_all(b"encoded")?;
        assert_eq!(child.wait()?.success(), path == &output);
    }
    assert_eq!(fs::read(output)?, b"encoded");
    for path in [input, sub, peer] {
        assert_eq!(fs::read(path)?, b"fixture");
    }
    Ok(())
}
