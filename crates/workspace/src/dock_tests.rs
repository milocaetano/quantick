use super::*;

#[test]
fn a_new_dock_shows_the_strip_with_no_tab_open() {
    let dock = Dock::new();
    assert!(dock.visible());
    assert_eq!(dock.tab(), None);
}

#[test]
fn selecting_toggles_between_open_and_collapsed() {
    let mut dock = Dock::new();
    dock.select(DockTab::Trading);
    assert_eq!(dock.tab(), Some(DockTab::Trading));
    // A second click on the open tab collapses; nothing else opens.
    dock.select(DockTab::Trading);
    assert_eq!(dock.tab(), None);
    // Switching tabs is one click, not collapse-then-open.
    dock.select(DockTab::Trading);
    dock.select(DockTab::Trades);
    assert_eq!(dock.tab(), Some(DockTab::Trades));
}

#[test]
fn open_tab_reveals_a_hidden_dock() {
    let mut dock = Dock::new();
    dock.toggle_visible();
    assert!(!dock.visible());
    dock.open_tab(DockTab::Session);
    assert!(dock.visible());
    assert_eq!(dock.tab(), Some(DockTab::Session));
}

#[test]
fn widths_are_remembered_per_tab_within_the_model_range() {
    let mut dock = Dock::new();
    dock.remember_width(DockTab::Trading, 500.0);
    assert_eq!(dock.width(DockTab::Trading), DOCK_MAX_WIDTH);
    dock.remember_width(DockTab::Trades, 10.0);
    assert_eq!(dock.width(DockTab::Trades), DOCK_MIN_WIDTH);
    dock.remember_width(DockTab::Session, 300.0);
    assert_eq!(dock.width(DockTab::Session), 300.0);
}

#[test]
fn an_old_l2_or_bubbles_tab_opens_no_dock_tab() {
    assert_eq!(DockTab::from_saved(SavedDockTab::L2), None);
    assert_eq!(DockTab::from_saved(SavedDockTab::Bubbles), None);
    for tab in DockTab::ALL {
        if let Some(saved) = tab.saved() {
            assert_eq!(DockTab::from_saved(saved), Some(tab));
        }
    }
}

#[test]
fn every_tab_has_strip_metadata() {
    for tab in DockTab::ALL {
        assert!(!tab.id().is_empty());
        assert!(!tab.title().is_empty());
        assert!(!tab.hover_text().is_empty());
    }
}
