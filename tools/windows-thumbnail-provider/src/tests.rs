use super::*;
use windows::Win32::UI::Shell::SHCreateMemStream;

// Exercise the factory and unload contract before decoding any input.
#[test]
fn class_unloads_after_all_references_and_locks_are_released() {
    unsafe {
        assert_eq!(DllCanUnloadNow(), S_OK);
        let mut object = null_mut();
        assert_eq!(
            DllGetClassObject(&GUID::zeroed(), &IClassFactory::IID, &mut object),
            CLASS_E_CLASSNOTAVAILABLE,
        );
        assert!(object.is_null());
        DllGetClassObject(&CLASS_ID, &IClassFactory::IID, &mut object)
            .ok()
            .unwrap();
        let factory = IClassFactory::from_raw(object);
        factory.LockServer(true).unwrap();
        assert_eq!(DllCanUnloadNow(), S_FALSE);
        let thumb: IThumbnailProvider = factory.CreateInstance(None).unwrap();
        let init: IInitializeWithStream = thumb.cast().unwrap();
        let stream = SHCreateMemStream(Some(&[0u8; 256])).unwrap();
        let mut bitmap = HBITMAP::default();
        let mut alpha = WTSAT_RGB;
        assert!(thumb.GetThumbnail(64, &mut bitmap, &mut alpha).is_err());
        assert!(bitmap.is_invalid());
        assert_eq!(alpha, WTSAT_UNKNOWN);
        init.Initialize(&stream, 0).unwrap();
        assert_eq!(
            init.Initialize(&stream, 0).unwrap_err().code(),
            ERROR_ALREADY_INITIALIZED.to_hresult()
        );
        assert!(thumb.GetThumbnail(0, &mut bitmap, &mut alpha).is_err());
        assert!(thumb.GetThumbnail(128, &mut bitmap, &mut alpha).is_err());
        assert!(bitmap.is_invalid());
        assert_eq!(alpha, WTSAT_UNKNOWN);
        factory.LockServer(false).unwrap();
        drop(factory);
        drop(thumb);
        assert_eq!(DllCanUnloadNow(), S_FALSE);
        drop(init);
        assert_eq!(DllCanUnloadNow(), S_OK);
    }
}
