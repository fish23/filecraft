//! Archive VFS (FC-VFS-01/02/03, D-07, D-25, D-27): ZIP, TAR and TAR.GZ read as directories.
//!
//! - An archive is indexed once per identity of its container (dev, inode, size, mtime) and the
//!   index is cached; a changed file is indexed again.
//! - ZIP is read by seeking (central directory, bounded by `fc-zip`). Plain TAR seeks over data.
//!   TAR.GZ is sequential: listing and every read is one bounded pass over the stream.
//! - A nested archive is first copied to a spool file that is unlinked right after creation, so
//!   it never outlives the process; the spool is bounded by `max_temp_bytes`.
//! - Every input is hostile: entry count, metadata, per-entry and total expanded bytes and the
//!   compression ratio are limited; `..` names are dropped, absolute names made relative; the
//!   later of duplicate names wins (as tar extracts). Limits fail closed (`limit_exceeded`).

pub mod tar;
pub mod write;

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::fs::FileExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use filecraft_model::{EntryKind, ErrorCode, FcError};

/// Limits for reading archives (FC-VFS-03). Defaults per D-27.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArchiveLimits {
    /// Archive levels, the outermost counted as 1 (default 5, setting 1..=10).
    pub max_depth: usize,
    pub max_entries: u64,
    /// Names, pax records and the ZIP central directory together.
    pub max_metadata_bytes: u64,
    /// Largest entry read or spooled.
    pub max_entry_bytes: u64,
    /// Bytes one automatic pass (listing a TAR.GZ, reading for a preview) may expand to.
    pub max_total_bytes: u64,
    /// Spool for nested archives, all together.
    pub max_temp_bytes: u64,
    /// Expanded:compressed ratio of a compressed stream (a second signal, not the only guard).
    pub max_ratio: u64,
}

impl Default for ArchiveLimits {
    fn default() -> Self {
        ArchiveLimits {
            max_depth: 5,
            max_entries: 1_000_000,
            max_metadata_bytes: 128 << 20,
            max_entry_bytes: 1 << 30,
            max_total_bytes: 4 << 30,
            max_temp_bytes: 1 << 30,
            max_ratio: 1000,
        }
    }
}

impl ArchiveLimits {
    /// Highest nesting depth the setting allows.
    pub const MAX_DEPTH_SETTING: usize = 10;

    /// The nesting depth, clamped to 1..=10.
    pub fn with_depth(mut self, depth: usize) -> Self {
        self.max_depth = depth.clamp(1, Self::MAX_DEPTH_SETTING);
        self
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArchiveFormat {
    Zip,
    Tar,
    TarGz,
}

/// The format a file name suggests (Enter opens these as directories); content decides later.
pub fn archive_format(name: &[u8]) -> Option<ArchiveFormat> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(b".zip") {
        Some(ArchiveFormat::Zip)
    } else if lower.ends_with(b".tar.gz") || lower.ends_with(b".tgz") {
        Some(ArchiveFormat::TarGz)
    } else if lower.ends_with(b".tar") {
        Some(ArchiveFormat::Tar)
    } else {
        None
    }
}

fn limit(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::LimitExceeded, msg)
}

fn damaged(msg: impl Into<String>) -> FcError {
    FcError::new(ErrorCode::InvalidParams, msg)
}

/// An error carried through `io::Error` so limits survive `Read` layers.
#[derive(Debug)]
struct Carried(FcError);

impl std::fmt::Display for Carried {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.message)
    }
}

impl std::error::Error for Carried {}

fn carry(e: FcError) -> io::Error {
    io::Error::other(Carried(e))
}

/// `io::Error` to `FcError`, unwrapping a carried one.
pub fn io_to_fc(e: &io::Error, what: &str) -> FcError {
    if let Some(c) = e.get_ref().and_then(|i| i.downcast_ref::<Carried>()) {
        return c.0.clone();
    }
    if e.kind() == io::ErrorKind::InvalidData || e.kind() == io::ErrorKind::UnexpectedEof {
        return damaged(format!("{what}: {e}"));
    }
    filecraft_platform::io_error(e, what)
}

fn zip_error(e: &fc_zip::Error) -> FcError {
    if e.is_limit() { limit(e.to_string()) } else { damaged(e.to_string()) }
}

// --- byte sources ---------------------------------------------------------------------------

/// Positional reads over a shared file: many readers, no shared offset.
pub(crate) struct PosReader {
    file: Arc<File>,
    pos: u64,
}

impl PosReader {
    pub(crate) fn new(file: Arc<File>) -> PosReader {
        PosReader { file, pos: 0 }
    }
}

impl Read for PosReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        crate::stop::check().map_err(carry)?;
        let n = self.file.read_at(buf, self.pos)?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for PosReader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let len = self.file.metadata()?.len();
        let next = match to {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::End(d) => len.checked_add_signed(d),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        };
        self.pos = next.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before start"))?;
        Ok(self.pos)
    }
}

impl tar::Source for PosReader {
    fn skip(&mut self, n: u64) -> io::Result<()> {
        self.pos = self.pos.checked_add(n).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "offset overflow"))?;
        Ok(())
    }
}

/// Counts compressed bytes read.
struct Counting<R> {
    inner: R,
    count: Arc<AtomicU64>,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.count.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

/// A gzip stream with a budget of expanded bytes and a ratio check.
struct GzSource {
    inner: flate2::read::MultiGzDecoder<Counting<PosReader>>,
    compressed: Arc<AtomicU64>,
    out: u64,
    budget: Option<u64>,
    ratio: u64,
}

impl GzSource {
    fn new(file: Arc<File>, budget: Option<u64>, ratio: u64) -> GzSource {
        let compressed = Arc::new(AtomicU64::new(0));
        let inner = flate2::read::MultiGzDecoder::new(Counting { inner: PosReader::new(file), count: compressed.clone() });
        GzSource { inner, compressed, out: 0, budget, ratio }
    }
}

impl Read for GzSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.out += n as u64;
        if let Some(b) = self.budget
            && self.out > b
        {
            return Err(carry(limit(format!("the archive expands to more than {b} bytes"))));
        }
        let compressed = self.compressed.load(Ordering::Relaxed);
        if self.out > self.ratio.saturating_mul(compressed).saturating_add(1 << 20) {
            return Err(carry(limit(format!("compression ratio above {}:1 (possible archive bomb)", self.ratio))));
        }
        Ok(n)
    }
}

impl tar::Source for GzSource {
    fn skip(&mut self, n: u64) -> io::Result<()> {
        let got = io::copy(&mut (&mut *self).take(n), &mut io::sink())?;
        if got < n {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the archive ends inside an entry"));
        }
        Ok(())
    }
}

// --- index ----------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub(crate) enum Locator {
    /// A directory implied by deeper names.
    Implicit,
    Zip(usize),
    Tar(u64),
    /// Ordinal of the member in the stream.
    TarGz(u64),
}

#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub path: Vec<u8>,
    pub kind: EntryKind,
    pub size: u64,
    pub mtime_ns: Option<i128>,
    pub mode: Option<u32>,
    pub link: Option<Vec<u8>>,
    pub loc: Locator,
}

impl Item {
    pub fn name(&self) -> &[u8] {
        self.path.rsplit(|&b| b == b'/').next().unwrap_or(&self.path)
    }
}

pub(crate) struct Index {
    pub format: ArchiveFormat,
    pub items: Vec<Item>,
    by_path: HashMap<Vec<u8>, usize>,
    children: HashMap<Vec<u8>, Vec<usize>>,
}

/// Normalizes an entry name: separators collapsed, `.` dropped, leading `/` removed; `..`, NUL
/// or nothing left gives `None`.
pub(crate) fn normalize(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.contains(&0) {
        return None;
    }
    let mut parts: Vec<&[u8]> = Vec::new();
    for c in raw.split(|&b| b == b'/') {
        match c {
            b"" | b"." => {}
            b".." => return None,
            c => parts.push(c),
        }
    }
    (!parts.is_empty()).then(|| parts.join(&b'/'))
}

/// The directory form of a location's entry: `""` for the archive root.
pub fn dir_path(raw: &[u8]) -> Result<Vec<u8>, FcError> {
    if raw.split(|&b| b == b'/').all(|c| c.is_empty() || c == b".") {
        return Ok(Vec::new());
    }
    normalize(raw).ok_or_else(|| FcError::new(ErrorCode::InvalidParams, "archive entry path with `..` or NUL"))
}

fn parent_of(path: &[u8]) -> &[u8] {
    path.iter().rposition(|&b| b == b'/').map_or(&[][..], |i| &path[..i])
}

impl Index {
    fn new(format: ArchiveFormat) -> Index {
        Index { format, items: Vec::new(), by_path: HashMap::new(), children: HashMap::new() }
    }

    fn add(&mut self, item: Item) {
        if let Some(&i) = self.by_path.get(&item.path) {
            // Duplicates: the later one wins; an explicit entry replaces an implied directory.
            self.items[i] = item;
            return;
        }
        let parent = parent_of(&item.path).to_vec();
        if !parent.is_empty() && !self.by_path.contains_key(&parent) {
            self.add(Item { path: parent.clone(), kind: EntryKind::Dir, size: 0, mtime_ns: None, mode: None, link: None, loc: Locator::Implicit });
        }
        let i = self.items.len();
        self.by_path.insert(item.path.clone(), i);
        self.children.entry(parent).or_default().push(i);
        self.items.push(item);
    }

    pub fn get(&self, path: &[u8]) -> Option<&Item> {
        self.by_path.get(path).map(|&i| &self.items[i])
    }

    /// Children of a directory (`""` = root).
    pub fn children(&self, dir: &[u8]) -> Result<Vec<&Item>, FcError> {
        if !dir.is_empty() {
            match self.get(dir) {
                None => return Err(FcError::new(ErrorCode::NotFound, "no such entry in the archive")),
                Some(i) if i.kind != EntryKind::Dir => return Err(FcError::new(ErrorCode::NotADirectory, "not a directory in the archive")),
                Some(_) => {}
            }
        }
        Ok(self.children.get(dir).map(|v| v.iter().map(|&i| &self.items[i]).collect()).unwrap_or_default())
    }

    /// The item and everything below it.
    pub fn subtree(&self, path: &[u8]) -> Vec<&Item> {
        let mut prefix = path.to_vec();
        prefix.push(b'/');
        self.items.iter().filter(|i| i.path == path || i.path.starts_with(&prefix)).collect()
    }

    /// Whether some ancestor of `path` inside the archive is not a directory (a symlink, say):
    /// writing through it could leave the extraction target.
    pub fn through_non_dir(&self, path: &[u8]) -> bool {
        let mut p = parent_of(path);
        while !p.is_empty() {
            if self.get(p).is_some_and(|i| i.kind != EntryKind::Dir) {
                return true;
            }
            p = parent_of(p);
        }
        false
    }
}

fn sniff(file: &File) -> Result<ArchiveFormat, FcError> {
    let mut head = [0u8; 512];
    let mut got = 0;
    while got < head.len() {
        match file.read_at(&mut head[got..], got as u64) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(filecraft_platform::io_error(&e, "read archive")),
        }
    }
    let head = &head[..got];
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        Ok(ArchiveFormat::Zip)
    } else if head.starts_with(&[0x1f, 0x8b]) {
        Ok(ArchiveFormat::TarGz)
    } else if got == 512 && fc_tar::tar_header_ok(head) {
        Ok(ArchiveFormat::Tar)
    } else {
        Err(damaged("not a ZIP, TAR or TAR.GZ archive"))
    }
}

/// Days since 1970-01-01 of a civil date.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// A ZIP's DOS time is wall-clock time of whoever wrote it; read it as local time here.
fn dos_time(t: (u16, u8, u8, u8, u8, u8)) -> Option<i128> {
    static ZONE: std::sync::OnceLock<filecraft_platform::TimeZone> = std::sync::OnceLock::new();
    let (y, mo, d, h, mi, s) = t;
    if !(1..=12).contains(&mo) || d == 0 {
        return None;
    }
    let naive = days_from_civil(i64::from(y), i64::from(mo), i64::from(d)) * 86_400 + i64::from(h) * 3600 + i64::from(mi) * 60 + i64::from(s);
    let off = ZONE.get_or_init(filecraft_platform::local_time_zone).offset_at(naive);
    Some(i128::from(naive - i64::from(off)) * 1_000_000_000)
}

fn zip_limits(l: &ArchiveLimits) -> fc_zip::SeekableLimits {
    fc_zip::SeekableLimits { max_entries: l.max_entries, max_metadata_bytes: l.max_metadata_bytes, max_total_bytes: l.max_total_bytes }
}

fn walk_limits(l: &ArchiveLimits) -> tar::WalkLimits {
    tar::WalkLimits { max_members: l.max_entries, max_metadata_bytes: l.max_metadata_bytes }
}

fn tar_item(m: &tar::Member, loc: Locator) -> Option<Item> {
    let path = normalize(&m.path)?;
    let kind = match m.kind {
        tar::Kind::File => EntryKind::File,
        tar::Kind::Dir => EntryKind::Dir,
        tar::Kind::Symlink => EntryKind::Symlink,
        tar::Kind::Hardlink | tar::Kind::Other => EntryKind::Other,
    };
    let link = matches!(m.kind, tar::Kind::Symlink).then(|| m.link.clone());
    Some(Item { path, kind, size: m.size, mtime_ns: m.mtime_ns, mode: Some(m.mode), link, loc })
}

pub(crate) fn build_index(file: &Arc<File>, limits: &ArchiveLimits) -> Result<Index, FcError> {
    let format = sniff(file)?;
    let mut index = Index::new(format);
    match format {
        ArchiveFormat::Zip => {
            let mut z = fc_zip::SeekableArchive::open(PosReader::new(file.clone()), zip_limits(limits)).map_err(|e| zip_error(&e))?;
            for i in 0..z.len() {
                let Some(name) = z.entry_name(i).map_err(|e| zip_error(&e))? else { continue };
                let Some(path) = normalize(name.as_bytes()) else { continue };
                let is_dir = z.entry_is_dir(i).map_err(|e| zip_error(&e))?.unwrap_or(false);
                let (size, _) = z.entry_sizes(i).map_err(|e| zip_error(&e))?.unwrap_or((0, 0));
                let meta = z.entry_meta(i).map_err(|e| zip_error(&e))?;
                let symlink = meta.is_some_and(|m| m.is_symlink);
                let kind = if is_dir {
                    EntryKind::Dir
                } else if symlink {
                    EntryKind::Symlink
                } else {
                    EntryKind::File
                };
                let link = if symlink { z.read_index(i, 4096).ok().flatten() } else { None };
                index.add(Item {
                    path,
                    kind,
                    size: if is_dir { 0 } else { size },
                    mtime_ns: meta.and_then(|m| m.modified).and_then(dos_time),
                    mode: meta.and_then(|m| m.unix_mode).map(|m| m & 0o7777),
                    link,
                    loc: Locator::Zip(i),
                });
            }
        }
        ArchiveFormat::Tar => {
            let mut src = PosReader::new(file.clone());
            tar::walk(&mut src, walk_limits(limits), |m, _| {
                if let Some(item) = tar_item(m, Locator::Tar(m.data_offset)) {
                    index.add(item);
                }
                Ok(tar::Flow::Continue)
            })?;
        }
        ArchiveFormat::TarGz => {
            let mut src = GzSource::new(file.clone(), Some(limits.max_total_bytes), limits.max_ratio);
            let mut ordinal = 0u64;
            tar::walk(&mut src, walk_limits(limits), |m, _| {
                if let Some(item) = tar_item(m, Locator::TarGz(ordinal)) {
                    index.add(item);
                }
                ordinal += 1;
                Ok(tar::Flow::Continue)
            })?;
        }
    }
    Ok(index)
}

/// Gives `f` a reader of one file entry, bounded by `max` and by `budget` for compressed streams
/// (`None`: an explicit extraction, only the ratio guard applies).
pub(crate) fn read_item<T>(
    file: &Arc<File>,
    item: &Item,
    limits: &ArchiveLimits,
    max: u64,
    budget: Option<u64>,
    f: &mut dyn FnMut(&mut dyn Read) -> Result<T, FcError>,
) -> Result<T, FcError> {
    if item.kind != EntryKind::File && item.kind != EntryKind::Symlink {
        return Err(FcError::new(ErrorCode::InvalidParams, "not a file in the archive"));
    }
    if item.size > max {
        return Err(limit(format!("the entry is larger than {max} bytes")));
    }
    match item.loc {
        Locator::Zip(i) => {
            let mut zl = zip_limits(limits);
            zl.max_total_bytes = max;
            let mut z = fc_zip::SeekableArchive::open(PosReader::new(file.clone()), zl).map_err(|e| zip_error(&e))?;
            let mut r = z.open_entry_index(i, max).map_err(|e| zip_error(&e))?.ok_or_else(|| FcError::new(ErrorCode::NotFound, "entry vanished"))?;
            f(&mut r)
        }
        Locator::Tar(off) => {
            let mut r = PosReader::new(file.clone());
            r.pos = off;
            f(&mut r.take(item.size))
        }
        Locator::TarGz(want) => {
            let mut src = GzSource::new(file.clone(), budget, limits.max_ratio);
            let mut ordinal = 0u64;
            let mut out = None;
            tar::walk(&mut src, walk_limits(limits), |_, data| {
                if ordinal == want {
                    out = Some(f(data));
                    return Ok(tar::Flow::Stop);
                }
                ordinal += 1;
                Ok(tar::Flow::Continue)
            })?;
            out.unwrap_or_else(|| Err(FcError::new(ErrorCode::NotFound, "entry vanished")))
        }
        Locator::Implicit => Err(FcError::new(ErrorCode::InvalidParams, "not a file in the archive")),
    }
}

/// One pass over a TAR.GZ handing chosen members (by ordinal) to `f`.
pub(crate) fn tar_gz_each(
    file: &Arc<File>,
    limits: &ArchiveLimits,
    wanted: &HashMap<u64, usize>,
    f: &mut dyn FnMut(usize, &mut dyn Read) -> Result<(), FcError>,
) -> Result<(), FcError> {
    let mut src = GzSource::new(file.clone(), None, limits.max_ratio);
    let mut ordinal = 0u64;
    let mut left = wanted.len();
    tar::walk(&mut src, walk_limits(limits), |_, data| {
        if let Some(&slot) = wanted.get(&ordinal) {
            f(slot, data)?;
            left -= 1;
            if left == 0 {
                return Ok(tar::Flow::Stop);
            }
        }
        ordinal += 1;
        Ok(tar::Flow::Continue)
    })?;
    Ok(())
}
