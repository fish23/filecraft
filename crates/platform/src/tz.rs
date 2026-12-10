//! Local time without a time-zone crate: a reader for compiled zoneinfo files (TZif, RFC 8536,
//! versions 1-4) and for POSIX `TZ` rules, which TZif v2+ also uses after its last transition.
//! Only the UTC offset is needed (panel dates, `DeletionDate` of the XDG trash).
//!
//! Everything here is bounded and never panics on hostile input: a file that does not parse is
//! refused, and callers fall back to UTC.

/// Seconds since 1970-01-01 to the civil date and time `(year, month, day, hour, minute, second)`
/// (H. Hinnant's days-to-civil; proleptic Gregorian, any `i64` day count that fits).
pub fn civil(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    // All of these are in range by construction.
    let small = |v: i64| u32::try_from(v).unwrap_or(0);
    (y, small(m), small(d), small(rem / 3600), small(rem / 60 % 60), small(rem % 60))
}

/// Days since 1970-01-01 of a civil date (inverse of [`civil`]).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn is_leap(y: i64) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

/// When a POSIX rule switches, in local wall time of the zone in effect before the switch.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Day {
    /// `Jn`: day 1..=365, February 29 never counted.
    Julian1(u32),
    /// `n`: day 0..=365, February 29 counted in leap years.
    Julian0(u32),
    /// `Mm.w.d`: weekday `d` (0 = Sunday) of week `w` (5 = last) of month `m`.
    Month { m: u32, w: u32, d: u32 },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Rule {
    day: Day,
    /// Seconds after local midnight; may be negative or past 24 h (TZif v3).
    time: i64,
}

impl Rule {
    /// Local seconds since the epoch at which the rule fires in year `y`.
    fn local_in(self, y: i64) -> i64 {
        let jan1 = days_from_civil(y, 1, 1);
        let day = match self.day {
            Day::Julian1(n) => {
                let n = i64::from(n);
                jan1 + n - 1 + i64::from(is_leap(y) && n >= 60)
            }
            Day::Julian0(n) => jan1 + i64::from(n),
            Day::Month { m, w, d } => {
                let first = days_from_civil(y, m, 1);
                let first_wd = (first + 4).rem_euclid(7); // 1970-01-01 was a Thursday
                let mut day = first + (i64::from(d) - first_wd).rem_euclid(7) + 7 * (i64::from(w) - 1);
                let next_month = if m == 12 { days_from_civil(y + 1, 1, 1) } else { days_from_civil(y, m + 1, 1) };
                while day >= next_month {
                    day -= 7;
                }
                day
            }
        };
        day * 86_400 + self.time
    }
}

/// A POSIX `TZ` value: `std offset [dst [offset] [,start[/time],end[/time]]]`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PosixTz {
    /// Seconds east of UTC (the POSIX sign is inverted on parsing).
    std_offset: i32,
    dst: Option<(i32, Rule, Rule)>,
}

struct Cursor<'a> {
    s: &'a [u8],
    i: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn name(&mut self) -> Option<()> {
        if self.eat(b'<') {
            let start = self.i;
            while self.peek().is_some_and(|c| c != b'>') {
                self.i += 1;
            }
            let len = self.i - start;
            (self.eat(b'>') && len >= 3).then_some(())
        } else {
            let start = self.i;
            while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                self.i += 1;
            }
            (self.i - start >= 3).then_some(())
        }
    }

    fn number(&mut self, max: u32) -> Option<u32> {
        let start = self.i;
        let mut v: u32 = 0;
        while let Some(c) = self.peek().filter(u8::is_ascii_digit) {
            v = v.checked_mul(10)?.checked_add(u32::from(c - b'0'))?;
            self.i += 1;
            if self.i - start > 3 {
                return None;
            }
        }
        (self.i > start && v <= max).then_some(v)
    }

    /// `[+-]hh[:mm[:ss]]` in seconds; `max_h` 24 for offsets, 167 for rule times.
    fn hms(&mut self, max_h: u32) -> Option<i64> {
        let neg = if self.eat(b'-') {
            true
        } else {
            self.eat(b'+');
            false
        };
        let mut secs = i64::from(self.number(max_h)?) * 3600;
        if self.eat(b':') {
            secs += i64::from(self.number(59)?) * 60;
            if self.eat(b':') {
                secs += i64::from(self.number(59)?);
            }
        }
        Some(if neg { -secs } else { secs })
    }

    fn rule(&mut self) -> Option<Rule> {
        let day = if self.eat(b'M') {
            let m = self.number(12)?;
            if m == 0 || !self.eat(b'.') {
                return None;
            }
            let w = self.number(5)?;
            if w == 0 || !self.eat(b'.') {
                return None;
            }
            Day::Month { m, w, d: self.number(6)? }
        } else if self.eat(b'J') {
            let n = self.number(365)?;
            if n == 0 {
                return None;
            }
            Day::Julian1(n)
        } else {
            Day::Julian0(self.number(365)?)
        };
        let time = if self.eat(b'/') { self.hms(167)? } else { 7200 };
        Some(Rule { day, time })
    }
}

impl PosixTz {
    pub fn parse(s: &str) -> Option<PosixTz> {
        let mut c = Cursor { s: s.as_bytes(), i: 0 };
        c.name()?;
        let std_offset = -c.hms(24)?;
        let dst = if c.peek().is_some() {
            c.name()?;
            let dst_offset = match c.peek() {
                Some(b',') | None => std_offset + 3600,
                _ => -c.hms(24)?,
            };
            // A dst name without rules: the POSIX default is US rules; zoneinfo never emits it.
            if !c.eat(b',') {
                return None;
            }
            let start = c.rule()?;
            if !c.eat(b',') {
                return None;
            }
            let end = c.rule()?;
            Some((dst_offset, start, end))
        } else {
            None
        };
        if c.peek().is_some() {
            return None;
        }
        Some(PosixTz { std_offset: i32::try_from(std_offset).ok()?, dst: dst.map(|(o, a, b)| (i32::try_from(o).unwrap_or(0), a, b)) })
    }

    pub fn offset_at(&self, utc: i64) -> i32 {
        let Some((dst_offset, start, end)) = self.dst else { return self.std_offset };
        let (y, ..) = civil(utc.saturating_add(i64::from(self.std_offset)));
        // Start is in standard time, end in daylight time. When start comes after end in the
        // year (southern hemisphere), daylight time spans the new year.
        let on = start.local_in(y) - i64::from(self.std_offset);
        let off = end.local_in(y) - i64::from(dst_offset);
        let in_dst = if on < off { utc >= on && utc < off } else { utc >= on || utc < off };
        if in_dst { dst_offset } else { self.std_offset }
    }
}

/// A time zone: transitions from a TZif file and/or a POSIX rule; UTC when empty.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct TimeZone {
    transitions: Vec<i64>,
    /// Offset (seconds east of UTC) in effect from the transition with the same index.
    offsets: Vec<i32>,
    /// Offset before the first transition.
    initial: i32,
    footer: Option<PosixTz>,
}

/// Largest TZif file accepted (real ones are under 4 KiB).
const MAX_TZIF: usize = 256 << 10;

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn be64(b: &[u8], at: usize) -> Option<i64> {
    Some(i64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

struct Header {
    isutcnt: usize,
    isstdcnt: usize,
    leapcnt: usize,
    timecnt: usize,
    typecnt: usize,
    charcnt: usize,
}

fn header(b: &[u8], at: usize) -> Option<Header> {
    if b.get(at..at + 4)? != b"TZif" {
        return None;
    }
    let n = |k: usize| be32(b, at + 20 + 4 * k).and_then(|v| usize::try_from(v).ok());
    let h = Header { isutcnt: n(0)?, isstdcnt: n(1)?, leapcnt: n(2)?, timecnt: n(3)?, typecnt: n(4)?, charcnt: n(5)? };
    (h.typecnt > 0 && h.typecnt <= 256 && h.timecnt <= MAX_TZIF && h.leapcnt <= MAX_TZIF).then_some(h)
}

impl TimeZone {
    pub fn utc() -> TimeZone {
        TimeZone::default()
    }

    pub fn from_posix(s: &str) -> Option<TimeZone> {
        let p = PosixTz::parse(s)?;
        Some(TimeZone { initial: p.std_offset, footer: Some(p), ..TimeZone::default() })
    }

    /// Parses a TZif file; `None` when it is not one or is damaged.
    pub fn from_tzif(b: &[u8]) -> Option<TimeZone> {
        if b.len() > MAX_TZIF {
            return None;
        }
        let h1 = header(b, 0)?;
        let version = *b.get(4)?;
        let (h, data, wide) = if version >= b'2' {
            let v1_len = h1.timecnt * 5 + h1.typecnt * 6 + h1.charcnt + h1.leapcnt * 8 + h1.isstdcnt + h1.isutcnt;
            let at = 44usize.checked_add(v1_len)?;
            (header(b, at)?, at + 44, true)
        } else {
            (h1, 44, false)
        };
        let tsize = if wide { 8 } else { 4 };
        let mut transitions = Vec::with_capacity(h.timecnt);
        for k in 0..h.timecnt {
            let t = if wide { be64(b, data + k * 8)? } else { i64::from(be32(b, data + k * 4)? as i32) };
            if transitions.last().is_some_and(|&p| t <= p) {
                return None; // must be strictly ascending
            }
            transitions.push(t);
        }
        let idx_at = data + h.timecnt * tsize;
        let types_at = idx_at + h.timecnt;
        let type_offset = |i: usize| -> Option<i32> { be32(b, types_at + i * 6).map(|v| v as i32) };
        let mut offsets = Vec::with_capacity(h.timecnt);
        for k in 0..h.timecnt {
            let i = usize::from(*b.get(idx_at + k)?);
            if i >= h.typecnt {
                return None;
            }
            offsets.push(type_offset(i)?);
        }
        let initial = type_offset(0)?;
        let end = types_at + h.typecnt * 6 + h.charcnt + h.leapcnt * (tsize + 4) + h.isstdcnt + h.isutcnt;
        if end > b.len() {
            return None;
        }
        let footer = if wide {
            let rest = b.get(end..)?;
            let rest = rest.strip_prefix(b"\n")?;
            let close = rest.iter().position(|&c| c == b'\n')?;
            let s = std::str::from_utf8(&rest[..close]).ok()?;
            if s.is_empty() { None } else { Some(PosixTz::parse(s)?) }
        } else {
            None
        };
        Some(TimeZone { transitions, offsets, initial, footer })
    }

    /// Seconds east of UTC at the instant `utc` (seconds since the epoch).
    pub fn offset_at(&self, utc: i64) -> i32 {
        match self.transitions.partition_point(|&t| t <= utc) {
            0 if self.transitions.is_empty() => self.footer.as_ref().map_or(self.initial, |f| f.offset_at(utc)),
            0 => self.initial,
            // RFC 8536 §3.3: the footer rule covers instants after the last transition.
            n if n == self.transitions.len() && self.transitions[n - 1] < utc && self.footer.is_some() => {
                self.footer.as_ref().map_or(0, |f| f.offset_at(utc))
            }
            n => self.offsets[n - 1],
        }
    }

    /// Local civil time of the instant `utc`.
    pub fn local(&self, utc: i64) -> (i64, u32, u32, u32, u32, u32) {
        civil(utc.saturating_add(i64::from(self.offset_at(utc))))
    }
}
