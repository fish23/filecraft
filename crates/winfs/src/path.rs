//! Windows paths and FileCraft's own form of them (docs/PORT-WIN-MAC.md, R2, R3).
//!
//! Inside FileCraft a path is bytes with `/` between names and one root `/`. A Windows path is
//! kept in that form too: `C:\Users\x` is `/C:/Users/x`, `\\server\share\x` is
//! `/UNC/server/share/x` (no drive is called `UNC`), and `/` stands for all the drives. Names
//! are WTF-8: UTF-8, and a lone surrogate (Windows allows it) as its three bytes, so every name
//! survives the way there and back.

/// Why a path or a name was refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refused {
    /// Not absolute, a device (`\\.\`), or a drive without a directory (`C:x`).
    NotAbsolute,
    /// The root of all drives: no directory of Windows.
    AllDrives,
    /// `..`, or a name Windows would read as something else.
    Name,
    /// Bytes that are no WTF-8.
    Encoding,
}

const SLASH: u16 = b'/' as u16;
const BACKSLASH: u16 = b'\\' as u16;
const COLON: u16 = b':' as u16;

/// WTF-8 of UTF-16 that need not be valid.
pub fn encode(wide: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(wide.len());
    for unit in char::decode_utf16(wide.iter().copied()) {
        match unit {
            Ok(c) => out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
            Err(e) => {
                let s = e.unpaired_surrogate();
                out.extend([0xe0 | (s >> 12) as u8, 0x80 | (s >> 6 & 0x3f) as u8, 0x80 | (s & 0x3f) as u8]);
            }
        }
    }
    out
}

/// The UTF-16 of WTF-8. A surrogate pair written as two halves is refused: it is the second form
/// of a name that has one already.
pub fn decode(bytes: &[u8]) -> Result<Vec<u16>, Refused> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    loop {
        let valid = match std::str::from_utf8(rest) {
            Ok(s) => {
                out.extend(s.encode_utf16());
                return Ok(out);
            }
            Err(e) => e.valid_up_to(),
        };
        let (good, bad) = rest.split_at(valid);
        out.extend(std::str::from_utf8(good).map_err(|_| Refused::Encoding)?.encode_utf16());
        let [0xed, b @ 0xa0..=0xbf, c @ 0x80..=0xbf, after @ ..] = bad else { return Err(Refused::Encoding) };
        let unit = 0xd000 | u16::from(b & 0x3f) << 6 | u16::from(c & 0x3f);
        let low = (0xdc00..=0xdfff).contains(&unit);
        if low && valid == 0 && out.last().is_some_and(|p| (0xd800..=0xdbff).contains(p)) {
            return Err(Refused::Encoding);
        }
        out.push(unit);
        rest = after;
    }
}

/// A drive as Windows writes it: a letter and a colon.
fn is_drive(name: &[u16]) -> bool {
    matches!(name, [letter, COLON] if u8::try_from(*letter).is_ok_and(|l| l.is_ascii_alphabetic()))
}

/// FileCraft's form of an absolute Windows path (`C:\…`, `\\server\share\…`, and both with `\\?\`).
pub fn from_windows(wide: &[u16]) -> Result<Vec<u8>, Refused> {
    let wide: Vec<u16> = wide.iter().map(|&u| if u == SLASH { BACKSLASH } else { u }).collect();
    let text = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let (unc, rest) = if let Some(rest) = wide.strip_prefix(text(r"\\?\UNC\").as_slice()) {
        (true, rest)
    } else if let Some(rest) = wide.strip_prefix(text(r"\\?\").as_slice()) {
        (false, rest)
    } else if wide.starts_with(&text(r"\\.\")) {
        return Err(Refused::NotAbsolute);
    } else if let Some(rest) = wide.strip_prefix(text(r"\\").as_slice()) {
        (true, rest)
    } else {
        (false, &wide[..])
    };
    let mut names: Vec<&[u16]> = rest.split(|&u| u == BACKSLASH).collect();
    let mut out = Vec::new();
    if unc {
        if names.len() < 2 || names[0].is_empty() || names[1].is_empty() {
            return Err(Refused::NotAbsolute);
        }
        out.extend_from_slice(b"/UNC");
    } else {
        // `C:` alone is the current directory of that drive, not its root.
        if names.len() < 2 || !is_drive(names[0]) {
            return Err(Refused::NotAbsolute);
        }
        let mut drive = encode(names.remove(0));
        drive.make_ascii_uppercase();
        out.push(b'/');
        out.extend(drive);
    }
    for name in names.into_iter().filter(|n| !n.is_empty() && *n != text(".")) {
        if name == text("..") || name.contains(&0) || name.contains(&COLON) {
            return Err(Refused::Name);
        }
        out.push(b'/');
        out.extend(encode(name));
    }
    Ok(out)
}

/// The Windows path of FileCraft's form, with `\\?\`: Windows then takes it letter by letter, of
/// any length, without giving `CON`, a trailing dot or `..` a meaning.
pub fn to_windows(path: &[u8]) -> Result<Vec<u16>, Refused> {
    let rest = path.strip_prefix(b"/").ok_or(Refused::NotAbsolute)?;
    let names = rest.split(|&b| b == b'/').filter(|n| !n.is_empty() && *n != b".").map(decode).collect::<Result<Vec<_>, _>>()?;
    let Some((first, names)) = names.split_first() else { return Err(Refused::AllDrives) };
    let mut out: Vec<u16> = r"\\?\".encode_utf16().collect();
    let unc = *first == [u16::from(b'U'), u16::from(b'N'), u16::from(b'C')] && names.len() >= 2;
    if !unc && !is_drive(first) {
        return Err(Refused::NotAbsolute);
    }
    out.extend(first);
    for name in names {
        existing_name(name)?;
        out.push(BACKSLASH);
        out.extend(name);
    }
    if names.is_empty() {
        out.push(BACKSLASH); // `C:\`: the root, not the current directory of the drive
    }
    Ok(out)
}

/// Whether `name` can be the name of one entry. `:` would open another stream of a file, `\` and
/// `/` another directory. What Windows itself would not make (`a.`, `NUL`) but another system may
/// have left on the disk is fine here: it can be read, renamed and removed.
pub fn existing_name(name: &[u16]) -> Result<(), Refused> {
    const DOT: u16 = b'.' as u16;
    if matches!(name, [] | [DOT] | [DOT, DOT]) || name.len() > 255 || name.iter().any(|u| [0, SLASH, BACKSLASH, COLON].contains(u)) {
        return Err(Refused::Name);
    }
    Ok(())
}

/// Whether FileCraft may give an entry this name: other programs could not open the refused ones,
/// or would reach something else by them.
pub fn new_name(name: &[u16]) -> Result<(), Refused> {
    existing_name(name)?;
    let forbidden = |u: &u16| *u < 0x20 || u8::try_from(*u).is_ok_and(|b| b"<>\"|?*".contains(&b));
    let trailing = name.last().is_some_and(|u| *u == u16::from(b'.') || *u == u16::from(b' '));
    if name.iter().any(forbidden) || trailing || is_device(name) {
        return Err(Refused::Name);
    }
    Ok(())
}

/// `CON`, `com1.txt`, `NUL .log`: devices, whatever follows the first dot.
fn is_device(name: &[u16]) -> bool {
    let stem = name.split(|&u| u == u16::from(b'.')).next().unwrap_or_default();
    let stem = String::from_utf16_lossy(stem).trim_end_matches(' ').to_ascii_uppercase();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) {
        return true;
    }
    let number = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"));
    number.is_some_and(|n| n.chars().count() == 1 && n.chars().all(|c| c.is_ascii_digit() || "¹²³".contains(c)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn inside(s: &str) -> Result<String, Refused> {
        from_windows(&w(s)).map(|b| String::from_utf8(b).unwrap())
    }

    #[test]
    fn windows_paths_get_one_form() {
        assert_eq!(inside(r"C:\Users\Žofie").unwrap(), "/C:/Users/Žofie");
        assert_eq!(inside(r"c:/Users//x/.\y\").unwrap(), "/C:/Users/x/y");
        assert_eq!(inside(r"C:\").unwrap(), "/C:");
        assert_eq!(inside(r"\\?\C:\a").unwrap(), "/C:/a");
        assert_eq!(inside(r"\\nas\data\a").unwrap(), "/UNC/nas/data/a");
        assert_eq!(inside(r"\\?\UNC\nas\data").unwrap(), "/UNC/nas/data");
        for bad in ["", "a", r"\a", "C:", "C:a", r"\\.\pipe\x", r"\\nas", r"\\nas\", r"\\?\Volume{1}\a", r"1:\a"] {
            assert_eq!(inside(bad), Err(Refused::NotAbsolute), "{bad}");
        }
        for bad in [r"C:\a\..\b", r"C:\a:stream", r"C:\D:\x"] {
            assert_eq!(inside(bad), Err(Refused::Name), "{bad}");
        }
    }

    #[test]
    fn the_way_back_leaves_windows_nothing_to_interpret() {
        let back = |s: &str| to_windows(s.as_bytes()).map(|p| String::from_utf16(&p).unwrap());
        assert_eq!(back("/C:/Users/x").unwrap(), r"\\?\C:\Users\x");
        assert_eq!(back("/C:").unwrap(), r"\\?\C:\");
        assert_eq!(back("/C:/a/NUL").unwrap(), r"\\?\C:\a\NUL");
        assert_eq!(back("/UNC/nas/data/a").unwrap(), r"\\?\UNC\nas\data\a");
        assert_eq!(back("/"), Err(Refused::AllDrives));
        for bad in ["C:/a", "/home/x", "/UNC/nas", ""] {
            assert_eq!(back(bad), Err(Refused::NotAbsolute), "{bad}");
        }
        for bad in ["/C:/a/../b", "/C:/a\\b", "/C:/a:b"] {
            assert_eq!(back(bad), Err(Refused::Name), "{bad}");
        }
    }

    #[test]
    fn every_name_survives_the_way_there_and_back() {
        for name in [vec![0xd800], vec![0xdc00, 0xd800], vec![0x61, 0xd83d, 0x62], w("😀é"), vec![0xdfff, 0x7a]] {
            let bytes = encode(&name);
            assert_eq!(decode(&bytes).unwrap(), name, "{name:x?}");
        }
        assert_eq!(decode(b"\xff"), Err(Refused::Encoding));
        // The two halves of a pair apart: a second spelling of an existing name.
        assert_eq!(decode(b"\xed\xa0\xbd\xed\xb8\x80"), Err(Refused::Encoding));
    }

    #[test]
    fn names_with_a_second_meaning_are_refused() {
        for bad in ["", ".", "..", "a/b", "a\\b", "a:b", "x::$DATA"] {
            assert!(existing_name(&w(bad)).is_err(), "{bad}");
        }
        for left_there in ["a.", "a ", "NUL", "a?"] {
            assert!(existing_name(&w(left_there)).is_ok(), "{left_there}");
            assert!(new_name(&w(left_there)).is_err(), "{left_there}");
        }
        for bad in ["con", "Con.txt", "aux.tar.gz", "COM1", "lpt9.x", "COM¹", "nul .txt", "CONIN$", "a\u{1}"] {
            assert!(new_name(&w(bad)).is_err(), "{bad}");
        }
        for good in ["console", "COM", "COM10", "nul-1", ".git", "a.b", "Žluťoučký kůň.txt"] {
            assert!(new_name(&w(good)).is_ok(), "{good}");
        }
    }
}
