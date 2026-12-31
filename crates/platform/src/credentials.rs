//! The user's credential store: Windows Credential Manager. A system without
//! one refuses; no file stands in for it.
//!
//! No error here holds a secret: each names the operation's failure alone.

use std::fmt;

/// Why the store did not do what was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialError {
    /// This system has no store quantick can use.
    Unsupported,
    /// The store's own error number.
    Failed(u32),
}

impl fmt::Display for CredentialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => {
                f.write_str("this system has no credential store quantick can use")
            }
            Self::Failed(code) => write!(f, "the Windows credential store failed (error {code})"),
        }
    }
}

impl std::error::Error for CredentialError {}

/// Keep `secret` under `name`, over what was there.
///
/// # Errors
/// There is no store, or it refused.
pub fn write(name: &str, secret: &[u8]) -> Result<(), CredentialError> {
    #[cfg(windows)]
    return win::write(name, secret);
    #[cfg(not(windows))]
    {
        let _ = (name, secret);
        Err(CredentialError::Unsupported)
    }
}

/// The secret kept under `name`, `None` when there is none. The caller wipes
/// the bytes once it is done with them.
///
/// # Errors
/// There is no store, or it did not read.
pub fn read(name: &str) -> Result<Option<Vec<u8>>, CredentialError> {
    #[cfg(windows)]
    return win::read(name);
    #[cfg(not(windows))]
    {
        let _ = name;
        Err(CredentialError::Unsupported)
    }
}

/// Remove `name`; one that is not there is already removed.
///
/// # Errors
/// There is no store, or it refused.
pub fn delete(name: &str) -> Result<(), CredentialError> {
    #[cfg(windows)]
    return win::delete(name);
    #[cfg(not(windows))]
    {
        let _ = name;
        Err(CredentialError::Unsupported)
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use std::ptr;

    use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
    use windows_sys::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
        CredReadW, CredWriteW,
    };

    use super::CredentialError;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    fn last_error() -> u32 {
        // SAFETY: reads the calling thread's last error; it takes no pointer.
        unsafe { GetLastError() }
    }

    pub(super) fn write(name: &str, secret: &[u8]) -> Result<(), CredentialError> {
        let mut name = wide(name);
        let size = u32::try_from(secret.len()).map_err(|_| CredentialError::Unsupported)?;
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: name.as_mut_ptr(),
            CredentialBlobSize: size,
            CredentialBlob: secret.as_ptr().cast_mut(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            // SAFETY: every other field is an integer or a pointer the call
            // reads as absent when zero.
            ..unsafe { std::mem::zeroed() }
        };
        // SAFETY: `name` and `secret` outlive the call, which only reads them,
        // and the size is that of `secret`.
        if unsafe { CredWriteW(&raw const credential, 0) } == 0 {
            return Err(CredentialError::Failed(last_error()));
        }
        Ok(())
    }

    pub(super) fn read(name: &str) -> Result<Option<Vec<u8>>, CredentialError> {
        let name = wide(name);
        let mut found: *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: `name` is NUL-terminated, and `found` receives an allocation
        // freed below.
        if unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &raw mut found) } == 0 {
            return match last_error() {
                ERROR_NOT_FOUND => Ok(None),
                code => Err(CredentialError::Failed(code)),
            };
        }
        // SAFETY: the call succeeded, so `found` is one credential whose blob
        // is `CredentialBlobSize` bytes, null only when that is zero. The blob
        // is copied, wiped and freed before `found` is dropped.
        let secret = unsafe {
            let blob = (*found).CredentialBlob;
            let size = (*found).CredentialBlobSize as usize;
            let secret = if blob.is_null() {
                Vec::new()
            } else {
                let held = std::slice::from_raw_parts_mut(blob, size);
                let copy = held.to_vec();
                held.fill(0);
                copy
            };
            CredFree(found.cast());
            secret
        };
        Ok(Some(secret))
    }

    pub(super) fn delete(name: &str) -> Result<(), CredentialError> {
        let name = wide(name);
        // SAFETY: `name` is NUL-terminated and only read.
        if unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            return match last_error() {
                ERROR_NOT_FOUND => Ok(()),
                code => Err(CredentialError::Failed(code)),
            };
        }
        Ok(())
    }
}

#[cfg(all(test, windows))]
#[path = "credentials_tests.rs"]
mod tests;
