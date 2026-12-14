use super::*;

#[test]
fn a_retired_id_is_refused_with_its_successors() {
    let refusal = unregistered_capability("workspace.save");
    assert_eq!(refusal.code.as_str(), codes::CAPABILITY_RETIRED);
    assert!(!refusal.retryable);
    assert!(refusal.message.contains("desk.save"), "{}", refusal.message);
    assert_eq!(
        refusal
            .context
            .details
            .expect("successors are in the details")["successors"],
        serde_json::json!(["desk.save", "workspace.save_to"])
    );
}

#[test]
fn any_other_id_is_unknown_with_the_gateway_wording() {
    let refusal = unregistered_capability("paper.order.place");
    assert_eq!(refusal.code.as_str(), codes::CAPABILITY_UNKNOWN);
    assert_eq!(
        refusal.message,
        "capability ID or version is not registered"
    );
    assert!(!refusal.retryable);
    assert!(retired_capability("paper.order.place").is_none());
}
