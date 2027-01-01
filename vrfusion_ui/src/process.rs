//! Bounded child-process capture and exact USB identifier validation.
use crate::CREATE_NO_WINDOW;
use std::ffi::OsStr;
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
pub(crate) fn drain_available<R: Read + std::os::windows::io::AsRawHandle>(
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
    run_process_with_timeout_env(program,args,&[],timeout,capture_stderr)
}

/// Child-only environment values are data, not interpolated shell source.
/// Existing callers retain the same bounded execution/capture behavior.
pub(crate) fn run_process_with_timeout_env(
    program: &Path,
    args: &[&str],
    envs: &[(&OsStr,&OsStr)],
    timeout: Duration,
    capture_stderr: bool,
) -> std::io::Result<Output> {
    run_process_with_timeout_env_observed(program,args,envs,timeout,capture_stderr,|_|Ok(()))
}

/// The observer may revoke this one owned child. It sees bounded stdout data
/// and runs before spawn and at each capture pass, never shell source.
pub(crate) fn run_process_with_timeout_env_observed(
    program:&Path,args:&[&str],envs:&[(&OsStr,&OsStr)],timeout:Duration,capture_stderr:bool,
    mut observe:impl FnMut(&[u8])->std::io::Result<()>,
)->std::io::Result<Output>{
    const MAX_CAPTURE_BYTES:usize=1024*1024;
    let deadline=Instant::now().checked_add(timeout).ok_or_else(||std::io::Error::new(std::io::ErrorKind::InvalidInput,"invalid command timeout"))?;
    let check_time=||if Instant::now()>=deadline{Err(std::io::Error::new(std::io::ErrorKind::TimedOut,"command timed out"))}else{Ok(())};
    check_time()?;observe(&[])?;check_time()?;
    let mut command = Command::new(program);
    command
        .args(args)
        .envs(envs.iter().copied())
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
    let result = (|| {
        loop {
            check_time()?;let status=child.try_wait()?;check_time()?;
            // Bound each pass independently so noisy stderr cannot starve stdout
            // or prevent checking the child/deadline.
            let stdout_progress = drain_available(&mut stdout_pipe, &mut stdout, MAX_CAPTURE_BYTES)?;
            let stderr_progress = drain_available(&mut stderr_pipe, &mut stderr, MAX_CAPTURE_BYTES)?;
            let progress=stdout_progress||stderr_progress;
            check_time()?;observe(&stdout)?;check_time()?;
            if let Some(status)=status{if !progress{return Ok(Output{status,stdout,stderr});}}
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

#[cfg(all(test,windows))]
mod tests {
    use super::*;
    #[test]
    fn observed_child_can_be_revoked_and_late_success_is_not_published(){
        let ps=std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let args=["-NoProfile","-NonInteractive","-Command","[Console]::WriteLine('fixture'); Start-Sleep -Seconds 5"];
        let started=Instant::now();let result=run_process_with_timeout_env_observed(&ps,&args,&[],Duration::from_secs(8),false,|out|if out.windows(7).any(|s|s==b"fixture"){Err(std::io::Error::new(std::io::ErrorKind::Interrupted,"fixture revoke"))}else{Ok(())});
        assert_eq!(result.unwrap_err().kind(),std::io::ErrorKind::Interrupted);assert!(started.elapsed()<Duration::from_secs(5));
        let mut saw_output=false;
        let result=run_process_with_timeout_env_observed(&ps,&["-NoProfile","-NonInteractive","-Command","[Console]::WriteLine('fixture')"],&[],Duration::from_secs(3),false,|out|{if !out.is_empty(){saw_output=true;thread::sleep(Duration::from_secs(3));}Ok(())});
        assert!(saw_output);assert_eq!(result.unwrap_err().kind(),std::io::ErrorKind::TimedOut);
        assert_eq!(run_process_with_timeout(&ps,&[],Duration::ZERO,false).unwrap_err().kind(),std::io::ErrorKind::TimedOut);
    }
    #[test]
    fn child_only_env_preserves_unicode_quote_path_data(){
        let ps=std::path::PathBuf::from(std::env::var_os("SystemRoot").expect("Windows system root"))
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        // A benign synthetic value, never a real path and never shell source.
        let path="C:\\fixture папка O'Brien ‘ ’ ‚ ‛";
        let expected=path.encode_utf16().flat_map(u16::to_le_bytes)
            .map(|b|format!("{b:02X}")).collect::<Vec<_>>().join("-");
        let out=run_process_with_timeout_env(&ps,&["-NoProfile","-NonInteractive","-Command",
            "[BitConverter]::ToString([Text.Encoding]::Unicode.GetBytes($env:VRFUSION_UPDATE_PATH))"],
            &[(OsStr::new("VRFUSION_UPDATE_PATH"),OsStr::new(path))],Duration::from_secs(10),false).unwrap();
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(),expected);
    }
}
