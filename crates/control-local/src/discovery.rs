//! Private descriptor publication and deterministic running-instance discovery.
//!
//! Both halves of ADR 0001's descriptor directory live here so the running
//! application (which publishes) and a client such as the MCP adapter (which
//! discovers) verify ownership and permissions with one implementation. The
//! directory is private to the current user on every platform; a descriptor
//! that fails that check is an issue, never a candidate.

use quantick_engine::invariant::Invariant;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

use quantick_control::{descriptor::InstanceDescriptor, limits::CONTROL_DESCRIPTOR_MAX_BYTES};

use quantick_control::limits::CONTROL_DISCOVERY_MAX_ENTRIES;

const NO_INSTANCE_NEXT_STEP: &str = "Start Quantick, open the window menu > Settings > Local agent access, and enable observer access.";
/// Covers the Unix boot-time resolution and small wall-clock adjustments.
const PROCESS_START_TOLERANCE_MS: i64 = 1_000;
#[cfg(windows)]
const WINDOWS_MIN_SID_BYTES: usize = 8;

#[cfg(windows)]
mod sys;

#[derive(Debug)]
pub struct PublishedDescriptor {
    path: Option<PathBuf>,
}

impl PublishedDescriptor {
    pub fn path(&self) -> &Path {
        self.path
            .as_deref()
            .invariant("a live published descriptor retains its path")
    }

    pub fn remove(mut self) -> Result<(), DiscoveryError> {
        let path = self
            .path
            .take()
            .invariant("a live published descriptor retains its path");
        remove_owned_descriptor(&path)
    }
}

impl Drop for PublishedDescriptor {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = remove_owned_descriptor(&path);
        }
    }
}

#[derive(Clone, Debug)]
pub struct DescriptorCandidate {
    pub descriptor: InstanceDescriptor,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiscoveryIssue {
    pub file_name: String,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct DescriptorDiscovery {
    pub candidates: Vec<DescriptorCandidate>,
    pub issues: Vec<DiscoveryIssue>,
    pub next_steps: Vec<String>,
}

impl DescriptorDiscovery {
    fn retain_candidate(&mut self, candidate: DescriptorCandidate) -> bool {
        self.candidates.push(candidate);
        self.candidates.sort_by(|left, right| {
            right
                .descriptor
                .published_at_unix_ms
                .cmp(&left.descriptor.published_at_unix_ms)
                .then_with(|| {
                    left.descriptor
                        .instance_id
                        .cmp(&right.descriptor.instance_id)
                })
        });
        if self.candidates.len() > CONTROL_DISCOVERY_MAX_ENTRIES {
            self.candidates.pop();
            true
        } else {
            false
        }
    }

    fn finish(mut self, live_overflow: bool) -> Self {
        if live_overflow {
            self.issues.push(DiscoveryIssue {
                file_name: "<directory>".to_owned(),
                message: format!(
                    "more than {CONTROL_DISCOVERY_MAX_ENTRIES} live descriptors; only the newest \
                     {CONTROL_DISCOVERY_MAX_ENTRIES} were retained"
                ),
            });
        }
        if self.candidates.is_empty() {
            self.next_steps.push(NO_INSTANCE_NEXT_STEP.to_owned());
        }
        self
    }
}

/// The platform base directory and the components beneath it that hold the
/// instance descriptors (ADR 0001 §4). Linux fails closed without an owned
/// `XDG_RUNTIME_DIR`: a shared temporary directory is no place for a bearer
/// token.
fn platform_runtime_base() -> Result<(PathBuf, &'static [&'static str]), DiscoveryError> {
    #[cfg(target_os = "linux")]
    {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| {
                DiscoveryError::new(
                    "XDG_RUNTIME_DIR is unavailable; local access fails closed on Linux",
                )
            })?;
        verify_unix_owner(&base)?;
        return Ok((base, &["quantick", "control", "instances"]));
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let base = dirs::data_local_dir().ok_or_else(|| {
            DiscoveryError::new("the operating system did not provide a local data directory")
        })?;
        return Ok((base, &["Quantick", "control", "instances"]));
    }

    #[allow(unreachable_code)]
    Err(DiscoveryError::new(
        "local gateway discovery is unsupported on this platform",
    ))
}

/// The private runtime directory, created and verified private on the way.
/// This is the publisher's entry point.
pub fn runtime_instances_dir() -> Result<PathBuf, DiscoveryError> {
    let (base, components) = platform_runtime_base()?;
    ensure_private_chain(&base, components)
}

/// The private runtime directory only if it already exists. Discovery uses
/// this so that looking for an instance never creates a directory a later
/// publisher would then find and trust.
pub fn runtime_instances_dir_if_present() -> Result<Option<PathBuf>, DiscoveryError> {
    let (base, components) = platform_runtime_base()?;
    let mut directory = base;
    for component in components {
        directory.push(component);
    }
    if !directory.exists() {
        return Ok(None);
    }
    Ok(Some(directory))
}

pub fn publish_descriptor(
    descriptor: &InstanceDescriptor,
) -> Result<PublishedDescriptor, DiscoveryError> {
    let directory = runtime_instances_dir()?;
    publish_descriptor_in_with_liveness(&directory, descriptor, &system_process_is_live)
}

pub fn publish_descriptor_in(
    directory: &Path,
    descriptor: &InstanceDescriptor,
) -> Result<PublishedDescriptor, DiscoveryError> {
    publish_descriptor_in_with_liveness(directory, descriptor, &system_process_is_live)
}

fn publish_descriptor_in_with_liveness(
    directory: &Path,
    descriptor: &InstanceDescriptor,
    liveness: &impl Fn(&InstanceDescriptor) -> bool,
) -> Result<PublishedDescriptor, DiscoveryError> {
    descriptor
        .validate()
        .map_err(|error| DiscoveryError::owned(format!("invalid descriptor: {error}")))?;
    ensure_explicit_private_directory(directory)?;
    prune_stale_descriptors(directory, liveness)?;

    let encoded = serde_json::to_vec(descriptor)
        .map_err(|_| DiscoveryError::new("instance descriptor JSON encoding failed"))?;
    if encoded.len() > CONTROL_DESCRIPTOR_MAX_BYTES {
        return Err(DiscoveryError::new(
            "instance descriptor exceeds its reviewed byte limit",
        ));
    }

    let target = directory.join(descriptor.file_name());
    if target.exists() {
        let previous = read_descriptor_file(&target)?;
        if previous.instance_id != descriptor.instance_id
            || previous.process_nonce != descriptor.process_nonce
        {
            return Err(DiscoveryError::new(
                "descriptor target belongs to a different application process",
            ));
        }
        remove_owned_descriptor(&target)?;
    }

    let temporary = directory.join(format!(
        ".{}.{}.new",
        descriptor.instance_id, descriptor.process_nonce
    ));
    if temporary.exists() {
        reject_redirect(&temporary)?;
        let metadata = fs::symlink_metadata(&temporary)
            .map_err(|error| DiscoveryError::io("inspect temporary descriptor", error))?;
        if !metadata.file_type().is_file() {
            return Err(DiscoveryError::new(
                "temporary descriptor path is not a regular file",
            ));
        }
        fs::remove_file(&temporary)
            .map_err(|error| DiscoveryError::io("remove owned temporary descriptor", error))?;
    }

    let write_result = (|| {
        let mut file = private_new_file(&temporary)?;
        file.write_all(&encoded)
            .map_err(|error| DiscoveryError::io("write instance descriptor", error))?;
        file.flush()
            .map_err(|error| DiscoveryError::io("flush instance descriptor", error))?;
        file.sync_all()
            .map_err(|error| DiscoveryError::io("synchronize instance descriptor", error))?;
        verify_private_file(&temporary)?;
        fs::rename(&temporary, &target)
            .map_err(|error| DiscoveryError::io("publish instance descriptor atomically", error))?;
        verify_private_file(&target)?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    write_result?;

    Ok(PublishedDescriptor { path: Some(target) })
}

/// Discover descriptors in the platform's private runtime directory.
///
/// Creates nothing: a missing directory is an empty report with a next step,
/// never a reason to publish or to start the application (ADR 0001 §1).
pub fn discover_descriptors() -> Result<DescriptorDiscovery, DiscoveryError> {
    let directory = match runtime_instances_dir_if_present()? {
        Some(directory) => directory,
        None => {
            return Ok(DescriptorDiscovery {
                candidates: Vec::new(),
                issues: Vec::new(),
                next_steps: vec![NO_INSTANCE_NEXT_STEP.to_owned()],
            });
        }
    };
    discover_descriptors_in_with_liveness(&directory, &system_process_is_live)
}

pub fn discover_descriptors_in(directory: &Path) -> Result<DescriptorDiscovery, DiscoveryError> {
    discover_descriptors_in_with_liveness(directory, &system_process_is_live)
}

/// Discover through the deterministic process-probe seam used by tests.
fn discover_descriptors_in_with_liveness(
    directory: &Path,
    liveness: &impl Fn(&InstanceDescriptor) -> bool,
) -> Result<DescriptorDiscovery, DiscoveryError> {
    if !directory.exists() {
        return Ok(DescriptorDiscovery {
            candidates: Vec::new(),
            issues: Vec::new(),
            next_steps: vec![NO_INSTANCE_NEXT_STEP.to_owned()],
        });
    }
    verify_explicit_private_directory(directory)?;
    let mut report = DescriptorDiscovery {
        candidates: Vec::new(),
        issues: Vec::new(),
        next_steps: Vec::new(),
    };
    let mut live_overflow = false;
    let entries = fs::read_dir(directory)
        .map_err(|error| DiscoveryError::io("read private instance directory", error))?;
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                report.issues.push(DiscoveryIssue {
                    file_name: "<unreadable-entry>".to_owned(),
                    message: format!("directory entry is unreadable: {error}"),
                });
                continue;
            }
        };
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let file_name = entry.file_name().to_string_lossy().into_owned();
        match read_descriptor_file(&path) {
            Ok(descriptor) if descriptor.file_name() == file_name => {
                if liveness(&descriptor) {
                    live_overflow |= report.retain_candidate(DescriptorCandidate { descriptor });
                } else if let Err(error) = remove_owned_descriptor(&path) {
                    report.issues.push(DiscoveryIssue {
                        file_name,
                        message: format!("stale descriptor could not be pruned: {error}"),
                    });
                }
            }
            Ok(_) => report.issues.push(DiscoveryIssue {
                file_name,
                message: "descriptor file name does not match its instance ID".to_owned(),
            }),
            Err(error) => report.issues.push(DiscoveryIssue {
                file_name,
                message: error.to_string(),
            }),
        }
    }
    Ok(report.finish(live_overflow))
}

fn prune_stale_descriptors(
    directory: &Path,
    liveness: &impl Fn(&InstanceDescriptor) -> bool,
) -> Result<(), DiscoveryError> {
    let entries = fs::read_dir(directory)
        .map_err(|error| DiscoveryError::io("read private instance directory", error))?;
    for entry in entries {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let Ok(descriptor) = read_descriptor_file(&path) else {
            continue;
        };
        if descriptor.file_name() == entry.file_name().to_string_lossy() && !liveness(&descriptor) {
            remove_owned_descriptor(&path)?;
        }
    }
    Ok(())
}

// Liveness from the process's exit code and creation time (`sys`).
#[cfg(windows)]
fn system_process_is_live(descriptor: &InstanceDescriptor) -> bool {
    use windows_sys::Win32::Foundation::{ERROR_INVALID_PARAMETER, STILL_ACTIVE};

    let process = match sys::Process::open(descriptor.process_id) {
        Ok(process) => process,
        Err(error) => return error.raw_os_error() != Some(ERROR_INVALID_PARAMETER as i32),
    };
    let Some(exit_code) = process.exit_code() else {
        return true;
    };
    if exit_code != STILL_ACTIVE as u32 {
        return false;
    }
    let Some(ticks) = process.created_at_filetime() else {
        return true;
    };
    const WINDOWS_TO_UNIX_EPOCH_100NS: u64 = 116_444_736_000_000_000;
    let Some(unix_ticks) = ticks.checked_sub(WINDOWS_TO_UNIX_EPOCH_100NS) else {
        return true;
    };
    let created_at_unix_ms = i64::try_from(unix_ticks / 10_000).unwrap_or(i64::MAX);
    descriptor
        .process_started_at_unix_ms
        .saturating_add(PROCESS_START_TOLERANCE_MS)
        >= created_at_unix_ms
}

// Converts Linux boot-relative process start ticks with the clock-tick rate.
#[cfg(target_os = "linux")]
fn system_process_is_live(descriptor: &InstanceDescriptor) -> bool {
    let stat = match fs::read_to_string(format!("/proc/{}/stat", descriptor.process_id)) {
        Ok(stat) => stat,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return true,
    };
    let Some(fields) = stat.rsplit_once(") ").map(|(_, fields)| fields) else {
        return true;
    };
    let fields = fields.split_whitespace().collect::<Vec<_>>();
    if fields.first().is_some_and(|state| *state == "Z") {
        return false;
    }
    // After the parenthesized command name, index 19 is Linux stat field 22:
    // process start ticks since boot.
    let Some(start_ticks) = fields.get(19).and_then(|value| value.parse::<u64>().ok()) else {
        return true;
    };
    let boot_seconds = match fs::read_to_string("/proc/stat") {
        Ok(stat) => stat.lines().find_map(|line| {
            line.strip_prefix("btime ")
                .and_then(|value| value.parse::<u64>().ok())
        }),
        Err(_) => None,
    };
    // `sysconf(_SC_CLK_TCK)`, read safely; zero when the kernel reports none.
    let ticks_per_second = rustix::param::clock_ticks_per_second();
    let Some(boot_seconds) = boot_seconds else {
        return true;
    };
    if ticks_per_second == 0 {
        return true;
    }
    let created_at_unix_ms = i64::try_from(
        boot_seconds
            .saturating_mul(1_000)
            .saturating_add(start_ticks.saturating_mul(1_000) / ticks_per_second),
    )
    .unwrap_or(i64::MAX);
    descriptor
        .process_started_at_unix_ms
        .saturating_add(PROCESS_START_TOLERANCE_MS)
        >= created_at_unix_ms
}

// `kill(pid, 0)` probes Unix process liveness without sending a signal.
#[cfg(all(unix, not(target_os = "linux")))]
fn system_process_is_live(descriptor: &InstanceDescriptor) -> bool {
    let Ok(process_id) = i32::try_from(descriptor.process_id) else {
        return false;
    };
    // `kill(0, 0)` probes the caller's own process group, which always
    // answers; a validated descriptor never carries process id zero.
    let Some(process_id) = rustix::process::Pid::from_raw(process_id) else {
        return true;
    };
    match rustix::process::test_kill_process(process_id) {
        Ok(()) => true,
        Err(error) => std::io::Error::from(error).kind() == std::io::ErrorKind::PermissionDenied,
    }
}

#[cfg(not(any(unix, windows)))]
const fn system_process_is_live(_descriptor: &InstanceDescriptor) -> bool {
    true
}

fn read_descriptor_file(path: &Path) -> Result<InstanceDescriptor, DiscoveryError> {
    reject_redirect(path)?;
    verify_private_file(path)?;
    let metadata = fs::metadata(path)
        .map_err(|error| DiscoveryError::io("inspect instance descriptor", error))?;
    if !metadata.is_file() {
        return Err(DiscoveryError::new(
            "instance descriptor is not a regular file",
        ));
    }
    let declared = usize::try_from(metadata.len()).unwrap_or(usize::MAX);
    if declared == 0 || declared > CONTROL_DESCRIPTOR_MAX_BYTES {
        return Err(DiscoveryError::new(
            "instance descriptor has an invalid byte length",
        ));
    }
    let file =
        File::open(path).map_err(|error| DiscoveryError::io("open instance descriptor", error))?;
    let mut bytes = Vec::with_capacity(declared);
    file.take((CONTROL_DESCRIPTOR_MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| DiscoveryError::io("read instance descriptor", error))?;
    if bytes.len() > CONTROL_DESCRIPTOR_MAX_BYTES {
        return Err(DiscoveryError::new(
            "instance descriptor grew beyond its reviewed byte limit",
        ));
    }
    let descriptor: InstanceDescriptor = serde_json::from_slice(&bytes)
        .map_err(|_| DiscoveryError::new("instance descriptor is not strict versioned JSON"))?;
    descriptor
        .validate()
        .map_err(|error| DiscoveryError::owned(format!("invalid instance descriptor: {error}")))?;
    Ok(descriptor)
}

pub(crate) fn remove_owned_descriptor(path: &Path) -> Result<(), DiscoveryError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            reject_metadata_redirect(&metadata)?;
            if !metadata.file_type().is_file() {
                return Err(DiscoveryError::new(
                    "refusing to remove a non-regular descriptor path",
                ));
            }
            verify_private_file(path)?;
            fs::remove_file(path)
                .map_err(|error| DiscoveryError::io("remove instance descriptor", error))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(DiscoveryError::io("inspect instance descriptor", error)),
    }
}

fn ensure_private_chain(base: &Path, components: &[&str]) -> Result<PathBuf, DiscoveryError> {
    if !base.is_dir() {
        return Err(DiscoveryError::new(
            "the platform runtime base is unavailable or is not a directory",
        ));
    }
    reject_redirect(base)?;
    let mut current = base.to_path_buf();
    for component in components {
        current.push(component);
        match fs::create_dir(&current) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(DiscoveryError::io(
                    "create private instance directory",
                    error,
                ));
            }
        }
        reject_redirect(&current)?;
        if !current.is_dir() {
            return Err(DiscoveryError::new(
                "instance directory component is not a directory",
            ));
        }
    }
    set_and_verify_private_directory(&current)?;
    Ok(current)
}

pub(crate) fn ensure_explicit_private_directory(directory: &Path) -> Result<(), DiscoveryError> {
    if !directory.exists() {
        fs::create_dir_all(directory)
            .map_err(|error| DiscoveryError::io("create private instance directory", error))?;
    }
    reject_redirect(directory)?;
    if !directory.is_dir() {
        return Err(DiscoveryError::new(
            "instance descriptor directory is not a directory",
        ));
    }
    set_and_verify_private_directory(directory)
}

fn verify_explicit_private_directory(directory: &Path) -> Result<(), DiscoveryError> {
    reject_redirect(directory)?;
    if !directory.is_dir() {
        return Err(DiscoveryError::new(
            "instance descriptor directory is not a directory",
        ));
    }
    verify_private_directory(directory)
}

fn reject_redirect(path: &Path) -> Result<(), DiscoveryError> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| DiscoveryError::io("inspect descriptor path", error))?;
    reject_metadata_redirect(&metadata)
}

fn reject_metadata_redirect(metadata: &fs::Metadata) -> Result<(), DiscoveryError> {
    if metadata.file_type().is_symlink() || metadata_is_reparse_point(metadata) {
        return Err(DiscoveryError::new(
            "descriptor path redirects through a symlink or reparse point",
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn metadata_is_reparse_point(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt as _;
    metadata.file_attributes()
        & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
        != 0
}

#[cfg(not(windows))]
const fn metadata_is_reparse_point(_metadata: &fs::Metadata) -> bool {
    false
}

pub(crate) fn private_new_file(path: &Path) -> Result<File, DiscoveryError> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let file = options
        .open(path)
        .map_err(|error| DiscoveryError::io("create private instance descriptor", error))?;
    #[cfg(windows)]
    set_private_windows_acl(path, false)?;
    Ok(file)
}

#[cfg(unix)]
fn set_and_verify_private_directory(path: &Path) -> Result<(), DiscoveryError> {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|error| DiscoveryError::io("set private instance directory mode", error))?;
    let metadata = fs::metadata(path)
        .map_err(|error| DiscoveryError::io("inspect private instance directory", error))?;
    if metadata.uid() != effective_uid() || metadata.mode() & 0o077 != 0 {
        return Err(DiscoveryError::new(
            "instance directory is not private to the current Unix user",
        ));
    }
    Ok(())
}

/// The effective user id the descriptor directory must belong to.
#[cfg(unix)]
fn effective_uid() -> u32 {
    rustix::process::geteuid().as_raw()
}

#[cfg(windows)]
fn set_and_verify_private_directory(path: &Path) -> Result<(), DiscoveryError> {
    verify_windows_owner(path)?;
    set_private_windows_acl(path, true)?;
    verify_windows_acl(path)
}

#[cfg(windows)]
fn verify_private_directory(path: &Path) -> Result<(), DiscoveryError> {
    verify_windows_acl(path)
}

#[cfg(unix)]
fn verify_private_directory(path: &Path) -> Result<(), DiscoveryError> {
    use std::os::unix::fs::MetadataExt as _;
    let metadata = fs::metadata(path)
        .map_err(|error| DiscoveryError::io("inspect private instance directory", error))?;
    if metadata.uid() != effective_uid() || metadata.mode() & 0o077 != 0 {
        return Err(DiscoveryError::new(
            "instance directory is not private to the current Unix user",
        ));
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) fn verify_private_file(path: &Path) -> Result<(), DiscoveryError> {
    use std::os::unix::fs::MetadataExt as _;
    let metadata = fs::metadata(path)
        .map_err(|error| DiscoveryError::io("inspect private descriptor file", error))?;
    if metadata.uid() != effective_uid() || metadata.mode() & 0o077 != 0 {
        return Err(DiscoveryError::new(
            "instance descriptor is not private to the current Unix user",
        ));
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn verify_private_file(path: &Path) -> Result<(), DiscoveryError> {
    verify_windows_acl(path)
}

#[cfg(target_os = "linux")]
fn verify_unix_owner(path: &Path) -> Result<(), DiscoveryError> {
    use std::os::unix::fs::MetadataExt as _;
    let metadata =
        fs::metadata(path).map_err(|error| DiscoveryError::io("inspect XDG_RUNTIME_DIR", error))?;
    if metadata.uid() != effective_uid() {
        return Err(DiscoveryError::new(
            "XDG_RUNTIME_DIR is not owned by the current user",
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn verify_windows_owner(path: &Path) -> Result<(), DiscoveryError> {
    let security = sys::file_security(path, false)
        .map_err(|error| DiscoveryError::io("read descriptor owner", error))?;
    verify_owner_sid(security.owner.as_ref())
}

/// Whether an object's owner SID is one this process itself creates objects
/// with. One predicate for both the owner check and the ACL check: an
/// elevated process creates objects owned by its token's default owner
/// (`BUILTIN\Administrators`), not by the user SID, and a check that accepts
/// that in one place and refuses it in the other leaves elevated Quantick
/// unable to publish at all. `None` is an owner that is absent or invalid.
#[cfg(windows)]
fn verify_owner_sid(owner: Option<&sys::Sid>) -> Result<(), DiscoveryError> {
    let Some(owner) = owner else {
        return Err(DiscoveryError::new(
            "descriptor owner SID is unavailable or invalid",
        ));
    };
    let owned_by_user = *owner == sys::Sid::current_user()?;
    // A token whose default owner cannot be read falls back to the user SID
    // alone.
    let owned_by_token_owner =
        sys::Sid::token_owner().is_ok_and(|default_owner| *owner == default_owner);
    if !owned_by_user && !owned_by_token_owner {
        return Err(DiscoveryError::new(
            "descriptor path is not owned by the current Windows user",
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn set_private_windows_acl(path: &Path, is_directory: bool) -> Result<(), DiscoveryError> {
    use windows_sys::Win32::Security::{
        Authorization::{TRUSTEE_IS_USER, TRUSTEE_IS_WELL_KNOWN_GROUP},
        CONTAINER_INHERIT_ACE, OBJECT_INHERIT_ACE, WinBuiltinAdministratorsSid, WinLocalSystemSid,
    };

    verify_windows_owner(path)?;
    let current_user = sys::Sid::current_user()?;
    let local_system = sys::Sid::well_known(WinLocalSystemSid)?;
    let administrators = sys::Sid::well_known(WinBuiltinAdministratorsSid)?;
    let inheritance = if is_directory {
        OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE
    } else {
        0
    };
    let grant = |sid, trustee_type| sys::Grant {
        sid,
        trustee_type,
        inheritance,
    };
    sys::set_protected_dacl(
        path,
        &[
            grant(&current_user, TRUSTEE_IS_USER),
            grant(&local_system, TRUSTEE_IS_USER),
            grant(&administrators, TRUSTEE_IS_WELL_KNOWN_GROUP),
        ],
    )
}

#[cfg(windows)]
fn verify_windows_acl(path: &Path) -> Result<(), DiscoveryError> {
    use windows_sys::Win32::{
        Foundation::{GENERIC_ALL, GENERIC_READ},
        Security::{WinBuiltinAdministratorsSid, WinLocalSystemSid},
        Storage::FileSystem::FILE_GENERIC_READ,
    };

    let security = sys::file_security(path, true)
        .map_err(|error| DiscoveryError::io("read descriptor ACL", error))?;
    // The same ownership rule the publisher applies, including the elevated
    // case: a check that refused the token owner here would reject the
    // directory this process had just created.
    verify_owner_sid(security.owner.as_ref())?;
    let current_user = sys::Sid::current_user()?;
    let Some(dacl) = security.dacl else {
        return Err(DiscoveryError::new(
            "descriptor ACL grants implicit access to everyone",
        ));
    };
    let local_system = sys::Sid::well_known(WinLocalSystemSid)?;
    let administrators = sys::Sid::well_known(WinBuiltinAdministratorsSid)?;
    let mut current_user_can_read = false;
    for ace in dacl {
        let ace = ace.map_err(|defect| DiscoveryError::new(ace_defect_message(defect)))?;
        if ace.sid == current_user {
            let read_mask = FILE_GENERIC_READ | GENERIC_READ | GENERIC_ALL;
            current_user_can_read |= ace.mask & read_mask != 0;
            continue;
        }
        if ace.sid == local_system || ace.sid == administrators {
            continue;
        }
        return Err(DiscoveryError::new(
            "descriptor ACL grants access outside the current Windows user and trusted operating-system principals",
        ));
    }
    if !current_user_can_read {
        return Err(DiscoveryError::new(
            "descriptor ACL does not grant read access to the current Windows user",
        ));
    }
    Ok(())
}

#[cfg(windows)]
const fn ace_defect_message(defect: sys::AceDefect) -> &'static str {
    match defect {
        sys::AceDefect::Unreadable => "descriptor ACL contains an unreadable ACE",
        sys::AceDefect::UnsupportedType => "descriptor ACL contains an unsupported ACE type",
        sys::AceDefect::TruncatedAce => "descriptor ACL contains a truncated allow ACE",
        sys::AceDefect::InvalidSid => "descriptor ACL contains an invalid or truncated SID",
    }
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("{0}")]
pub struct DiscoveryError(String);

impl DiscoveryError {
    pub(crate) fn new(message: &'static str) -> Self {
        Self(message.to_owned())
    }

    fn owned(message: String) -> Self {
        Self(message)
    }

    pub(crate) fn io(action: &str, error: std::io::Error) -> Self {
        Self(format!("{action} failed: {error}"))
    }
}

#[cfg(all(test, windows))]
mod windows_tests;

#[cfg(test)]
#[path = "discovery_tests.rs"]
mod discovery_tests;
