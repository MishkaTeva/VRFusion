//! Explicit historical log-file snapshot only. No directory discovery, write,
//! network request, raw log return, or live VRChat/OpenVR authority. The caller
//! must obtain explicit selection and discard results after cancellation.
//! The one-handle checks reject ordinary redirection/sharing mistakes, not
//! hostile ancestor races, network-backed storage or pending OS-call stalls.

use crate::vrchat_audit::{self, AuditError, Report, MAX_BYTES};
use std::io::{self, Read};

const CHUNK: usize = 64 * 1024;
const MAX_PATH_UNITS: usize = 32_767;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) enum Error {
    InvalidPath, Unavailable, Busy, TooLarge, Changed, Cancelled, InvalidLog(AuditError),
}

// No Debug implementation: this contains a user-selected path.
struct CheckedPath { path: String, drive: u8 }

fn device_component(component: &str) -> bool {
    // Win32 also interprets DOS devices with extensions and superscript digits.
    let stem = component.split('.').next().unwrap_or("").trim_end_matches(' ').to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$") {
        return true;
    }
    stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|s| matches!(s, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
}

fn checked_path(input: &str) -> Result<CheckedPath, Error> {
    let bytes = input.as_bytes();
    // Reserve room for the normalized Win32 verbatim prefix and terminator.
    if bytes.len() < 4 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\'
        || input.encode_utf16().count() > MAX_PATH_UNITS - 4 {
        return Err(Error::InvalidPath);
    }
    for component in input[3..].split('\\') {
        if component.is_empty() || matches!(component, "." | "..")
            || component.ends_with(' ') || component.ends_with('.') || device_component(component)
            || component.chars().any(|c| c.is_control() || matches!(c, '/' | ':' | '<' | '>' | '"' | '|' | '?' | '*')) {
            return Err(Error::InvalidPath);
        }
    }
    // The drive letter is the only case folding. A short-name alias or an
    // alternate spelling/case for the rest of the resolved path is refused.
    let drive = bytes[0].to_ascii_uppercase();
    let mut path = String::with_capacity(input.len());
    path.push(char::from(drive));
    path.push_str(&input[1..]);
    Ok(CheckedPath { path, drive })
}

fn final_path_matches(path: &CheckedPath, resolved: &[u16]) -> bool {
    let prefix = [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    if !resolved.starts_with(&prefix) { return false; }
    let actual = &resolved[prefix.len()..];
    let mut expected = path.path.encode_utf16();
    let Some(drive) = actual.first().copied().and_then(|v| u8::try_from(v).ok()) else { return false; };
    drive.is_ascii_alphabetic() && drive.to_ascii_uppercase() == path.drive
        && expected.next() == Some(u16::from(path.drive)) && actual[1..].iter().copied().eq(expected)
}

fn io_error(_error: io::Error) -> Error {
    #[cfg(windows)]
    if matches!(_error.raw_os_error(), Some(32 | 33)) { return Error::Busy; }
    Error::Unavailable
}

fn check_cancelled(cancelled: &mut impl FnMut() -> bool) -> Result<(), Error> {
    if cancelled() { Err(Error::Cancelled) } else { Ok(()) }
}

/// Read at most cap + 1 total bytes (extra byte is a sentinel, never retained).
/// Initial metadata is not authority for the read length. No retries on
/// interrupted/error reads and no partial result on cancellation.
fn read_bounded(reader: &mut impl Read, cap: usize, initial_hint: usize,
                cancelled: &mut impl FnMut() -> bool) -> Result<Vec<u8>, Error> {
    check_cancelled(cancelled)?;
    if initial_hint > cap { return Err(Error::TooLarge); }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(initial_hint).map_err(|_| Error::Unavailable)?;
    let mut chunk = [0u8; CHUNK];
    let sentinel = cap.checked_add(1).ok_or(Error::TooLarge)?;
    loop {
        check_cancelled(cancelled)?;
        let room = (sentinel - bytes.len()).min(chunk.len());
        let result = reader.read(&mut chunk[..room]);
        check_cancelled(cancelled)?;
        let n = result.map_err(io_error)?;
        if n == 0 { return Ok(bytes); }
        if n > room { return Err(Error::Unavailable); } // invalid Read implementation
        if n > cap - bytes.len() { return Err(Error::TooLarge); }
        bytes.try_reserve_exact(n).map_err(|_| Error::Unavailable)?;
        bytes.extend_from_slice(&chunk[..n]);
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{ffi::c_void, fs::{self, File, Metadata, OpenOptions},
              os::windows::{fs::{MetadataExt, OpenOptionsExt}, io::AsRawHandle}, path::Path,
              time::SystemTime};

    const DRIVE_FIXED: u32 = 3;
    const FILE_TYPE_DISK: u32 = 1;
    const FILE_SHARE_READ: u32 = 1;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const ATTR_DIRECTORY: u32 = 0x10;
    const ATTR_DEVICE: u32 = 0x40;
    const ATTR_REPARSE: u32 = 0x400;
    const ATTR_OFFLINE: u32 = 0x1000;
    // RECALL_ON_OPEN overlaps EA on some filesystem APIs. Refuse either.
    const ATTR_RECALL_ON_OPEN: u32 = 0x0004_0000;
    const ATTR_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    const UNSAFE_ATTRIBUTES: u32 = ATTR_DEVICE | ATTR_REPARSE | ATTR_OFFLINE
        | ATTR_RECALL_ON_OPEN | ATTR_RECALL_ON_DATA_ACCESS;

    #[link(name="kernel32")]
    extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn GetFileType(handle: *mut c_void) -> u32;
        fn GetFinalPathNameByHandleW(handle: *mut c_void, output: *mut u16,
                                     capacity: u32, flags: u32) -> u32;
    }

    fn fixed_drive(drive: u8) -> bool {
        let root = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
        unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_FIXED }
    }

    #[derive(PartialEq, Eq)]
    struct FileStamp { len: u64, modified: SystemTime, attributes: u32 }

    fn stamp(meta: &Metadata) -> Result<FileStamp, Error> {
        let attributes = meta.file_attributes();
        if !meta.is_file() || meta.file_type().is_symlink()
            || attributes & (UNSAFE_ATTRIBUTES | ATTR_DIRECTORY) != 0 {
            return Err(Error::InvalidPath);
        }
        if meta.len() > MAX_BYTES as u64 { return Err(Error::TooLarge); }
        Ok(FileStamp { len: meta.len(), modified: meta.modified().map_err(io_error)?, attributes })
    }

    fn preflight(path: &CheckedPath, cancelled: &mut impl FnMut() -> bool) -> Result<FileStamp, Error> {
        check_cancelled(cancelled)?;
        if !fixed_drive(path.drive) { return Err(Error::InvalidPath); }
        let leaf = Path::new(&path.path);
        let parent = leaf.parent().ok_or(Error::InvalidPath)?;
        // Observe ancestors from the accepted drive root, before any payload
        // handle. This is not a race-proof directory walk.
        for dir in parent.ancestors().collect::<Vec<_>>().into_iter().rev() {
            check_cancelled(cancelled)?;
            let meta = fs::symlink_metadata(dir).map_err(io_error)?;
            if !meta.is_dir() || meta.file_type().is_symlink()
                || meta.file_attributes() & UNSAFE_ATTRIBUTES != 0 {
                return Err(Error::InvalidPath);
            }
        }
        check_cancelled(cancelled)?;
        stamp(&fs::symlink_metadata(leaf).map_err(io_error)?)
    }

    fn same_local_handle(file: &File, path: &CheckedPath) -> bool {
        let handle = file.as_raw_handle();
        if unsafe { GetFileType(handle) } != FILE_TYPE_DISK { return false; }
        // FILE_NAME_NORMALIZED | VOLUME_NAME_DOS, both zero. No fallback to
        // opened-name/UNC/device/volume-GUID paths on lookup failure.
        let mut final_name = vec![0u16; MAX_PATH_UNITS + 1];
        let len = unsafe { GetFinalPathNameByHandleW(handle, final_name.as_mut_ptr(), final_name.len() as u32, 0) } as usize;
        len > 0 && len < final_name.len() && final_path_matches(path, &final_name[..len]) && fixed_drive(path.drive)
    }

    pub(super) fn read_snapshot(path: &CheckedPath, cancelled: &mut impl FnMut() -> bool) -> Result<Vec<u8>, Error> {
        let before_open = preflight(path, cancelled)?;
        check_cancelled(cancelled)?;
        // Existing file, read-only, no write or delete sharing, final reparse
        // point opened as such. An active writer is intentionally not allowed.
        let mut file = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&path.path).map_err(io_error)?;
        check_cancelled(cancelled)?;
        let before = stamp(&file.metadata().map_err(io_error)?)?;
        if before_open != before { return Err(Error::Changed); }
        if !same_local_handle(&file, path) { return Err(Error::InvalidPath); }
        // First payload read is after positive same-handle metadata/type/path.
        let bytes = read_bounded(&mut file, MAX_BYTES, before.len as usize, cancelled)?;
        check_cancelled(cancelled)?;
        if before != stamp(&file.metadata().map_err(io_error)?)? || bytes.len() as u64 != before.len
            || !same_local_handle(&file, path) {
            return Err(Error::Changed);
        }
        check_cancelled(cancelled)?;
        Ok(bytes) // File drops here, before parser work or result publication.
    }
}

/// One explicitly selected local historical file. The result contains only
/// the parser's typed aggregate or a fixed error category. The raw snapshot
/// and owned path are dropped before returning; neither is persisted/exported.
pub(crate) fn read_selected(path: &str, mut cancelled: impl FnMut() -> bool) -> Result<Report, Error> {
    check_cancelled(&mut cancelled)?;
    let path = checked_path(path)?;
    #[cfg(windows)]
    {
        let bytes = platform::read_snapshot(&path, &mut cancelled)?;
        check_cancelled(&mut cancelled)?;
        let report = vrchat_audit::audit_bytes(&bytes).map_err(Error::InvalidLog);
        drop(bytes);
        check_cancelled(&mut cancelled)?;
        report
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(Error::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, io::Cursor};

    #[test]
    fn lexical_and_final_path_strict() {
        let good = checked_path(r"c:\Users\Synthetic\output_log_test.txt").unwrap();
        assert_eq!(good.drive, b'C');
        assert_eq!(good.path, r"C:\Users\Synthetic\output_log_test.txt");
        for bad in ["C:", "C:foo", "C:\\", "C:/foo", r"\\server\share\file.txt", r"\\?\C:\foo.txt",
                    r"\\.\PhysicalDrive0", r"C:\a\..\foo.txt", r"C:\a\.\foo.txt", r"C:\a\\foo.txt",
                    r"C:\a\file.txt:secret", r"C:\a\NUL.txt", r"C:\a\COM¹.txt", r"C:\a\CON ",
                    r"C:\a\trailing.\file.txt", r"C:\a\trailing \file.txt", r"C:\a\foo*", "C:\\a\\line\n.txt",
                    "C:\\a\\nul\0.txt", "C:\\a\\file.txt\\"] {
            assert!(matches!(checked_path(bad), Err(Error::InvalidPath)));
        }
        assert!(checked_path(&format!("C:\\{}", "x".repeat(MAX_PATH_UNITS))).is_err());
        let resolved = |p: &str| p.encode_utf16().collect::<Vec<_>>();
        assert!(final_path_matches(&good, &resolved(r"\\?\C:\Users\Synthetic\output_log_test.txt")));
        assert!(final_path_matches(&good, &resolved(r"\\?\c:\Users\Synthetic\output_log_test.txt")));
        for bad in [r"C:\Users\Synthetic\output_log_test.txt", r"\\?\D:\Users\Synthetic\output_log_test.txt",
                    r"\\?\C:\Users\synthetic\output_log_test.txt", r"\\?\C:\Users\SYNTH~1\output_log_test.txt",
                    r"\\?\UNC\server\share\output_log_test.txt", r"\\?\C:\Users\Synthetic\output_log_test.txt:secret",
                    r"\\?\C:\Users\Synthetic\other.txt", r"\\?\Volume{synthetic}\output_log_test.txt"] {
            assert!(!final_path_matches(&good, &resolved(bad)));
        }
        assert!(!final_path_matches(&good, &resolved(r"\\?\")));
        let unicode = checked_path(r"C:\Synthetic\сетка\output_log_test.txt").unwrap();
        assert!(final_path_matches(&unicode, &resolved(r"\\?\C:\Synthetic\сетка\output_log_test.txt")));
        assert!(!final_path_matches(&unicode, &[92, 92, 63, 92, 67, 58, 92, 0xd800]));
    }

    #[test]
    fn bounded_exact_cap_and_growth_sentinel() {
        let cap = CHUNK + 5;
        let mut exact = Cursor::new(vec![b'x'; cap]);
        assert_eq!(read_bounded(&mut exact, cap, cap, &mut || false).unwrap().len(), cap);
        let mut growth = Cursor::new(vec![b'x'; cap + 10]);
        assert_eq!(read_bounded(&mut growth, cap, 1, &mut || false), Err(Error::TooLarge));
        assert_eq!(growth.position(), (cap + 1) as u64);
        assert_eq!(read_bounded(&mut Cursor::new(vec![]), 0, 0, &mut || false), Ok(vec![]));
        assert_eq!(read_bounded(&mut Cursor::new(vec![1]), 0, 0, &mut || false), Err(Error::TooLarge));
        assert_eq!(read_bounded(&mut Cursor::new(vec![]), 10, 11, &mut || false), Err(Error::TooLarge));
    }

    #[test]
    fn cancel_and_error_never_return_partial_bytes() {
        struct Reader<'a> { calls: &'a Cell<usize>, fail: bool }
        impl Read for Reader<'_> {
            fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
                self.calls.set(self.calls.get() + 1);
                if self.fail && self.calls.get() == 2 { return Err(io::Error::from(io::ErrorKind::Interrupted)); }
                assert!(data.len() <= CHUNK);
                let n = data.len().min(2);
                data[..n].fill(b'x');
                Ok(n)
            }
        }
        let calls = Cell::new(0);
        let mut reader = Reader { calls: &calls, fail: false };
        assert_eq!(read_bounded(&mut reader, 100, 0, &mut || true), Err(Error::Cancelled));
        assert_eq!(calls.get(), 0);
        assert_eq!(read_bounded(&mut reader, 100, 0, &mut || calls.get() >= 2), Err(Error::Cancelled));
        assert_eq!(calls.get(), 2);
        calls.set(0);
        reader.fail = true;
        assert_eq!(read_bounded(&mut reader, 100, 0, &mut || false), Err(Error::Unavailable));
        assert_eq!(calls.get(), 2); // no interrupted retry
    }

    #[cfg(not(windows))]
    #[test]
    fn unavailable_platform_never_opens() {
        assert_eq!(read_selected(r"C:\synthetic\log.txt", || false), Err(Error::Unavailable));
        assert_eq!(read_selected("host-relative.txt", || false), Err(Error::InvalidPath));
        assert_eq!(read_selected(r"C:\synthetic\log.txt", || true), Err(Error::Cancelled));
        assert_eq!(MAX_BYTES, 32 * 1024 * 1024);
        assert!(vrchat_audit::audit_bytes(b"synthetic\n").is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn one_handle_synthetic_windows_read_and_denials() {
        use std::{fs, path::PathBuf, os::windows::fs::OpenOptionsExt};
        struct Temp(PathBuf);
        impl Drop for Temp { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
        // Canonicalization is test-fixture setup only, never on a selected file.
        let base = fs::canonicalize(std::env::temp_dir()).unwrap();
        let base = base.to_str().unwrap().strip_prefix(r"\\?\").unwrap();
        let path = PathBuf::from(base).join(format!("vrfusion-audit-io-synthetic-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let temp = Temp(path);
        let log = temp.0.join("output_log_test.txt");
        let payload = b"synthetic unrelated row\n";
        fs::write(&log, payload).unwrap();
        let selected = log.to_str().unwrap();
        assert_eq!(read_selected(selected, || false), vrchat_audit::audit_bytes(payload).map_err(Error::InvalidLog));
        assert_eq!(read_selected(selected, || true), Err(Error::Cancelled));
        assert_eq!(read_selected(temp.0.to_str().unwrap(), || false), Err(Error::InvalidPath));
        let writer = fs::OpenOptions::new().write(true).share_mode(1 | 2 | 4).open(&log).unwrap();
        assert_eq!(read_selected(selected, || false), Err(Error::Busy));
        drop(writer);
        assert!(read_selected(selected, || false).is_ok());
        let large = temp.0.join("output_log_large.txt");
        fs::File::create(&large).unwrap().set_len(MAX_BYTES as u64 + 1).unwrap();
        assert_eq!(read_selected(large.to_str().unwrap(), || false), Err(Error::TooLarge));
        let broken = temp.0.join("output_log_invalid.txt");
        fs::write(&broken, [0xff]).unwrap();
        assert_eq!(read_selected(broken.to_str().unwrap(), || false), Err(Error::InvalidLog(AuditError::InvalidUtf8)));
        let link = temp.0.join("output_log_link.txt");
        match std::os::windows::fs::symlink_file(&log, &link) {
            Ok(()) => {
                assert_eq!(read_selected(link.to_str().unwrap(), || false), Err(Error::InvalidPath));
                fs::remove_file(&link).unwrap();
            }
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(1314) => (),
            Err(_) => panic!("synthetic reparse fixture failed"),
        }
        let subdir = temp.0.join("ordinary");
        fs::create_dir(&subdir).unwrap();
        fs::write(subdir.join("output_log_test.txt"), payload).unwrap();
        let alias = temp.0.join("alias");
        match std::os::windows::fs::symlink_dir(&subdir, &alias) {
            Ok(()) => {
                assert_eq!(read_selected(alias.join("output_log_test.txt").to_str().unwrap(), || false), Err(Error::InvalidPath));
                fs::remove_dir(&alias).unwrap();
            }
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(1314) => (),
            Err(_) => panic!("synthetic ancestor reparse fixture failed"),
        }
    }
}
