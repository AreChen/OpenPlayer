//! An Explorer invocation is one queue, even with mixed extensions. The COM
//! command passes only JSON paths on stdin. No media text is parsed as flags.
use anyhow::{Result, ensure};
use openplayer_control::Session;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Component, Path, PathBuf, Prefix};

pub(super) const MAX_FILES: usize = 16384;
const MAX_BYTES: usize = openplayer_control::MAX_REQUEST - 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Open,
    Append,
}

impl Action {
    pub(super) fn parse(flag: &OsStr) -> Option<Self> {
        match flag.to_str()? {
            "--explorer-open" => Some(Self::Open),
            "--explorer-append" => Some(Self::Append),
            _ => None,
        }
    }
}

fn valid_path(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    matches!(
        prefix.kind(),
        Prefix::Disk(_) | Prefix::UNC(_, _) | Prefix::VerbatimDisk(_) | Prefix::VerbatimUNC(_, _)
    ) && path.is_absolute()
        && path.components().all(|part| match part {
            Component::Normal(name) => !name
                .as_encoded_bytes()
                .iter()
                .any(|&ch| ch == b':' || ch == 0),
            Component::ParentDir => false,
            _ => true,
        })
        && !super::plugin_open::is_package(path)
}

pub(super) fn read_selection(
    mut args: impl Iterator<Item = OsString>,
    input: impl Read,
) -> Result<Vec<PathBuf>> {
    let paths: Vec<PathBuf> = if let Some(single) = args.next() {
        // Plain command-line fallback for callers that do not use DelegateExecute.
        ensure!(args.next().is_none(), "Invalid Explorer invocation");
        vec![single.into()]
    } else {
        let mut bytes = Vec::new();
        input.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= MAX_BYTES, "Explorer selection too large");
        serde_json::from_slice(&bytes)?
    };
    ensure!(
        (1..=MAX_FILES).contains(&paths.len()) && paths.iter().all(|p| valid_path(p)),
        "Invalid Explorer selection"
    );
    Ok(paths)
}

// A user may deliberately have several players open. Prefer the one nearest
// the foreground, even if Explorer has just taken focus.
pub(super) fn prefer_front_window(sessions: &mut [Session]) {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible},
    };
    if sessions.len() < 2 {
        return;
    }
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> i32 {
        // SAFETY: EnumWindows calls synchronously on this thread. The vector
        // and the window handles are used only for the duration of this call.
        unsafe {
            if IsWindowVisible(hwnd) != 0 {
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, &mut pid);
                (*(data as *mut Vec<u32>)).push(pid);
            }
        }
        1
    }
    let mut pids = Vec::<u32>::new();
    unsafe {
        EnumWindows(Some(visit), (&raw mut pids) as LPARAM);
    }
    sessions.sort_by_key(|session| {
        pids.iter()
            .position(|&pid| pid == session.pid())
            .unwrap_or(usize::MAX)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_is_ordered_and_not_command_line_syntax() {
        let paths = [
            r"I:\2.mp4",
            r"I:\1.mkv",
            r"I:\--resume-local-session",
            r"I:\视频 & %1",
            r"\\server\share\4.webm",
        ];
        let data = serde_json::to_vec(&paths).unwrap();
        assert_eq!(
            read_selection(std::iter::empty(), data.as_slice()).unwrap(),
            paths.map(PathBuf::from)
        );
        assert_eq!(
            read_selection([paths[0].into()].into_iter(), std::io::empty()).unwrap(),
            [PathBuf::from(paths[0])]
        );
        for bad in [
            r"C:\a.opplugin",
            "https://example.org/movie.mp4",
            r"\\.\pipe\a",
            r"D:\a.mp4:x",
            r"I:\..\a",
            "--version",
            "a.mp4",
        ] {
            let data = serde_json::to_vec(&[paths[0], bad]).unwrap();
            assert!(read_selection(std::iter::empty(), data.as_slice()).is_err());
        }
        assert!(read_selection(std::iter::empty(), &b"[]"[..]).is_err());
        assert!(read_selection(std::iter::empty(), std::io::repeat(0)).is_err());
    }
}
