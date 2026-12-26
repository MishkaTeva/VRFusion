//! Bounded child-process capture and exact USB identifier validation.
use crate::CREATE_NO_WINDOW;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) fn valid_usb_serial(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && !value.starts_with('-')
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

// A child exit does not imply EOF: the ADB server or another descendant can
// inherit the pipe's write handle. Never block waiting for that descendant.
#[cfg(windows)]
fn drain_available<R: Read + std::os::windows::io::AsRawHandle>(
    reader: &mut Option<R>, out: &mut Vec<u8>, limit: usize,
) -> std::io::Result<bool> {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn PeekNamedPipe(pipe: *mut c_void, buffer: *mut c_void, buffer_size: u32,
            bytes_read: *mut u32, total_available: *mut u32, message_left: *mut u32) -> i32;
    }
    let Some(pipe) = reader.as_mut() else { return Ok(false); };
    let mut available = 0u32;
    let ok = unsafe { PeekNamedPipe(pipe.as_raw_handle(), std::ptr::null_mut(),
        0, std::ptr::null_mut(), &mut available, std::ptr::null_mut()) };
    if ok == 0 {
        let err = std::io::Error::last_os_error();
        // Broken, closing, or disconnected pipe: the writer has gone away.
        if matches!(err.raw_os_error(), Some(109 | 232 | 233)) {
            *reader = None;
            return Ok(false);
        }
        return Err(err);
    }
    if available == 0 { return Ok(false); }
    // This is the only reader; read no more than is already available.
    let mut chunk = [0u8; 16 * 1024];
    let take = chunk.len().min(available as usize);
    let n = pipe.read(&mut chunk[..take])?;
    if n == 0 {
        *reader = None;
        return Ok(false);
    }
    out.extend_from_slice(&chunk[..n.min(limit.saturating_sub(out.len()))]);
    Ok(true)
}

/// Spawns a child, interleaves bounded stdout/stderr reads, and enforces a
/// deadline even if its output pipes remain open in a descendant.
pub(crate) fn run_process_with_timeout(
    program: &Path,
    args: &[&str],
    timeout: Duration,
    capture_stderr: bool,
) -> std::io::Result<Output> {
    const MAX_CAPTURE_BYTES: usize = 1024 * 1024;
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(if capture_stderr { Stdio::piped() } else { Stdio::null() });
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    let mut child = command.spawn()?;
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let deadline = Instant::now() + timeout;
    let result = (|| {
        loop {
            let status = child.try_wait()?;
            if status.is_none() && Instant::now() >= deadline {
                return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "command timed out"));
            }
            // Bound each pass independently so noisy stderr cannot starve stdout
            // or prevent checking the child/deadline.
            let stdout_progress = drain_available(&mut stdout_pipe, &mut stdout, MAX_CAPTURE_BYTES)?;
            let stderr_progress = drain_available(&mut stderr_pipe, &mut stderr, MAX_CAPTURE_BYTES)?;
            let progress = stdout_progress || stderr_progress;
            if let Some(status) = status {
                if !progress || Instant::now() >= deadline {
                    return Ok(Output { status, stdout, stderr });
                }
            }
            if !progress {
                thread::sleep(deadline.saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(5)));
            }
        }
    })();
    if result.is_err() {
        // Own only this Command child, not a daemon it may have started.
        // Reap it if possible, with a bounded grace period, never an EOF join.
        if matches!(child.try_wait(), Ok(None)) {
            let _ = child.kill();
            let reap_deadline = Instant::now() + Duration::from_millis(100);
            while Instant::now() < reap_deadline && matches!(child.try_wait(), Ok(None)) {
                thread::sleep(Duration::from_millis(5));
            }
        }
    }
    result
}
