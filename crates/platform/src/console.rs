//! The console of the shell that started this process.

/// Attach to the parent's console, so a program built without one can print to
/// the shell it was typed in.
///
/// Never opens a console: with none to attach to, or one already held, nothing
/// changes. Output redirected to a file, a pipe or `NUL` stays there. A no-op
/// on every other target.
// Win32 console FFI to attach and to keep the redirected handles.
#[allow(unsafe_code)]
pub fn attach_parent() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_UNKNOWN, GetFileType};
        use windows_sys::Win32::System::Console::{
            ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE,
            STD_OUTPUT_HANDLE, SetStdHandle,
        };
        // Attaching may point both slots at the console, redirected or not.
        let held = [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|slot| {
            // SAFETY: the call takes a plain number and touches no memory of ours.
            (slot, unsafe { GetStdHandle(slot) })
        });
        // A missing or stale handle has no file type.
        // SAFETY: the call only queries the handle, and refuses one that is not open.
        let held = held.map(|(slot, handle)| {
            let open = unsafe { GetFileType(handle) } != FILE_TYPE_UNKNOWN;
            (slot, handle, open)
        });
        // SAFETY: the call takes a plain number and touches no memory of ours.
        if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } == 0 {
            return;
        }
        for (slot, handle, open) in held {
            if open {
                // SAFETY: the handle was in this slot and open above, and
                // nothing here closes it.
                unsafe { SetStdHandle(slot, handle) };
            }
        }
    }
}
