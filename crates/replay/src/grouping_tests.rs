use super::*;

#[test]
fn counts_group_their_thousands() {
    assert_eq!(thousands(0), "0");
    assert_eq!(thousands(999), "999");
    assert_eq!(thousands(2_301_455), "2 301 455");
}
