//! Native file and folder dialogs, each on its own named thread.
//!
//! A dialog is an OS window `ui-egui` cannot paint with egui. It blocks the
//! thread that shows it, and on Windows it needs COM on that thread, so every
//! [`open`] spawns one thread that shows the dialog and answers once through
//! a channel; the frame loop polls the [`PendingDialog`] and never blocks.
//! The request knows titles, paths and extensions only: what a chosen path
//! means stays with the caller, as the intent a [`DialogSlot`] holds.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

/// Which native dialog to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogKind {
    PickFolder,
    PickFile,
    SaveFile,
}

/// One dialog to show.
#[derive(Debug)]
pub struct DialogRequest {
    /// The dialog thread's name, which the logs carry.
    pub thread: &'static str,
    pub title: &'static str,
    pub kind: DialogKind,
    /// A filter's label and its extensions, without the dot.
    pub filter: Option<(&'static str, &'static [&'static str])>,
    /// Where the dialog starts; ignored unless it is an existing folder.
    pub start_dir: Option<PathBuf>,
    /// The name a save dialog suggests.
    pub file_name: Option<String>,
}

/// How a dialog closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogAnswer {
    /// Closed without a choice.
    Cancelled,
    /// The dialog thread ended without answering (it panicked, or could not
    /// be spawned): no choice will ever come.
    Lost,
    Chosen(PathBuf),
}

/// The answer side of one open dialog. It answers once; a later poll reads
/// [`DialogAnswer::Lost`], so a [`DialogSlot`] drops it on the first answer.
#[derive(Debug)]
pub struct PendingDialog {
    receiver: Receiver<Option<PathBuf>>,
}

impl PendingDialog {
    /// A pending dialog and the sender that answers it: [`open`]'s seam, and
    /// the way a test stands in for the OS dialog.
    #[must_use]
    pub fn channel() -> (Sender<Option<PathBuf>>, Self) {
        let (sender, receiver) = std::sync::mpsc::channel();
        (sender, Self { receiver })
    }

    /// Read the answer without blocking: `None` while the dialog is open.
    fn poll(&self) -> Option<DialogAnswer> {
        match self.receiver.try_recv() {
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(DialogAnswer::Lost),
            Ok(None) => Some(DialogAnswer::Cancelled),
            Ok(Some(path)) => Some(DialogAnswer::Chosen(path)),
        }
    }
}

/// The one dialog a purpose may have open, with the intent it was opened
/// for: what its answer will mean to the caller. Opening while one is open
/// is refused, and the first answer empties the slot before the caller acts
/// on it, so the next open is allowed again.
#[derive(Debug)]
pub struct DialogSlot<T = ()> {
    open: Option<(T, PendingDialog)>,
}

impl<T> Default for DialogSlot<T> {
    fn default() -> Self {
        Self { open: None }
    }
}

impl<T> DialogSlot<T> {
    /// Whether a dialog is open in this slot.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Show `request`'s dialog for `intent`, unless one is already open.
    pub fn open(&mut self, intent: T, request: DialogRequest) {
        if !self.is_open() {
            self.hold(intent, open(request));
        }
    }

    /// Hold `dialog` for `intent`, dropping any dialog held before: its
    /// answer is never read. The test seam, beside [`PendingDialog::channel`].
    pub fn hold(&mut self, intent: T, dialog: PendingDialog) {
        self.open = Some((intent, dialog));
    }

    /// The held dialog's answer and intent, once; `None` while the slot is
    /// empty or the dialog is still open.
    pub fn poll(&mut self) -> Option<(T, DialogAnswer)> {
        let answer = self.open.as_ref()?.1.poll()?;
        let (intent, _) = self.open.take()?;
        Some((intent, answer))
    }
}

/// Show `request`'s dialog on a new thread named `request.thread`. A thread
/// that cannot be spawned is logged and answers [`DialogAnswer::Lost`].
#[must_use]
pub fn open(request: DialogRequest) -> PendingDialog {
    let (sender, pending) = PendingDialog::channel();
    let thread = request.thread;
    let spawned = std::thread::Builder::new()
        .name(thread.into())
        .spawn(move || {
            let _ = sender.send(show(request));
        });
    if let Err(error) = spawned {
        tracing::warn!(target: "quantick::platform", thread, %error, "could not spawn a native dialog thread");
    }
    pending
}

/// Show the dialog on the calling thread, blocking until it closes.
fn show(request: DialogRequest) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(request.title);
    if let Some((label, extensions)) = request.filter {
        dialog = dialog.add_filter(label, extensions);
    }
    if let Some(start) = request.start_dir.filter(|start| start.is_dir()) {
        dialog = dialog.set_directory(start);
    }
    if let Some(name) = request.file_name {
        dialog = dialog.set_file_name(name);
    }
    match request.kind {
        DialogKind::PickFolder => dialog.pick_folder(),
        DialogKind::PickFile => dialog.pick_file(),
        DialogKind::SaveFile => dialog.save_file(),
    }
}

#[cfg(test)]
#[path = "dialog_tests.rs"]
mod dialog_tests;
