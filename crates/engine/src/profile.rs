//! Volume-by-price profiles over a range of bars, and the value area over them. A [`VolumeProfile`]
//! is the exact fold of [`BarFootprint`](crate::BarFootprint) ladders (a `BTreeMap` sum); mixed
//! doublings merge at the coarsest grouping, different base groups refuse (`None`). It caps like a
//! bar, reports itself aggregated, and saturates (untrusted feed).

use std::collections::BTreeMap;

use rust_decimal::Decimal;

use crate::{BarFootprint, FootprintLevel};

/// The value area of a [`VolumeProfile`]: the contiguous row band around the
/// point of control holding the requested volume fraction. All three fields
/// are buckets under the profile's [`group`](VolumeProfile::group), inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueArea {
    /// Point of control: the highest-volume bucket of the profile.
    pub poc: i64,
    /// Value area high: the highest bucket inside the area.
    pub vah: i64,
    /// Value area low: the lowest bucket inside the area.
    pub val: i64,
}

/// The volume-by-price ladder of a range of bars. Obtained from
/// [`VolumeProfile::merge`]; pure data, like the footprint it is folded from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeProfile {
    levels: BTreeMap<i64, FootprintLevel>,
    group: Decimal,
    aggregated: bool,
}

impl VolumeProfile {
    /// Fold `ladders` into one profile at the coarsest input grouping, doubling past `level_cap`
    /// rows. `None` when empty or base groupings differ. Written on top of
    /// [`ProfileFold`](crate::ProfileFold). Panics if `level_cap` is zero.
    #[must_use]
    pub fn merge<'a>(
        ladders: impl IntoIterator<Item = &'a BarFootprint>,
        level_cap: usize,
    ) -> Option<Self> {
        assert!(level_cap > 0, "profile level cap must be positive");
        let mut ladders = ladders.into_iter();
        let first = ladders.next()?;
        // The first ladder's grouping becomes the fold's, so it is never refused, and its base
        // group is positive by `FootprintBuilder`'s construction.
        let mut fold = crate::ProfileFold::new(first.base_group(), level_cap);
        fold.push_ladder(first);
        for ladder in ladders {
            // One ladder on another base grouping and there is no honest
            // profile over the set — answered the moment it is seen, rather
            // than after folding the rest of a range nobody will read.
            if !fold.push_ladder(ladder) {
                return None;
            }
        }
        fold.profile()
    }

    /// The profile these rows, grouping and honesty flag describe. Crate-only: a `VolumeProfile` is
    /// a fold's result and [`ProfileFold`](crate::ProfileFold) is the only fold; exposing this
    /// would allow a second one.
    pub(crate) fn from_parts(
        levels: BTreeMap<i64, FootprintLevel>,
        group: Decimal,
        aggregated: bool,
    ) -> Self {
        Self {
            levels,
            group,
            aggregated,
        }
    }

    /// The ladder, lowest bucket first. Keys are `floor(price / group())`.
    #[must_use]
    pub fn levels(&self) -> &BTreeMap<i64, FootprintLevel> {
        &self.levels
    }

    /// The price width of one row of the profile.
    #[must_use]
    pub fn group(&self) -> Decimal {
        self.group
    }

    /// The lower price bound of `bucket` under the profile's grouping.
    #[must_use]
    pub fn bucket_price(&self, bucket: i64) -> Decimal {
        self.group.saturating_mul(Decimal::from(bucket))
    }

    /// True when this profile is coarser than the bars' base grouping (a capped input or merge).
    /// Consumers must surface this; coarser data is labeled, never silently patched.
    #[must_use]
    pub fn is_aggregated(&self) -> bool {
        self.aggregated
    }

    /// Total traded quantity across the profile. Saturates on overflow.
    #[must_use]
    pub fn total_volume(&self) -> Decimal {
        self.levels
            .values()
            .fold(Decimal::ZERO, |acc, l| acc.saturating_add(l.volume()))
    }

    /// The highest single-row volume — the histogram's full-width row.
    #[must_use]
    pub fn max_level_volume(&self) -> Decimal {
        self.levels
            .values()
            .map(FootprintLevel::volume)
            .max()
            .unwrap_or(Decimal::ZERO)
    }

    /// Order-flow delta of the whole range: `buy - sell`. Saturates.
    #[must_use]
    pub fn total_delta(&self) -> Decimal {
        self.levels.values().fold(Decimal::ZERO, |acc, l| {
            acc.saturating_add(l.buy).saturating_sub(l.sell)
        })
    }

    /// Point of control: the bucket with the highest total volume. Ties break
    /// toward the **lowest** bucket, the same rule as
    /// [`BarFootprint::poc`](crate::BarFootprint::poc).
    #[must_use]
    pub fn poc(&self) -> Option<i64> {
        let mut best: Option<(i64, Decimal)> = None;
        for (&bucket, level) in &self.levels {
            let volume = level.volume();
            match best {
                Some((_, best_volume)) if volume <= best_volume => {}
                _ => best = Some((bucket, volume)),
            }
        }
        best.map(|(bucket, _)| bucket)
    }

    /// The narrowest printed-row band around the POC holding `fraction` of the volume (Sierra/CQG:
    /// grow toward the larger next pair, empties 0, tie down; a gap jumps to the next printed row).
    /// VAH/VAL are always printed rows; `None` when empty; `fraction >= 1` covers every printed row.
    #[must_use]
    pub fn value_area(&self, fraction: Decimal) -> Option<ValueArea> {
        let poc = self.poc()?;
        let rows: Vec<(i64, Decimal)> = self
            .levels
            .iter()
            .map(|(&bucket, level)| (bucket, level.volume()))
            .collect();
        // The POC came from these same rows; position lookup cannot fail.
        let poc_idx = rows.iter().position(|&(bucket, _)| bucket == poc)?;

        // Volume printed at exactly `bucket`, zero when nothing traded there.
        let vol_at = |bucket: i64| -> Decimal {
            rows.binary_search_by_key(&bucket, |&(b, _)| b)
                .map(|idx| rows[idx].1)
                .unwrap_or(Decimal::ZERO)
        };

        let target = self.total_volume().saturating_mul(fraction);
        let mut lo = poc_idx;
        let mut hi = poc_idx;
        let mut captured = rows[poc_idx].1;

        while captured < target && (lo > 0 || hi + 1 < rows.len()) {
            let above_exhausted = hi + 1 >= rows.len();
            let pair_above = if above_exhausted {
                Decimal::ZERO
            } else {
                vol_at(rows[hi].0 + 1).saturating_add(vol_at(rows[hi].0 + 2))
            };
            let pair_below = if lo == 0 {
                Decimal::ZERO
            } else {
                vol_at(rows[lo].0 - 1).saturating_add(vol_at(rows[lo].0 - 2))
            };
            let take_below = if lo == 0 {
                false
            } else if above_exhausted {
                true
            } else {
                pair_below >= pair_above
            };

            if take_below {
                if pair_below == Decimal::ZERO {
                    // Both buckets of the pair are inside a gap: this side was chosen only because
                    // the other is exhausted, so jump to the next printed row rather than crawling
                    // the price axis.
                    lo -= 1;
                    captured = captured.saturating_add(rows[lo].1);
                } else {
                    let edge = rows[lo].0;
                    for want in [edge - 1, edge - 2] {
                        if lo > 0 && rows[lo - 1].0 == want {
                            lo -= 1;
                            captured = captured.saturating_add(rows[lo].1);
                            if captured >= target {
                                break;
                            }
                        }
                        // `want` not printed: a gap bucket adds nothing and
                        // is not an edge; keep scanning the pair.
                    }
                }
            } else if pair_above == Decimal::ZERO {
                // Mirror of the gap jump below.
                hi += 1;
                captured = captured.saturating_add(rows[hi].1);
            } else {
                let edge = rows[hi].0;
                for want in [edge + 1, edge + 2] {
                    if hi + 1 < rows.len() && rows[hi + 1].0 == want {
                        hi += 1;
                        captured = captured.saturating_add(rows[hi].1);
                        if captured >= target {
                            break;
                        }
                    }
                }
            }
        }

        Some(ValueArea {
            poc,
            vah: rows[hi].0,
            val: rows[lo].0,
        })
    }
}

/// `bucket / 2^shift`, floored — the exact fold that lands a finer ladder's
/// bucket in the coarser grouping. A shift past the integer width collapses
/// every bucket to row 0 (or -1 below zero), which is where `floor` sends it.
pub(crate) fn fold_bucket(bucket: i64, shift: u32) -> i64 {
    if shift >= i64::BITS - 1 {
        if bucket < 0 { -1 } else { 0 }
    } else {
        bucket.div_euclid(1i64 << shift)
    }
}

#[cfg(test)]
#[path = "profile_tests.rs"]
mod profile_tests;
