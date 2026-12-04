use super::HistorySettings;
use quantick_sources::history_reach::{HistoryReach, MAX_CAMPAIGN_SPAN_MS};

/// `[history] reach_span_minutes` as the config seeds it.
const SEED: u32 = 300;

/// The window as the config seeds it.
fn seeded() -> HistorySettings {
    HistorySettings {
        progressive_history: true,
        history_reach: HistoryReach::default(),
        history_reach_span_minutes: SEED,
        venue_lead_in: false,
    }
}

/// (row, saved span, saved token, expected span, expected reach)
type RestoreRow = (
    &'static str,
    Option<u32>,
    Option<&'static str>,
    u32,
    HistoryReach,
);

/// (row, live span, live reach, expected saved span, expected saved token)
type SaveRow = (
    &'static str,
    u32,
    HistoryReach,
    Option<u32>,
    Option<&'static str>,
);

#[test]
fn a_saved_history_restores_through_the_span_setter_and_the_legacy_token() {
    // Every row opens onto a trader's pick mid-session, so a kept reach shows.
    let picked = HistoryReach::Hours(7);
    let ceiling = (MAX_CAMPAIGN_SPAN_MS / 60_000) as u32;
    let rows: [RestoreRow; 7] = [
        ("silence keeps span and reach", None, None, SEED, picked),
        (
            "a token reads",
            None,
            Some("hours:4"),
            SEED,
            HistoryReach::Hours(4),
        ),
        (
            "a legacy span reads at the kept span",
            None,
            Some("span"),
            SEED,
            HistoryReach::Hours(5),
        ),
        (
            "a legacy span reads at the saved span",
            Some(90),
            Some("span"),
            90,
            HistoryReach::Hours(2),
        ),
        (
            "an unknown token keeps the reach",
            Some(90),
            Some("fortnight"),
            90,
            picked,
        ),
        ("a zero span clamps up", Some(0), None, 1, picked),
        (
            "a hand-edited span clamps down",
            Some(u32::MAX),
            None,
            ceiling,
            picked,
        ),
    ];
    for (row, span, token, want_span, want_reach) in rows {
        let mut history = HistorySettings {
            history_reach: picked,
            ..seeded()
        };
        history.restore_saved(false, span, token, true);
        assert_eq!(history.history_reach_span_minutes, want_span, "{row}: span");
        assert_eq!(history.history_reach, want_reach, "{row}: reach");
        assert!(
            !history.progressive_history,
            "{row}: progressive is the file's"
        );
        assert!(history.venue_lead_in, "{row}: lead-in is the file's");
    }
}

#[test]
fn a_saved_history_writes_only_what_differs_from_the_seed() {
    let rows: [SaveRow; 3] = [
        (
            "the seed writes nothing",
            SEED,
            HistoryReach::default(),
            None,
            None,
        ),
        (
            "a moved span writes its minutes",
            90,
            HistoryReach::default(),
            Some(90),
            None,
        ),
        (
            "a moved reach writes its token",
            SEED,
            HistoryReach::Hours(4),
            None,
            Some("hours:4"),
        ),
    ];
    for (row, span, reach, want_span, want_token) in rows {
        let history = HistorySettings {
            history_reach_span_minutes: span,
            history_reach: reach,
            ..seeded()
        };
        let (saved_span, saved_token) = history.saved_reach(SEED);
        assert_eq!(saved_span, want_span, "{row}: span");
        assert_eq!(saved_token.as_deref(), want_token, "{row}: token");
    }
}
