//! Native file and folder dialogs, each on its own named thread.
//!
//! A dialog is an OS window `app` cannot paint with egui. It blocks the
//! thread that shows it, and on Windows it needs COM on that thread, so every
//! [`open`] spawns one thread that shows the dialog and answers once through
//! a channel; the frame loop polls the [`PendingDialog`] and never blocks.
//! The request knows titles, paths and extensions only: what a chosen path
//! means stays with the caller.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

/// Which native dialog to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogKind {
    PickFolder,
    PickFile,
    SaveFile,
}

/// One dialog to show: its thread name (the logs name it), title and kind,
/// plus the optional filter, start folder and suggested file name.
#[derive(Debug, Clone)]
pub struct DialogRequest {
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

/// What a [`PendingDialog`] has to say this frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogPoll {
    /// Still open.
    Pending,
    /// Closed without a choice.
    Cancelled,
    /// The dialog thread ended without answering (it panicked, or could not
    /// be spawned): no choice will ever come.
    Lost,
    Chosen(PathBuf),
}

/// The answer side of one open dialog. It answers a terminal poll once; the
/// caller drops it then, and a later poll reads [`DialogPoll::Lost`].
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

    /// Read the answer without blocking.
    #[must_use]
    pub fn poll(&self) -> DialogPoll {
        match self.receiver.try_recv() {
            Err(TryRecvError::Empty) => DialogPoll::Pending,
            Err(TryRecvError::Disconnected) => DialogPoll::Lost,
            Ok(None) => DialogPoll::Cancelled,
            Ok(Some(path)) => DialogPoll::Chosen(path),
        }
    }
}

/// Show `request`'s dialog on a new thread named `request.thread`. A thread
/// that cannot be spawned is logged and polls as [`DialogPoll::Lost`].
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
mod tests {
    use super::*;

    #[test]
    fn a_pending_dialog_answers_by_what_its_thread_sent() {
        let chosen = PathBuf::from("chosen");
        for (row, answer, expected) in [
            ("cancelled", Some(None), DialogPoll::Cancelled),
            (
                "chosen",
                Some(Some(chosen.clone())),
                DialogPoll::Chosen(chosen),
            ),
            ("lost", None, DialogPoll::Lost),
        ] {
            let (sender, pending) = PendingDialog::channel();
            assert_eq!(pending.poll(), DialogPoll::Pending, "{row}: before");
            match answer {
                Some(answer) => sender.send(answer).unwrap(),
                None => drop(sender),
            }
            assert_eq!(pending.poll(), expected, "{row}: the answer");
        }
    }

    #[test]
    fn a_dialog_answers_once_and_reads_lost_after() {
        let (sender, pending) = PendingDialog::channel();
        sender.send(None).unwrap();
        drop(sender);
        assert_eq!(pending.poll(), DialogPoll::Cancelled);
        assert_eq!(pending.poll(), DialogPoll::Lost);
    }
}
