use super::*;

/// Each built-in profile is found by its name, and nothing else is.
#[test]
fn a_built_in_profile_is_found_by_its_name() {
    for (name, profile) in HeatColours::ALL
        .iter()
        .map(|look| (look.config_name(), look.profile()))
    {
        assert_eq!(HeatProfile::built_in(name), Some(profile));
    }
    // A file that names `default` keeps the look it was written for.
    assert_eq!(
        HeatProfile::built_in("default"),
        Some(COLOURFUL_HEAT_PROFILE)
    );
    assert_eq!(HeatProfile::default(), BLUISH_HEAT_PROFILE);
    assert_eq!(HeatProfile::built_in("Calm"), None);
    assert_eq!(HeatProfile::built_in(""), None);
}

/// Cuts are shares strictly between 0 and 1, each above the one before.
#[test]
fn band_cuts_must_rise_inside_the_book() {
    let calm: [f64; 15] = std::array::from_fn(|index| BLUISH_HEAT_PROFILE.band_ranks.share(index));
    assert_eq!(BandRanks::new(calm), Ok(BLUISH_HEAT_PROFILE.band_ranks));
    let mut flat = calm;
    flat[4] = flat[3];
    assert_eq!(
        BandRanks::new(flat),
        Err(BandRanksError::NotRising { band: 5 })
    );
    let mut whole = calm;
    whole[14] = 1.0;
    assert_eq!(
        BandRanks::new(whole),
        Err(BandRanksError::OutOfRange {
            band: 15,
            share: 1.0
        })
    );
}

/// Every profile's cuts rise, each a share of the book.
#[test]
fn every_profile_cuts_the_book_in_rising_shares() {
    for (name, profile) in HeatColours::ALL
        .iter()
        .map(|look| (look.name(), look.profile()))
    {
        let shares: Vec<f64> = profile.band_ranks.shares().collect();
        assert!(shares.windows(2).all(|pair| pair[0] < pair[1]), "{name}");
        assert!(shares.iter().all(|share| (0.0..1.0).contains(share)));
    }
}
