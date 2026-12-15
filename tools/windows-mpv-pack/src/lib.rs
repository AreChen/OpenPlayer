use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
};
use tempfile::NamedTempFile;

fn hex(digest: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(64);
    for byte in digest {
        write!(result, "{byte:02x}").unwrap();
    }
    result
}

pub fn verify(source: &Path, len: u64, hash: &str, mut output: impl Write) -> io::Result<()> {
    let mut decoder = zstd::Decoder::new(File::open(source)?)?;
    decoder.window_log_max(27)?;
    let mut digest = Sha256::new();
    let mut count = 0u64;
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = decoder.read(&mut buf)?;
        if n == 0 {
            break;
        }
        count += n as u64;
        if count > len {
            return Err(io::Error::other("libmpv size exceeded"));
        }
        digest.update(&buf[..n]);
        output.write_all(&buf[..n])?;
    }
    if count != len || !hex(&digest.finalize()).eq_ignore_ascii_case(hash) {
        return Err(io::Error::other("libmpv integrity check failed"));
    }
    Ok(())
}

pub fn install(source: &Path, dest: &Path, len: u64, hash: &str) -> io::Result<()> {
    let mut staged = NamedTempFile::new_in(
        dest.parent()
            .ok_or_else(|| io::Error::other("missing installation directory"))?,
    )?;
    verify(source, len, hash, &mut staged)?;
    staged.as_file().sync_all()?;
    staged.persist(dest)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn rejects_damage_without_replacing_previous_runtime() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let src = root.path().join("runtime.zst");
        let dst = root.path().join("libmpv-2.dll");
        let data = b"new binary";
        let hash = hex(&Sha256::digest(data));
        let packed = zstd::encode_all(&data[..], 3)?;
        fs::write(&dst, b"old")?;
        fs::write(&src, &packed[..packed.len() - 1])?;
        let size = data.len() as u64;
        assert!(install(&src, &dst, size, &hash).is_err());
        fs::write(&src, &packed)?;
        assert!(install(&src, &dst, size, "wrong").is_err());
        for n in [size - 1, size + 1] {
            assert!(install(&src, &dst, n, &hash).is_err());
        }
        assert_eq!(fs::read(&dst)?, b"old");
        assert_eq!(fs::read_dir(root.path())?.count(), 2);
        install(&src, &dst, size, &hash.to_uppercase())?;
        assert_eq!(fs::read(&dst)?, data);
        Ok(())
    }
}
