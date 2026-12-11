//! Writing a command's data to stdout.
//!
//! The document views -- `tasks`, `report` and `doctor` -- are meant to be
//! piped, and a reader that stops early closes the pipe. That is its decision,
//! not a failure of the command, so it ends the run successfully instead of
//! panicking: `bureau report | head -20` prints twenty lines and says nothing
//! more.

use std::io::{self, ErrorKind, Write};

use crate::Result;

/// Write `text` to stdout, treating a reader that has gone as success.
///
/// # Errors
///
/// Whatever the write failed with, other than a closed pipe: a full disk or a
/// stream in a state it cannot be written to is still the command's problem.
pub fn stdout(text: &str) -> Result<()> {
    write(&mut io::stdout().lock(), text)
}

/// Write `text` to `out`, ignoring a closed pipe.
fn write(out: &mut impl Write, text: &str) -> Result<()> {
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        // The reader asked for less than the whole text and closed the pipe.
        // Nothing is wrong on this side, and there is no one left to tell.
        Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(()),
        written => written.map_err(Into::into),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{self, Write};

    use super::write;

    /// A writer whose every call fails with one kind of error.
    struct Failing(io::ErrorKind);

    impl Write for Failing {
        fn write(&mut self, _buffer: &[u8]) -> io::Result<usize> {
            Err(io::Error::from(self.0))
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::from(self.0))
        }
    }

    #[test]
    fn a_closed_pipe_is_not_an_error() {
        // `bureau report | less` that gives up on the pipe, or any reader that
        // stops early: the run is over, and it did what was asked of it.
        assert!(write(&mut Failing(io::ErrorKind::BrokenPipe), "data").is_ok());
    }

    #[test]
    fn another_write_error_is_reported() {
        assert!(write(&mut Failing(io::ErrorKind::PermissionDenied), "data").is_err());
    }
}
