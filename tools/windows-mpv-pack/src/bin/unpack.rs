#![cfg_attr(windows, windows_subsystem = "windows")]
use std::{env, io, path::Path};

fn main() -> io::Result<()> {
    let args = env::args_os().collect::<Vec<_>>();
    let [_, archive, dest, size, digest] = args.as_slice() else {
        return Err(io::Error::other("usage: unpack ARCHIVE DLL LENGTH SHA256"));
    };
    let len = size
        .to_str()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| io::Error::other("invalid size"))?;
    let hash = digest
        .to_str()
        .ok_or_else(|| io::Error::other("invalid digest"))?;
    openplayer_mpv_pack::install(Path::new(archive), Path::new(dest), len, hash)
}
