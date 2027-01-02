//! Starting the other app.

use std::{
    env,
    io::{self, ErrorKind},
    path::Path,
    process::{Command, Stdio},
    thread,
};

/// Brings the other app to the front. `running` is its process id, if it runs, because
/// starting it again would open a second one. Otherwise this starts the program from the
/// folder that this one is in, as both are when built from source. The error is
/// [`ErrorKind::NotFound`] if it is not there.
///
/// Only a Mac can bring a running app forward. Elsewhere the user switches to it.
pub fn open_app(program: &str, running: Option<u32>) -> io::Result<()> {
    if let Some(process) = running {
        bring_forward(process);
        return Ok(());
    }
    let me = env::current_exe()?;
    start(&me, program)
}

fn start(me: &Path, program: &str) -> io::Result<()> {
    let other = me.with_file_name(format!("{program}{}", env::consts::EXE_SUFFIX));
    if !other.is_file() {
        return Err(ErrorKind::NotFound.into());
    }
    let mut child = Command::new(other).stdin(Stdio::null()).spawn()?;
    // Waited for, so that nothing of it is left behind once it has closed.
    thread::Builder::new()
        .name("fq-other-app".into())
        .spawn(move || drop(child.wait()))?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn bring_forward(process: u32) {
    use objc2::{class, msg_send, msg_send_id, rc::Retained, runtime::AnyObject};

    /// `NSApplicationActivateIgnoringOtherApps`.
    const IGNORING_OTHERS: usize = 1 << 1;
    let Ok(process) = i32::try_from(process) else {
        return;
    };
    // SAFETY: The class method takes a process id and gives the app with it, or nothing.
    let app: Option<Retained<AnyObject>> = unsafe {
        msg_send_id![
            class!(NSRunningApplication),
            runningApplicationWithProcessIdentifier: process
        ]
    };
    if let Some(app) = app {
        // SAFETY: An `NSRunningApplication` takes these options and says whether it could.
        let _: bool = unsafe { msg_send![&app, activateWithOptions: IGNORING_OTHERS] };
    }
}

#[cfg(not(target_os = "macos"))]
fn bring_forward(_: u32) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_is_not_there_is_said_to_be_missing() {
        let me = env::current_exe().unwrap();

        let error = start(&me, "no-such-program").unwrap_err();

        assert_eq!(error.kind(), ErrorKind::NotFound);
    }
}
