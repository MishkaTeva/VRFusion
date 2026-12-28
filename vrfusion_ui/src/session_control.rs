//! Launch the normal session controller without blocking the egui frame.
use std::io::{BufRead, BufReader, Read};
use crate::audio_ui::Selection as AudioSelection;
use crate::stage_telemetry;
use crate::diagnostic::Code;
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
const DIAG_ENV: &str = "VRFUSION_UI_DIAG_NONCE";
const DIAG_NAMESPACE: &str = "VRFUSION_DIAG_";

fn diagnostic_nonce() -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
    let mut bytes=[0u8;16];
    let status=unsafe{BCryptGenRandom(std::ptr::null_mut(),bytes.as_mut_ptr(),bytes.len() as u32,BCRYPT_USE_SYSTEM_PREFERRED_RNG)};
    (status==0 && bytes.iter().any(|v|*v!=0)).then(||bytes.iter().map(|b|format!("{b:02x}")).collect())
}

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
    Ended,
    EndedWithError,
    OwnerUnobserved,
}

#[derive(Debug)]
pub struct Outcome {
    pub operation: Operation,
    pub status: Status,
    pub detail: String,
    pub diagnostic:Option<Code>,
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
    run_with_audio_timeout(root, operation, adb_serial, phone_address, audio, wait_limit(operation),None)
}

#[cfg(test)]
fn run_with_timeout(
    root: PathBuf,
    operation: Operation,
    adb_serial: Option<String>,
    phone_address: Option<String>,
    timeout: Duration,
) -> Receiver<Outcome> {
    run_with_audio_timeout(root, operation, adb_serial, phone_address, AudioSelection::default(), timeout,None)
}

pub fn run_owned_start(root:PathBuf,adb_serial:Option<String>,phone_address:Option<String>,audio:AudioSelection,
    stages:stage_telemetry::Session)->Receiver<Outcome>{
    run_with_audio_timeout(root,Operation::Start,adb_serial,phone_address,audio,START_WAIT_LIMIT,Some(stages))
}

fn run_with_audio_timeout(
    root: PathBuf,
    operation: Operation,
    adb_serial: Option<String>,
    phone_address: Option<String>,
    audio: AudioSelection,
    timeout: Duration,
    stages:Option<stage_telemetry::Session>,
) -> Receiver<Outcome> {
    let (tx, rx) = mpsc::channel();
    let error_tx = tx.clone();
    if let Err(error) = thread::Builder::new()
        .name("vrfusion-session".into())
        .spawn(move || {
            // Only our explicit argument validator, not arbitrary OS InvalidInput,
            // authorizes the canonical INVALID_INPUT code.
            let invalid=invalid_start(operation,adb_serial.as_deref(),phone_address.as_deref(),&audio);
            let nonce=(operation==Operation::Start).then(diagnostic_nonce).flatten();
            let result = launch(
                &root,
                operation,
                adb_serial.as_deref(),
                phone_address.as_deref(),
                &audio,
                nonce.as_deref(),
            );
            match result {
                Ok(child) => supervise(child, operation, timeout, tx,stages,nonce),
                Err(error) => {
                    let mut failure=outcome(operation,Status::Failed,error.to_string());
                    if invalid{failure.diagnostic=Some(Code::InvalidInput);}
                    let _ = tx.send(failure);
                }
            }
        })
    {
        let _ = error_tx.send(outcome(operation, Status::Failed, error.to_string()));
    }
    rx
}

fn invalid_start(operation:Operation,adb_serial:Option<&str>,phone_address:Option<&str>,audio:&AudioSelection)->bool{
    operation==Operation::Start&&([adb_serial,phone_address].into_iter().flatten().any(|s|s.starts_with('-'))||!audio.valid())
}
fn launch(
    root: &Path,
    operation: Operation,
    adb_serial: Option<&str>,
    phone_address: Option<&str>,
    audio: &AudioSelection,
    nonce: Option<&str>,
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
    // Never inherit a stale process value, nor expose a Start nonce to Stop.
    command.env_remove(DIAG_ENV);
    match operation {
        Operation::Stop => {
            command.arg("-Stop");
        }
        Operation::Start => {
            if let Some(nonce)=nonce{command.env(DIAG_ENV,nonce);}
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
    let diagnostic=match status{
        Status::TimedOut=>Some(Code::AckTimeout),
        Status::Failed|Status::EndedWithError|Status::OwnerUnobserved=>Some(Code::Unknown),
        _=>None,
    };
    Outcome {operation,status,detail,diagnostic}
}
pub(super) fn owned_exit_outcome(end:stage_telemetry::OwnedExit)->Outcome{
    owned_exit_outcome_with_code(end,None)
}
pub(super) fn owned_exit_outcome_with_code(end:stage_telemetry::OwnedExit,code:Option<Code>)->Outcome{
    let status=match end{
        stage_telemetry::OwnedExit::Clean=>Status::Ended,
        stage_telemetry::OwnedExit::Failed=>Status::EndedWithError,
        stage_telemetry::OwnedExit::Unobserved=>Status::OwnerUnobserved,
    };
    let mut result=outcome(Operation::Start,status,String::new());
    if status==Status::EndedWithError && code.is_some(){result.diagnostic=code;}
    result
}

enum Stream {
    Stdout,
    Stderr,
}
enum PipeEvent {
    Record { stdout:bool, line:String, terminated:bool, oversized:bool },
    StdoutEof,
}

fn has_diagnostic_namespace(bytes:&[u8])->bool{
    bytes.windows(DIAG_NAMESPACE.len()).any(|part|part==DIAG_NAMESPACE.as_bytes())
}

// Cap input bytes before allocating, split both CR progress records and LF lines.
// A truncated/unterminated oversized record must not become a valid protocol marker.
fn bounded_records(mut reader: impl BufRead, mut record: impl FnMut(&[u8],bool,bool)) -> std::io::Result<()> {
    let mut line = Vec::with_capacity(LOG_LIMIT);
    let mut oversized = false;
    let mut pending_cr=false;
    loop {
        let bytes = reader.fill_buf()?;
        if bytes.is_empty() { break; }
        for &b in bytes {
            // Only a reserved diagnostic record waits one byte to distinguish
            // CRLF from a CR progress delimiter. Ordinary CR records remain immediate.
            if pending_cr {
                record(&line,b==b'\n',oversized);
                line.clear(); oversized=false; pending_cr=false;
                if b==b'\n'{continue;}
            }
            if b == b'\r' || b == b'\n' {
                if b==b'\r' && has_diagnostic_namespace(&line){pending_cr=true;continue;}
                if !line.is_empty() || oversized { record(&line,b==b'\n',oversized); }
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
    if !line.is_empty() || oversized { record(&line,false,oversized); }
    Ok(())
}

fn drain<R: Read + Send + 'static>(
    pipe: R,
    stream: Stream,
    tx: SyncSender<PipeEvent>,
) -> std::io::Result<()> {
    let stdout = matches!(stream, Stream::Stdout);
    thread::Builder::new()
        .name("vrfusion-session-io".into())
        .spawn(move || {
            // Start may be long-lived. Keep draining even when the handshake receiver is dropped.
            let read = bounded_records(BufReader::new(pipe), |bytes,terminated,oversized| {
                let line = String::from_utf8_lossy(bytes).into_owned();
                let _ = tx.send(PipeEvent::Record{stdout,line,terminated,oversized});
            });
            if stdout && read.is_ok(){let _=tx.send(PipeEvent::StdoutEof);}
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
    diagnostic:TerminalDiagnostic,
}

#[derive(Default)]
struct TerminalDiagnostic {
    nonce:Option<String>,
    candidate:Option<Code>,
    invalid:bool,
    stdout_eof:bool,
}
impl TerminalDiagnostic {
    // Returns whether the record is reserved/private and must not enter any log.
    fn record(&mut self,stdout:bool,line:&str,terminated:bool,oversized:bool)->bool{
        let reserved=has_diagnostic_namespace(line.as_bytes()) ||
            self.nonce.as_ref().is_some_and(|nonce|line.contains(nonce.as_str()));
        if !stdout{return reserved;}
        if self.candidate.is_some() && (!line.trim().is_empty() || oversized) {
            // No later stdout record may follow the sole terminal marker.
            self.invalid=true;
        }
        let Some(nonce)=self.nonce.as_deref()else{return reserved;};
        if !reserved || !line.contains(nonce){return reserved;}
        let mut fields=line.split(' ');
        let code=if terminated && !oversized && line.len()<=64 &&
            fields.next()==Some("VRFUSION_DIAG_V1") && fields.next()==Some(nonce) &&
            fields.next()==Some("START") {
            fields.next().and_then(Code::launcher_start).filter(|_|fields.next().is_none())
        }else{None};
        match code {
            Some(code) if self.candidate.is_none()&&!self.invalid=>self.candidate=Some(code),
            _=>self.invalid=true,
        }
        reserved
    }
    fn failed_code(&self,exit:Option<i32>)->Option<Code>{
        if self.stdout_eof && !self.invalid && exit.is_some_and(|code|code!=0){self.candidate}else{None}
    }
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
    fn event(&mut self,event:PipeEvent){
        match event {
            PipeEvent::StdoutEof=>self.diagnostic.stdout_eof=true,
            PipeEvent::Record{stdout,line,terminated,oversized}=>{
                if !self.diagnostic.record(stdout,&line,terminated,oversized) && !oversized {
                    self.record(stdout,&line);
                }
            }
        }
    }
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

fn follow_owned_stages(mut child:Child,lines:Receiver<PipeEvent>,stages:stage_telemetry::Session,mut log:Log){
    let observed=loop{
        match child.try_wait(){
            Ok(Some(status))=>break Some(status),
            Err(_)=>break None,
            Ok(None)=>{},
        }
        match lines.recv_timeout(POLL){
            Ok(event)=>{
                if let PipeEvent::Record{stdout:true,line,oversized:false,..}=&event{
                    if !has_diagnostic_namespace(line.as_bytes()){
                        stages.record(line,stage_telemetry::ticks());
                    }
                }
                log.event(event);
            },
            Err(RecvTimeoutError::Timeout)=>{},
            Err(RecvTimeoutError::Disconnected)=>break None,
        }
    };
    // EOF alone is not proof of process exit. Clear live stages immediately;
    // after exit, drain only terminal evidence within the existing short bound.
    stages.clear();
    if observed.is_some(){
        let deadline=Instant::now()+EXIT_DRAIN;
        while let Some(left)=deadline.checked_duration_since(Instant::now()){
            if left.is_zero(){break;}
            match lines.recv_timeout(left){
                Ok(event)=>log.event(event),
                Err(_)=>break,
            }
        }
    }
    drop(lines);
    let status=observed.or_else(||child.wait().ok());
    let end=match status{
        Some(s) if s.success()=>stage_telemetry::OwnedExit::Clean,
        Some(_)=>stage_telemetry::OwnedExit::Failed,
        None=>stage_telemetry::OwnedExit::Unobserved,
    };
    let diagnostic=log.diagnostic.failed_code(status.and_then(|s|s.code()));
    stages.finish_with_diagnostic(end,diagnostic);
}

fn supervise(mut child: Child, operation: Operation, timeout: Duration, result: Sender<Outcome>,stages:Option<stage_telemetry::Session>,nonce:Option<String>) {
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

    let mut log = Log{diagnostic:TerminalDiagnostic{nonce,..TerminalDiagnostic::default()},..Log::default()};
    let deadline = Instant::now() + timeout;
    let mut exit: Option<(ExitStatus, Instant)> = None;
    let mut streams_closed = false;
    loop {
        if !streams_closed {
            match lines.recv_timeout(POLL) {
                Ok(event) => log.event(event),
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
                    if status==Status::Started{
                        if let Some(stages)=stages{follow_owned_stages(child,lines,stages,log);return;}
                    }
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
                let mut failure=outcome(
                    operation,
                    status_kind,
                    log.detail(status.to_string()),
                );
                if operation==Operation::Start && status_kind==Status::Failed {
                    if let Some(code)=log.diagnostic.failed_code(status.code()){failure.diagnostic=Some(code);}
                }
                let _ = result.send(failure);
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
        bounded_records(BufReader::with_capacity(7, bytes.as_slice()), |r,_,oversized| {
            if !oversized{lines.push(r.to_vec());}
        }).unwrap();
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
    fn owned_start_keeps_stage_pipe_and_clears_on_exit() {
        let stub=Stub::new(r#"
Write-Output 'VRFUSION_START status=accepted'
Add-Type -Name Tick -Namespace StageTest -MemberDefinition '[System.Runtime.InteropServices.DllImport("kernel32.dll")] public static extern ulong GetTickCount64();'
Write-Output 'VRFUSION_STAGE_OWNER_V1 ff 2'
$t=[StageTest.Tick]::GetTickCount64()
[Console]::Error.WriteLine("VRFUSION_STAGE_V1 ff 2 99 2 $t 9 9 9 9")
Write-Output "VRFUSION_STAGE_V1 ff 2 3 2 $t 1 2 3 5"
Start-Sleep -Milliseconds 1000
"#);
        let stage=stage_telemetry::Session::default();
        let other=stage_telemetry::Session::default();
        let rx=run_owned_start(stub.0.clone(),None,None,AudioSelection::default(),stage.clone());
        assert_eq!(rx.recv_timeout(Duration::from_secs(15)).unwrap().status,Status::Started);
        let deadline=Instant::now()+Duration::from_secs(10);
        let snapshot=loop{
            if let Some(s)=stage.snapshot(stage_telemetry::ticks()){break s;}
            assert!(Instant::now()<deadline,"owned stdout record not received");
            thread::sleep(POLL);
        };
        assert_eq!(snapshot.us,[1,2,3,5]);
        assert!(other.snapshot(stage_telemetry::ticks()).is_none());
        let deadline=Instant::now()+Duration::from_secs(2);
        while stage.snapshot(stage_telemetry::ticks()).is_some(){
            assert!(Instant::now()<deadline,"snapshot did not clear on child exit before TTL");
            thread::sleep(POLL);
        }
    }

    #[test]
    fn actual_owned_launcher_end_is_distinct_from_start_acceptance(){
        for (code,end,want,diag) in [
            (0,stage_telemetry::OwnedExit::Clean,Status::Ended,None),
            (7,stage_telemetry::OwnedExit::Failed,Status::EndedWithError,Some(Code::Unknown)),
        ]{
            let stub=Stub::new(&format!("Write-Output 'VRFUSION_START status=accepted'\nStart-Sleep -Milliseconds 500\nexit {code}"));
            let owner=stage_telemetry::Session::default();
            let rx=run_owned_start(stub.0.clone(),None,None,AudioSelection::default(),owner.clone());
            let started=rx.recv_timeout(Duration::from_secs(15)).unwrap();
            assert_eq!(started.status,Status::Started);
            assert_eq!(started.diagnostic,None);
            let deadline=Instant::now()+Duration::from_secs(5);
            while owner.ended().is_none(){
                assert!(Instant::now()<deadline,"owned process exit not published");
                thread::sleep(POLL);
            }
            assert_eq!(owner.ended(),Some(end));
            let finished=owned_exit_outcome(end);
            assert_eq!(finished.status,want);
            assert_eq!(finished.diagnostic,diag);
            assert!(finished.detail.is_empty()); // no private log detail in terminal event
            assert!(owner.snapshot(stage_telemetry::ticks()).is_none());
        }
        let immediate=Stub::new("Write-Output 'VRFUSION_START status=accepted'\nexit 0");
        let owner=stage_telemetry::Session::default();
        let rx=run_owned_start(immediate.0.clone(),None,None,AudioSelection::default(),owner.clone());
        assert_eq!(rx.recv_timeout(Duration::from_secs(15)).unwrap().status,Status::Started);
        let deadline=Instant::now()+Duration::from_secs(5);
        while owner.ended().is_none(){assert!(Instant::now()<deadline);thread::sleep(POLL);}
        assert_eq!(owner.ended(),Some(stage_telemetry::OwnedExit::Clean));
    }

    #[test]
    fn closed_pipes_child_fixture(){
        // Only the specifically spawned test process receives this unique gate.
        let Some(gate)=std::env::var_os("VRFUSION_SYNTHETIC_EOF_GATE")else{return;};
        let gate=PathBuf::from(gate);
        assert!(gate.file_name().is_some_and(|s|s=="exit-gate"));
        #[link(name="kernel32")]
        extern "system"{
            fn GetStdHandle(kind:u32)->*mut std::ffi::c_void;
            fn CloseHandle(handle:*mut std::ffi::c_void)->i32;
        }
        println!("\nVRFUSION_START status=accepted");
        std::io::Write::flush(&mut std::io::stdout()).unwrap();
        std::io::Write::flush(&mut std::io::stderr()).unwrap();
        // Native child owns these redirected standard handles; no PowerShell host
        // or descendants can keep another copy alive.
        let closed=unsafe{
            let out=GetStdHandle((-11i32) as u32);
            let err=GetStdHandle((-12i32) as u32);
            let a=CloseHandle(out)!=0;
            let b=CloseHandle(err)!=0;
            a&&b
        };
        if !closed{std::process::exit(8);}
        let deadline=Instant::now()+Duration::from_secs(12);
        while !gate.exists()&&Instant::now()<deadline{thread::sleep(POLL);}
        std::process::exit(7);
    }

    #[test]
    fn actual_closed_pipes_do_not_prove_owned_process_exit(){
        let stub=Stub::new("");
        let mut child=Command::new(std::env::current_exe().unwrap())
            .args(["--exact","session_control::tests::closed_pipes_child_fixture","--nocapture"])
            .env("VRFUSION_SYNTHETIC_EOF_GATE",stub.0.join("exit-gate"))
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let (tx,rx)=mpsc::sync_channel(128);
        drain(child.stdout.take().unwrap(),Stream::Stdout,tx.clone()).unwrap();
        drain(child.stderr.take().unwrap(),Stream::Stderr,tx).unwrap();
        let mut accepted=false;
        let deadline=Instant::now()+Duration::from_secs(8);
        loop {
            match rx.recv_timeout(POLL){
                Ok(PipeEvent::Record{stdout:true,line,..}) if line=="VRFUSION_START status=accepted"=>accepted=true,
                Ok(_)|Err(RecvTimeoutError::Timeout)=>{},
                Err(RecvTimeoutError::Disconnected)=>break,
            }
            assert!(Instant::now()<deadline,"both OS pipes did not reach actual EOF");
        }
        assert!(accepted);
        // This is a real process with both captured readers closed, but held alive by a gate file.
        assert!(child.try_wait().unwrap().is_none(),"launcher already exited before pipe EOF check");
        let owner=stage_telemetry::Session::default();
        let tick=stage_telemetry::ticks();
        owner.record("VRFUSION_STAGE_OWNER_V1 ff 2",tick);
        owner.record(&format!("VRFUSION_STAGE_V1 ff 2 3 2 {tick} 1 2 3 5"),tick);
        assert!(owner.snapshot(tick).is_some());
        let observer=owner.clone();
        let worker=thread::spawn(move||follow_owned_stages(child,rx,observer,Log::default()));
        let deadline=Instant::now()+Duration::from_secs(1);
        while owner.snapshot(stage_telemetry::ticks()).is_some(){
            assert!(Instant::now()<deadline,"closed pipes did not clear stage snapshot");
            thread::sleep(POLL);
        }
        assert!(owner.ended().is_none(),"pipe EOF falsely declared process exit");
        fs::write(stub.0.join("exit-gate"),b"go").unwrap();
        worker.join().unwrap();
        assert_eq!(owner.ended(),Some(stage_telemetry::OwnedExit::Failed));
        assert_eq!(owned_exit_outcome(owner.ended().unwrap()).diagnostic,Some(Code::Unknown));
    }

    #[test]
    fn invalid_audio_start_is_rejected_without_spawn_but_stop_ignores_audio(){
        let stub=Stub::new(r#"
param([switch]$Stop)
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'spawned'),'yes')
if(!$Stop){exit 7}
Write-Output 'VRFUSION_STOP status=stopped'
exit 0
"#);
        let audio=AudioSelection{playback_endpoint:None,mic:false,mic_render_endpoint:Some("fixture".into())};
        assert!(!audio.valid());
        let out=run_with_audio(stub.0.clone(),Operation::Start,None,None,audio.clone()).recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(out.status,Status::Failed);assert_eq!(out.diagnostic,Some(Code::InvalidInput));
        assert!(!stub.0.join("spawned").exists());
        let out=run_with_audio(stub.0.clone(),Operation::Stop,None,None,audio).recv_timeout(Duration::from_secs(15)).unwrap();
        assert_eq!(out.status,Status::Stopped);assert!(out.diagnostic.is_none());
        assert!(stub.0.join("spawned").exists());
    }

    #[test]
    fn runtime_codes_are_typed_and_never_derived_from_raw_detail(){
        let stub=Stub::new("throw 'NVENC_INIT_FAILED secret-looking diagnostic text'");
        let bad=stub.run(Operation::Start);
        assert_eq!(bad.diagnostic,Some(Code::Unknown));
        let invalid=run(stub.0.clone(),Operation::Start,Some("-Stop".into()),None)
            .recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(invalid.diagnostic,Some(Code::InvalidInput));
        let timeout=outcome(Operation::Start,Status::TimedOut,"DEVICE_REMOVED".into());
        assert_eq!(timeout.diagnostic,Some(Code::AckTimeout));
        for status in [Status::Started,Status::AlreadyRunning,Status::Stopped,Status::Idle,Status::Ended]{
            assert!(outcome(Operation::Start,status,"any text".into()).diagnostic.is_none());
        }
    }

    #[test]
    fn terminal_diagnostic_is_exact_correlated_and_never_retained_in_tail(){
        let nonce="0123456789abcdef0123456789abcdef";
        let valid=format!("VRFUSION_DIAG_V1 {nonce} START 107");
        let check=|bytes:&[u8],stdout:bool,exit:Option<i32>,eof:bool|{
            let mut log=Log{diagnostic:TerminalDiagnostic{nonce:Some(nonce.into()),..TerminalDiagnostic::default()},..Log::default()};
            bounded_records(BufReader::with_capacity(3,bytes),|r,terminated,oversized|{
                log.event(PipeEvent::Record{stdout,line:String::from_utf8_lossy(r).into_owned(),terminated,oversized});
            }).unwrap();
            if eof{log.event(PipeEvent::StdoutEof);}
            assert!(!log.detail(String::new()).contains(nonce));
            assert!(!log.detail(String::new()).contains(DIAG_NAMESPACE));
            log.diagnostic.failed_code(exit)
        };
        for delimiter in ["\n","\r\n"]{
            let bytes=format!("{valid}{delimiter}");
            assert_eq!(check(bytes.as_bytes(),true,Some(7),true),Some(Code::ResourceBusy));
            assert_eq!(check(bytes.as_bytes(),false,Some(7),true),None);
            assert_eq!(check(bytes.as_bytes(),true,Some(0),true),None);
            assert_eq!(check(bytes.as_bytes(),true,None,true),None);
            assert_eq!(check(bytes.as_bytes(),true,Some(7),false),None);
        }
        for bad in [
            valid.clone(),format!("{valid}\r"),format!("{valid}\rmore\n"),
            format!(" {valid}\n"),format!("{valid} \n"),
            format!("{valid}\n{valid}\n"),
            format!("{valid}\nVRFUSION_DIAG_V1 {nonce} START 100\n"),
            format!("{valid}\nother\n"),
            format!("VRFUSION_DIAG_V1 {nonce} START 0107\n"),
            format!("VRFUSION_DIAG_V1 {nonce} STOP 107\n"),
            format!("VRFUSION_DIAG_V1 {nonce} START 205\n"),
            format!("VRFUSION_DIAG_V1 {} START 107\n","a".repeat(32)),
            format!("{valid}{}\n","x".repeat(LOG_LIMIT)),
            format!("VRFUSION_DIAG_V1 {nonce} START 107\u{fffd}\n"),
        ]{assert_eq!(check(bad.as_bytes(),true,Some(7),true),None);}
        for (id,code) in [("100",Code::AckTimeout),("110",Code::AdbSelectedUnavailable),("111",Code::AdbSelectionAmbiguous)]{
            let line=format!("VRFUSION_DIAG_V1 {nonce} START {id}\n");
            assert_eq!(check(line.as_bytes(),true,Some(2),true),Some(code));
        }
        let invalid_then_valid=format!("VRFUSION_DIAG_V1 {nonce} START 0107\n{valid}\n");
        assert_eq!(check(invalid_then_valid.as_bytes(),true,Some(7),true),None);
    }

    #[test]
    fn actual_terminal_marker_requires_failed_exit_and_follows_owned_acceptance(){
        let body=r#"
$n=$env:VRFUSION_UI_DIAG_NONCE
if($n -cnotmatch '^[0-9a-f]{32}$' -or $n -eq ('0'*32)){exit 9}
Write-Output "VRFUSION_DIAG_V1 $n START 110"
exit 7
"#;
        let pre=Stub::new(body);
        let failed=pre.run(Operation::Start);
        assert_eq!(failed.status,Status::Failed);
        assert_eq!(failed.diagnostic,Some(Code::AdbSelectedUnavailable));
        assert!(!failed.detail.contains(DIAG_NAMESPACE));
        let clean=Stub::new(&body.replace("exit 7","exit 0"));
        assert_eq!(clean.run(Operation::Start).diagnostic,Some(Code::Unknown));
        let post=Stub::new(&format!("Write-Output 'VRFUSION_START status=accepted'\nStart-Sleep -Milliseconds 1000\n{body}"));
        let owner=stage_telemetry::Session::default();
        let unrelated=stage_telemetry::Session::default();
        let rx=run_owned_start(post.0.clone(),None,None,AudioSelection::default(),owner.clone());
        let accepted=rx.recv_timeout(Duration::from_secs(15)).unwrap();
        assert_eq!(accepted.status,Status::Started);
        assert_eq!(accepted.diagnostic,None);
        let deadline=Instant::now()+Duration::from_secs(8);
        let (end,code)=loop{
            if let Some(finished)=owner.finished(){break finished;}
            assert!(Instant::now()<deadline,"owned process exit not published");
            thread::sleep(POLL);
        };
        assert_eq!(end,stage_telemetry::OwnedExit::Failed);
        let finished=owned_exit_outcome_with_code(end,code);
        assert_eq!(finished.status,Status::EndedWithError);
        assert_eq!(finished.diagnostic,Some(Code::AdbSelectedUnavailable));
        assert!(finished.detail.is_empty());
        assert!(unrelated.finished().is_none());
    }

    #[test]
    fn already_running_does_not_adopt_stage_owner() {
        let stub=Stub::new(r#"
Write-Output 'VRFUSION_START status=already_running'
Write-Output 'VRFUSION_STAGE_OWNER_V1 ff 2'
Add-Type -Name Tick -Namespace StageTest -MemberDefinition '[System.Runtime.InteropServices.DllImport("kernel32.dll")] public static extern ulong GetTickCount64();'
$t=[StageTest.Tick]::GetTickCount64()
Write-Output "VRFUSION_STAGE_V1 ff 2 3 2 $t 1 2 3 5"
exit 0
"#);
        let stage=stage_telemetry::Session::default();
        let rx=run_owned_start(stub.0.clone(),None,None,AudioSelection::default(),stage.clone());
        assert_eq!(rx.recv_timeout(Duration::from_secs(15)).unwrap().status,Status::AlreadyRunning);
        assert!(stage.snapshot(stage_telemetry::ticks()).is_none());
        assert!(stage.ended().is_none());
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
            let error = launch(&stub.0, Operation::Start, serial, address, &AudioSelection::default(),None).unwrap_err();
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
