//! One Windows generic credential per player profile, plugin and source. The
//! endpoint fingerprint prevents reusing a key with a different destination.
use sha2::{Digest, Sha256};
use std::{io, path::Path};
use windows_sys::Win32::{
    Foundation::ERROR_NOT_FOUND,
    Security::Credentials::{
        CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW,
        CredDeleteW, CredFree, CredReadW, CredWriteW,
    },
};

pub(super) struct Vault(Vec<u16>);

impl Vault {
    pub fn new(profile: &Path, id: &str, source: &str) -> Self {
        let digest = Sha256::new()
            .chain_update(profile.as_os_str().as_encoded_bytes())
            .chain_update([0])
            .chain_update(source.to_ascii_lowercase())
            .finalize();
        let name = format!("OpenPlayer/Subtitles/{id}/{}", hex::encode(digest));
        Self(name.encode_utf16().chain([0]).collect())
    }

    pub fn read(&self, endpoint: &str) -> io::Result<Option<String>> {
        let mut ptr = std::ptr::null_mut();
        // SAFETY: target is NUL terminated. The returned allocation is owned
        // by Windows and remains valid until CredFree below.
        if unsafe { CredReadW(self.0.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) } == 0 {
            return missing_or_error(None);
        }
        let record = unsafe { &*ptr };
        let key = if record.CredentialBlob.is_null() || record.CredentialBlobSize <= 32 {
            None
        } else {
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    record.CredentialBlob,
                    record.CredentialBlobSize as usize,
                )
            };
            let (binding, token) = bytes.split_at(32);
            (binding == Sha256::digest(endpoint).as_slice()
                && token.iter().all(u8::is_ascii_graphic))
            .then(|| String::from_utf8_lossy(token).into_owned())
        };
        unsafe { CredFree(ptr.cast()) };
        key.map(Some)
            .ok_or_else(|| io::ErrorKind::InvalidData.into())
    }

    pub fn save(&self, endpoint: &str, key: Option<&str>) -> io::Result<()> {
        let Some(key) = key else {
            // Deleting an already missing credential is a successful reset.
            if unsafe { CredDeleteW(self.0.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
                return missing_or_error(());
            }
            return Ok(());
        };
        if endpoint.is_empty()
            || key.is_empty()
            || key.len() + 32 > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut blob = Sha256::digest(endpoint).to_vec();
        blob.extend_from_slice(key.as_bytes());
        let record = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: self.0.as_ptr().cast_mut(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            ..Default::default()
        };
        // SAFETY: all pointers refer to live storage for this synchronous call.
        if unsafe { CredWriteW(&record, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

fn missing_or_error<T>(value: T) -> io::Result<T> {
    let e = io::Error::last_os_error();
    if e.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
        Ok(value)
    } else {
        Err(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs an interactive Windows credential store"]
    fn remember_replace_isolate_and_reset() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("op-vault-{}", std::process::id()));
        let make = || Vault::new(&dir, "example.test", "example/test");
        let url = "https://example.invalid/v1";
        make().save(url, Some("dummy"))?;
        let restored = make().read(url)?;
        let mismatch = make().read("https://other.invalid");
        let isolated = Vault::new(&dir, "example.test", "another/test").read(url)?;
        make().save(url, Some("replacement"))?;
        let replaced = make().read(url)?;
        make().save(url, None)?;
        make().save(url, None)?;
        assert!(restored.as_deref() == Some("dummy") && isolated.is_none());
        assert!(mismatch.is_err() && replaced.as_deref() == Some("replacement"));
        assert!(make().read(url)?.is_none());
        Ok(())
    }
}
