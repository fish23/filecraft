//! What FileCraft asks Windows about itself: drives, processes, the time zone.

use crate::sys;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Drive {
    /// `C`
    pub letter: char,
    /// `NTFS`; empty when unknown (a network drive is not asked: that could take long).
    pub filesystem: String,
    pub read_only: bool,
    pub remote: bool,
}

/// The drives with something in them.
pub fn drives() -> Vec<Drive> {
    const NO_ROOT: u32 = 1;
    const REMOTE: u32 = 4;
    let mask = sys::drive_letters();
    let present = (0..26u8).filter(|i| mask >> i & 1 != 0).map(|i| b'A' + i);
    present
        .filter_map(|letter| {
            let remote = match sys::drive_type(letter) {
                NO_ROOT => return None,
                kind => kind == REMOTE,
            };
            let (filesystem, read_only) = if remote {
                (String::new(), false)
            } else {
                // An empty card reader or DVD drive has a letter, but no volume.
                sys::volume(letter).map(|(name, ro)| (String::from_utf16_lossy(&name), ro)).ok()?
            };
            Some(Drive { letter: char::from(letter), filesystem, read_only, remote })
        })
        .collect()
}

/// Whether the process `pid` runs; one that cannot be asked counts as running.
pub fn process_runs(pid: u32) -> bool {
    sys::process_runs(pid)
}

/// The local time zone as a POSIX `TZ` rule (`<S>-1:00<D>-2:00,M3.5.0/2:00,M10.5.0/3:00`): the
/// rules of this year, Windows keeps those of other years elsewhere.
pub fn posix_time_zone() -> Option<String> {
    let (standard, daylight, rules) = sys::time_zone()?;
    let offset = |west: i32| format!("{}{}:{:02}", if west < 0 { "-" } else { "" }, west.abs() / 60, west.abs() % 60);
    let mut out = format!("<STD>{}", offset(standard));
    if let Some((to_standard, to_daylight)) = rules {
        let rule = |[month, week, day, hour, minute]: [u16; 5]| format!("M{month}.{week}.{day}/{hour}:{minute:02}");
        out += &format!("<DST>{},{},{}", offset(daylight), rule(to_daylight), rule(to_standard));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn this_computer_has_a_system_drive_and_this_process() {
        let drives = super::drives();
        assert!(drives.iter().any(|d| d.letter == 'C' && d.filesystem == "NTFS" && !d.remote && !d.read_only), "{drives:?}");
        assert!(super::process_runs(std::process::id()));
        let mut done = std::process::Command::new("cmd").args(["/c", "exit"]).spawn().unwrap();
        done.wait().unwrap();
        assert!(!super::process_runs(done.id()), "ended, although we still hold it");
        assert!(super::posix_time_zone().unwrap().starts_with("<STD>"));
    }
}
