use super::*;

/// Tokens are file stems: lower-case, digits and hyphens, so the name
/// in a preset is the name on disk on every filesystem.
#[test]
fn tokens_are_portable_file_stems() {
    for clip in CLIPS {
        assert!(
            !clip.token.is_empty()
                && clip
                    .token
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
            "{:?} is not a portable stem",
            clip.token
        );
        assert!(
            clip.category != SoundCategory::System,
            "a clip is never filed under the platform's own heading"
        );
    }
}

/// An id resolves to the row it names and to nothing else.
#[test]
fn ids_round_trip_through_tokens() {
    for id in ClipId::all() {
        assert_eq!(ClipId::from_token(id.clip().token), Some(id));
    }
    assert_eq!(ClipId::from_token("missing"), None);
}
