//! Where the local time zone comes from on Linux: `TZ` like glibc reads it, else `/etc/localtime`.

use std::ffi::OsStr;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use crate::tz::TimeZone;

fn read_tzif(path: &Path) -> Option<TimeZone> {
    let mut buf = Vec::new();
    std::fs::File::open(path).ok()?.take(300 << 10).read_to_end(&mut buf).ok()?;
    TimeZone::from_tzif(&buf)
}

/// The local zone: `TZ` (a zone name under `$TZDIR` or `/usr/share/zoneinfo`, an absolute
/// TZif path, or a POSIX rule; a leading `:` is ignored), else `/etc/localtime`, else UTC.
pub fn local_time_zone() -> TimeZone {
    let tzdir = std::env::var_os("TZDIR").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| PathBuf::from("/usr/share/zoneinfo"));
    zone_from(std::env::var_os("TZ").as_deref(), Path::new("/etc/localtime"), &tzdir)
}

/// [`local_time_zone`] with its inputs given (for tests).
pub fn zone_from(tz: Option<&OsStr>, localtime: &Path, zoneinfo: &Path) -> TimeZone {
    let Some(tz) = tz else { return read_tzif(localtime).unwrap_or_default() };
    let bytes = tz.as_bytes();
    let bytes = bytes.strip_prefix(b":").unwrap_or(bytes);
    if bytes.is_empty() {
        return TimeZone::utc();
    }
    let path = Path::new(OsStr::from_bytes(bytes));
    if path.is_absolute() {
        if let Some(z) = read_tzif(path) {
            return z;
        }
    } else if path.components().all(|c| matches!(c, Component::Normal(_)))
        && let Some(z) = read_tzif(&zoneinfo.join(path))
    {
        return z;
    }
    std::str::from_utf8(bytes).ok().and_then(TimeZone::from_posix).unwrap_or_default()
}
