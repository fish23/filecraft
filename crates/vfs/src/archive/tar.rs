//! Streaming TAR walker (D-07): one pass over any `Read`, never the whole archive in memory.
//! Headers are checked with the harvested `fc_tar::tar_header_ok`; v7, ustar (prefix), GNU long
//! names (`L`/`K`), base-256 numbers and pax `path`/`linkpath`/`size`/`mtime` are understood.
//! Names stay raw bytes. Metadata records are bounded; no input makes it panic or loop.

use std::io::{self, Read};

use filecraft_model::{ErrorCode, FcError};

const BLOCK: usize = 512;
/// Largest GNU long-name or pax record accepted.
const MAX_META_RECORD: u64 = 1 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    File,
    Dir,
    Symlink,
    Hardlink,
    Other,
}

#[derive(Clone, Debug)]
pub struct Member {
    pub path: Vec<u8>,
    pub kind: Kind,
    pub size: u64,
    pub mtime_ns: Option<i128>,
    pub mode: u32,
    pub link: Vec<u8>,
    /// Offset of the data from the start of the TAR stream.
    pub data_offset: u64,
}

pub enum Flow {
    Continue,
    Stop,
}

/// A byte source that can skip forward cheaply (seek) or by reading (compressed streams).
pub trait Source: Read {
    fn skip(&mut self, n: u64) -> io::Result<()>;
}

/// Bounds for one walk.
#[derive(Clone, Copy)]
pub struct WalkLimits {
    pub max_members: u64,
    pub max_metadata_bytes: u64,
}

fn limit(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::LimitExceeded, msg)
}

fn damaged(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::InvalidParams, msg)
}

fn trim(f: &[u8]) -> &[u8] {
    let end = f.iter().position(|&b| b == 0).unwrap_or(f.len());
    &f[..end]
}

/// Octal (padded with spaces/NULs) or GNU base-256 (positive only).
fn number(f: &[u8]) -> Option<u64> {
    if let Some((&first, rest)) = f.split_first()
        && first & 0x80 != 0
    {
        if first & 0x40 != 0 {
            return None; // negative
        }
        let mut v = u64::from(first & 0x3f);
        for &b in rest {
            v = v.checked_mul(256)?.checked_add(u64::from(b))?;
        }
        return Some(v);
    }
    let s: Vec<u8> = f.iter().copied().filter(|&b| b != 0 && b != b' ').collect();
    if s.is_empty() {
        return Some(0);
    }
    let mut v = 0u64;
    for b in s {
        if !(b'0'..=b'7').contains(&b) {
            return None;
        }
        v = v.checked_mul(8)?.checked_add(u64::from(b - b'0'))?;
    }
    Some(v)
}

/// `secs[.fraction]` of a pax `mtime` in nanoseconds.
fn pax_time(v: &[u8]) -> Option<i128> {
    let s = std::str::from_utf8(v).ok()?;
    let (neg, s) = s.strip_prefix('-').map_or((false, s), |r| (true, r));
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    if int.is_empty() || !int.bytes().all(|b| b.is_ascii_digit()) || !frac.bytes().all(|b| b.is_ascii_digit()) || int.len() > 15 {
        return None;
    }
    let secs: i128 = int.parse().ok()?;
    let mut ns: i128 = 0;
    for (i, d) in frac.bytes().take(9).enumerate() {
        ns += i128::from(d - b'0') * 10i128.pow(8 - u32::try_from(i).ok()?);
    }
    let t = secs * 1_000_000_000 + ns;
    Some(if neg { -t } else { t })
}

#[derive(Default)]
struct Pax {
    path: Option<Vec<u8>>,
    link: Option<Vec<u8>>,
    size: Option<u64>,
    mtime: Option<i128>,
}

fn parse_pax(mut data: &[u8], into: &mut Pax) -> Result<(), FcError> {
    while !data.is_empty() {
        let sp = data.iter().position(|&b| b == b' ').ok_or_else(|| damaged("damaged pax record"))?;
        let len: usize = std::str::from_utf8(&data[..sp]).ok().and_then(|s| s.parse().ok()).ok_or_else(|| damaged("damaged pax length"))?;
        if len <= sp + 1 || len > data.len() {
            return Err(damaged("damaged pax length"));
        }
        let rec = data[sp + 1..len].strip_suffix(b"\n").ok_or_else(|| damaged("damaged pax record"))?;
        let eq = rec.iter().position(|&b| b == b'=').ok_or_else(|| damaged("damaged pax record"))?;
        let (k, v) = (&rec[..eq], &rec[eq + 1..]);
        match k {
            b"path" => into.path = Some(v.to_vec()),
            b"linkpath" => into.link = Some(v.to_vec()),
            b"size" => into.size = Some(std::str::from_utf8(v).ok().and_then(|s| s.parse().ok()).ok_or_else(|| damaged("damaged pax size"))?),
            b"mtime" => into.mtime = pax_time(v),
            _ => {}
        }
        data = &data[len..];
    }
    Ok(())
}

/// Reads exactly `buf.len()` bytes; `Ok(false)` on a clean EOF before the first byte.
fn read_block<R: Read + ?Sized>(r: &mut R, buf: &mut [u8]) -> Result<bool, FcError> {
    let mut got = 0;
    while got < buf.len() {
        match r.read(&mut buf[got..]) {
            Ok(0) if got == 0 => return Ok(false),
            Ok(0) => return Err(damaged("the archive ends inside a header")),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(super::io_to_fc(&e, "read archive")),
        }
    }
    Ok(true)
}

fn padding(size: u64) -> u64 {
    (BLOCK as u64 - size % BLOCK as u64) % BLOCK as u64
}

/// Walks the members. `on` gets each member and a reader limited to its data; whatever it does
/// not read is skipped. Returns how many members were seen.
pub fn walk<S: Source>(src: &mut S, limits: WalkLimits, mut on: impl FnMut(&Member, &mut dyn Read) -> Result<Flow, FcError>) -> Result<u64, FcError> {
    let mut h = [0u8; BLOCK];
    let mut pos: u64 = 0;
    let mut members = 0u64;
    let mut meta_bytes = 0u64;
    let mut pax = Pax::default();
    let mut long_name: Option<Vec<u8>> = None;
    let mut long_link: Option<Vec<u8>> = None;
    loop {
        if !read_block(src, &mut h)? {
            if pos == 0 {
                return Err(damaged("not a TAR archive (empty)"));
            }
            return Ok(members); // EOF at a block boundary without an end marker: accepted
        }
        pos += BLOCK as u64;
        if h.iter().all(|&b| b == 0) {
            return Ok(members);
        }
        if !fc_tar::tar_header_ok(&h) {
            return Err(damaged(if pos == BLOCK as u64 {
                "not a TAR archive".to_owned()
            } else {
                format!("damaged TAR header at offset {}", pos - BLOCK as u64)
            }));
        }
        let typeflag = h[156];
        let header_size = number(&h[124..136]).ok_or_else(|| damaged("damaged TAR size"))?;
        if matches!(typeflag, b'L' | b'K' | b'x' | b'g') {
            if header_size > MAX_META_RECORD {
                return Err(limit("TAR name or pax record too large"));
            }
            meta_bytes += header_size;
            if meta_bytes > limits.max_metadata_bytes {
                return Err(limit("TAR metadata exceeds the limit"));
            }
            let mut body = vec![0u8; usize::try_from(header_size).unwrap_or(0)];
            if !body.is_empty() && !read_block(src, &mut body)? {
                return Err(damaged("the archive ends inside a record"));
            }
            src.skip(padding(header_size)).map_err(|e| super::io_to_fc(&e, "read archive"))?;
            pos += header_size + padding(header_size);
            match typeflag {
                b'L' => long_name = Some(trim(&body).to_vec()),
                b'K' => long_link = Some(trim(&body).to_vec()),
                b'x' => parse_pax(&body, &mut pax)?,
                _ => parse_pax(&body, &mut Pax::default())?, // global: validated, not applied
            }
            continue;
        }
        members += 1;
        if members > limits.max_members {
            return Err(limit(format!("the archive has more than {} entries", limits.max_members)));
        }
        let p = std::mem::take(&mut pax);
        let size = p.size.unwrap_or(header_size);
        let ustar = &h[257..263] == b"ustar\0";
        let base = trim(&h[0..100]);
        let joined = if ustar && !trim(&h[345..500]).is_empty() { [trim(&h[345..500]), b"/", base].concat() } else { base.to_vec() };
        let path = p.path.or(long_name.take()).unwrap_or(joined);
        let link = p.link.or(long_link.take()).unwrap_or_else(|| trim(&h[157..257]).to_vec());
        meta_bytes += (path.len() + link.len()) as u64;
        if meta_bytes > limits.max_metadata_bytes {
            return Err(limit("TAR metadata exceeds the limit"));
        }
        let kind = match typeflag {
            b'0' | 0 | b'7' if path.ends_with(b"/") => Kind::Dir,
            b'0' | 0 | b'7' => Kind::File,
            b'1' => Kind::Hardlink,
            b'2' => Kind::Symlink,
            b'5' => Kind::Dir,
            _ => Kind::Other,
        };
        let mtime_ns = p.mtime.or_else(|| number(&h[136..148]).map(|s| i128::from(s) * 1_000_000_000));
        let mode = number(&h[100..108]).and_then(|m| u32::try_from(m & 0o7777).ok()).unwrap_or(0o644);
        let data_size = if matches!(kind, Kind::Dir | Kind::Symlink | Kind::Hardlink) { 0 } else { size };
        let member = Member { path, kind, size: data_size, mtime_ns, mode, link, data_offset: pos };
        let mut data = (&mut *src).take(size);
        let flow = on(&member, &mut data)?;
        let left = data.limit();
        if let Flow::Stop = flow {
            return Ok(members);
        }
        src.skip(left + padding(size)).map_err(|e| super::io_to_fc(&e, "read archive"))?;
        pos += size + padding(size);
    }
}

/// Builds a TAR stream (ustar, GNU long names when needed) — for pack (FC-PACK-01).
pub struct Writer<W: io::Write> {
    out: W,
}

impl<W: io::Write> Writer<W> {
    pub fn new(out: W) -> Self {
        Writer { out }
    }

    fn header(&mut self, name: &[u8], size: u64, typeflag: u8, link: &[u8], mtime: u64, mode: u32) -> io::Result<()> {
        if name.len() > 100 {
            let mut body = name.to_vec();
            body.push(0);
            self.header(b"././@LongLink", body.len() as u64, b'L', b"", 0, 0o644)?;
            self.out.write_all(&body)?;
            self.out.write_all(&vec![0u8; usize::try_from(padding(body.len() as u64)).unwrap_or(0)])?;
        }
        if link.len() > 100 {
            let mut body = link.to_vec();
            body.push(0);
            self.header(b"././@LongLink", body.len() as u64, b'K', b"", 0, 0o644)?;
            self.out.write_all(&body)?;
            self.out.write_all(&vec![0u8; usize::try_from(padding(body.len() as u64)).unwrap_or(0)])?;
        }
        let mut h = [0u8; BLOCK];
        let n = name.len().min(100);
        h[..n].copy_from_slice(&name[..n]);
        let oct = |f: &mut [u8], v: u64| {
            let s = format!("{v:0w$o}", w = f.len() - 1);
            if s.len() < f.len() {
                f[..s.len()].copy_from_slice(s.as_bytes());
            } else {
                // GNU base-256 for values that do not fit in octal
                f.fill(0);
                f[0] = 0x80;
                let bytes = v.to_be_bytes();
                let l = f.len();
                f[l - 8..].copy_from_slice(&bytes);
            }
        };
        oct(&mut h[100..108], u64::from(mode & 0o7777));
        oct(&mut h[108..116], 0);
        oct(&mut h[116..124], 0);
        oct(&mut h[124..136], size);
        oct(&mut h[136..148], mtime);
        h[156] = typeflag;
        let l = link.len().min(100);
        h[157..157 + l].copy_from_slice(&link[..l]);
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        h[148..156].fill(b' ');
        let sum: u64 = h.iter().map(|&b| u64::from(b)).sum();
        let s = format!("{sum:06o}\0 ");
        h[148..156].copy_from_slice(s.as_bytes());
        self.out.write_all(&h)
    }

    pub fn dir(&mut self, name: &[u8], mtime: u64, mode: u32) -> io::Result<()> {
        let mut n = name.to_vec();
        if !n.ends_with(b"/") {
            n.push(b'/');
        }
        self.header(&n, 0, b'5', b"", mtime, mode)
    }

    pub fn symlink(&mut self, name: &[u8], target: &[u8], mtime: u64) -> io::Result<()> {
        self.header(name, 0, b'2', target, mtime, 0o777)
    }

    /// A file of exactly `size` bytes read from `data`.
    pub fn file(&mut self, name: &[u8], size: u64, mtime: u64, mode: u32, data: &mut dyn Read) -> io::Result<()> {
        self.header(name, size, b'0', b"", mtime, mode)?;
        let copied = io::copy(&mut data.take(size), &mut self.out)?;
        if copied != size {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the file changed size while packing"));
        }
        self.out.write_all(&vec![0u8; usize::try_from(padding(size)).unwrap_or(0)])
    }

    pub fn finish(mut self) -> io::Result<W> {
        self.out.write_all(&[0u8; 2 * BLOCK])?;
        Ok(self.out)
    }
}
