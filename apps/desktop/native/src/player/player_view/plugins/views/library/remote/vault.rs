//! Back secrets with the OS credential service. The catalog contains no secret,
//! reversible secret representation, or reference accepted from a plugin.
use super::Store;
use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};
use std::path::Path;

fn target(path: &Path, name: &str, endpoint: &str) -> String {
    let hash = Sha256::new()
        .chain_update(path.as_os_str().as_encoded_bytes())
        .chain_update([0])
        .chain_update(name)
        .chain_update([0])
        .chain_update(endpoint)
        .finalize();
    format!("OpenPlayer/Library/{}", hex::encode(hash))
}

impl Store {
    pub fn credential(&self, name: &str, endpoint: &str) -> Result<Option<String>> {
        platform::read(&target(&self.path, name, endpoint))
    }

    pub fn save_credential(&self, name: &str, endpoint: &str, value: Option<&str>) -> Result<()> {
        ensure!(
            !name.is_empty()
                && !name.contains('\0')
                && !endpoint.is_empty()
                && !endpoint.contains('\0'),
            "Invalid credential binding"
        );
        ensure!(
            value.is_none_or(|v| !v.is_empty() && !v.contains('\0') && v.len() <= 2560),
            "Invalid credential"
        );
        platform::write(&target(&self.path, name, endpoint), value)?;
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(name);
        Ok(())
    }
}

#[cfg(windows)]
mod platform {
    use anyhow::{Result, ensure};
    use std::io;
    use windows_sys::Win32::{
        Foundation::ERROR_NOT_FOUND,
        Security::Credentials::{
            CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
            CredReadW, CredWriteW,
        },
    };

    fn missing<T>(value: T) -> Result<T> {
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
            Ok(value)
        } else {
            Err(err.into())
        }
    }

    pub fn read(name: &str) -> Result<Option<String>> {
        let name: Vec<_> = name.encode_utf16().chain([0]).collect();
        let mut ptr = std::ptr::null_mut();
        // SAFETY: name is NUL terminated. Copy the credential before releasing the
        // single Windows allocation, including when the stored UTF-8 is invalid.
        if unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) } == 0 {
            return missing(None);
        }
        let bytes = unsafe {
            let record = &*ptr;
            let value = if record.CredentialBlob.is_null() || record.CredentialBlobSize == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(
                    record.CredentialBlob,
                    record.CredentialBlobSize as usize,
                )
                .to_vec()
            };
            CredFree(ptr.cast());
            value
        };
        ensure!(!bytes.is_empty(), "Empty credential");
        Ok(Some(String::from_utf8(bytes).map_err(|_| {
            anyhow::anyhow!("Invalid credential encoding")
        })?))
    }

    pub fn write(name: &str, value: Option<&str>) -> Result<()> {
        let mut name: Vec<_> = name.encode_utf16().chain([0]).collect();
        let Some(secret) = value else {
            // SAFETY: target remains NUL terminated and alive for this call.
            if unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
                return missing(());
            }
            return Ok(());
        };
        let mut blob = secret.as_bytes().to_vec();
        let record = CREDENTIALW {
            TargetName: name.as_mut_ptr(),
            Type: CRED_TYPE_GENERIC,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            CredentialBlob: blob.as_mut_ptr(),
            CredentialBlobSize: blob.len() as u32,
            ..Default::default()
        };
        // SAFETY: both buffers are valid throughout this synchronous call.
        if unsafe { CredWriteW(&record, 0) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use anyhow::Result;
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };
    const SERVICE: &str = "OpenPlayer Library";
    const NOT_FOUND: i32 = -25300;

    pub fn read(name: &str) -> Result<Option<String>> {
        match get_generic_password(SERVICE, name) {
            Ok(bytes) => {
                Ok(Some(String::from_utf8(bytes).map_err(|_| {
                    anyhow::anyhow!("Invalid credential encoding")
                })?))
            }
            Err(e) if e.code() == NOT_FOUND => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn write(name: &str, value: Option<&str>) -> Result<()> {
        if let Some(secret) = value {
            set_generic_password(SERVICE, name, secret.as_bytes())?;
        } else if let Err(e) = delete_generic_password(SERVICE, name)
            && e.code() != NOT_FOUND
        {
            return Err(e.into());
        }
        Ok(())
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform {
    use anyhow::{Context as _, Result, ensure};
    use std::{
        io::Write as _,
        process::{Command, Stdio},
    };

    // libsecret reads the entire secret from a pipe. Never pass it in argv,
    // environment variables, a temporary file, or an error message.
    fn run(operation: &str, name: &str, value: Option<&str>) -> Result<Option<Vec<u8>>> {
        let mut command = Command::new("/usr/bin/secret-tool");
        command.arg(operation);
        if value.is_some() {
            command.arg("--label=OpenPlayer Library");
        }
        let mut child = command
            .args(["openplayer-library", name])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("Install libsecret-tools to store library credentials")?;
        let mut input = child.stdin.take().context("Secret Service unavailable")?;
        let sent = if let Some(value) = value {
            input.write_all(value.as_bytes())
        } else {
            Ok(())
        };
        drop(input);
        let output = child.wait_with_output()?;
        sent?;
        if operation != "store" && output.status.code() == Some(1) && output.stderr.is_empty() {
            return Ok(None);
        }
        ensure!(output.status.success(), "Secret Service unavailable");
        Ok(Some(output.stdout))
    }

    pub fn read(name: &str) -> Result<Option<String>> {
        run("lookup", name, None)?
            .map(String::from_utf8)
            .transpose()
            .map_err(|_| anyhow::anyhow!("Invalid credential encoding"))
    }
    pub fn write(name: &str, value: Option<&str>) -> Result<()> {
        run(if value.is_some() { "store" } else { "clear" }, name, value)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn binding_is_per_catalog_account_and_server() {
        let binding = target(Path::new("p"), "a", "https://example.invalid");
        assert_ne!(
            binding,
            target(Path::new("p2"), "a", "https://example.invalid")
        );
        assert_ne!(
            binding,
            target(Path::new("p"), "b", "https://example.invalid")
        );
        assert_ne!(binding, target(Path::new("p"), "a", "https://else.invalid"));
        assert!(!binding.contains("example.invalid"));
    }
}
