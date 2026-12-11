//! Journal records (§5a.2): one JSON object per line followed by its CRC-32, so a torn or
//! damaged record is recognised. Paths are hex of their raw bytes (lossless).

use serde_json::Value;

/// CRC-32 (IEEE 802.3, reflected, as in ZIP and gzip).
pub(crate) fn crc32(data: &[u8]) -> u32 {
    const fn table() -> [u32; 256] {
        let mut t = [0u32; 256];
        let mut i = 0;
        while i < 256 {
            let mut c = i as u32;
            let mut k = 0;
            while k < 8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
                k += 1;
            }
            t[i] = c;
            i += 1;
        }
        t
    }
    const TABLE: [u32; 256] = table();
    let mut c = !0u32;
    for &b in data {
        c = TABLE[((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8);
    }
    !c
}

/// `<json> <crc32 hex>\n`.
pub(crate) fn encode(v: &Value) -> Vec<u8> {
    let body = v.to_string();
    format!("{body} {:08x}\n", crc32(body.as_bytes())).into_bytes()
}

/// One line (without its `\n`) back to its JSON object, if intact.
pub(crate) fn decode(line: &[u8]) -> Option<Value> {
    let space = line.iter().rposition(|&b| b == b' ')?;
    let (body, crc) = (&line[..space], &line[space + 1..]);
    let crc = u32::from_str_radix(std::str::from_utf8(crc).ok()?, 16).ok()?;
    if crc != crc32(body) {
        return None;
    }
    let v: Value = serde_json::from_slice(body).ok()?;
    v.is_object().then_some(v)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Damage {
    None,
    /// Damage at the end only: cut at `valid_len`.
    Tail,
    /// A damaged record with intact ones after it: never cut, needs recovery.
    Middle,
}

pub(crate) struct Scan {
    pub records: Vec<Value>,
    /// Bytes up to the end of the last valid record before any damage.
    pub valid_len: u64,
    pub damage: Damage,
}

/// Reads a journal: records must be intact and numbered `g` = 1, 2, 3, … in order.
pub(crate) fn scan(bytes: &[u8]) -> Scan {
    let mut records = Vec::new();
    let mut pos = 0usize;
    let mut expected = 1u64;
    while pos < bytes.len() {
        let Some(nl) = bytes[pos..].iter().position(|&b| b == b'\n') else {
            // An unterminated last line: a write cut short.
            return Scan { records, valid_len: pos as u64, damage: Damage::Tail };
        };
        let line = &bytes[pos..pos + nl];
        match decode(line).filter(|v| v.get("g").and_then(Value::as_u64) == Some(expected)) {
            Some(v) => {
                records.push(v);
                expected += 1;
                pos += nl + 1;
            }
            None => {
                let rest = &bytes[pos + nl + 1..];
                let intact_after = rest.split(|&b| b == b'\n').any(|l| decode(l).is_some());
                let damage = if intact_after { Damage::Middle } else { Damage::Tail };
                return Scan { records, valid_len: pos as u64, damage };
            }
        }
    }
    Scan { records, valid_len: pos as u64, damage: Damage::None }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const D: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(D[usize::from(b >> 4)] as char);
        s.push(D[usize::from(b & 15)] as char);
    }
    s
}

pub(crate) fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let nib = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    s.as_bytes().chunks(2).map(|p| Some(nib(p[0])? << 4 | nib(p[1])?)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn crc32_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn records_round_trip_and_damage_is_classified() {
        let a = encode(&json!({"g": 1, "op": "x"}));
        let b = encode(&json!({"g": 2, "op": "y"}));
        let all = [a.clone(), b.clone()].concat();
        let s = scan(&all);
        assert_eq!((s.records.len(), s.damage, s.valid_len), (2, Damage::None, all.len() as u64));
        let torn = [&all[..], b"{\"g\":3"].concat();
        assert_eq!(scan(&torn).damage, Damage::Tail);
        let mut mid = all.clone();
        mid[3] ^= 1;
        let s = scan(&mid);
        assert_eq!((s.damage, s.valid_len), (Damage::Middle, 0));
        let mut last = all.clone();
        last[a.len() + 2] ^= 1;
        let s = scan(&last);
        assert_eq!((s.damage, s.valid_len, s.records.len()), (Damage::Tail, a.len() as u64, 1));
        let gap = [a, encode(&json!({"g": 3}))].concat();
        assert_eq!(scan(&gap).damage, Damage::Tail, "a numbering gap at the end is a torn tail");
        assert_eq!(unhex(&hex(b"\x00\xffab")).unwrap(), b"\x00\xffab");
    }
}
