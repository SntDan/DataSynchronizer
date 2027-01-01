//! The only FFI boundary. CopyFileEx calls its callback synchronously.
use super::*;
use std::{
    ffi::c_void,
    io,
    os::windows::{ffi::OsStrExt, io::AsRawHandle},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE},
    Storage::FileSystem::*,
};
fn wide(path: &Path) -> Vec<u16> {
    let s = path.as_os_str().encode_wide().collect::<Vec<_>>();
    let prefix = if s.starts_with(&[92, 92, 63, 92]) {
        ""
    } else if s.starts_with(&[92, 92]) {
        r"\\?\UNC\"
    } else {
        r"\\?\"
    };
    prefix
        .encode_utf16()
        .chain(
            s.into_iter()
                .skip(if prefix.ends_with("UNC\\") { 2 } else { 0 }),
        )
        .chain([0])
        .collect()
}
pub fn identity(f: &fs::File) -> Result<(u64, u64, u64)> {
    // SAFETY: the handle is borrowed for the call and info is a plain Win32 record.
    unsafe {
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        if GetFileInformationByHandle(f.as_raw_handle(), &mut info) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok((
            info.dwVolumeSerialNumber as u64,
            (info.nFileIndexHigh as u64) << 32 | info.nFileIndexLow as u64,
            info.nNumberOfLinks as u64,
        ))
    }
}
pub fn plain(p: &Path) -> bool {
    // Unknown stream layouts must be copied by Windows, never by a main-stream resume.
    unsafe {
        let mut data: WIN32_FIND_STREAM_DATA = std::mem::zeroed();
        let h = FindFirstStreamW(wide(p).as_ptr(), 0, (&raw mut data).cast(), 0);
        if h == INVALID_HANDLE_VALUE {
            return false;
        }
        let only = data
            .cStreamName
            .starts_with(&[58, 58, 36, 68, 65, 84, 65, 0])
            && FindNextStreamW(h, (&raw mut data).cast()) == 0
            && io::Error::last_os_error().raw_os_error() == Some(38);
        FindClose(h);
        only
    }
}
struct Report<'a> {
    progress: &'a Progress,
    last: u64,
}
unsafe extern "system" fn report(
    _: i64,
    total: i64,
    _: i64,
    _: i64,
    _: u32,
    _: u32,
    _: HANDLE,
    _: HANDLE,
    data: *const c_void,
) -> u32 {
    // SAFETY: the caller keeps this stack record alive until CopyFileExW returns.
    let r = unsafe { &mut *data.cast_mut().cast::<Report>() };
    r.progress
        .bytes
        .fetch_add((total as u64).saturating_sub(r.last), Relaxed);
    r.last = total as u64;
    if r.progress.cancel.load(Relaxed) {
        2
    } else {
        0
    }
}
pub fn native(
    src: &Path,
    dst: &Path,
    stage: &fs::File,
    progress: &Progress,
    plain: bool,
) -> Result<bool> {
    let mut r = Report { progress, last: 0 };
    progress.check()?;
    let ok = unsafe {
        CopyFileExW(
            wide(src).as_ptr(),
            wide(dst).as_ptr(),
            Some(report),
            (&raw mut r).cast(),
            std::ptr::null_mut(),
            0,
        )
    };
    if ok != 0 {
        return Ok(true);
    }
    let err = io::Error::last_os_error();
    // CopyFileEx can preallocate the entire file. Only the reported prefix is
    // eligible for a checkpoint, and the next run still verifies its contents.
    if plain {
        stage.set_len(r.last.min(stage.metadata()?.len()))?;
    }
    if plain && matches!(err.raw_os_error(), Some(1 | 50 | 120)) {
        return Ok(false);
    }
    Err(err.into())
}
