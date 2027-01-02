//! Starting the other app.

use std::{
    env,
    io::{self, ErrorKind},
    path::Path,
    process::{Command, Stdio},
    thread,
};

/// Starts a program that is in the same folder as this one, as both are when built from
/// source. The error is [`ErrorKind::NotFound`] if it is not there.
///
/// It only starts one. A copy that already runs is asked to come to the front by its own
/// means, because starting it again would open a second one.
pub fn open_app(program: &str) -> io::Result<()> {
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
