//! A native message box, for what must be said when no window can say it.

/// Show `text` as an error under `title`, blocking the calling thread until it
/// is dismissed. Windows only: a no-op on every other target.
pub fn show_error(title: &str, text: &str) {
    #[cfg(windows)]
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(title)
        .set_description(text)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
    #[cfg(not(windows))]
    let _ = (title, text);
}
