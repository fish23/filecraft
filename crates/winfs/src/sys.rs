//! The system calls. Every function here is safe to call: it takes borrowed handles and slices,
//! checks lengths, and owns the buffers it gives to the kernel.
//!
//! The `Nt` calls are used where Win32 only takes whole paths: opening, renaming and linking
//! relative to an open directory.

use std::io;
use std::os::windows::io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};

use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{NtCreateFile, NtQueryVolumeInformationFile, NtSetInformationFile};
use windows_sys::Win32::Foundation::{ERROR_NO_MORE_FILES, HANDLE, NTSTATUS, OBJ_CASE_INSENSITIVE, RtlNtStatusToDosError, UNICODE_STRING};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_NORMAL, FILE_BASIC_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileBasicInfo, GetFileInformationByHandleEx,
    SetFileInformationByHandle,
};
use windows_sys::Win32::System::IO::{DeviceIoControl, IO_STATUS_BLOCK};

/// 8-byte aligned memory for the kernel's variable-length structures.
pub struct Buffer(Vec<u64>);

impl Buffer {
    pub fn new(bytes: usize) -> Buffer {
        Buffer(vec![0; bytes.div_ceil(8)])
    }

    fn len(&self) -> u32 {
        u32::try_from(self.0.len() * 8).unwrap_or(0)
    }

    pub fn bytes(&self) -> &[u8] {
        // SAFETY: the vector owns that many initialised bytes, and `u8` has no alignment.
        unsafe { std::slice::from_raw_parts(self.0.as_ptr().cast(), self.0.len() * 8) }
    }

    fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: as in `bytes`; the borrow is exclusive, and any bytes make valid `u64`s.
        unsafe { std::slice::from_raw_parts_mut(self.0.as_mut_ptr().cast(), self.0.len() * 8) }
    }
}

fn check(status: NTSTATUS) -> io::Result<()> {
    if status >= 0 {
        return Ok(());
    }
    // SAFETY: a pure translation of a number.
    let code = unsafe { RtlNtStatusToDosError(status) };
    Err(io::Error::from_raw_os_error(code.cast_signed()))
}

/// Opens `name` in the directory `dir`; an empty name opens `dir`'s own file again (with other
/// rights or options). Shared with everybody: FileCraft does not lock others out.
pub fn open_at(dir: BorrowedHandle<'_>, name: &[u16], access: u32, disposition: u32, options: u32) -> io::Result<OwnedHandle> {
    let bytes = u16::try_from(name.len() * 2).map_err(|_| io::Error::from(io::ErrorKind::InvalidFilename))?;
    let text = UNICODE_STRING { Length: bytes, MaximumLength: bytes, Buffer: name.as_ptr().cast_mut() };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: dir.as_raw_handle(),
        ObjectName: &text,
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: null(),
        SecurityQualityOfService: null(),
    };
    let mut handle: HANDLE = null_mut();
    let mut io_status = IO_STATUS_BLOCK::default();
    // SAFETY: every pointer is to a live local or to `name`, which outlives the call; the kernel
    // only reads the name although the field is `*mut`. No extended attributes are given.
    check(unsafe {
        NtCreateFile(
            &mut handle,
            access,
            &attributes,
            &mut io_status,
            null(),
            FILE_ATTRIBUTE_NORMAL,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            disposition,
            options,
            null(),
            0,
        )
    })?;
    // SAFETY: the call succeeded, so this is a new handle nobody else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// Fills `buffer` with the information `class` (`FILE_INFO_BY_HANDLE_CLASS`). `false`: there is no
/// more (directory listings).
pub fn query(file: BorrowedHandle<'_>, class: i32, buffer: &mut Buffer) -> io::Result<bool> {
    // SAFETY: the buffer is owned, aligned for every such structure and as long as stated.
    let ok = unsafe { GetFileInformationByHandleEx(file.as_raw_handle(), class, buffer.0.as_mut_ptr().cast(), buffer.len()) };
    if ok != 0 {
        return Ok(true);
    }
    let e = io::Error::last_os_error();
    if e.raw_os_error() == Some(ERROR_NO_MORE_FILES.cast_signed()) { Ok(false) } else { Err(e) }
}

/// `FileFsFullSizeInformation` (7): total, available to the caller and actually free units, then
/// sectors in a unit and bytes in a sector.
pub fn volume_size(file: BorrowedHandle<'_>) -> io::Result<Buffer> {
    let mut buffer = Buffer::new(32);
    let mut io_status = IO_STATUS_BLOCK::default();
    // SAFETY: as in `query`.
    check(unsafe { NtQueryVolumeInformationFile(file.as_raw_handle(), &mut io_status, buffer.0.as_mut_ptr().cast(), buffer.len(), 7) })?;
    Ok(buffer)
}

/// Sets `class` (`FILE_INFORMATION_CLASS`) to 4 bytes of flags.
pub fn set_flags(file: BorrowedHandle<'_>, class: i32, flags: u32) -> io::Result<()> {
    let mut io_status = IO_STATUS_BLOCK::default();
    // SAFETY: a live `u32` with its size. The kernel checks the length against the class.
    check(unsafe { NtSetInformationFile(file.as_raw_handle(), &mut io_status, (&raw const flags).cast(), 4, class) })
}

/// Sets `class` to one byte: a class with a single `BOOLEAN`.
pub fn set_bool(file: BorrowedHandle<'_>, class: i32, value: bool) -> io::Result<()> {
    let value = u8::from(value);
    let mut io_status = IO_STATUS_BLOCK::default();
    // SAFETY: a live byte with its size.
    check(unsafe { NtSetInformationFile(file.as_raw_handle(), &mut io_status, (&raw const value).cast(), 1, class) })
}

/// Sets `class` to `FILE_RENAME_INFORMATION` or `FILE_LINK_INFORMATION` (the same layout): flags
/// (or a `BOOLEAN` in their first byte), the target directory, the length of the name, the name.
pub fn set_name(file: BorrowedHandle<'_>, class: i32, flags: u32, dir: BorrowedHandle<'_>, name: &[u16]) -> io::Result<()> {
    use std::mem::offset_of;
    use windows_sys::Wdk::Storage::FileSystem::FILE_RENAME_INFORMATION as Layout;
    let name_at = offset_of!(Layout, FileName);
    let name_bytes = name.len() * 2;
    // Never shorter than the structure itself, which the kernel asks for.
    let used = (name_at + name_bytes).max(size_of::<Layout>());
    let mut buffer = Buffer::new(used);
    let b = buffer.bytes_mut();
    b[..4].copy_from_slice(&flags.to_le_bytes());
    let root = dir.as_raw_handle().expose_provenance().to_le_bytes();
    b[offset_of!(Layout, RootDirectory)..][..root.len()].copy_from_slice(&root);
    b[offset_of!(Layout, FileNameLength)..][..4].copy_from_slice(&u32::try_from(name_bytes).unwrap_or(u32::MAX).to_le_bytes());
    for (to, unit) in b[name_at..].chunks_mut(2).zip(name) {
        to.copy_from_slice(&unit.to_le_bytes());
    }
    let mut io_status = IO_STATUS_BLOCK::default();
    // SAFETY: the buffer is owned, aligned and at least `used` long; `dir` lives through the call.
    check(unsafe { NtSetInformationFile(file.as_raw_handle(), &mut io_status, buffer.0.as_ptr().cast(), u32::try_from(used).unwrap_or(0), class) })
}

/// Sets the time of the last write (100 ns since 1601); everything else stays.
pub fn set_modified(file: BorrowedHandle<'_>, time: i64) -> io::Result<()> {
    let info = FILE_BASIC_INFO { LastWriteTime: time, ..FILE_BASIC_INFO::default() };
    // SAFETY: a live structure of the class with its size; zero means "leave as it is".
    let ok =
        unsafe { SetFileInformationByHandle(file.as_raw_handle(), FileBasicInfo, (&raw const info).cast(), size_of::<FILE_BASIC_INFO>() as u32) };
    if ok != 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// The answer to a control code that takes no input, and its length.
pub fn control(file: BorrowedHandle<'_>, code: u32, bytes: usize) -> io::Result<(Buffer, usize)> {
    let mut buffer = Buffer::new(bytes);
    let mut got = 0u32;
    // SAFETY: the output buffer is owned and as long as stated; the handle is synchronous, so no
    // `OVERLAPPED` is needed and nothing writes after the return.
    let ok = unsafe { DeviceIoControl(file.as_raw_handle(), code, null(), 0, buffer.0.as_mut_ptr().cast(), buffer.len(), &mut got, null_mut()) };
    if ok != 0 { Ok((buffer, got as usize)) } else { Err(io::Error::last_os_error()) }
}

/// Bit 0 is `A:`, bit 1 `B:`…
pub fn drive_letters() -> u32 {
    // SAFETY: no arguments.
    unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() }
}

/// `DRIVE_*` of `letter`. Asks no server and wakes no disk.
pub fn drive_type(letter: u8) -> u32 {
    let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
    // SAFETY: a live string with its terminating zero.
    unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) }
}

/// The name of the file system of `letter` and whether it is read-only.
pub fn volume(letter: u8) -> io::Result<(Vec<u16>, bool)> {
    const READ_ONLY: u32 = 0x0008_0000; // FILE_READ_ONLY_VOLUME
    let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
    let mut name = [0u16; 64];
    let mut flags = 0u32;
    // SAFETY: the root ends with zero, the name's buffer has the stated length, the rest is not
    // asked for (null is allowed there).
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW(
            root.as_ptr(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            &mut flags,
            name.as_mut_ptr(),
            name.len() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((name.iter().copied().take_while(|u| *u != 0).collect(), flags & READ_ONLY != 0))
}

/// Whether the process `pid` runs. One that cannot be asked counts as running.
pub fn process_runs(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{ERROR_INVALID_PARAMETER, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    // SAFETY: plain numbers.
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        // This error says there is no such process.
        return io::Error::last_os_error().raw_os_error() != Some(ERROR_INVALID_PARAMETER.cast_signed());
    }
    // SAFETY: a new handle nobody else owns.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    // SAFETY: a live handle with the right to wait; zero time does not block.
    unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) != WAIT_OBJECT_0 }
}

/// Minutes west of UTC without and with daylight saving, and when each starts as month, week
/// (5: the last), weekday (0: Sunday), hour, minute; `None` where there is no such time.
pub type Zone = (i32, i32, Option<([u16; 5], [u16; 5])>);

pub fn time_zone() -> Option<Zone> {
    use windows_sys::Win32::System::Time::{DYNAMIC_TIME_ZONE_INFORMATION, GetDynamicTimeZoneInformation, TIME_ZONE_ID_INVALID};
    let mut z = DYNAMIC_TIME_ZONE_INFORMATION::default();
    // SAFETY: a live structure the call fills.
    if unsafe { GetDynamicTimeZoneInformation(&mut z) } == TIME_ZONE_ID_INVALID {
        return None;
    }
    let (s, d) = (z.StandardDate, z.DaylightDate);
    // A year means a single date, not a rule; month 0 means no change.
    let rules = s.wMonth != 0 && d.wMonth != 0 && s.wYear == 0 && d.wYear == 0 && !z.DynamicDaylightTimeDisabled;
    let when = |t: windows_sys::Win32::Foundation::SYSTEMTIME| [t.wMonth, t.wDay, t.wDayOfWeek, t.wHour, t.wMinute];
    Some((z.Bias + z.StandardBias, z.Bias + z.DaylightBias, rules.then(|| (when(s), when(d)))))
}
