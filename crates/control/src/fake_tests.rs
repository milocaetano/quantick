use super::*;

fn full_session() -> TrustedSession {
    TrustedSession {
        principal_id: PrincipalId::from_bytes([2; 16]),
        connection_id: ConnectionId::from_bytes([3; 16]),
        client_name: "reference client".to_owned(),
        granted_permissions: BTreeSet::from([
            PermissionId::new("observe").unwrap(),
            PermissionId::new("fake.write").unwrap(),
        ]),
    }
}

#[test]
fn revision_conflict_does_not_change_state() {
    let instance = InstanceId::from_bytes([1; 16]);
    let mut host = FakeHost::new(instance.clone()).unwrap();
    {
        let connection = host.connect(full_session());
        let mut client = FakeClient::new(instance, connection);
        let mut invocation = FakeInvocation::try_new(COUNTER_SET, json!({"value": 8})).unwrap();
        invocation.expected_revisions = vec![ModuleRevision {
            module_id: ModuleId::new("fake").unwrap(),
            revision: WireU64::new(9),
        }];
        invocation.idempotency_key = Some(IdempotencyKey::new("set-8").unwrap());
        assert!(matches!(
            client.invoke(invocation).outcome,
            ResponseOutcome::Failure { error }
                if error.code.as_str() == codes::REVISION_CONFLICT
        ));
    }
    assert_eq!(host.counter(), 0);
    assert_eq!(host.fake_revision(), 0);
}
