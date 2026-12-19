//! Registration-free smoke test. No shell cache reads or registry changes.
use std::{ffi::c_void, io::Write, path::Path, ptr::null_mut, time::Instant};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, LibraryLoader::*},
        UI::Shell::{
            IThumbnailProvider, PropertiesSystem::IInitializeWithStream, SHCreateStreamOnFileEx,
            WTSAT_UNKNOWN,
        },
    },
    core::{GUID, HRESULT, HSTRING, Interface, Result, s},
};

type GetClass = unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;
type CanUnload = unsafe extern "system" fn() -> HRESULT;
const PLAYER: GUID = GUID::from_u128(0x6abd24ef_a294_4b3b_8a54_6a291bd183f2);
const SYSTEM: GUID = GUID::from_u128(0x9dbd2c50_62ad_11d0_b806_00c04fd706ec);

struct Library(HMODULE);
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}

struct Image(HBITMAP);
impl Drop for Image {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

impl Image {
    fn save(&self, path: &Path) -> std::io::Result<(i32, i32)> {
        let mut bm = BITMAP::default();
        // SAFETY: The thumbnail handle remains live while GetDIBits writes into
        // storage sized for exactly the requested number of 32-bit rows.
        let bytes = unsafe {
            if GetObjectW(
                self.0.into(),
                size_of::<BITMAP>() as i32,
                Some((&raw mut bm).cast()),
            ) == 0
                || !(1..=4096).contains(&bm.bmWidth)
                || !(1..=4096).contains(&bm.bmHeight)
            {
                return Err(std::io::Error::other("Invalid bitmap"));
            }
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: bm.bmWidth,
                    biHeight: bm.bmHeight,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bytes = vec![0u8; (bm.bmWidth * bm.bmHeight * 4) as usize];
            let dc = GetDC(None);
            let count = GetDIBits(
                dc,
                self.0,
                0,
                bm.bmHeight as u32,
                Some(bytes.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            );
            ReleaseDC(None, dc);
            if count != bm.bmHeight {
                return Err(std::io::Error::other("GetDIBits failed"));
            }
            bytes
        };
        let mut file = std::fs::File::create(path)?;
        file.write_all(b"BM")?;
        for n in [
            54 + bytes.len() as u32,
            0,
            54,
            40,
            bm.bmWidth as u32,
            bm.bmHeight as u32,
            32 << 16 | 1,
            0,
            bytes.len() as u32,
            0,
            0,
            0,
            0,
        ] {
            file.write_all(&n.to_le_bytes())?;
        }
        file.write_all(&bytes)?;
        Ok((bm.bmWidth, bm.bmHeight))
    }
}

fn provider(library: Option<&Library>) -> Result<(IThumbnailProvider, Option<CanUnload>)> {
    // SAFETY: Call the documented COM exports of our adjacent DLL or the
    // installed system provider. The library outlives all interface pointers.
    unsafe {
        let Some(dll) = library else {
            return Ok((CoCreateInstance(&SYSTEM, None, CLSCTX_INPROC_SERVER)?, None));
        };
        let get = GetProcAddress(dll.0, s!("DllGetClassObject")).ok_or(E_FAIL)?;
        let unload = GetProcAddress(dll.0, s!("DllCanUnloadNow")).ok_or(E_FAIL)?;
        let get = std::mem::transmute::<unsafe extern "system" fn() -> isize, GetClass>(get);
        let unload = std::mem::transmute::<unsafe extern "system" fn() -> isize, CanUnload>(unload);
        assert_eq!(unload(), S_OK);
        let mut object = null_mut();
        get(&PLAYER, &IClassFactory::IID, &mut object).ok()?;
        let factory = IClassFactory::from_raw(object);
        let instance = factory.CreateInstance(None)?;
        drop(factory);
        assert_eq!(unload(), S_FALSE);
        Ok((instance, Some(unload)))
    }
}

fn extract(path: &HSTRING, edge: u32, library: Option<&Library>) -> Result<Image> {
    let (thumbnail, unload) = provider(library)?;
    // SAFETY: The owned stream and provider are released before the unload check.
    let result = (|| unsafe {
        if library.is_none() {
            use windows::Win32::UI::Shell::{
                IInitializeWithItem, IShellItem, SHCreateItemFromParsingName,
            };
            let init: IInitializeWithItem = thumbnail.cast()?;
            let item: IShellItem = SHCreateItemFromParsingName(path, None)?;
            init.Initialize(&item, STGM_READ.0)?;
        } else {
            let init: IInitializeWithStream = thumbnail.cast()?;
            let stream =
                SHCreateStreamOnFileEx(path, (STGM_READ | STGM_SHARE_DENY_NONE).0, 0, false, None)?;
            init.Initialize(&stream, STGM_READ.0)?;
        }
        let mut bitmap = HBITMAP::default();
        let mut alpha = WTSAT_UNKNOWN;
        thumbnail.GetThumbnail(edge, &mut bitmap, &mut alpha)?;
        Ok(Image(bitmap))
    })();
    drop(thumbnail);
    if let Some(check) = unload {
        assert_eq!(unsafe { check() }, S_OK);
    }
    result
}

fn run() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let input = args
        .next()
        .ok_or("usage: thumbnail-probe <input> <output.bmp> [edge] [--system] [--repeat=N]")?;
    let output = args.next().ok_or("missing output file")?;
    let mut system = false;
    let mut repeat = 1u32;
    let mut edge = 256;
    for arg in args {
        let arg = arg.to_string_lossy();
        if let Some(value) = arg.strip_prefix("--repeat=") {
            repeat = value.parse()?;
        } else if arg == "--system" {
            system = true;
        } else {
            edge = arg.parse()?;
        }
    }
    let path = HSTRING::from(std::path::absolute(input)?.as_path());
    let library = if system {
        None
    } else {
        let dll = std::env::current_exe()?.with_file_name("openplayer_thumbnail.dll");
        Some(Library(unsafe {
            LoadLibraryExW(
                &HSTRING::from(dll.as_path()),
                None,
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )?
        }))
    };
    for i in 0..repeat {
        let start = Instant::now();
        let image = extract(&path, edge, library.as_ref())?;
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let (w, h) = image.save(Path::new(&output))?;
        println!("{i} {w}x{h} {ms:.3} ms");
    }
    Ok(())
}

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let result = run();
    unsafe {
        CoUninitialize();
    }
    result
}
