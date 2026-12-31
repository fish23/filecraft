//! An open directory and what can be done with one name in it.

use std::fs::File;
use std::io;
use std::mem::offset_of;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsHandle, BorrowedHandle, OwnedHandle};

use windows_sys::Wdk::Storage::FileSystem::{
    FILE_CREATE, FILE_DIRECTORY_FILE, FILE_DISPOSITION_DELETE, FILE_DISPOSITION_POSIX_SEMANTICS, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_IF,
    FILE_OPEN_REPARSE_POINT, FILE_RENAME_POSIX_SEMANTICS, FILE_RENAME_REPLACE_IF_EXISTS, FILE_SYNCHRONOUS_IO_NONALERT, FileDispositionInformation,
    FileDispositionInformationEx, FileLinkInformation, FileRenameInformation, FileRenameInformationEx,
};
use windows_sys::Win32::Foundation::{ERROR_INVALID_FUNCTION, ERROR_INVALID_LEVEL, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_ADD_FILE, FILE_APPEND_DATA, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FILE_BASIC_INFO,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_BOTH_DIR_INFO, FILE_ID_EXTD_DIR_INFO, FILE_ID_INFO, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES,
    FILE_READ_DATA, FILE_STANDARD_INFO, FILE_TRAVERSE, FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA, FileAttributeTagInfo, FileBasicInfo,
    FileIdBothDirectoryInfo, FileIdBothDirectoryRestartInfo, FileIdExtdDirectoryInfo, FileIdExtdDirectoryRestartInfo, FileIdInfo, FileStandardInfo,
    SYNCHRONIZE,
};
use windows_sys::Win32::System::Ioctl::FSCTL_GET_REPARSE_POINT;

use crate::path::{Refused, existing_name, new_name, to_windows};
use crate::sys::{self, Buffer};

const TAG_SYMLINK: u32 = 0xa000_000c;
const TAG_MOUNT_POINT: u32 = 0xa000_0003;
/// Tags with this bit stand for another place (links, junctions, mounted volumes). Without it the
/// file is here, only stored in another way (OneDrive, compression, deduplication).
const TAG_IS_ELSEWHERE: u32 = 0x2000_0000;

const DIR_ACCESS: u32 = FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
const SYNC: u32 = FILE_SYNCHRONOUS_IO_NONALERT;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    File,
    Dir,
    /// A symbolic link, a junction or a mounted volume: leads elsewhere, never entered.
    Link,
}

/// Volume and file number. 128 bits: ReFS uses them all.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Identity {
    pub volume: u64,
    pub file: u128,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Info {
    pub kind: Kind,
    pub size: u64,
    pub allocated: u64,
    /// Nanoseconds since the Unix epoch.
    pub modified_ns: i128,
    /// Any change, also of metadata; programs cannot set it as they set `modified_ns`.
    pub changed_ns: i128,
    /// `FILE_ATTRIBUTE_*` (hidden, system, read-only, offline…).
    pub attributes: u32,
    pub identity: Identity,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Entry {
    pub name: Vec<u16>,
    pub info: Info,
}

/// Inside the `io::Error` of an operation that met a link where it follows none.
#[derive(Debug)]
pub struct LinkRefused;

impl std::fmt::Display for LinkRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a link is not followed")
    }
}

impl std::error::Error for LinkRefused {}

/// Whether an operation failed because the entry is a link ([`LinkRefused`]).
pub fn is_link_refused(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|e| e.is::<LinkRefused>())
}

fn refused(r: Refused) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidFilename, format!("this name or path cannot be used: {r:?}"))
}

fn link_refused() -> io::Error {
    io::Error::other(LinkRefused)
}

fn unix_ns(windows: i64) -> i128 {
    (i128::from(windows) - 116_444_736_000_000_000) * 100
}

fn kind_of(attributes: u32, tag: u32) -> Kind {
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 && tag & TAG_IS_ELSEWHERE != 0 {
        Kind::Link
    } else if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
        Kind::Dir
    } else {
        Kind::File
    }
}

/// Little-endian numbers of the kernel's structures, by the offsets of their fields. Out of range
/// is zero: the kernel's lengths are not trusted with a panic.
struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn u32(&self, at: usize) -> u32 {
        self.0.get(at..at + 4).and_then(|b| b.try_into().ok()).map_or(0, u32::from_le_bytes)
    }

    fn i64(&self, at: usize) -> i64 {
        self.0.get(at..at + 8).and_then(|b| b.try_into().ok()).map_or(0, i64::from_le_bytes)
    }

    fn size(&self, at: usize) -> u64 {
        u64::try_from(self.i64(at)).unwrap_or(0)
    }

    fn u128(&self, at: usize) -> u128 {
        self.0.get(at..at + 16).and_then(|b| b.try_into().ok()).map_or(0, u128::from_le_bytes)
    }
}

/// An error that says "this file system does not know this request", not "no".
fn unknown_request(e: &io::Error) -> bool {
    e.raw_os_error()
        .is_some_and(|c| [ERROR_INVALID_FUNCTION, ERROR_INVALID_LEVEL, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED].contains(&c.cast_unsigned()))
}

fn info_of(file: BorrowedHandle<'_>) -> io::Result<Info> {
    let read = |class, bytes| {
        let mut b = Buffer::new(bytes);
        sys::query(file, class, &mut b).map(|_| b)
    };
    let tag = read(FileAttributeTagInfo, size_of::<FILE_ATTRIBUTE_TAG_INFO>())?;
    let tag = Fields(tag.bytes());
    let attributes = tag.u32(offset_of!(FILE_ATTRIBUTE_TAG_INFO, FileAttributes));
    let basic = read(FileBasicInfo, size_of::<FILE_BASIC_INFO>())?;
    let basic = Fields(basic.bytes());
    let standard = read(FileStandardInfo, size_of::<FILE_STANDARD_INFO>())?;
    let standard = Fields(standard.bytes());
    let id = read(FileIdInfo, size_of::<FILE_ID_INFO>())?;
    let id = Fields(id.bytes());
    Ok(Info {
        kind: kind_of(attributes, tag.u32(offset_of!(FILE_ATTRIBUTE_TAG_INFO, ReparseTag))),
        size: standard.size(offset_of!(FILE_STANDARD_INFO, EndOfFile)),
        allocated: standard.size(offset_of!(FILE_STANDARD_INFO, AllocationSize)),
        modified_ns: unix_ns(basic.i64(offset_of!(FILE_BASIC_INFO, LastWriteTime))),
        changed_ns: unix_ns(basic.i64(offset_of!(FILE_BASIC_INFO, ChangeTime))),
        attributes,
        identity: Identity {
            volume: id.i64(offset_of!(FILE_ID_INFO, VolumeSerialNumber)).cast_unsigned(),
            file: id.u128(offset_of!(FILE_ID_INFO, FileId)),
        },
    })
}

/// The identity of an open file.
pub fn identity(file: BorrowedHandle<'_>) -> io::Result<Identity> {
    info_of(file).map(|i| i.identity)
}

/// Opens the entry itself, never where it leads. A link is refused unless `links`.
///
/// A file that only looks like a link to the file system (`TAG_IS_ELSEWHERE` not set) is opened
/// once more without `FILE_OPEN_REPARSE_POINT`, by its handle, so its driver gives the content;
/// if that ends at another file, it is refused.
fn open_entry(dir: BorrowedHandle<'_>, name: &[u16], access: u32, options: u32, links: bool) -> io::Result<(OwnedHandle, Info)> {
    existing_name(name).map_err(refused)?;
    let access = access | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
    let handle = sys::open_at(dir, name, access, FILE_OPEN, options | SYNC | FILE_OPEN_REPARSE_POINT)?;
    let info = info_of(handle.as_handle())?;
    if info.kind == Kind::Link {
        return if links { Ok((handle, info)) } else { Err(link_refused()) };
    }
    if links || info.attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
        return Ok((handle, info));
    }
    let content = sys::open_at(handle.as_handle(), &[], access, FILE_OPEN, options | SYNC)?;
    let now = info_of(content.as_handle())?;
    if now.identity != info.identity || now.kind == Kind::Link {
        return Err(link_refused());
    }
    Ok((content, now))
}

fn regular((handle, info): (OwnedHandle, Info)) -> io::Result<(File, Info)> {
    if info.kind == Kind::File { Ok((File::from(handle), info)) } else { Err(io::ErrorKind::IsADirectory.into()) }
}

#[derive(Debug)]
pub struct Dir(OwnedHandle);

impl Dir {
    /// Opens a directory by its path in FileCraft's form, as the user goes there: links in the
    /// path are followed.
    pub fn open(path: &[u8]) -> io::Result<Dir> {
        let path = std::ffi::OsString::from_wide(&to_windows(path).map_err(refused)?);
        let file = std::fs::OpenOptions::new().access_mode(DIR_ACCESS).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(path)?;
        let dir = Dir(file.into());
        if dir.info()?.kind == Kind::Dir { Ok(dir) } else { Err(io::ErrorKind::NotADirectory.into()) }
    }

    pub fn try_clone(&self) -> io::Result<Dir> {
        self.0.try_clone().map(Dir)
    }

    pub fn info(&self) -> io::Result<Info> {
        info_of(self.0.as_handle())
    }

    /// The child directory `name`; a link or a mounted volume is refused.
    pub fn open_dir(&self, name: &[u16]) -> io::Result<Dir> {
        // Without FILE_DIRECTORY_FILE, so that a file and a link are told apart below.
        let (handle, info) = open_entry(self.0.as_handle(), name, DIR_ACCESS, 0, false)?;
        if info.kind == Kind::Dir { Ok(Dir(handle)) } else { Err(io::ErrorKind::NotADirectory.into()) }
    }

    /// Makes the directory `name`; an existing entry is `AlreadyExists`.
    pub fn create_dir(&self, name: &[u16]) -> io::Result<()> {
        new_name(name).map_err(refused)?;
        sys::open_at(self.0.as_handle(), name, FILE_READ_ATTRIBUTES | SYNCHRONIZE, FILE_CREATE, FILE_DIRECTORY_FILE | SYNC).map(drop)
    }

    /// Opens a file for reading, with what it is now.
    pub fn open_file(&self, name: &[u16]) -> io::Result<(File, Info)> {
        regular(open_entry(self.0.as_handle(), name, FILE_READ_DATA, 0, false)?)
    }

    /// Makes the new file `name`, for writing and reading; an existing entry is `AlreadyExists`.
    pub fn create_file(&self, name: &[u16]) -> io::Result<File> {
        new_name(name).map_err(refused)?;
        let access = FILE_READ_DATA | FILE_WRITE_DATA | FILE_APPEND_DATA | FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES | SYNCHRONIZE;
        sys::open_at(self.0.as_handle(), name, access, FILE_CREATE, FILE_NON_DIRECTORY_FILE | SYNC | FILE_OPEN_REPARSE_POINT).map(File::from)
    }

    /// Opens `name` for appending only, making it when missing.
    pub fn open_append(&self, name: &[u16]) -> io::Result<File> {
        new_name(name).map_err(refused)?;
        let access = FILE_APPEND_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
        let options = FILE_NON_DIRECTORY_FILE | SYNC | FILE_OPEN_REPARSE_POINT;
        let handle = sys::open_at(self.0.as_handle(), name, access, FILE_OPEN_IF, options)?;
        let info = info_of(handle.as_handle())?;
        if info.kind == Kind::Link { Err(link_refused()) } else { Ok(File::from(handle)) }
    }

    /// Opens the existing file `name` and empties it, only while it is the one examined; `None`
    /// when another file is there now (it is left alone).
    pub fn open_for_overwrite(&self, name: &[u16], examined: Identity) -> io::Result<Option<File>> {
        let access = FILE_WRITE_DATA | FILE_APPEND_DATA | FILE_WRITE_ATTRIBUTES;
        let (file, info) = regular(open_entry(self.0.as_handle(), name, access, 0, false)?)?;
        if info.identity != examined {
            return Ok(None);
        }
        file.set_len(0)?;
        Ok(Some(file))
    }

    /// What `name` is (a link itself, not its target); `None` when there is no such entry.
    pub fn entry(&self, name: &[u16]) -> io::Result<Option<Info>> {
        match open_entry(self.0.as_handle(), name, 0, 0, true) {
            Ok((_, info)) => Ok(Some(info)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Removes the file or link `name`; a directory is `IsADirectory`. The name is free at once
    /// even when another program still reads the file (where the file system can do that).
    pub fn unlink(&self, name: &[u16]) -> io::Result<()> {
        let (handle, info) = open_entry(self.0.as_handle(), name, DELETE, 0, true)?;
        if info.kind == Kind::Dir {
            return Err(io::ErrorKind::IsADirectory.into());
        }
        delete(handle.as_handle())
    }

    /// Removes the directory `name`; `false` when it is not empty.
    pub fn remove_empty_dir(&self, name: &[u16]) -> io::Result<bool> {
        let (handle, info) = open_entry(self.0.as_handle(), name, DELETE, 0, true)?;
        if info.kind != Kind::Dir {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        match delete(handle.as_handle()) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Renames `name` to `to_name` in `to`, in one step. Without `replace` an existing target is
    /// `AlreadyExists`; another volume is `CrossesDevices`.
    pub fn rename(&self, name: &[u16], to: &Dir, to_name: &[u16], replace: bool) -> io::Result<()> {
        new_name(to_name).map_err(refused)?;
        let (handle, _) = open_entry(self.0.as_handle(), name, DELETE, 0, true)?;
        let to = to.0.as_handle();
        let flags = FILE_RENAME_POSIX_SEMANTICS | if replace { FILE_RENAME_REPLACE_IF_EXISTS } else { 0 };
        match sys::set_name(handle.as_handle(), FileRenameInformationEx, flags, to, to_name) {
            // FAT, older servers: the request without flags, which cannot replace an open file.
            Err(e) if unknown_request(&e) => sys::set_name(handle.as_handle(), FileRenameInformation, u32::from(replace), to, to_name),
            done => done,
        }
    }

    /// Gives the file `name` a second name; an existing one is `AlreadyExists`.
    pub fn link(&self, name: &[u16], to: &Dir, to_name: &[u16]) -> io::Result<()> {
        new_name(to_name).map_err(refused)?;
        let (handle, _) = open_entry(self.0.as_handle(), name, FILE_WRITE_ATTRIBUTES, 0, true)?;
        sys::set_name(handle.as_handle(), FileLinkInformation, 0, to.0.as_handle(), to_name)
    }

    /// Where the link `name` leads, as it is written there.
    pub fn read_link(&self, name: &[u16]) -> io::Result<Vec<u16>> {
        let (handle, info) = open_entry(self.0.as_handle(), name, 0, 0, true)?;
        if info.kind != Kind::Link {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let (buffer, len) = sys::control(handle.as_handle(), FSCTL_GET_REPARSE_POINT, 16 << 10)?;
        link_target(&buffer.bytes()[..len.min(buffer.bytes().len())]).ok_or_else(|| io::ErrorKind::Unsupported.into())
    }

    /// Every entry with what it is, read in blocks with one request for many entries.
    pub fn list(&self) -> io::Result<Vec<Entry>> {
        // A handle of its own: the position in the listing belongs to the handle.
        let own = sys::open_at(self.0.as_handle(), &[], DIR_ACCESS, FILE_OPEN, FILE_DIRECTORY_FILE | SYNC)?;
        let volume = self.info()?.identity.volume;
        match list_with(own.as_handle(), volume, true) {
            Err(e) if unknown_request(&e) => list_with(own.as_handle(), volume, false),
            done => done,
        }
    }

    /// Bytes this user can still write, and all, of the volume.
    pub fn space(&self) -> io::Result<(u64, u64)> {
        let b = sys::volume_size(self.0.as_handle())?;
        let f = Fields(b.bytes());
        let unit = u64::from(f.u32(24)) * u64::from(f.u32(28));
        Ok((f.size(8).saturating_mul(unit), f.size(0).saturating_mul(unit)))
    }

    /// Whether entries can be made here. A look ahead only: the operation itself decides.
    pub fn can_add_entries(&self) -> bool {
        sys::open_at(self.0.as_handle(), &[], FILE_ADD_FILE | SYNCHRONIZE, FILE_OPEN, FILE_DIRECTORY_FILE | SYNC).is_ok()
    }

    /// Flushes the directory's entries to the disk (needs the right to add entries).
    pub fn sync(&self) -> io::Result<()> {
        let own = sys::open_at(self.0.as_handle(), &[], FILE_ADD_FILE | SYNCHRONIZE, FILE_OPEN, FILE_DIRECTORY_FILE | SYNC)?;
        File::from(own).sync_all()
    }

    /// Sets this directory's own time of modification (after copying into it).
    pub fn set_modified(&self, unix_ns: i128) -> io::Result<()> {
        let time = i64::try_from(unix_ns.div_euclid(100) + 116_444_736_000_000_000).ok().filter(|t| *t > 0);
        let time = time.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let own = sys::open_at(self.0.as_handle(), &[], FILE_WRITE_ATTRIBUTES | SYNCHRONIZE, FILE_OPEN, FILE_DIRECTORY_FILE | SYNC)?;
        sys::set_modified(own.as_handle(), time)
    }
}

fn delete(file: BorrowedHandle<'_>) -> io::Result<()> {
    match sys::set_flags(file, FileDispositionInformationEx, FILE_DISPOSITION_DELETE | FILE_DISPOSITION_POSIX_SEMANTICS) {
        Err(e) if unknown_request(&e) => sys::set_bool(file, FileDispositionInformation, true),
        done => done,
    }
}

/// `extended`: with 128-bit numbers and the kind of link; else what FAT and older servers know.
fn list_with(dir: BorrowedHandle<'_>, volume: u64, extended: bool) -> io::Result<Vec<Entry>> {
    macro_rules! at {
        ($field:ident) => {
            if extended { offset_of!(FILE_ID_EXTD_DIR_INFO, $field) } else { offset_of!(FILE_ID_BOTH_DIR_INFO, $field) }
        };
    }
    let (mut class, next_class) =
        if extended { (FileIdExtdDirectoryRestartInfo, FileIdExtdDirectoryInfo) } else { (FileIdBothDirectoryRestartInfo, FileIdBothDirectoryInfo) };
    let mut buffer = Buffer::new(64 << 10);
    let mut out = Vec::new();
    while sys::query(dir, class, &mut buffer)? {
        class = next_class;
        let mut rest = buffer.bytes();
        loop {
            let f = Fields(rest);
            let name_len = f.u32(at!(FileNameLength)) as usize;
            let name: Vec<u16> = rest
                .get(at!(FileName)..at!(FileName) + name_len)
                .unwrap_or_default()
                .chunks(2)
                .map(|c| u16::from_le_bytes([c[0], c[c.len() - 1]]))
                .collect();
            let attributes = f.u32(at!(FileAttributes));
            // The older form has the tag where the size of extended attributes otherwise is.
            let tag = f.u32(if extended { offset_of!(FILE_ID_EXTD_DIR_INFO, ReparsePointTag) } else { offset_of!(FILE_ID_BOTH_DIR_INFO, EaSize) });
            let file = if extended { f.u128(at!(FileId)) } else { u128::from(f.i64(at!(FileId)).cast_unsigned()) };
            let dots = matches!(name.as_slice(), [0x2e] | [0x2e, 0x2e]);
            if !dots && !name.is_empty() {
                out.push(Entry {
                    name,
                    info: Info {
                        kind: kind_of(attributes, tag),
                        size: f.size(at!(EndOfFile)),
                        allocated: f.size(at!(AllocationSize)),
                        modified_ns: unix_ns(f.i64(at!(LastWriteTime))),
                        changed_ns: unix_ns(f.i64(at!(ChangeTime))),
                        attributes,
                        identity: Identity { volume, file },
                    },
                });
            }
            let next = f.u32(at!(NextEntryOffset)) as usize;
            match rest.get(next..) {
                Some(more) if next > 0 => rest = more,
                _ => break,
            }
        }
    }
    Ok(out)
}

/// The target in a `REPARSE_DATA_BUFFER` of a symbolic link or a junction: the name for people
/// when there is one, else the kernel's without its `\??\`.
fn link_target(b: &[u8]) -> Option<Vec<u16>> {
    let u16_at = |at: usize| b.get(at..at + 2).map(|x| usize::from(u16::from_le_bytes([x[0], x[1]])));
    let names = match Fields(b).u32(0) {
        TAG_SYMLINK => 20,
        TAG_MOUNT_POINT => 16,
        _ => return None,
    };
    let text = |offset: usize, len: usize| -> Option<Vec<u16>> {
        let raw = b.get(names + offset..names + offset + len)?;
        Some(raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect())
    };
    let shown = text(u16_at(12)?, u16_at(14)?)?;
    if !shown.is_empty() {
        return Some(shown);
    }
    let kernel = text(u16_at(8)?, u16_at(10)?)?;
    let prefix: Vec<u16> = r"\??\".encode_utf16().collect();
    Some(kernel.strip_prefix(prefix.as_slice()).map_or(kernel.clone(), <[u16]>::to_vec))
}
