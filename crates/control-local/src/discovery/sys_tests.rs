//! The safe Win32 wrappers against the live token, the filesystem and this
//! process, and the discovery decisions that now read their owned results.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::super::{
    DiscoveryError, ace_defect_message, set_and_verify_private_directory, verify_owner_sid,
};
use super::*;
use crate::scratch::ScratchDir;
use windows_sys::Win32::{
    Foundation::STILL_ACTIVE,
    Security::{WinBuiltinAdministratorsSid, WinLocalSystemSid, WinWorldSid},
};

#[test]
fn token_sids_are_valid_and_compare_by_value() {
    let user = Sid::current_user().unwrap();
    assert_eq!(user, Sid::current_user().unwrap());
    // A process's default owner is its user, or Administrators when elevated.
    let owner = Sid::token_owner().unwrap();
    assert!(owner == user || owner == Sid::well_known(WinBuiltinAdministratorsSid).unwrap());
}

#[test]
fn well_known_sids_are_distinct_and_never_the_user() {
    let system = Sid::well_known(WinLocalSystemSid).unwrap();
    let administrators = Sid::well_known(WinBuiltinAdministratorsSid).unwrap();
    assert_eq!(system, Sid::well_known(WinLocalSystemSid).unwrap());
    assert_ne!(system, administrators);
    assert_ne!(Sid::current_user().unwrap(), system);
}

#[test]
fn a_missing_or_foreign_owner_is_refused_with_the_same_messages() {
    assert_eq!(
        verify_owner_sid(None),
        Err(DiscoveryError::new(
            "descriptor owner SID is unavailable or invalid"
        ))
    );
    let everyone = Sid::well_known(WinWorldSid).unwrap();
    assert_eq!(
        verify_owner_sid(Some(&everyone)),
        Err(DiscoveryError::new(
            "descriptor path is not owned by the current Windows user"
        ))
    );
    assert_eq!(
        verify_owner_sid(Some(&Sid::current_user().unwrap())),
        Ok(())
    );
}

#[test]
fn a_private_directory_reads_back_as_exactly_the_three_grants() {
    let directory = ScratchDir::new("sys-dacl");
    set_and_verify_private_directory(directory.path()).unwrap();
    let owner_only = file_security(directory.path(), false).unwrap();
    assert!(owner_only.owner.is_some());
    assert!(
        owner_only.dacl.is_none(),
        "the DACL is read only on request"
    );

    let security = file_security(directory.path(), true).unwrap();
    let aces = security
        .dacl
        .expect("a protected DACL is never null")
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let mut sids = aces.iter().map(|ace| ace.sid.clone()).collect::<Vec<_>>();
    sids.sort_by(|left, right| left.0.cmp(&right.0));
    let mut expected = vec![
        Sid::current_user().unwrap(),
        Sid::well_known(WinLocalSystemSid).unwrap(),
        Sid::well_known(WinBuiltinAdministratorsSid).unwrap(),
    ];
    expected.sort_by(|left, right| left.0.cmp(&right.0));
    assert_eq!(sids, expected);
}

#[test]
fn reading_a_missing_path_reports_the_os_error() {
    let directory = ScratchDir::new("sys-missing");
    let error = file_security(&directory.join("absent"), true)
        .err()
        .expect("a missing path has no security descriptor");
    assert!(error.raw_os_error().is_some());
}

#[test]
fn every_ace_defect_keeps_its_refusal_message() {
    assert_eq!(
        ace_defect_message(AceDefect::Unreadable),
        "descriptor ACL contains an unreadable ACE"
    );
    assert_eq!(
        ace_defect_message(AceDefect::UnsupportedType),
        "descriptor ACL contains an unsupported ACE type"
    );
    assert_eq!(
        ace_defect_message(AceDefect::TruncatedAce),
        "descriptor ACL contains a truncated allow ACE"
    );
    assert_eq!(
        ace_defect_message(AceDefect::InvalidSid),
        "descriptor ACL contains an invalid or truncated SID"
    );
}

#[test]
fn this_process_is_open_running_and_has_a_creation_time() {
    let process = Process::open(std::process::id()).unwrap();
    assert_eq!(process.exit_code(), Some(STILL_ACTIVE as u32));
    let created = process.created_at_filetime().unwrap();
    // After 2020-01-01 in 100 ns ticks since 1601.
    assert!(created > 132_223_104_000_000_000);
}

#[test]
fn process_id_zero_is_an_invalid_parameter_and_not_live() {
    use windows_sys::Win32::Foundation::ERROR_INVALID_PARAMETER;
    let error = Process::open(0)
        .err()
        .expect("process id zero cannot be opened");
    assert_eq!(error.raw_os_error(), Some(ERROR_INVALID_PARAMETER as i32));
}
