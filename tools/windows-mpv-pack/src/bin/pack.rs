use openplayer_mpv_pack::verify;
use std::{env, fs::File, io, path::Path};

fn main() -> io::Result<()> {
    let args = env::args_os().collect::<Vec<_>>();
    let [_, dll, archive, digest] = args.as_slice() else {
        return Err(io::Error::other("usage: pack DLL ARCHIVE SHA256"));
    };
    let mut input = File::open(dll)?;
    let len = input.metadata()?.len();
    let path = Path::new(archive);
    let hash = digest
        .to_str()
        .ok_or_else(|| io::Error::other("invalid digest"))?;
    if path.is_file() && verify(path, len, hash, io::sink()).is_ok() {
        return Ok(());
    }
    let mut staged = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    let mut encoder = zstd::Encoder::new(&mut staged, 22)?;
    encoder.set_pledged_src_size(Some(len))?;
    encoder.include_checksum(true)?;
    io::copy(&mut input, &mut encoder)?;
    encoder.finish()?;
    verify(staged.path(), len, hash, io::sink())?;
    staged.persist(path)?;
    Ok(())
}
