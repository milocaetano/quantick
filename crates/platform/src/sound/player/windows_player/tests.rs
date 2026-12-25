use std::time::Duration;

use super::*;

/// A shipped alarm clip longer than three seconds, read from the
/// assets `app` embeds rather than copied beside this crate.
const FIXTURE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../shell-runtime/assets/alarms/standard/american-phone.m4a"
));

fn clip(cap: Option<Duration>) -> Clip {
    Clip {
        name: "american-phone",
        bytes: FIXTURE,
        cap,
    }
}

/// How long a source runs, measured by pulling every sample out of it
/// — the ground truth a `total_duration` header can only estimate.
fn measured_length(mut source: Box<dyn rodio::Source + Send>) -> Duration {
    let rate = u64::from(source.sample_rate().get());
    let channels = u64::from(source.channels().get());
    let mut samples: u64 = 0;
    while source.next().is_some() {
        samples += 1;
    }
    Duration::from_secs_f64(samples as f64 / (rate * channels) as f64)
}

/// How far a measured length may sit from the one asked for: the
/// decoder hands out whole frames, and a frame is a few milliseconds.
const SLACK: Duration = Duration::from_millis(50);

/// The cap is a cut, not a hint: a clip asked for two seconds runs two
/// seconds of samples, and one asked for whole runs longer than that.
/// Measured by decoding, on the same `Source` the device would play.
#[test]
fn a_capped_clip_is_cut_where_the_cap_says() {
    let whole = measured_length(cue_source(&clip(None)).expect("decodes"));
    assert!(
        whole > Duration::from_secs(3),
        "the whole clip is longer than the cap under test: {whole:?}"
    );

    let target = Duration::from_secs(2);
    let capped = measured_length(cue_source(&clip(Some(target))).expect("decodes"));
    assert!(
        capped.abs_diff(target) <= SLACK,
        "cut at two seconds, measured {capped:?}"
    );

    // A cap past the end changes nothing.
    let generous =
        measured_length(cue_source(&clip(Some(Duration::from_secs(3_600)))).expect("decodes"));
    assert!(
        generous.abs_diff(whole) <= SLACK,
        "a cap longer than the clip plays it whole: {generous:?} vs {whole:?}"
    );
}

/// Bytes that are not a recording are refused, never handed to the
/// device: the batch reports instead of playing half.
#[test]
fn bytes_that_are_not_a_clip_are_refused() {
    let junk = Clip {
        name: "junk",
        bytes: b"not an mp4 container",
        cap: None,
    };
    assert_eq!(
        cue_source(&junk).err(),
        Some("the alarm clip could not be decoded")
    );
    assert!(decodes(&junk).is_err());
}
