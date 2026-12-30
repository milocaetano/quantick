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

/// Write a rendered dump, or fail loudly without writing a byte.
///
/// Never a panic and never a partial write. A caller redirects this over a
/// committed file, and the shell truncates that file before the process starts
/// — so half a document on stdout is a corrupted index the next `git diff`
/// reports as a real change. Either the whole thing lands, or nothing does and
/// the exit code says so.
// Intentional CLI entrypoint exit on --dump-* render/write failure.
#[allow(clippy::exit)]
pub fn emit(rendered: Result<String, impl std::fmt::Display>) {
    use std::io::Write as _;

    // A windowed build starts with no console, even when typed in a shell.
    // Only here: a window attached to that shell would end with it.
    attach_parent();
    let markdown = match rendered {
        Ok(markdown) => markdown,
        Err(error) => {
            eprintln!("quantick-app: cannot render the dump: {error}");
            std::process::exit(1);
        }
    };
    // `print!` swallows the write error and panics on a broken pipe, which
    // would leave a truncated committed index behind an exit code of 0 — the
    // opposite of what this function promises.
    let mut stdout = std::io::stdout();
    if let Err(error) = stdout
        .write_all(markdown.as_bytes())
        .and_then(|()| stdout.flush())
    {
        eprintln!("quantick-app: cannot write the dump: {error}");
        std::process::exit(1);
    }
}
