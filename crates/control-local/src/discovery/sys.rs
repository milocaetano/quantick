//! The Win32 calls discovery needs, behind safe functions.
//!
//! Neither std nor a crate already in the tree reads a token's SIDs, a file's
//! owner and DACL, or another process's times without raw FFI, so every such
//! call in this crate lives here and nowhere else. The module's contract:
//!
//! - every OS allocation (process and token handles, the security descriptor
//!   `GetNamedSecurityInfoW` returns, the ACL `SetEntriesInAclW` builds) is
//!   owned by a guard whose `Drop` releases it exactly once;
//! - every SID leaves as an owned, validated [`Sid`] copied out of OS memory,
//!   so no caller holds a pointer into a buffer that may be freed;
//! - the DACL leaves as owned [`AllowedAce`] values, read in order and cut at
//!   the first entry that cannot be read safely.
//!
//! The decisions (who may own a path, which grants are acceptable) stay in
//! `discovery.rs`; this module only reads and writes what the OS holds.

#![allow(unsafe_code)]

use std::{ffi::c_void, mem, os::windows::ffi::OsStrExt as _, path::Path, ptr, slice};

use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_SUCCESS, FILETIME, HANDLE, LocalFree},
    Security::{
        ACCESS_ALLOWED_ACE, ACE_FLAGS, ACE_HEADER, ACL,
        Authorization::{
            EXPLICIT_ACCESS_W, GetNamedSecurityInfoW, NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT,
            SET_ACCESS, SetEntriesInAclW, SetNamedSecurityInfoW, TRUSTEE_IS_SID, TRUSTEE_TYPE,
            TRUSTEE_W,
        },
        CreateWellKnownSid, DACL_SECURITY_INFORMATION, GetAce, GetLengthSid, GetTokenInformation,
        IsValidSid, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, PSID, SECURITY_MAX_SID_SIZE, SID_AND_ATTRIBUTES,
        TOKEN_INFORMATION_CLASS, TOKEN_OWNER, TOKEN_QUERY, TOKEN_USER, TokenOwner, TokenUser,
        WELL_KNOWN_SID_TYPE,
    },
    Storage::FileSystem::FILE_ALL_ACCESS,
    System::{
        SystemServices::ACCESS_ALLOWED_ACE_TYPE,
        Threading::{
            GetCurrentProcess, GetExitCodeProcess, GetProcessTimes, OpenProcess, OpenProcessToken,
            PROCESS_QUERY_LIMITED_INFORMATION,
        },
    },
};

use super::{DiscoveryError, WINDOWS_MIN_SID_BYTES};
use quantick_engine::invariant::Invariant;

/// A validated security identifier, copied out of OS memory at its exact
/// length.
///
/// Equality is byte equality. That is what `EqualSid` decides for two valid
/// SIDs: it compares the revision, then the sub-authority count, then the
/// identifier authority and sub-authorities, which together are all of a
/// SID's bytes at its exact length.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Sid(Vec<u8>);

impl Sid {
    /// Copies the SID `sid` points to, if it is non-null, valid, and no
    /// longer than `readable` bytes when a bound is given.
    ///
    /// # Safety
    ///
    /// `sid` is null, or points to memory readable for at least the SID's
    /// eight-byte header and, when `readable` is given, for `readable` bytes.
    unsafe fn copy_from(sid: PSID, readable: Option<usize>) -> Option<Self> {
        if sid.is_null() {
            return None;
        }
        // SAFETY: the caller guarantees `sid` is readable for the header
        // `IsValidSid` inspects before it reads further; `GetLengthSid` is
        // only called once the SID is known to be valid; the copy reads
        // exactly that many bytes, which the caller's bound or the SID's own
        // validity guarantees are readable.
        unsafe {
            if IsValidSid(sid) == 0 {
                return None;
            }
            let length = GetLengthSid(sid) as usize;
            if readable.is_some_and(|readable| length > readable) {
                return None;
            }
            Some(Self(
                slice::from_raw_parts(sid.cast::<u8>(), length).to_vec(),
            ))
        }
    }

    /// A well-known identity such as `WinLocalSystemSid`, built without a
    /// domain SID.
    pub(super) fn well_known(kind: WELL_KNOWN_SID_TYPE) -> Result<Self, DiscoveryError> {
        let mut bytes = vec![0u8; SECURITY_MAX_SID_SIZE as usize];
        let mut length = SECURITY_MAX_SID_SIZE;
        // SAFETY: the buffer has `length` writable bytes, and a null domain
        // SID is valid for the absolute well-known identities callers name.
        let built = unsafe {
            CreateWellKnownSid(
                kind,
                ptr::null_mut(),
                bytes.as_mut_ptr().cast(),
                &mut length,
            )
        };
        if built == 0 {
            return Err(DiscoveryError::io(
                "construct well-known Windows SID",
                std::io::Error::last_os_error(),
            ));
        }
        bytes.truncate(length as usize);
        Ok(Self(bytes))
    }

    /// The user SID of this process's token (`TokenUser`).
    pub(super) fn current_user() -> Result<Self, DiscoveryError> {
        token_sid(
            TokenUser,
            mem::size_of::<TOKEN_USER>(),
            TokenSidMessages {
                size: "current Windows user token did not report a valid SID size",
                read: "read current Windows user SID",
                invalid: "current Windows process token contains an invalid user SID",
            },
        )
    }

    /// The SID this process's token assigns as owner to the objects it
    /// creates (`TokenOwner`).
    pub(super) fn token_owner() -> Result<Self, DiscoveryError> {
        token_sid(
            TokenOwner,
            mem::size_of::<TOKEN_OWNER>(),
            TokenSidMessages {
                size: "current Windows token did not report a valid owner SID size",
                read: "read current Windows token owner SID",
                invalid: "current Windows process token contains an invalid owner SID",
            },
        )
    }
}

/// A handle this module opened and closes once.
struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: the handle is a real one an `Open*` call returned, and no
        // other value owns it.
        unsafe { CloseHandle(self.0) };
    }
}

/// Memory the OS allocated with `LocalAlloc`, freed once.
struct LocalBox(*mut c_void);

impl Drop for LocalBox {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the pointer came from an API documented to allocate it
            // with `LocalAlloc`, and no other value owns it.
            unsafe { LocalFree(self.0) };
        }
    }
}

struct TokenSidMessages {
    size: &'static str,
    read: &'static str,
    invalid: &'static str,
}

// Both token records start with the SID pointer, so one read serves both.
const _: () = assert!(mem::offset_of!(TOKEN_USER, User) == 0);
const _: () = assert!(mem::offset_of!(SID_AND_ATTRIBUTES, Sid) == 0);
const _: () = assert!(mem::offset_of!(TOKEN_OWNER, Owner) == 0);

fn token_sid(
    class: TOKEN_INFORMATION_CLASS,
    record_size: usize,
    messages: TokenSidMessages,
) -> Result<Sid, DiscoveryError> {
    let mut raw = ptr::null_mut();
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle that needs no
    // closing, and `raw` is a valid output pointer.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) } == 0 {
        return Err(DiscoveryError::io(
            "open current Windows process token",
            std::io::Error::last_os_error(),
        ));
    }
    let token = OwnedHandle(raw);
    let mut required = 0u32;
    // SAFETY: a null buffer of length zero is the documented size query; the
    // call is expected to fail with `required` set to the byte count.
    unsafe { GetTokenInformation(token.0, class, ptr::null_mut(), 0, &mut required) };
    if required < u32::try_from(record_size).unwrap_or(u32::MAX) {
        return Err(DiscoveryError::new(messages.size));
    }
    let words = (required as usize).div_ceil(mem::size_of::<usize>());
    let mut buffer = vec![0usize; words];
    let mut written = required;
    // SAFETY: the word buffer is aligned for either token record and holds at
    // least `required` writable bytes; `written` is a valid output pointer.
    let filled = unsafe {
        GetTokenInformation(
            token.0,
            class,
            buffer.as_mut_ptr().cast::<c_void>(),
            required,
            &mut written,
        )
    };
    if filled == 0 {
        return Err(DiscoveryError::io(
            messages.read,
            std::io::Error::last_os_error(),
        ));
    }
    // SAFETY: the successful call wrote a record that starts with the SID
    // pointer (asserted above) at the start of the aligned buffer, and the
    // SID it points to lives inside `buffer`, which outlives the copy.
    let sid = unsafe { Sid::copy_from(buffer.as_ptr().cast::<PSID>().read(), None) };
    sid.ok_or_else(|| DiscoveryError::new(messages.invalid))
}

/// Why an ACE could not be read safely. The first defect ends the list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AceDefect {
    Unreadable,
    UnsupportedType,
    TruncatedAce,
    InvalidSid,
}

/// One standard access-allowed ACE.
#[derive(Clone, Debug)]
pub(super) struct AllowedAce {
    pub(super) mask: u32,
    pub(super) sid: Sid,
}

/// What a path's security descriptor said, owned.
pub(super) struct FileSecurity {
    /// The owner, or `None` when it is absent or not a valid SID.
    pub(super) owner: Option<Sid>,
    /// The DACL's entries in order, or `None` for a null DACL. Only read when
    /// the DACL was asked for.
    pub(super) dacl: Option<Vec<Result<AllowedAce, AceDefect>>>,
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Reads a path's owner and, when `with_dacl`, its DACL.
pub(super) fn file_security(path: &Path, with_dacl: bool) -> Result<FileSecurity, std::io::Error> {
    let wide = wide(path);
    let mut owner: PSID = ptr::null_mut();
    let mut dacl: *mut ACL = ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    let sections = if with_dacl {
        DACL_SECURITY_INFORMATION | OWNER_SECURITY_INFORMATION
    } else {
        OWNER_SECURITY_INFORMATION
    };
    // SAFETY: `wide` is NUL-terminated and every output pointer is valid for
    // the call. Windows allocates `descriptor`, which `LocalBox` releases.
    let status = unsafe {
        GetNamedSecurityInfoW(
            wide.as_ptr(),
            SE_FILE_OBJECT,
            sections,
            &mut owner,
            ptr::null_mut(),
            if with_dacl {
                &mut dacl
            } else {
                ptr::null_mut()
            },
            ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(std::io::Error::from_raw_os_error(status as i32));
    }
    let descriptor = LocalBox(descriptor);
    // SAFETY: `owner` is null or points into the live security descriptor,
    // which holds the whole SID.
    let owner = unsafe { Sid::copy_from(owner, None) };
    let dacl = (!dacl.is_null()).then(|| {
        // SAFETY: a non-null `dacl` points into the live security descriptor.
        unsafe { allowed_aces(dacl) }
    });
    drop(descriptor);
    Ok(FileSecurity { owner, dacl })
}

/// # Safety
///
/// `dacl` points to a valid ACL that stays live for the call.
unsafe fn allowed_aces(dacl: *mut ACL) -> Vec<Result<AllowedAce, AceDefect>> {
    let sid_offset = mem::offset_of!(ACCESS_ALLOWED_ACE, SidStart);
    let mut aces = Vec::new();
    // SAFETY: the caller guarantees a valid, live ACL. `AceCount` bounds every
    // `GetAce` call, and `GetAce` keeps each ACE inside the ACL. The header is
    // read before the type is trusted; only standard allow ACEs whose size
    // covers the SID header are read as `ACCESS_ALLOWED_ACE`, and the SID is
    // copied only when its length fits inside that ACE.
    unsafe {
        for index in 0..u32::from((*dacl).AceCount) {
            let mut raw: *mut c_void = ptr::null_mut();
            if GetAce(dacl, index, &mut raw) == 0 || raw.is_null() {
                aces.push(Err(AceDefect::Unreadable));
                break;
            }
            let header = &*raw.cast::<ACE_HEADER>();
            if u32::from(header.AceType) != ACCESS_ALLOWED_ACE_TYPE {
                aces.push(Err(AceDefect::UnsupportedType));
                break;
            }
            let ace_size = usize::from(header.AceSize);
            if ace_size < sid_offset + WINDOWS_MIN_SID_BYTES {
                aces.push(Err(AceDefect::TruncatedAce));
                break;
            }
            let ace = &*raw.cast::<ACCESS_ALLOWED_ACE>();
            let sid = ptr::addr_of!(ace.SidStart).cast_mut().cast::<c_void>();
            let Some(sid) = Sid::copy_from(sid, Some(ace_size - sid_offset)) else {
                aces.push(Err(AceDefect::InvalidSid));
                break;
            };
            aces.push(Ok(AllowedAce {
                mask: ace.Mask,
                sid,
            }));
        }
    }
    aces
}

/// One full-access grant in a protected DACL.
pub(super) struct Grant<'a> {
    pub(super) sid: &'a Sid,
    pub(super) trustee_type: TRUSTEE_TYPE,
    pub(super) inheritance: ACE_FLAGS,
}

/// Replaces a path's DACL with exactly `grants`, protected from
/// inheritance. The error names which half failed.
pub(super) fn set_protected_dacl(path: &Path, grants: &[Grant<'_>]) -> Result<(), DiscoveryError> {
    let entries = grants
        .iter()
        .map(|grant| EXPLICIT_ACCESS_W {
            grfAccessPermissions: FILE_ALL_ACCESS,
            grfAccessMode: SET_ACCESS,
            grfInheritance: grant.inheritance,
            Trustee: TRUSTEE_W {
                pMultipleTrustee: ptr::null_mut(),
                MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: grant.trustee_type,
                // `SetEntriesInAclW` only reads the SID.
                ptstrName: grant.sid.0.as_ptr().cast_mut().cast(),
            },
        })
        .collect::<Vec<_>>();
    let mut acl: *mut ACL = ptr::null_mut();
    // SAFETY: each entry points into a live, validated SID owned by `grants`;
    // the output ACL is released by `LocalBox` on every path.
    let built = unsafe {
        SetEntriesInAclW(
            u32::try_from(entries.len()).invariant("the private ACL entry count fits u32"),
            entries.as_ptr(),
            ptr::null(),
            &mut acl,
        )
    };
    let owned = LocalBox(acl.cast());
    if built != ERROR_SUCCESS || acl.is_null() {
        return Err(DiscoveryError::io(
            "build private descriptor ACL",
            std::io::Error::from_raw_os_error(built as i32),
        ));
    }
    let wide = wide(path);
    // SAFETY: `wide` is NUL-terminated and `acl` is the live ACL built above.
    // Protecting the DACL removes inherited access entries.
    let installed = unsafe {
        SetNamedSecurityInfoW(
            wide.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            acl,
            ptr::null(),
        )
    };
    drop(owned);
    if installed != ERROR_SUCCESS {
        return Err(DiscoveryError::io(
            "install private descriptor ACL",
            std::io::Error::from_raw_os_error(installed as i32),
        ));
    }
    Ok(())
}

/// Another process, opened for limited queries.
pub(super) struct Process(OwnedHandle);

impl Process {
    /// Opens `process_id`; the error is the OS error `OpenProcess` set.
    pub(super) fn open(process_id: u32) -> Result<Self, std::io::Error> {
        // SAFETY: plain values in, a handle or null out.
        let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id) };
        if raw.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self(OwnedHandle(raw)))
    }

    /// The exit code (`STILL_ACTIVE` while running), if it can be read.
    pub(super) fn exit_code(&self) -> Option<u32> {
        let mut exit_code = 0;
        // SAFETY: the handle is live and `exit_code` is a valid output.
        (unsafe { GetExitCodeProcess(self.0.0, &mut exit_code) } != 0).then_some(exit_code)
    }

    /// The creation time in 100 ns ticks since 1601, if it can be read.
    pub(super) fn created_at_filetime(&self) -> Option<u64> {
        let mut created = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut exited = created;
        let mut kernel = created;
        let mut user = created;
        // SAFETY: the handle is live and all four outputs are valid.
        let read =
            unsafe { GetProcessTimes(self.0.0, &mut created, &mut exited, &mut kernel, &mut user) };
        (read != 0)
            .then(|| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }
}

#[cfg(test)]
#[path = "sys_tests.rs"]
mod sys_tests;
