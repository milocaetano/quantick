use super::*;
use quantick_workspace::indicator_document::SavedInput;
use quantick_workspace::workspace_recipe::{DeclaredLayout, PaneRecipe};

fn one(kind: SavedKind) -> SavedIndicator {
    SavedIndicator {
        kind,
        hidden: false,
        mouse_vertical_line: false,
        inputs: Vec::new(),
        plot_styles: Vec::new(),
    }
}

fn script(name: &str) -> SavedIndicator {
    one(SavedKind::Script {
        name: name.to_owned(),
    })
}

fn recipe(layout: DeclaredLayout, sets: &[Vec<SavedIndicator>]) -> WorkspaceRecipe {
    WorkspaceRecipe {
        layout,
        panes: (sets.iter())
            .map(|set| PaneRecipe {
                indicators: set.clone(),
                ..PaneRecipe::default()
            })
            .collect(),
        ..WorkspaceRecipe::default()
    }
}

/// The trader's report first: his workspace holds the CVD under its Pine
/// name, his tab came back without it, and the question named only
/// "cvd.pine" with Enter on the save that took it out.
#[test]
fn each_edit_is_counted_as_what_the_save_does_to_the_workspace() {
    let (cvd, bar) = (|| script("cvd.pine"), || script("force_bar.pine"));
    let ema = || one(SavedKind::native("native.ema"));
    let on = |name: &str, panes: &[usize]| vec![(name.to_owned(), panes.to_vec())];
    let two = |flow, time| recipe(DeclaredLayout::TimeAndFlow, &[flow, time]);
    let tuned = SavedIndicator {
        inputs: vec![SavedInput::Int(9)],
        ..ema()
    };
    let same = SaveEffects::default;
    for (row, saved, held, expected, removes) in [
        (
            "the CVD taken out everywhere",
            two(vec![cvd(), bar()], vec![cvd(), bar()]),
            two(vec![bar()], vec![bar()]),
            SaveEffects {
                removed: on("CVD", &[0, 1]),
                ..same()
            },
            true,
        ),
        (
            "one of two alike taken out",
            two(vec![ema(), ema()], vec![]),
            two(vec![ema()], vec![]),
            SaveEffects {
                removed: on("EMA", &[0]),
                ..same()
            },
            true,
        ),
        (
            "the native and the script of one name, one pane",
            two(vec![cvd(), one(SavedKind::native("native.cvd"))], vec![]),
            two(vec![], vec![]),
            SaveEffects {
                removed: on("CVD", &[0]),
                ..same()
            },
            true,
        ),
        (
            "a retired name read back as its twin",
            two(vec![cvd()], vec![]),
            two(vec![script("cvd.js")], vec![]),
            same(),
            false,
        ),
        (
            "one put in, one retuned",
            two(vec![ema()], vec![]),
            two(vec![tuned], vec![bar()]),
            SaveEffects {
                added: on("Force bar", &[1]),
                changed: on("EMA", &[0]),
                ..same()
            },
            false,
        ),
        (
            "a chart closed",
            two(vec![ema()], vec![]),
            recipe(DeclaredLayout::Flow, &[vec![ema()], vec![]]),
            SaveEffects {
                closed_panes: 1,
                ..same()
            },
            true,
        ),
        (
            "a chart opened",
            recipe(DeclaredLayout::Flow, &[vec![]]),
            two(vec![], vec![]),
            SaveEffects {
                opened_panes: 1,
                ..same()
            },
            false,
        ),
    ] {
        let effects = SaveEffects::of(&held, &saved);
        assert_eq!(effects, expected, "{row}");
        assert_eq!(effects.removes(), removes, "{row}");
    }
}
