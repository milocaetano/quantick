use super::*;
use quantick_control::{
    descriptor::{
        INSTANCE_DESCRIPTOR_HOST, INSTANCE_DESCRIPTOR_TRANSPORT, INSTANCE_DESCRIPTOR_VERSION,
    },
    handshake::{BearerToken, ProtocolVersionRange},
    id::{InstanceId, ProcessNonce},
};
use std::cell::Cell;

fn descriptor(id: u8, published_at: i64) -> InstanceDescriptor {
    InstanceDescriptor {
        descriptor_version: INSTANCE_DESCRIPTOR_VERSION,
        instance_id: InstanceId::from_bytes([id; 16]),
        process_nonce: ProcessNonce::from_bytes([id.wrapping_add(1); 16]),
        process_id: std::process::id(),
        process_started_at_unix_ms: i64::MAX,
        application_version: "0.1.0".to_owned(),
        application_commit: "test".to_owned(),
        protocol_versions: ProtocolVersionRange::new(1, 1).unwrap(),
        transport: INSTANCE_DESCRIPTOR_TRANSPORT.to_owned(),
        host: INSTANCE_DESCRIPTOR_HOST.to_owned(),
        port: 10_000 + u16::from(id),
        bearer_token: BearerToken::from_bytes([id; 32]),
        published_at_unix_ms: published_at,
    }
}

fn scratch(name: &str) -> crate::scratch::ScratchDir {
    let dir = crate::scratch::ScratchDir::new(name);
    set_and_verify_private_directory(dir.path()).unwrap();
    dir
}

#[test]
fn empty_discovery_explains_how_to_create_an_instance() {
    let directory = scratch("empty");
    let report = discover_descriptors_in(&directory).unwrap();
    assert!(report.candidates.is_empty());
    assert_eq!(report.next_steps, vec![NO_INSTANCE_NEXT_STEP]);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn descriptors_are_private_strict_and_deterministically_sorted() {
    let directory = scratch("sorted");
    let later = descriptor(8, 20);
    let earlier_b = descriptor(7, 10);
    let earlier_a = descriptor(6, 10);
    let mut published = Vec::new();
    for item in [&later, &earlier_b, &earlier_a] {
        published.push(publish_descriptor_in(&directory, item).unwrap());
    }
    let report = discover_descriptors_in(&directory).unwrap();
    assert!(report.issues.is_empty());
    let ids = report
        .candidates
        .iter()
        .map(|candidate| candidate.descriptor.instance_id.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        vec![
            later.instance_id,
            earlier_a.instance_id,
            earlier_b.instance_id
        ]
    );
    drop(published);
    assert!(
        discover_descriptors_in(&directory)
            .unwrap()
            .candidates
            .is_empty()
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn malformed_and_oversized_files_are_issues_not_candidates() {
    let directory = scratch("invalid");
    let malformed = directory.join("malformed.json");
    let oversized = directory.join("oversized.json");
    fs::write(&malformed, b"{not-json").unwrap();
    fs::write(&oversized, vec![b'x'; CONTROL_DESCRIPTOR_MAX_BYTES + 1]).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&malformed, fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(&oversized, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let report = discover_descriptors_in(&directory).unwrap();
    assert!(report.candidates.is_empty());
    assert_eq!(report.issues.len(), 2);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn discovery_directory_entry_count_is_bounded() {
    let directory = scratch("bounded");
    let mut published = Vec::new();
    for index in 0..=CONTROL_DISCOVERY_MAX_ENTRIES {
        published.push(
            publish_descriptor_in(
                &directory,
                &descriptor(u8::try_from(index).unwrap(), index as i64 + 1),
            )
            .unwrap(),
        );
    }

    let report = discover_descriptors_in(&directory).unwrap();
    assert_eq!(report.candidates.len(), CONTROL_DISCOVERY_MAX_ENTRIES);
    assert_eq!(
        report.candidates[0].descriptor.published_at_unix_ms,
        CONTROL_DISCOVERY_MAX_ENTRIES as i64 + 1
    );
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.message.contains("only the newest")),
        "the live-descriptor overflow is reported after newest-first ordering"
    );
    drop(published);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn one_live_descriptor_is_found_before_connect_after_one_hundred_stale_entries() {
    let directory = scratch("stale-crowd");
    let mut published = Vec::new();
    for id in 0..100 {
        published.push(
            publish_descriptor_in_with_liveness(
                &directory,
                &descriptor(id, i64::from(id) + 1),
                &|_| true,
            )
            .unwrap(),
        );
    }
    let live = descriptor(200, 10_000);
    published.push(publish_descriptor_in_with_liveness(&directory, &live, &|_| true).unwrap());
    let probes = Cell::new(0);
    let liveness = |descriptor: &InstanceDescriptor| {
        probes.set(probes.get() + 1);
        descriptor.instance_id == live.instance_id
    };

    let report = discover_descriptors_in_with_liveness(&directory, &liveness).unwrap();

    assert_eq!(probes.get(), 101);
    assert_eq!(report.candidates.len(), 1);
    assert_eq!(
        report.candidates[0].descriptor.instance_id,
        live.instance_id
    );
    assert!(report.issues.is_empty());
    assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
    drop(published);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn publication_prunes_descriptors_from_dead_processes() {
    let directory = scratch("publish-prune");
    let stale = descriptor(31, 1);
    let stale_path = stale.file_name();
    let stale_publication =
        publish_descriptor_in_with_liveness(&directory, &stale, &|_| true).unwrap();
    let live = descriptor(32, 2);
    let liveness = |descriptor: &InstanceDescriptor| descriptor.instance_id == live.instance_id;

    let live_publication =
        publish_descriptor_in_with_liveness(&directory, &live, &liveness).unwrap();

    assert!(!directory.join(stale_path).exists());
    assert!(live_publication.path().exists());
    drop(stale_publication);
    drop(live_publication);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn system_probe_rejects_a_reused_process_id() {
    let mut stale = descriptor(41, 1);
    stale.process_started_at_unix_ms = 1;
    assert!(!system_process_is_live(&stale));
}

#[test]
fn system_probe_accepts_the_running_process() {
    let mut running = descriptor(42, 1);
    running.process_started_at_unix_ms = i64::MAX;
    assert!(system_process_is_live(&running));
}

#[cfg(unix)]
#[test]
fn the_effective_user_owns_what_this_process_creates() {
    use std::os::unix::fs::MetadataExt as _;
    let directory = scratch("effective-uid");
    assert_eq!(
        fs::metadata(directory.path()).unwrap().uid(),
        effective_uid()
    );
    fs::remove_dir_all(directory.path()).unwrap();
}
