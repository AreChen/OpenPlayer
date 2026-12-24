use super::*;
use std::io::{Cursor, Write};
use windows::Win32::UI::Shell::SHCreateMemStream;
use zip::{ZipWriter, write::SimpleFileOptions};

const DATA: &str = r#"{"id":"example.test","name":{"zhCn":"示例","en":"Demo\r\nSpoof\u202e"},"author":"Player","version":"1.0","minimumHostVersion":"3.5.0","runtime":"wasm","permissions":["nativeView","capture"]}"#;

fn package(entry: &str, manifest: &[u8]) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    archive.start_file(entry, options).unwrap();
    archive.write_all(manifest).unwrap();
    archive.start_file("plugin.wasm", options).unwrap();
    archive.write_all(b"not executable").unwrap();
    archive.finish().unwrap().into_inner()
}
#[test]
fn shows_localized_untrusted_fields_and_never_reads_the_module() {
    let archive = package("plugin.opplugin.json", DATA.as_bytes());
    let mut bytes = archive.as_slice();
    let summary = manifest::describe(&mut bytes, false).unwrap();
    assert!(summary.contains("Demo  Spoof"));
    assert!(!summary.contains('\u{202e}'));
    assert!(summary.contains("OpenPlayer 3.5.0"));
    assert!(summary.contains("capture"));
    assert!(bytes.starts_with(b"PK\x03\x04"));
    assert!(
        manifest::describe(archive.as_slice(), true)
            .unwrap()
            .contains("示例")
    );
}
#[test]
fn malformed_and_oversized_input_is_not_previewed() {
    for invalid in [
        Vec::new(),
        b"PK\x03\x04".to_vec(),
        package("other.wasm", DATA.as_bytes()),
        package("plugin.opplugin.json", b"{}"),
        package("plugin.opplugin.json", &[b' '; 65_537]),
    ] {
        assert!(manifest::describe(invalid.as_slice(), true).is_none());
    }
}
#[test]
fn read_only_com_preview_can_resize_unload_and_release_the_stream() -> Result<()> {
    let archive = match std::env::var_os("OPENPLAYER_PLUGIN_PREVIEW_TEST") {
        Some(path) => std::fs::read(path).unwrap(),
        None => package("plugin.opplugin.json", DATA.as_bytes()),
    };
    let expected = manifest::describe(
        archive.as_slice(),
        unsafe { GetUserDefaultUILanguage() } & 0x03ff == 4,
    )
    .unwrap();
    // Directly instantiate the class with an invisible parent. No COM registration.
    unsafe {
        assert_eq!(DllCanUnloadNow(), S_OK);
        let mut object = null_mut();
        assert_eq!(
            DllGetClassObject(&GUID::zeroed(), &IClassFactory::IID, &mut object),
            CLASS_E_CLASSNOTAVAILABLE
        );
        DllGetClassObject(&CLASS_ID, &IClassFactory::IID, &mut object).ok()?;
        let factory = IClassFactory::from_raw(object);
        factory.LockServer(true)?;
        let viewer: IPreviewHandler = factory.CreateInstance(None)?;
        let init: IInitializeWithStream = viewer.cast()?;
        let stream = SHCreateMemStream(Some(&archive)).unwrap();
        let ole: IOleWindow = viewer.cast()?;
        let parent = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!("Preview test"),
            WS_POPUP,
            0,
            0,
            420,
            500,
            None,
            None,
            None,
            None,
        )?;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 340,
            bottom: 480,
        };
        viewer.SetWindow(parent, &rect)?;
        assert!(viewer.DoPreview().is_err());
        init.Initialize(&stream, 0)?;
        assert!(init.Initialize(&stream, 0).is_err());
        viewer.DoPreview()?;
        let child = ole.GetWindow()?;
        assert_ne!(GetWindowLongW(child, GWL_STYLE) & ES_READONLY, 0);
        let mut buf = vec![0u16; 8192];
        let n = GetWindowTextW(child, &mut buf);
        assert_eq!(String::from_utf16_lossy(&buf[..n as usize]), expected);
        rect.right = 240;
        viewer.SetRect(&rect)?;
        let mut actual = RECT::default();
        GetWindowRect(child, &mut actual)?;
        assert_eq!(dimensions(actual), (240, 480));
        viewer.Unload()?;
        assert!(!IsWindow(Some(child)).as_bool());
        DestroyWindow(parent)?;
        drop((ole, init, viewer));
        assert_eq!(DllCanUnloadNow(), S_FALSE);
        factory.LockServer(false)?;
        drop(factory);
        assert_eq!(DllCanUnloadNow(), S_OK);
    }
    Ok(())
}
