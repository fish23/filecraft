//! Starting external programs (FC-OPEN-03): an exact argv, never a shell.

use std::ffi::OsString;
use std::path::PathBuf;

/// A program to start: `argv[0]` is the program, the rest its arguments, each passed as is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub argv: Vec<OsString>,
    /// Working directory; `None` keeps the caller's.
    pub cwd: Option<PathBuf>,
}
