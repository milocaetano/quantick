use super::*;
use quantick_stores::{
    bubble_look::BubbleLook,
    bubble_presets::{BubblePresetFile, PresetSource, embedded},
};

#[test]
fn whole_preset_pages_cover_custom_names_and_refuse_stale_or_invalid_continuations() {
    let mut presets = embedded();
    let template = presets.presets[0].clone();
    for index in 0..150 {
        let mut preset = template.clone();
        preset.name = format!("custom {index:03}");
        presets.presets.push(preset);
    }
    let expected: Vec<_> = presets
        .presets
        .iter()
        .map(|preset| preset.name.clone())
        .collect();
    let mut look = BubbleLook::open(
        (presets, PresetSource::Embedded, None),
        &mut quantick_orderflow::HeatmapConfig::default(),
    );
    let mut input = ListInput {
        tab_id: WireU64::new(1),
        pane_id: WireU64::new(2),
        offset: WireU64::new(0),
        limit: 64,
        revision: None,
    };
    let mut names = Vec::new();
    loop {
        let result = page(&input, &look).unwrap();
        assert!(result.names.len() <= 64);
        names.extend(result.names);
        let Some(next) = result.next_offset else {
            break;
        };
        input.offset = next;
        input.revision = Some(result.revision);
    }
    assert_eq!(names, expected);
    input.offset = WireU64::new(1);
    input.revision = None;
    assert!(page(&input, &look).is_err());
    input.offset = WireU64::new(u64::MAX);
    assert!(page(&input, &look).is_err());
    input.offset = WireU64::new(0);
    input.limit = 0;
    assert!(page(&input, &look).is_err());
    input.limit = 65;
    assert!(page(&input, &look).is_err());
    input.limit = 1;
    let result = page(&input, &look).unwrap();
    input.offset = result.next_offset.unwrap();
    input.revision = Some(result.revision);
    look.reload(
        (embedded(), PresetSource::Embedded, None),
        &mut quantick_orderflow::HeatmapConfig::default(),
    );
    assert!(page(&input, &look).is_err());
}

/// A presets file that lacks the shipped looks still lists them, and the
/// revision and the total count them.
#[test]
fn a_page_lists_the_shipped_looks_a_presets_file_lacks() {
    let mut file = BubblePresetFile::default();
    let mut mine = embedded().presets[0].clone();
    "mine".clone_into(&mut mine.name);
    file.upsert(mine);
    let look = BubbleLook::open(
        (file, PresetSource::Embedded, None),
        &mut quantick_orderflow::HeatmapConfig::default(),
    );
    let mut input = ListInput {
        tab_id: WireU64::new(1),
        pane_id: WireU64::new(2),
        offset: WireU64::new(0),
        limit: 2,
        revision: None,
    };
    let first = page(&input, &look).unwrap();
    assert_eq!(first.names, ["mine", "mini index regions"]);
    assert_eq!(first.total, WireU64::new(3));
    input.offset = first.next_offset.unwrap();
    input.revision = Some(first.revision);
    assert_eq!(page(&input, &look).unwrap().names, ["Crypto default"]);
}
