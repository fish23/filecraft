//! Declared platform capabilities (§1.3): the engine decides by them instead of by OS name.

/// What the current platform backend can guarantee. A missing capability means an explicit
/// error or a documented degraded mode, never a silently weaker security check (FC-SEC-02).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Capabilities {
    /// Opening relative to a directory handle (`openat`).
    pub fd_relative_open: bool,
    /// Kernel-enforced "stay beneath this directory" resolution (Linux `openat2` RESOLVE_BENEATH).
    pub resolve_beneath: bool,
    /// POSIX permission bits.
    pub posix_mode: bool,
    /// Symbolic links can exist and be listed.
    pub symlinks: bool,
    /// File names are compared case-sensitively by the filesystem layer. Without it the sandbox, which compares
    /// names by their bytes, is not available.
    pub case_sensitive: bool,
    /// The system has a trash of its own that takes a path (macOS); otherwise the XDG one is used.
    pub system_trash: bool,
}
