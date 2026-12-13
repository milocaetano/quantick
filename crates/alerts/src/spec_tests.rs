use super::*;

#[test]
fn a_notification_cues_only_a_catalog_sound() {
    let mut notification = Notification {
        popup: false,
        toast: true,
        sound: None,
        sound_seconds: Some(2),
    };
    assert_eq!(notification.cue(), None, "a silent alert");
    notification.sound = Some("no-such-sound".into());
    assert_eq!(notification.cue(), None, "an unknown token");
    let sound = crate::sound::AlertSound::Beep;
    notification.sound = Some(sound.token().into());
    let cue = crate::sound::Cue::new(sound, Some(2));
    assert_eq!(notification.cue(), Some(cue));
}

/// Native C11: an alert without a message raised an empty toast, so the
/// trader could not tell which alert fired. The notice always names it.
#[test]
fn the_notice_names_the_alert_even_without_a_message() {
    let mut spec = AlertSpec {
        version: FORMAT_VERSION,
        id: AlertId(1),
        name: "C11 value down 101".into(),
        market: crate::MarketRef {
            source: crate::SourceContext::Live {
                feed: "fixture".into(),
            },
            symbol: "TEST".into(),
            aggregation: "tick:10".into(),
        },
        conditions: Vec::new(),
        frequency: Frequency::Once,
        expiration: Expiration::Never,
        message: "  ".into(),
        notification: Notification {
            popup: false,
            toast: true,
            sound: None,
            sound_seconds: None,
        },
    };
    assert_eq!(spec.notice(), "C11 value down 101");
    spec.message = "Price crossed".into();
    assert_eq!(spec.notice(), "C11 value down 101: Price crossed");
}
