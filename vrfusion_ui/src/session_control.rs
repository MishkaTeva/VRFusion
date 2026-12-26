//! Launch the normal session controller without blocking the egui frame.
use std::io::{BufRead, BufReader, Read};
use crate::audio_ui::Selection as AudioSelection;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

use crate::CREATE_NO_WINDOW;
const START_WAIT_LIMIT: Duration = Duration::from_secs(30);
// The launcher spends up to 5s on its gate, 45s waiting for cleanup and
// 2s on owner acknowledgement. Allow PowerShell startup and exit drain too.
const STOP_WAIT_LIMIT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(40);
const EXIT_DRAIN: Duration = Duration::from_millis(250);
const STOP_REAP: Duration = Duration::from_secs(2);
const LOG_LIMIT: usize = 1800;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    Start,
    Stop,
}

fn wait_limit(operation: Operation) -> Duration {
    match operation {
        Operation::Start => START_WAIT_LIMIT,
        Operation::Stop => STOP_WAIT_LIMIT,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Started,
    AlreadyRunning,
    Stopped,
    Idle,
    TimedOut,
    Failed,
}

#[derive(Debug)]
pub struct Outcome {
    pub operation: Operation,
    pub status: Status,
    pub detail: String,
}

pub fn run(
    root: PathBuf,
    operation: Operation,
    adb_serial: Option<String>,
    phone_address: Option<String>,
) -> Receiver<Outcome> {
    run_with_audio(root, operation, adb_serial, phone_address, AudioSelection::default())
}

pub fn run_with_audio(
    root: PathBuf,
    operation: Operation,
    adb_serial: Option<String>,
    phone_address: Option<String>,
    audio: AudioSelection,
) -> Receiver<Outcome> {
    run_with_audio_timeout(root, operation, adb_serial, phone_address, audio, wait_limit(operation))
}

#[cfg(test)]
fn run_with_timeout(
    root: PathBuf,
    operation: Operation,
    adb_serial: Option<String>,
    phone_address: Option<String>,
    timeout: Duration,
) -> Receiver<Outcome> {
    run_with_audio_timeout(root, operation, adb_serial, phone_address, AudioSelection::default(), timeout)
}

fn run_with_audio_timeout(
    root: PathBuf,
    operation: Operation,
    adb_serial: Option<String>,
    phone_address: Option<String>,
    audio: AudioSelection,
    timeout: Duration,
) -> Receiver<Outcome> {
    let (tx, rx) = mpsc::channel();
    let error_tx = tx.clone();
    if let Err(error) = thread::Builder::new()
        .name("vrfusion-session".into())
        .spawn(move || {
            let result = launch(
                &root,
                operation,
                adb_serial.as_deref(),
                phone_address.as_deref(),
                &audio,
            );
            match result {
                Ok(child) => supervise(child, operation, timeout, tx),
                Err(error) => {
                    let _ = tx.send(outcome(operation, Status::Failed, error.to_string()));
                }
            }
        })
    {
        let _ = error_tx.send(outcome(operation, Status::Failed, error.to_string()));
    }
    rx
}

fn launch(
    root: &Path,
    operation: Operation,
    adb_serial: Option<&str>,
    phone_address: Option<&str>,
    audio: &AudioSelection,
) -> std::io::Result<Child> {
    if operation == Operation::Start && [adb_serial, phone_address].into_iter().flatten().any(|s| s.starts_with('-')) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "Invalid launcher argument"));
    }
    let script_path = root.join("Start_VR_Session.ps1");
    if !script_path.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("Launcher not found: {}", script_path.display()),
        ));
    }
    let windows = std::env::var_os("SystemRoot").ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "SystemRoot is not set")
    })?;
    let powershell = PathBuf::from(windows).join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let mut command = Command::new(powershell);
    command
        .current_dir(root)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&script_path)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match operation {
        Operation::Stop => {
            command.arg("-Stop");
        }
        Operation::Start => {
            command
                .env_remove("VRFUSION_ADB_SERIAL")
                .env_remove("VRFUSION_PHONE_IP");
            if let Some(serial) = adb_serial.filter(|s| !s.is_empty()) {
                command.arg("-AdbSerial").arg(serial);
            }
            if let Some(address) = phone_address.filter(|s| !s.is_empty()) {
                command.arg("-PhoneAddress").arg(address);
            }
            if !audio.valid() {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "Invalid session audio selection"));
            }
            if let Some(endpoint) = &audio.playback_endpoint {
                command.arg("-AudioPlaybackEndpoint").arg(endpoint);
            }
            if audio.mic {
                command.arg("-AudioMic");
                if let Some(endpoint) = &audio.mic_render_endpoint {
                    command.arg("-AudioMicRenderEndpoint").arg(endpoint);
                }
            }
        }
    }
    command.spawn()
}

fn outcome(operation: Operation, status: Status, detail: String) -> Outcome {
    Outcome {
        operation,
        status,
        detail,
    }
}

enum Stream {
    Stdout,
    Stderr,
}

// Cap input bytes before allocating, split both CR progress records and LF lines.
// A truncated/unterminated oversized record must not become a valid protocol marker.
fn bounded_records(mut reader: impl BufRead, mut record: impl FnMut(&[u8])) -> std::io::Result<()> {
    let mut line = Vec::with_capacity(LOG_LIMIT);
    let mut oversized = false;
    loop {
        let bytes = reader.fill_buf()?;
        if bytes.is_empty() { break; }
        for &b in bytes {
            if b == b'\r' || b == b'\n' {
                if !oversized && !line.is_empty() { record(&line); }
                line.clear(); oversized = false;
            } else if line.len() < LOG_LIMIT && !oversized {
                line.push(b);
            } else {
                oversized = true;
            }
        }
        let n = bytes.len();
        reader.consume(n);
    }
    if !oversized && !line.is_empty() { record(&line); }
    Ok(())
}

fn drain<R: Read + Send + 'static>(
    pipe: R,
    stream: Stream,
    tx: SyncSender<(bool, String)>,
) -> std::io::Result<()> {
    let stdout = matches!(stream, Stream::Stdout);
    thread::Builder::new()
        .name("vrfusion-session-io".into())
        .spawn(move || {
            // Start may be long-lived. Keep draining even when the handshake receiver is dropped.
            let _ = bounded_records(BufReader::new(pipe), |bytes| {
                let line = String::from_utf8_lossy(bytes).into_owned();
                let _ = tx.send((stdout, line));
            });
        })?;
    Ok(())
}

#[derive(Default)]
struct Log {
    stdout: String,
    stderr: String,
    stop_marker: Option<String>,
    conflicting_stop_marker: bool,
    start_marker: Option<Status>,
}

fn append_tail(tail: &mut String, line: &str) {
    if !tail.is_empty() {
        tail.push('\n');
    }
    tail.push_str(line);
    if tail.len() > LOG_LIMIT {
        let mut end = tail.len() - LOG_LIMIT;
        while !tail.is_char_boundary(end) {
            end += 1;
        }
        tail.drain(..end);
    }
}

impl Log {
    fn record(&mut self, stdout: bool, line: &str) {
        let line = line.trim();
        if stdout {
            match line {
                "VRFUSION_START status=accepted" => self.start_marker = Some(Status::Started),
                "VRFUSION_START status=already_running" => {
                    self.start_marker = Some(Status::AlreadyRunning)
                }
                _ => {}
            }
            if let Some(marker) = line.strip_prefix("VRFUSION_STOP status=") {
                if self
                    .stop_marker
                    .as_deref()
                    .is_some_and(|previous| previous != marker)
                {
                    self.conflicting_stop_marker = true;
                }
                self.stop_marker = Some(marker.into());
            }
            append_tail(&mut self.stdout, line);
        } else {
            append_tail(&mut self.stderr, line);
        }
    }

    fn detail(&self, fallback: String) -> String {
        match (self.stdout.trim(), self.stderr.trim()) {
            ("", "") => fallback,
            ("", stderr) => format!("{fallback}\n{stderr}"),
            (stdout, "") => format!("{fallback}\n{stdout}"),
            (stdout, stderr) => format!("{fallback}\n{stderr}\n{stdout}"),
        }
    }

    fn stop_status(&self, code: Option<i32>) -> Status {
        if self.conflicting_stop_marker {
            return Status::Failed;
        }
        match (code, self.stop_marker.as_deref()) {
            (Some(0), Some("stopped")) => Status::Stopped,
            (Some(0), Some("idle")) => Status::Idle,
            (Some(2), Some("timeout")) => Status::TimedOut,
            _ => Status::Failed,
        }
    }
}

// Only this short-lived Stop request is ours to terminate, never the active
// Start/session owner. Termination and reaping must not block the worker
// indefinitely if a failed Stop request is already being reported.
fn terminate_stop_request(child: &mut Child) {
    let _ = child.kill();
    let deadline = Instant::now() + STOP_REAP;
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(None) => thread::sleep(POLL),
            Ok(Some(_)) | Err(_) => break,
        }
    }
}

fn deadline_exceeded(exit_observed: bool, now: Instant, deadline: Instant) -> bool {
    !exit_observed && now >= deadline
}

fn supervise(mut child: Child, operation: Operation, timeout: Duration, result: Sender<Outcome>) {
    let (lines_tx, lines) = mpsc::sync_channel(128);
    let stdout_tx = lines_tx.clone();
    let started_readers = child
        .stdout
        .take()
        .ok_or_else(|| std::io::Error::other("Missing launcher stdout pipe"))
        .and_then(|pipe| drain(pipe, Stream::Stdout, stdout_tx))
        .and_then(|()| {
            child
                .stderr
                .take()
                .ok_or_else(|| std::io::Error::other("Missing launcher stderr pipe"))
                .and_then(|pipe| drain(pipe, Stream::Stderr, lines_tx))
        });
    if let Err(error) = started_readers {
        // The script may already own a VR session. Never force-terminate a Start launcher.
        let _ = result.send(outcome(operation, Status::Failed, error.to_string()));
        drop(lines); // unblock any already-started bounded reader before waiting
        if operation == Operation::Stop {
            terminate_stop_request(&mut child);
        } else {
            let _ = child.wait();
        }
        return;
    }

    let mut log = Log::default();
    let deadline = Instant::now() + timeout;
    let mut exit: Option<(ExitStatus, Instant)> = None;
    let mut streams_closed = false;
    loop {
        if !streams_closed {
            match lines.recv_timeout(POLL) {
                Ok((stdout, line)) => log.record(stdout, &line),
                Err(RecvTimeoutError::Disconnected) => streams_closed = true,
                Err(RecvTimeoutError::Timeout) => {}
            }
        } else {
            thread::sleep(POLL);
        }

        if exit.is_none() {
            match child.try_wait() {
                Ok(Some(status)) => exit = Some((status, Instant::now())),
                Ok(None) => {}
                Err(error) => {
                    let _ = result.send(outcome(
                        operation,
                        Status::Failed,
                        log.detail(error.to_string()),
                    ));
                    drop(lines);
                    if operation == Operation::Stop {
                        terminate_stop_request(&mut child);
                    } else {
                        let _ = child.wait();
                    }
                    return;
                }
            }
        }

        if operation == Operation::Start {
            if let Some(status) = log.start_marker {
                // accepted proves the stop protocol is registered, not that SteamVR or the phone is ready.
                // already_running is a terminating request; require its success exit.
                let can_report = match (status, exit.as_ref()) {
                    (Status::Started, None) => true,
                    (Status::Started, Some((exit, _))) => exit.success(),
                    (Status::AlreadyRunning, Some((exit, _))) => exit.success(),
                    _ => false,
                };
                if can_report {
                    let _ = result.send(outcome(
                        operation,
                        status,
                        log.detail(String::new()).trim().into(),
                    ));
                    drop(lines);
                    let _ = child.wait(); // The worker, not egui, reaps the actual session later.
                    return;
                }
            }
        }

        if let Some((status, observed_at)) = exit {
            // A descendant might inherit a pipe. Never block on EOF after the launcher itself exits.
            if streams_closed || observed_at.elapsed() >= EXIT_DRAIN {
                let status_kind = if operation == Operation::Stop {
                    log.stop_status(status.code())
                } else {
                    Status::Failed
                };
                let _ = result.send(outcome(
                    operation,
                    status_kind,
                    log.detail(status.to_string()),
                ));
                return;
            }
        }

        if deadline_exceeded(exit.is_some(), Instant::now(), deadline) {
            let _ = result.send(outcome(
                operation,
                Status::TimedOut,
                log.detail(
                    "The launcher did not confirm the requested operation before the timeout."
                        .into(),
                ),
            ));
            drop(lines);
            if operation == Operation::Stop {
                terminate_stop_request(&mut child);
            } else {
                let _ = child.wait();
            }
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn bounded_records_preserve_cr_tail_and_reject_oversized_markers() {
        let mut bytes = b"progress\rVRFUSION_STOP status=stopped\r\n".to_vec();
        bytes.extend(std::iter::repeat_n(b'x', LOG_LIMIT + 10));
        bytes.extend_from_slice(b"VRFUSION_STOP status=idle\nlast");
        let mut lines = Vec::new();
        bounded_records(BufReader::with_capacity(7, bytes.as_slice()), |r| lines.push(r.to_vec())).unwrap();
        assert_eq!(lines, vec![b"progress".to_vec(), b"VRFUSION_STOP status=stopped".to_vec(), b"last".to_vec()]);
    }

    struct Stub(PathBuf);

    impl Stub {
        fn new(body: &str) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "VRFusion test {} {}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            fs::write(path.join("Start_VR_Session.ps1"), body).unwrap();
            Self(path)
        }

        fn run(&self, op: Operation) -> Outcome {
            run(self.0.clone(), op, None, None)
                .recv_timeout(Duration::from_secs(15))
                .unwrap()
        }
    }

    impl Drop for Stub {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn stop_requires_both_confirmation_and_matching_exit() {
        for (marker, code, want) in [
            ("stopped", 0, Status::Stopped),
            ("idle", 0, Status::Idle),
            ("timeout", 2, Status::TimedOut),
            ("failed", 1, Status::Failed),
            ("stopped", 1, Status::Failed),
            ("unknown", 0, Status::Failed),
        ] {
            let stub = Stub::new(&format!(
                "param([switch]$Stop)\nif (!$Stop) {{ exit 7 }}\nWrite-Output 'VRFUSION_STOP status={marker}'\nexit {code}"
            ));
            let result = stub.run(Operation::Stop);
            assert_eq!(result.status, want, "{}", result.detail);
            assert_eq!(result.operation, Operation::Stop);
        }
    }

    #[test]
    fn exited_process_has_drain_grace_and_leading_flags_never_launch() {
        let now = Instant::now();
        assert!(deadline_exceeded(false, now, now));
        assert!(!deadline_exceeded(true, now + EXIT_DRAIN, now));
        assert!(!deadline_exceeded(false, now, now + POLL));
        let stub = Stub::new("throw 'must not run'");
        for (serial, address) in [(Some("-Stop"), None), (None, Some("-Stop"))] {
            let error = launch(&stub.0, Operation::Start, serial, address, &AudioSelection::default()).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        }
    }

    #[test]
    fn stop_wait_covers_launcher_budget_and_exit_drain() {
        let script = include_str!("../../Start_VR_Session.ps1");
        let value = |name: &str| -> u64 {
            let prefix = format!("${name} = ");
            script.lines().find_map(|line| {
                line.trim().strip_prefix(prefix.as_str()).and_then(|v| v.parse().ok())
            }).expect("launcher Stop deadline constant")
        };
        let budget = Duration::from_millis(value("stopGateTimeoutMs")
            + value("stopAckTimeoutMs") + value("stopOwnerTimeoutMs"));
        assert!(wait_limit(Operation::Stop) >= budget + EXIT_DRAIN + Duration::from_secs(5));
        assert_eq!(wait_limit(Operation::Start), Duration::from_secs(30));
    }

    #[test]
    fn zero_exit_without_stop_marker_is_not_a_confirmed_stop() {
        let stub = Stub::new("param([switch]$Stop)\nWrite-Output 'unverified'\nexit 0");
        let result = stub.run(Operation::Stop);
        assert_eq!(result.status, Status::Failed);
        assert!(result.detail.contains("unverified"));
    }

    #[test]
    fn start_acceptance_is_from_the_script_and_arguments_stay_separate() {
        let stub = Stub::new(
            r#"
param([string]$AdbSerial, [string]$PhoneAddress)
if ($AdbSerial -ne 'serial with spaces' -or $PhoneAddress -ne '192.0.2.24') { exit 7 }
Write-Output 'VRFUSION_START status=accepted'
Start-Sleep -Milliseconds 500
"#,
        );
        let rx = run(
            stub.0.clone(),
            Operation::Start,
            Some("serial with spaces".into()),
            Some("192.0.2.24".into()),
        );
        let result = rx.recv_timeout(Duration::from_secs(15)).unwrap();
        assert_eq!(result.status, Status::Started, "{}", result.detail);
    }

    #[test]
    fn audio_arguments_only_when_explicit_and_never_on_stop() {
        let start = Stub::new(r#"
param([string]$AudioPlaybackEndpoint, [switch]$AudioMic, [string]$AudioMicRenderEndpoint)
if ($AudioPlaybackEndpoint -ne '{endpoint A}' -or !$AudioMic -or $AudioMicRenderEndpoint -ne '{endpoint B}') { exit 7 }
Write-Output 'VRFUSION_START status=accepted'
"#);
        let selected = AudioSelection {
            playback_endpoint: Some("{endpoint A}".into()), mic: true,
            mic_render_endpoint: Some("{endpoint B}".into()),
        };
        let result = run_with_audio(start.0.clone(), Operation::Start, None, None, selected.clone())
            .recv_timeout(Duration::from_secs(15)).unwrap();
        assert_eq!(result.status, Status::Started, "{}", result.detail);
        let stop = Stub::new(r#"
param([switch]$Stop,[string]$AudioPlaybackEndpoint,[switch]$AudioMic,[string]$AudioMicRenderEndpoint)
if (!$Stop -or $AudioPlaybackEndpoint -or $AudioMic -or $AudioMicRenderEndpoint) { exit 7 }
Write-Output 'VRFUSION_STOP status=stopped'
"#);
        let result = run_with_audio(stop.0.clone(), Operation::Stop, None, None, selected)
            .recv_timeout(Duration::from_secs(15)).unwrap();
        assert_eq!(result.status, Status::Stopped, "{}", result.detail);
        let silent = Stub::new(r#"
param([string]$AudioPlaybackEndpoint,[switch]$AudioMic,[string]$AudioMicRenderEndpoint)
if ($AudioPlaybackEndpoint -or $AudioMic -or $AudioMicRenderEndpoint) { exit 7 }
Write-Output 'VRFUSION_START status=accepted'
"#);
        assert_eq!(silent.run(Operation::Start).status, Status::Started);
    }

    #[test]
    fn start_distinguishes_already_running_and_stderr_failure() {
        let running = Stub::new("Write-Output 'VRFUSION_START status=already_running'\nexit 0");
        assert_eq!(running.run(Operation::Start).status, Status::AlreadyRunning);
        let failed = Stub::new("[Console]::Error.WriteLine('stub detail')\nexit 7");
        let result = failed.run(Operation::Start);
        assert_eq!(result.status, Status::Failed);
        assert!(result.detail.contains("stub detail"), "{}", result.detail);
    }

    #[test]
    fn timeout_and_missing_script_are_not_success() {
        let stub = Stub::new("param([switch]$Stop)\nStart-Sleep -Seconds 10");
        let result = run_with_timeout(
            stub.0.clone(),
            Operation::Stop,
            None,
            None,
            Duration::from_millis(250),
        )
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
        assert_eq!(result.status, Status::TimedOut);
        let result = run(stub.0.join("missing"), Operation::Start, None, None)
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        assert_eq!(result.status, Status::Failed);
        assert!(result.detail.contains("Launcher not found"));
    }
}
