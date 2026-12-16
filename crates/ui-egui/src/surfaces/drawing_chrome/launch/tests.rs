use super::*;
use crate::surfaces::drawing_chrome::InspectorTab;
use eframe::egui;

#[test]
fn six_values_are_captured_once_and_applied_at_the_owner_phase() {
    let input = DrawingChromeLaunch::capture(|name| {
        Some(
            match name {
                "QUANTICK_DRAWING_INSPECTOR_TAB" => " coordinates ",
                "QUANTICK_DRAWING_INSPECTOR_POS" => " -4, 200.5 ",
                "QUANTICK_CONTEXT_BAR_POS" => "0,-8",
                _ => "1",
            }
            .into(),
        )
    });
    let mut owner = super::super::new_owner();
    let mut chrome = super::super::borrow(&mut owner);
    chrome.queue_launch(input);
    assert!(
        !chrome.manager.open && !chrome.shared.open && !chrome.state().scenario.note_requested()
    );
    chrome.apply_launch();
    assert!(chrome.manager.open && chrome.shared.open && chrome.state().scenario.note_requested());
    assert!(matches!(
        chrome.state().inspector.tab,
        InspectorTab::Coordinates
    ));
    assert_eq!(
        chrome.state().inspector.remembered_position(),
        Some([-4.0, 200.5])
    );
    assert_eq!(
        chrome.view.bar.bar.manual_position(),
        Some(egui::pos2(0.0, -8.0))
    );
    chrome.set_manager_open(false);
    chrome.emit(super::super::Intent::InspectorOpen(false));
    chrome.note_text_note_placed();
    chrome.apply_launch();
    assert!(
        !chrome.manager.open && !chrome.shared.open && !chrome.state().scenario.note_requested()
    );
}

#[test]
fn rejected_tab_warning_waits_for_apply_and_is_emitted_once() {
    use std::io::Write;
    use std::sync::{Arc, Mutex};
    #[derive(Clone)]
    struct Log(Arc<Mutex<Vec<u8>>>);
    impl Write for Log {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let writer = Log(bytes.clone());
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let input = DrawingChromeLaunch::capture(|name| {
            (name == "QUANTICK_DRAWING_INSPECTOR_TAB").then(|| " unknown ".into())
        });
        let mut owner = super::super::new_owner();
        let mut chrome = super::super::borrow(&mut owner);
        chrome.queue_launch(input);
        assert!(
            bytes.lock().unwrap().is_empty(),
            "capture precedes tracing in production"
        );
        chrome.apply_launch();
        chrome.apply_launch();
    });
    let log = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
    assert_eq!(log.matches("unknown drawing inspector tab").count(), 1);
    assert!(log.contains("unknown"));
}

#[test]
fn note_timestamp_binding_preserves_the_selected_slot() {
    assert_eq!(
        NotePlacement::point(
            scenario::NotePlacement {
                slot: 55,
                price: 1.0
            },
            Some(123)
        ),
        quantick_drawings::ChartPoint::at_time(55.5, 1.0, Some(123))
    );
}
