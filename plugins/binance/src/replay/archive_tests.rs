use super::*;

#[test]
fn only_the_published_checksum_passes() {
    let digest = ring::digest::digest(&ring::digest::SHA256, b"abc");
    let good = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD  a.zip\n";
    assert!(check(digest.as_ref(), good).is_ok());
    let cut = ring::digest::digest(&ring::digest::SHA256, b"ab");
    for (case, digest, published) in [
        ("a cut file", cut.as_ref(), good),
        ("an empty checksum", digest.as_ref(), ""),
    ] {
        assert!(
            matches!(check(digest, published), Err(Failure::Checksum)),
            "{case}"
        );
    }
}

#[test]
fn a_listing_names_its_zips_days_and_must_be_whole() {
    let page = "<IsTruncated>false</IsTruncated>\
        <Key>data/x/X-aggTrades-2025-01-01.zip</Key><Size>7340032</Size>\
        <Key>data/x/X-aggTrades-2025-01-01.zip.CHECKSUM</Key>\
        <Key>data/x/X-aggTrades-2025-01-02.zip</Key>";
    let days = listed(page).expect("whole");
    let read: Vec<_> = (days.iter())
        .map(|one| (one.day.as_str(), one.bytes))
        .collect();
    assert_eq!(
        read,
        [("2025-01-01", Some(7_340_032)), ("2025-01-02", None)]
    );
    let cut = page.replace("false", "true");
    assert!(matches!(listed(&cut), Err(Failure::Broken(_))));
}
