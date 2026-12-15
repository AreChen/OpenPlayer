//! Optional Windows speech runtimes, independent of the service and model files.
use super::{Asset, AtomicBool, AtomicU64, Ordering, Result, ensure, fetch_asset};
use std::{fs, path::Path};

pub(super) const CPU: (&str, u64, &str) = (
    "whisper-bin-x64.zip",
    9_168_428,
    "ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b",
);
pub(super) const CUDA: (&str, u64, &str) = (
    "whisper-bin-win-cuda-12.4.0-x64.zip",
    735_571_214,
    "34f872ce724ca1ff0a4afca481853e5ee74250f8cb22153e499f953562846039",
);

const COMMON: &[&str] = &[
    "ggml-base.dll",
    "ggml-cpu-alderlake.dll",
    "ggml-cpu-cannonlake.dll",
    "ggml-cpu-cascadelake.dll",
    "ggml-cpu-haswell.dll",
    "ggml-cpu-icelake.dll",
    "ggml-cpu-sandybridge.dll",
    "ggml-cpu-skylakex.dll",
    "ggml-cpu-sse42.dll",
    "ggml-cpu-x64.dll",
    "ggml.dll",
    "whisper-cli.exe",
    "whisper.dll",
];
const ACCELERATION: &[&str] = &[
    "cublas64_12.dll",
    "cublasLt64_12.dll",
    "cudart64_12.dll",
    "ggml-cuda.dll",
    "nvrtc-builtins64_124.dll",
    "nvrtc64_120_0.dll",
];

const MSVC: &[&str] = &[
    "msvcp140.dll",
    "vcruntime140.dll",
    "vcruntime140_1.dll",
    "vcomp140.dll",
];

pub fn needs_msvc(dir: &Path) -> bool {
    let Some(root) = std::env::var_os("SystemRoot") else {
        return true;
    };
    let system = Path::new(&root).join("System32");
    MSVC.iter()
        .any(|file| !system.join(file).is_file() && !dir.join("cpu").join(file).is_file())
}

pub(super) fn install(
    dir: &Path,
    kind: Asset,
    bytes: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<()> {
    let (entry, folder, extra) = match kind {
        Asset::Cpu => (CPU, "cpu-b5907", &[][..]),
        Asset::Cuda => (CUDA, "cuda-b5907", ACCELERATION),
        Asset::Model => anyhow::bail!("Expected a speech runtime"),
    };
    fs::create_dir_all(dir)?;
    let stage = tempfile::Builder::new()
        .prefix(".runtime-")
        .tempdir_in(dir)?;
    let url = format!(
        "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/{}",
        entry.0
    );
    let archive = stage.path().join(entry.0);
    #[cfg(not(test))]
    let cached = false;
    #[cfg(test)]
    let cached = if let Some(source) = std::env::var_os("OPENPLAYER_TEST_SPEECH_ARCHIVE") {
        use sha2::{Digest, Sha256};
        use std::io::{Read, Write};
        let mut input = fs::File::open(source)?;
        ensure!(input.metadata()?.len() == entry.1, "Wrong fixture size");
        let mut copy = fs::File::create(&archive)?;
        let mut digest = Sha256::new();
        let mut buf = vec![0; 128 * 1024];
        loop {
            ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
            let count = input.read(&mut buf)?;
            if count == 0 {
                break;
            }
            digest.update(&buf[..count]);
            copy.write_all(&buf[..count])?;
            bytes.fetch_add(count as u64, Ordering::Relaxed);
        }
        ensure!(
            hex::encode(digest.finalize()) == entry.2,
            "Wrong fixture digest"
        );
        true
    } else {
        false
    };
    if !cached {
        fetch_asset(stage.path(), entry, &url, bytes, cancel)?;
    }
    let mut zip = zip::ZipArchive::new(fs::File::open(archive)?)?;
    let out = stage.path().join("runtime");
    fs::create_dir(&out)?;
    // Select only the CLI and its dependencies from the verified upstream ZIP.
    for name in COMMON.iter().chain(extra) {
        ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
        let mut file = zip.by_name(&format!("Release/{name}"))?;
        let mut dest = fs::File::create(out.join(name))?;
        ensure!(
            std::io::copy(&mut file, &mut dest)? == file.size(),
            "Incomplete speech runtime"
        );
    }
    // Old offline kits may have installed local copies of the Microsoft runtime.
    for file in MSVC {
        let src = dir.join("cpu").join(file);
        if src.is_file() {
            fs::copy(src, out.join(file))?;
        }
    }
    fs::write(
        out.join("runtime-license"),
        include_bytes!("whisper-license.txt"),
    )?;
    ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
    fs::rename(out, dir.join(folder))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn verify(kind: Asset, folder: &str, size: u64) -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("Test profile 测试/speech");
        let bytes = AtomicU64::new(0);
        install(&dir, kind, &bytes, &AtomicBool::new(false))?;
        assert_eq!(bytes.load(Ordering::Relaxed), size);
        assert_eq!(fs::read_dir(&dir)?.count(), 1);
        let runtime = dir.join(folder);
        assert!(runtime.join("whisper-cli.exe").is_file());
        assert!(!runtime.join("whisper-server.exe").exists());
        assert_eq!(runtime.join("ggml-cuda.dll").exists(), kind == Asset::Cuda);
        Ok(())
    }
    #[test]
    #[ignore = "downloads the Windows CPU runtime"]
    fn live_cpu_runtime() -> Result<()> {
        verify(Asset::Cpu, "cpu-b5907", CPU.1)
    }
    #[test]
    #[ignore = "downloads the Windows CUDA runtime"]
    fn live_cuda_runtime() -> Result<()> {
        verify(Asset::Cuda, "cuda-b5907", CUDA.1)
    }
}
