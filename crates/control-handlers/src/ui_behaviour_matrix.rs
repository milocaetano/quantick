//! The joined UI behaviour matrix: the wire crate's family files, then the
//! `BEHAVIOURS` of each handler module whose manifest row ends
//! `ui: BEHAVIOURS`. The join lives here, beside `retry_matrix` and
//! `schema_documents`, because only this crate can name the handler modules.

use quantick_control_wire::ui_behaviours::FAMILIES;
use quantick_operability::UiBehaviour;
use quantick_operability::registry::{flatten, total};

/// The `BEHAVIOURS` of each family whose manifest row ends `ui: BEHAVIOURS`,
/// in manifest order: rows that dock beside their calls' handlers.
macro_rules! docked_rows {
    ($args:tt $($family:ident {
        wire: $wire:tt, handlers: $handlers:tt, actions: $actions:tt $(, ui: $ui:ident)?
    })*) => {
        const DOCKED: &[&[UiBehaviour]] = &[$($(docked_rows!(@rows $family $ui),)?)*];
    };
    (@rows $family:ident BEHAVIOURS) => {
        crate::$family::BEHAVIOURS
    };
}

crate::control_families!(docked_rows);

/// [`FAMILIES`], then the docked rows.
const EVERY: [&[UiBehaviour]; FAMILIES.len() + DOCKED.len()] = chain(FAMILIES, DOCKED);
const TOTAL: usize = total(&EVERY);
// A static: the joined rows outgrew what a const array may copy.
static JOINED: [UiBehaviour; TOTAL] = flatten(&EVERY);

const fn chain<const N: usize>(
    first: &[&'static [UiBehaviour]],
    then: &[&'static [UiBehaviour]],
) -> [&'static [UiBehaviour]; N] {
    assert!(N == first.len() + then.len(), "the chain holds both lists");
    let mut joined: [&[UiBehaviour]; N] = [&[]; N];
    let mut next = 0;
    while next < N {
        joined[next] = if next < first.len() {
            first[next]
        } else {
            then[next - first.len()]
        };
        next += 1;
    }
    joined
}

/// Every supported UI behaviour, in the order the matrix renders.
///
/// Grouped by what the trader is doing rather than by which registry
/// registered it, because "what can I not do without a mouse" is the
/// question this answers.
pub const UI_BEHAVIOURS: &[UiBehaviour] = &JOINED;

/// The committed contents of `docs/control-plane/ui-behaviour-matrix.md`.
pub fn ui_behaviour_matrix_markdown() -> String {
    quantick_operability::matrix::ui_behaviour_matrix_markdown(UI_BEHAVIOURS)
}

#[cfg(test)]
mod tests {
    use quantick_operability::Mapping;
    use quantick_operability::matrix::GENERATED_MARKER;

    use super::{UI_BEHAVIOURS, ui_behaviour_matrix_markdown};

    fn committed_path() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(std::path::Path::parent)
            .expect("crates/control-handlers sits two levels below the workspace root")
            .join("docs/control-plane/ui-behaviour-matrix.md")
    }

    /// The authoritative check on the document: the committed file is what the
    /// generator emits today, byte for byte.
    #[test]
    fn the_committed_matrix_is_what_the_generator_emits() {
        let path = committed_path();
        let committed = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        assert_eq!(
            committed,
            ui_behaviour_matrix_markdown(),
            "the committed UI behaviour matrix is stale. Regenerate it:\n  \
             cargo run -p quantick-ui-egui -- --dump-ui-behaviour-matrix > \
             docs/control-plane/ui-behaviour-matrix.md"
        );
    }

    /// Every row is legible on its own: an identifier that reads like a
    /// capability id, a title, a reach, and — where it is excluded — a reason
    /// long enough to argue with.
    ///
    /// A generator that dropped a column would still pass the byte comparison
    /// above, because that test regenerates the file it compares against.
    #[test]
    fn every_row_carries_an_identifier_a_title_a_reach_and_a_reason() {
        for behaviour in UI_BEHAVIOURS {
            assert!(
                !behaviour.id.is_empty()
                    && behaviour
                        .id
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c)),
                "behaviour id is not a dotted lowercase identifier: {}",
                behaviour.id
            );
            assert!(!behaviour.title.is_empty(), "{} has no title", behaviour.id);
            assert!(!behaviour.reach.is_empty(), "{} has no reach", behaviour.id);
            if let Mapping::Excluded { reason, .. } = behaviour.mapping {
                assert!(
                    reason.len() > 40,
                    "{}'s exclusion reason is too short to argue with: {reason}",
                    behaviour.id
                );
            }
        }
    }

    /// A family docking its rows by its manifest row's `ui: BEHAVIOURS` joins
    /// them after every family file's rows, each once.
    #[test]
    fn docked_rows_join_after_the_family_files() {
        let files = quantick_operability::registry::total(super::FAMILIES);
        for docked in crate::drawing_object::BEHAVIOURS {
            let at: Vec<usize> = UI_BEHAVIOURS
                .iter()
                .enumerate()
                .filter(|(_, row)| row.id == docked.id)
                .map(|(at, _)| at)
                .collect();
            assert!(
                matches!(at[..], [at] if at >= files),
                "{} sits at {at:?}, not once after the {files} family file rows",
                docked.id
            );
        }
    }

    /// The rendered document carries the marker, the regeneration command and
    /// a row for every behaviour.
    #[test]
    fn the_rendered_matrix_carries_the_marker_and_every_row() {
        let markdown = ui_behaviour_matrix_markdown();
        assert!(markdown.contains(GENERATED_MARKER), "no generated marker");
        assert!(
            markdown.contains("--dump-ui-behaviour-matrix"),
            "the document does not say how to regenerate itself"
        );
        for behaviour in UI_BEHAVIOURS {
            assert!(
                markdown.contains(&format!("| `{}` |", behaviour.id)),
                "{} has no row in the rendered matrix",
                behaviour.id
            );
        }
    }

    /// The tape header's window selector and `chart.tape_view.set` with `file`
    /// are one act, and the row says that flag is what makes them one.
    #[test]
    fn the_tape_window_selector_maps_to_the_tape_view_call() {
        let window = UI_BEHAVIOURS
            .iter()
            .find(|behaviour| behaviour.id == "chart.tape.window")
            .expect("the selector has a row");
        assert!(
            matches!(window.mapping, Mapping::Capabilities(ids) if ids == ["chart.tape_view.set"])
        );
        assert!(window.reach.contains("selector"), "{}", window.reach);
        assert!(window.reach.contains("`file`"), "{}", window.reach);
    }

    /// The toolbar's market button and `tab.market.set` are one act: an
    /// operator reading the matrix finds the capability behind the button, and
    /// is not told the picker is the only door to a market.
    #[test]
    fn the_market_button_maps_to_the_switch_capability() {
        let source = UI_BEHAVIOURS
            .iter()
            .find(|behaviour| {
                matches!(behaviour.mapping, Mapping::Capabilities(ids) if ids.contains(&"tab.market.set"))
            })
            .expect("a row maps tab.market.set");
        assert!(
            source.reach.contains("market button"),
            "{} names the market button: {}",
            source.id,
            source.reach
        );
        let open = UI_BEHAVIOURS
            .iter()
            .find(|behaviour| behaviour.id == "tab.market.open")
            .expect("opening a tab has a row");
        assert!(
            matches!(open.mapping, Mapping::Capabilities(ids) if ids == ["market.palette.open"]),
            "+ and Ctrl+T open the palette, the same door market.palette.open opens"
        );
    }
}
