use super::OwnerFault;

#[test]
fn an_owner_fault_displays_the_owners_sentence_verbatim() {
    let fault = OwnerFault::new("The tab has closed");
    assert_eq!(fault.to_string(), "The tab has closed");
    assert_eq!(fault.sentence(), "The tab has closed");
}
