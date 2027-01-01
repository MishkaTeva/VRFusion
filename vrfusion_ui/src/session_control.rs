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
const AUDIO_CLOCK_NAMESPACE: &str = "VRFUSION_AUDIO_CLOCK_";

pub(crate) fn companion_nonce()->Option<String>{diagnostic_nonce()}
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

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum ExclusivePrimaryCodec { H264, Hevc }
impl ExclusivePrimaryCodec {
    pub fn from_codec(codec:&str)->Option<Self>{match codec{"h264"=>Some(Self::H264),"hevc"=>Some(Self::Hevc),_=>None}}
    fn as_arg(self)->&'static str{match self{Self::H264=>"h264",Self::Hevc=>"hevc"}}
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
    run_with_audio_timeout(root, operation, adb_serial, phone_address, audio, wait_limit(operation),None,false,0,false,false)
}

#[cfg(test)]
fn run_with_timeout(
    root: PathBuf,
    operation: Operation,
    adb_serial: Option<String>,
    phone_address: Option<String>,
    timeout: Duration,
) -> Receiver<Outcome> {
    run_with_audio_timeout(root, operation, adb_serial, phone_address, AudioSelection::default(), timeout,None,false,0,false,false)
}

pub fn run_owned_start(root:PathBuf,adb_serial:Option<String>,phone_address:Option<String>,audio:AudioSelection,
    stages:stage_telemetry::Session)->Receiver<Outcome>{
    run_owned_start_with_audio_clock(root,adb_serial,phone_address,audio,stages,false)
}

// Separate runtime request, not persisted audio preferences. The UI must
// retire this same owner synchronously on Stop/replacement/route loss.
pub fn run_owned_start_with_audio_clock(root:PathBuf,adb_serial:Option<String>,phone_address:Option<String>,
    audio:AudioSelection,stages:stage_telemetry::Session,request_audio_clock:bool)->Receiver<Outcome>{
    run_owned_start_with_experiments(root,adb_serial,phone_address,audio,stages,request_audio_clock,0,false)
}

pub fn run_owned_start_with_experiments(root:PathBuf,adb_serial:Option<String>,phone_address:Option<String>,
    audio:AudioSelection,stages:stage_telemetry::Session,request_audio_clock:bool,contrast_percent:u8,center_qp:bool)->Receiver<Outcome>{
    run_owned_start_with_mode(root,adb_serial,phone_address,audio,stages,request_audio_clock,contrast_percent,center_qp,false)
}

pub fn run_owned_start_with_mode(root:PathBuf,adb_serial:Option<String>,phone_address:Option<String>,
    audio:AudioSelection,stages:stage_telemetry::Session,request_audio_clock:bool,contrast_percent:u8,center_qp:bool,direct_lan:bool)->Receiver<Outcome>{
    run_with_audio_timeout(root,Operation::Start,adb_serial,phone_address,audio,START_WAIT_LIMIT,Some(stages),request_audio_clock,contrast_percent,center_qp,direct_lan)
}

pub fn run_owned_hdr_pip_start(root:PathBuf,adb_serial:Option<String>,phone_address:Option<String>,
    audio:AudioSelection,stages:stage_telemetry::Session,request_audio_clock:bool)->Receiver<Outcome>{
    run_with_mode_nonce(root,Operation::Start,adb_serial,phone_address,audio,START_WAIT_LIMIT,Some(stages),
        request_audio_clock,0,false,false,true,None,false,None,None,diagnostic_nonce)
}

pub fn run_owned_view_menu_start(root:PathBuf,adb_serial:Option<String>,phone_address:Option<String>,
    audio:AudioSelection,stages:stage_telemetry::Session,request_audio_clock:bool,slot:u8,reading_lock:bool,companion:Option<crate::companion_ui::Request>)->Receiver<Outcome>{
    run_with_mode_nonce(root,Operation::Start,adb_serial,phone_address,audio,START_WAIT_LIMIT,Some(stages),
        request_audio_clock,0,false,false,false,Some(slot),reading_lock,companion,None,diagnostic_nonce)
}

pub fn run_owned_exclusive_primary_start(root:PathBuf,adb_serial:Option<String>,phone_address:Option<String>,
    audio:AudioSelection,stages:stage_telemetry::Session,codec:ExclusivePrimaryCodec)->Receiver<Outcome>{
    run_with_mode_nonce(root,Operation::Start,adb_serial,phone_address,audio,START_WAIT_LIMIT,Some(stages),
        false,0,false,false,false,None,false,None,Some(codec),diagnostic_nonce)
}

fn run_with_audio_timeout(
    root: PathBuf,
    operation: Operation,
    adb_serial: Option<String>,
    phone_address: Option<String>,
    audio: AudioSelection,
    timeout: Duration,
    stages:Option<stage_telemetry::Session>,
    request_audio_clock:bool,
    contrast_percent:u8,
    center_qp:bool,
    direct_lan:bool,
) -> Receiver<Outcome> {
    run_with_audio_timeout_with_nonce(root,operation,adb_serial,phone_address,audio,timeout,stages,request_audio_clock,contrast_percent,center_qp,direct_lan,diagnostic_nonce)
}

fn run_with_audio_timeout_with_nonce(
    root: PathBuf,
    operation: Operation,
    adb_serial: Option<String>,
    phone_address: Option<String>,
    audio: AudioSelection,
    timeout: Duration,
    stages:Option<stage_telemetry::Session>,
    request_audio_clock:bool,
    contrast_percent:u8,
    center_qp:bool,
    direct_lan:bool,
    make_nonce:impl FnOnce()->Option<String>+Send+'static,
) -> Receiver<Outcome> {
    run_with_mode_nonce(root,operation,adb_serial,phone_address,audio,timeout,stages,request_audio_clock,
        contrast_percent,center_qp,direct_lan,false,None,false,None,None,make_nonce)
}

fn run_with_mode_nonce(
    root:PathBuf,operation:Operation,adb_serial:Option<String>,phone_address:Option<String>,
    audio:AudioSelection,timeout:Duration,stages:Option<stage_telemetry::Session>,request_audio_clock:bool,
    contrast_percent:u8,center_qp:bool,direct_lan:bool,hdr_pip:bool,view_menu_slot:Option<u8>,reading_lock:bool,companion:Option<crate::companion_ui::Request>,exclusive:Option<ExclusivePrimaryCodec>,
    make_nonce:impl FnOnce()->Option<String>+Send+'static,
) -> Receiver<Outcome> {
    // One original budget includes worker scheduling, route preparation,
    // nonce creation, process spawn and its first authoritative response.
    let deadline = Instant::now() + timeout;
    let (tx, rx) = mpsc::channel();
    let error_tx = tx.clone();
    let stage_on_spawn_failure=stages.clone();
    if let Err(error) = thread::Builder::new()
        .name("vrfusion-session".into())
        .spawn(move || {
            if Instant::now() >= deadline {
                if let Some(stages)=stages{stages.retire_audio_clock();}
                let _=tx.send(timeout_outcome(operation, "Launcher preparation expired before start.".into()));
                return;
            }
            // Only our explicit argument validator, not arbitrary OS InvalidInput,
            // authorizes the canonical INVALID_INPUT code.
            if !valid_exclusive_primary(operation,adb_serial.as_deref(),&audio,request_audio_clock,contrast_percent,center_qp,direct_lan,hdr_pip,view_menu_slot,reading_lock,companion.is_some(),exclusive){
                if let Some(stages)=stages{stages.retire_audio_clock();}
                let mut failure=outcome(operation,Status::Failed,"Invalid exclusive primary request".into());
                failure.diagnostic=Some(Code::InvalidInput);let _=tx.send(failure);return;
            }
            let invalid=invalid_start(operation,adb_serial.as_deref(),phone_address.as_deref(),&audio)||!valid_contrast_request(operation,contrast_percent)||!valid_center_qp_request(operation,contrast_percent,center_qp)
                ||!valid_hdr_pip_request(operation,adb_serial.as_deref(),contrast_percent,center_qp,direct_lan,hdr_pip)
                ||!valid_view_menu_request(operation,contrast_percent,center_qp,direct_lan,hdr_pip,view_menu_slot,reading_lock)
                ||companion.as_ref().is_some_and(|c|operation!=Operation::Start||!c.current(adb_serial.as_deref(),view_menu_slot,Instant::now()));
            let direct_valid=valid_direct_lan(operation,adb_serial.as_deref(),phone_address.as_deref(),&audio,request_audio_clock,contrast_percent,center_qp,direct_lan);
            let direct_source=if direct_lan{
                if !direct_valid{
                    if let Some(stages)=stages{stages.retire_audio_clock();}
                    let mut failure=outcome(operation,Status::Failed,"Invalid LAN-only request".into());
                    failure.diagnostic=Some(Code::InvalidInput);let _=tx.send(failure);return;
                }
                let selected=phone_address.as_deref().and_then(|s|s.parse().ok()).unwrap();
                let Some(source)=crate::lan_discovery::direct_lan_source(selected) else{
                    if let Some(stages)=stages{stages.retire_audio_clock();}
                    let mut failure=outcome(operation,Status::Failed,"LAN-only local route could not be verified".into());
                    failure.diagnostic=Some(Code::DirectLanUnavailable);let _=tx.send(failure);return;
                };
                Some(source)
            }else{None};
            let nonce=(operation==Operation::Start).then(make_nonce).flatten();
            if Instant::now() >= deadline {
                if let Some(stages)=stages{stages.retire_audio_clock();}
                let _=tx.send(timeout_outcome(operation, "Launcher preparation expired before start.".into()));
                return;
            }
            let request_audio_clock=request_audio_clock && operation==Operation::Start && stages.is_some()
                && nonce.is_some()&&capture_clock_playback_only(&audio);
            let result = launch_mode(
                &root,
                operation,
                adb_serial.as_deref(),
                phone_address.as_deref(),
                &audio,
                nonce.as_deref(),
                if request_audio_clock{stages.as_ref()}else{None},
                contrast_percent,center_qp,direct_source,hdr_pip,view_menu_slot,reading_lock,companion.as_ref(),exclusive,Some(deadline),
            );
            match result {
                Ok((child,clock_requested)) => supervise(child, operation, deadline, tx,stages,nonce,clock_requested,contrast_percent,exclusive.is_some()),
                Err(error) => {
                    if let Some(stages)=stages{stages.retire_audio_clock();}
                    if Instant::now() >= deadline {
                        let _=tx.send(timeout_outcome(operation, error.to_string()));
                        return;
                    }
                    let mut failure=outcome(operation,Status::Failed,error.to_string());
                    if invalid{failure.diagnostic=Some(Code::InvalidInput);}
                    let _ = tx.send(failure);
                }
            }
        })
    {
        if let Some(stages)=stage_on_spawn_failure{stages.retire_audio_clock();}
        let _ = error_tx.send(outcome(operation, Status::Failed, error.to_string()));
    }
    rx
}

fn invalid_start(operation:Operation,adb_serial:Option<&str>,phone_address:Option<&str>,audio:&AudioSelection)->bool{
    operation==Operation::Start&&([adb_serial,phone_address].into_iter().flatten().any(|s|s.starts_with('-'))||!audio.valid())
}
fn capture_clock_playback_only(audio:&AudioSelection)->bool{
    audio.valid()&&audio.playback_endpoint.as_deref().is_some_and(|id|!id.trim().is_empty())
        &&!audio.mic&&audio.mic_render_endpoint.is_none()
}
fn valid_diagnostic_nonce(nonce:&str)->bool{
    nonce.len()==32&&nonce.bytes().all(|b|matches!(b,b'0'..=b'9'|b'a'..=b'f'))&&nonce.bytes().any(|b|b!=b'0')
}
fn valid_contrast_request(operation:Operation,percent:u8)->bool{
    percent==0||(operation==Operation::Start&&(1..=40).contains(&percent))
}

fn valid_direct_lan(operation:Operation,adb_serial:Option<&str>,phone_address:Option<&str>,audio:&AudioSelection,
    clock:bool,contrast:u8,qp:bool,direct:bool)->bool{
    !direct||(operation==Operation::Start&&adb_serial.is_none_or(str::is_empty)&&!clock&&contrast==0&&!qp
        &&*audio==AudioSelection::default()
        &&phone_address.is_some_and(|s|s.parse::<std::net::Ipv4Addr>().is_ok_and(|ip|ip.is_private()&&ip.to_string()==s)))
}

fn valid_center_qp_request(operation:Operation,percent:u8,center_qp:bool)->bool{
    !center_qp||(operation==Operation::Start&&percent==0)
}

fn valid_view_menu_request(operation:Operation,contrast:u8,qp:bool,direct:bool,hdr:bool,slot:Option<u8>,reading_lock:bool)->bool{
    (!reading_lock||slot.is_some())&&slot.is_none_or(|s|s<=3&&operation==Operation::Start&&contrast==0&&!qp&&!direct&&!hdr)
}

fn valid_hdr_pip_request(operation:Operation,adb_serial:Option<&str>,contrast:u8,qp:bool,direct:bool,hdr_pip:bool)->bool{
    !hdr_pip||(operation==Operation::Start&&adb_serial.is_some_and(|s|!s.trim().is_empty())&&contrast==0&&!qp&&!direct)
}

fn valid_adb_serial(serial:&str)->bool{
    let b=serial.as_bytes();(1..=128).contains(&b.len())&&b[0].is_ascii_alphanumeric()&&b.iter().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'_'|b'.'|b':'|b'-'))
}
fn valid_exclusive_primary(operation:Operation,serial:Option<&str>,audio:&AudioSelection,clock:bool,
    contrast:u8,qp:bool,direct:bool,hdr:bool,slot:Option<u8>,reading:bool,companion:bool,exclusive:Option<ExclusivePrimaryCodec>)->bool{
    exclusive.is_none()||(operation==Operation::Start&&serial.is_some_and(valid_adb_serial)&&*audio==AudioSelection::default()
        &&!clock&&contrast==0&&!qp&&!direct&&!hdr&&slot.is_none()&&!reading&&!companion)
}

#[cfg(test)]
fn launch(root:&Path,operation:Operation,adb_serial:Option<&str>,phone_address:Option<&str>,audio:&AudioSelection,
    nonce:Option<&str>,audio_clock_owner:Option<&stage_telemetry::Session>,contrast_percent:u8,center_qp:bool,
    direct_source:Option<std::net::Ipv4Addr>)->std::io::Result<(Child,bool)>{
    launch_mode(root,operation,adb_serial,phone_address,audio,nonce,audio_clock_owner,contrast_percent,center_qp,direct_source,false,None,false,None,None,None)
}

fn launch_mode(
    root: &Path,
    operation: Operation,
    adb_serial: Option<&str>,
    phone_address: Option<&str>,
    audio: &AudioSelection,
    nonce: Option<&str>,
    audio_clock_owner:Option<&stage_telemetry::Session>,
    contrast_percent:u8,
    center_qp:bool,
    direct_source:Option<std::net::Ipv4Addr>,
    hdr_pip:bool,view_menu_slot:Option<u8>,reading_lock:bool,companion:Option<&crate::companion_ui::Request>,exclusive:Option<ExclusivePrimaryCodec>,
    deadline:Option<Instant>,
) -> std::io::Result<(Child,bool)> {
    if !valid_exclusive_primary(operation,adb_serial,audio,audio_clock_owner.is_some(),contrast_percent,center_qp,direct_source.is_some(),hdr_pip,view_menu_slot,reading_lock,companion.is_some(),exclusive){return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput,"Invalid exclusive primary request"));}
    if companion.is_some_and(|c|operation!=Operation::Start||!c.current(adb_serial,view_menu_slot,Instant::now())){return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput,"Invalid companion role or expired challenge"));}
    if !valid_view_menu_request(operation,contrast_percent,center_qp,direct_source.is_some(),hdr_pip,view_menu_slot,reading_lock){
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput,"Invalid view-only menu request"));
    }
    if !valid_hdr_pip_request(operation,adb_serial,contrast_percent,center_qp,direct_source.is_some(),hdr_pip){
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput,"Invalid explicit HDR PiP request"));
    }
    if !valid_direct_lan(operation,adb_serial,phone_address,audio,audio_clock_owner.is_some(),contrast_percent,center_qp,direct_source.is_some())
        ||direct_source.is_some_and(|source|!source.is_private()||phone_address==Some(source.to_string().as_str())){
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput,"Invalid LAN-only route request"));
    }
    if !valid_contrast_request(operation,contrast_percent)||!valid_center_qp_request(operation,contrast_percent,center_qp){
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput,"Invalid experimental SDR contrast request"));
    }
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
    command.env_remove("VRFUSION_F1_CHALLENGE");
    match operation {
        Operation::Stop => {
            command.arg("-Stop");
        }
        Operation::Start => {
            if contrast_percent>0{command.arg("-ExperimentalSdrContrastPercent").arg(contrast_percent.to_string());}
            if center_qp{command.arg("-ExperimentalCenterQp");}
            if hdr_pip{command.args(["-Codec","hevc_hdr10","-ExperimentalHdrPip"]);}
            if let Some(codec)=exclusive{command.args(["-ExclusivePrimary","-Codec",codec.as_arg()]);}
            if let Some(slot)=view_menu_slot{command.arg("-ViewMenuSlot").arg(slot.to_string());if reading_lock{command.arg("-ViewMenuReadingLock");}}
            if let Some(c)=companion{command.arg("-CompanionSerial").arg(&c.serial).env("VRFUSION_F1_CHALLENGE",&c.challenge);}
            if let Some(nonce)=nonce{command.env(DIAG_ENV,nonce);}
            command
                .env_remove("VRFUSION_ADB_SERIAL")
                .env_remove("VRFUSION_PHONE_IP");
            if let Some(source)=direct_source{command.arg("-DirectLan").arg("-PcAddress").arg(source.to_string());}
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
    // Check this exact owner's revocation at the last local launch boundary,
    // without holding a mutex across external process creation.
    let clock_requested=operation==Operation::Start&&nonce.is_some_and(valid_diagnostic_nonce)&&capture_clock_playback_only(audio)
        &&audio_clock_owner.is_some_and(stage_telemetry::Session::audio_clock_request_open);
    if clock_requested{command.arg("-AudioCaptureClockEvidence");}
    if deadline.is_some_and(|d|Instant::now()>=d){
        return Err(std::io::Error::new(std::io::ErrorKind::TimedOut,"Launcher preparation expired before spawn."));
    }
    command.spawn().map(|child|(child,clock_requested))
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
    StdoutReadFailed,
}

fn has_diagnostic_namespace(bytes:&[u8])->bool{
    bytes.windows(DIAG_NAMESPACE.len()).any(|part|part==DIAG_NAMESPACE.as_bytes())
}
fn has_audio_clock_namespace(bytes:&[u8])->bool{
    bytes.windows(AUDIO_CLOCK_NAMESPACE.len()).any(|part|part==AUDIO_CLOCK_NAMESPACE.as_bytes())||
        bytes.windows(b"VRFUSION_AUDIO_AGE_".len()).any(|part|part==b"VRFUSION_AUDIO_AGE_")
}
fn has_control_namespace(bytes:&[u8])->bool{
    [b"VRFUSION_START".as_slice(),b"VRFUSION_STOP".as_slice()].into_iter()
        .any(|prefix|bytes.windows(prefix.len()).any(|part|part==prefix))
}
fn has_exclusive_framing(bytes:&[u8])->bool{
    has_control_namespace(bytes)||bytes.windows(b"VRFUSION_EXCLUSIVE_RETIRE_".len()).any(|part|part==b"VRFUSION_EXCLUSIVE_RETIRE_")
}
fn has_stage_namespace(bytes:&[u8])->bool{
    bytes.starts_with(b"VRFUSION_STAGE_")||bytes.starts_with(b"VRFUSION_VRAM_")||bytes.starts_with(b"VRFUSION_ADAPTER_")||bytes.starts_with(b"VRFUSION_CONTRAST_")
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
            // Reserved protocol records wait one byte to distinguish
            // CRLF from a CR progress delimiter. Ordinary CR records remain immediate.
            if pending_cr {
                record(&line,b==b'\n',oversized);
                line.clear(); oversized=false; pending_cr=false;
                if b==b'\n'{continue;}
            }
            if b == b'\r' || b == b'\n' {
                if b==b'\r' && (has_diagnostic_namespace(&line)||has_audio_clock_namespace(&line)||has_stage_namespace(&line)||has_exclusive_framing(&line)){pending_cr=true;continue;}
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
            if stdout{
                let _=tx.send(if read.is_ok(){PipeEvent::StdoutEof}else{PipeEvent::StdoutReadFailed});
            }
        })?;
    Ok(())
}

#[derive(Default)]
struct Log {
    stdout: String,
    stderr: String,
    control:ControlReceipt,
    diagnostic:TerminalDiagnostic,
    exclusive:crate::exclusive_retirement::Receipt,
}

// Exact stdout control records, separate from trimmed user-facing logs. Stop
// and already_running terminate the request; an accepted Start is deliberately
// only an early registration handshake for a potentially long-lived owner.
#[derive(Default)]
struct ControlReceipt {
    start:Option<Status>,
    stop:Option<Status>,
    invalid:bool,
    stdout_eof:bool,
}
impl ControlReceipt {
    fn record(&mut self,stdout:bool,line:&str,terminated:bool,oversized:bool){
        if !stdout{return;}
        if self.stop.is_some()&&(!line.trim().is_empty()||oversized){self.invalid=true;}
        if !has_control_namespace(line.as_bytes()){return;}
        if self.invalid||self.stdout_eof||!terminated||oversized||self.start.is_some()||self.stop.is_some(){
            self.invalid=true;return;
        }
        match line {
            "VRFUSION_START status=accepted"=>self.start=Some(Status::Started),
            "VRFUSION_START status=already_running"=>self.start=Some(Status::AlreadyRunning),
            "VRFUSION_STOP status=stopped"=>self.stop=Some(Status::Stopped),
            "VRFUSION_STOP status=idle"=>self.stop=Some(Status::Idle),
            "VRFUSION_STOP status=timeout"=>self.stop=Some(Status::TimedOut),
            "VRFUSION_STOP status=failed"=>self.stop=Some(Status::Failed),
            _=>self.invalid=true,
        }
    }
    fn start_status(&self)->Option<Status>{
        if self.invalid{return None;}
        self.start.filter(|status|*status!=Status::AlreadyRunning||self.stdout_eof)
    }
    fn stop_status(&self,code:Option<i32>)->Status{
        if self.invalid||!self.stdout_eof{return Status::Failed;}
        match (code,self.stop){
            (Some(0),Some(Status::Stopped))=>Status::Stopped,
            (Some(0),Some(Status::Idle))=>Status::Idle,
            (Some(2),Some(Status::TimedOut))=>Status::TimedOut,
            _=>Status::Failed,
        }
    }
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
        let audio=stage_telemetry::audio_clock_namespace(line)||stage_telemetry::audio_age_namespace(line);
        let reserved=audio || has_diagnostic_namespace(line.as_bytes()) ||
            self.nonce.as_ref().is_some_and(|nonce|line.contains(nonce.as_str()));
        if !stdout{return reserved;}
        if self.candidate.is_some() && (!line.trim().is_empty() || oversized) {
            // No later stdout record may follow the sole terminal marker.
            self.invalid=true;
        }
        // Audio records use the same nonce but have a separate grammar and
        // owner. Never interpret them as a malformed I1 terminal candidate.
        // The preceding terminal-last check still applies to every stdout line.
        if audio{return true;}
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
            PipeEvent::StdoutEof=>{self.control.stdout_eof=true;self.diagnostic.stdout_eof=true;self.exclusive.stdout_eof();},
            PipeEvent::StdoutReadFailed=>{self.control.invalid=true;self.exclusive.stdout_failed();},
            PipeEvent::Record{stdout,line,terminated,oversized}=>{
                self.control.record(stdout,&line,terminated,oversized);
                if !self.exclusive.record(stdout,&line,terminated,oversized) && !self.diagnostic.record(stdout,&line,terminated,oversized) && !oversized && !stage_telemetry::contrast_namespace(&line) {
                    self.record(stdout,&line);
                }
            }
        }
    }
    // Audio cannot be accepted before the launcher handshake. A current-nonce
    // reserved audio line arriving early, terminal evidence, or stdout loss
    // permanently fences this invocation before any later arm.
    fn preaccept_event(&mut self,event:PipeEvent,stages:Option<&stage_telemetry::Session>){
        let lost_stdout=matches!(&event,PipeEvent::StdoutEof|PipeEvent::StdoutReadFailed);
        let retire=match &event{
            PipeEvent::StdoutEof|PipeEvent::StdoutReadFailed=>false,
            PipeEvent::Record{line,..}=>stage_telemetry::audio_clock_namespace(line)&&
                self.diagnostic.nonce.as_ref().is_some_and(|nonce|line.contains(nonce.as_str())),
        };
        let early_contrast=matches!(&event,PipeEvent::Record{stdout:true,line,..} if stage_telemetry::contrast_namespace(line));
        let early_age=matches!(&event,PipeEvent::Record{stdout:true,line,..} if stage_telemetry::audio_age_namespace(line));
        self.event(event);
        if let Some(stages)=stages{
            if early_contrast{stages.retire_contrast();}
            if early_age{stages.retire_audio_age();}
            if lost_stdout{stages.retire_stdout();}
            else if retire||self.diagnostic.candidate.is_some(){stages.retire_audio_clock();}
        }
    }
    fn owned_event(&mut self,event:PipeEvent,stages:&stage_telemetry::Session){
        self.owned_event_with_clock(event,stages,stage_telemetry::ticks);
    }
    fn owned_event_with_clock(&mut self,event:PipeEvent,stages:&stage_telemetry::Session,now:impl FnOnce()->u64){
        match &event{
            PipeEvent::StdoutEof|PipeEvent::StdoutReadFailed=>stages.retire_stdout(),
            PipeEvent::Record{stdout,line,terminated,oversized}=>{
                if stage_telemetry::contrast_namespace(line){
                    stages.record_contrast(*stdout,line,*terminated,*oversized);
                }else if stage_telemetry::audio_age_namespace(line){
                    stages.record_audio_age_with_clock(*stdout,line,*terminated,*oversized,now);
                }else if stage_telemetry::audio_clock_namespace(line){
                    stages.record_audio_clock_with_clock(*stdout,line,*terminated,*oversized,now);
                }else if *stdout&&*terminated&&!*oversized&&!has_diagnostic_namespace(line.as_bytes()){
                    stages.record_with_clock(line,now);
                }
            }
        }
        self.event(event);
        if self.diagnostic.candidate.is_some(){stages.retire_audio_clock();stages.retire_audio_age();}
    }
    fn record(&mut self, stdout: bool, line: &str) {
        let line = line.trim();
        if stdout {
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

fn deadline_exceeded(exit_observed: Option<Instant>, now: Instant, deadline: Instant) -> bool {
    // Existing bounded exit-drain grace applies only when we independently
    // observed the child exit BEFORE the original deadline. A late exit is
    // not proof that the operation was confirmed in time.
    now >= deadline && exit_observed.is_none_or(|t|t >= deadline)
}

fn timeout_outcome(operation:Operation,detail:String)->Outcome{
    outcome(operation,Status::TimedOut,detail)
}

fn follow_owned_stages(mut child:Child,lines:Receiver<PipeEvent>,stages:stage_telemetry::Session,mut log:Log){
    let observed=loop{
        match child.try_wait(){
            Ok(Some(status))=>break Some(status),
            Err(_)=>break None,
            Ok(None)=>{},
        }
        match lines.recv_timeout(POLL){
            Ok(event)=>log.owned_event(event,&stages),
            Err(RecvTimeoutError::Timeout)=>{},
            Err(RecvTimeoutError::Disconnected)=>break None,
        }
    };
    // EOF alone is not proof of process exit. Clear live stages immediately;
    // after exit, drain only terminal evidence within the existing short bound.
    stages.retire_stdout();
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
    stages.finish_with_retirement(end,diagnostic,log.exclusive.finish(end==stage_telemetry::OwnedExit::Clean));
}

fn supervise(mut child: Child, operation: Operation, deadline: Instant, result: Sender<Outcome>,stages:Option<stage_telemetry::Session>,nonce:Option<String>,request_audio_clock:bool,contrast_percent:u8,exclusive:bool) {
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
        if let Some(stages)=&stages{stages.retire_audio_clock();}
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

    let retirement=crate::exclusive_retirement::Receipt::new(exclusive,nonce.as_deref());
    let mut log = Log{diagnostic:TerminalDiagnostic{nonce,..TerminalDiagnostic::default()},exclusive:retirement,..Log::default()};
    let mut exit: Option<(ExitStatus, Instant)> = None;
    let mut streams_closed = false;
    loop {
        let wait=if exit.is_some(){POLL}else{POLL.min(deadline.saturating_duration_since(Instant::now()))};
        if !streams_closed {
            match lines.recv_timeout(wait) {
                Ok(event) => log.preaccept_event(event,stages.as_ref()),
                Err(RecvTimeoutError::Disconnected) => {
                    streams_closed=true;
                    if let Some(stages)=&stages{stages.retire_stdout();}
                },
                Err(RecvTimeoutError::Timeout) => {}
            }
        } else {
            thread::sleep(wait);
        }

        if exit.is_none() {
            match child.try_wait() {
                Ok(Some(status)) => exit = Some((status, Instant::now())),
                Ok(None) => {}
                Err(error) => {
                    if let Some(stages)=&stages{stages.retire_audio_clock();}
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

        if deadline_exceeded(exit.as_ref().map(|(_,observed)|*observed), Instant::now(), deadline) {
            if let Some(stages)=&stages{stages.retire_audio_clock();}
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
        if operation == Operation::Start {
            if let Some(status) = log.control.start_status() {
                // accepted proves the stop protocol is registered, not that SteamVR or the phone is ready.
                // already_running is a terminating request; require its success exit.
                let can_report = match (status, exit.as_ref()) {
                    (Status::Started, None) => true,
                    (Status::Started, Some((exit, _))) => exit.success(),
                    (Status::AlreadyRunning, Some((exit, _))) => exit.success(),
                    _ => false,
                };
                if can_report {
                    let sent = result.send(outcome(
                        operation,
                        status,
                        log.detail(String::new()).trim().into(),
                    )).is_ok();
                    if status==Status::Started{
                        if let Some(stages)=stages.as_ref(){
                            if sent && request_audio_clock && exit.is_none(){
                                if let Some(nonce)=log.diagnostic.nonce.as_deref(){stages.arm_audio_clock(nonce);}
                                else{stages.retire_audio_clock();}
                            }else{stages.retire_audio_clock();}
                            if sent&&exit.is_none(){
                                stages.arm_contrast(contrast_percent);
                                if let Some(nonce)=log.diagnostic.nonce.as_deref(){stages.arm_audio_age(nonce);}
                            }
                            follow_owned_stages(child,lines,stages.clone(),log);return;
                        }
                    }
                    if let Some(stages)=&stages{stages.retire_audio_clock();}
                    drop(lines);
                    let _ = child.wait(); // The worker, not egui, reaps the actual session later.
                    return;
                }
            }
        }

        if let Some((status, observed_at)) = exit {
            // A descendant might inherit a pipe. Never block on EOF after the launcher itself exits.
            if streams_closed || observed_at.elapsed() >= EXIT_DRAIN {
                if let Some(stages)=&stages{stages.retire_audio_clock();}
                let status_kind = if operation == Operation::Stop {
                    log.control.stop_status(status.code())
                } else {
                    Status::Failed
                };
                let detail=if status.success()&&status_kind==Status::Failed {
                    // A clean child exit is not affirmative control evidence.
                    // Report why the UI cannot confirm the requested operation.
                    let reason=if operation==Operation::Stop{"Stop not confirmed: missing, malformed or incomplete launcher receipt."}
                        else{"Start not confirmed: missing, malformed or incomplete launcher receipt."};
                    format!("{reason} ({status})")
                }else{status.to_string()};
                let mut failure=outcome(
                    operation,
                    status_kind,
                    log.detail(detail),
                );
                if operation==Operation::Start && status_kind==Status::Failed {
                    if let Some(code)=log.diagnostic.failed_code(status.code()){failure.diagnostic=Some(code);}
                }
                let _ = result.send(failure);
                return;
            }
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

    #[test]
    fn common_control_receipt_requires_complete_exact_stdout_and_terminal_stop(){
        fn parse(bytes:&[u8],eof:bool)->Log{
            let mut log=Log::default();
            bounded_records(BufReader::with_capacity(3,bytes),|line,terminated,oversized|{
                log.event(PipeEvent::Record{stdout:true,line:String::from_utf8_lossy(line).into_owned(),terminated,oversized});
            }).unwrap();
            if eof{log.event(PipeEvent::StdoutEof);}
            log
        }
        assert_eq!(parse(b"VRFUSION_STOP status=stopped\r\n",true).control.stop_status(Some(0)),Status::Stopped);
        assert_eq!(parse(b"notice\r\nVRFUSION_STOP status=idle\n\n",true).control.stop_status(Some(0)),Status::Idle);
        for malformed in [
            b"VRFUSION_STOP status=stopped".as_slice(),
            b"VRFUSION_STOP status=stopped\r",
            b"VRFUSION_STOP status=stopped\r\r\n",
            b" VRFUSION_STOP status=stopped\n",
            b"VRFUSION_STOP status=stopped \n",
            b"VRFUSION_STOP status=stopped\nVRFUSION_STOP status=stopped\n",
            b"VRFUSION_STOP status=idle\nVRFUSION_STOP status=stopped\n",
            b"VRFUSION_STOP status=stopped\nlate output\n",
            b"VRFUSION_START status=accepted\nVRFUSION_STOP status=stopped\n",
        ]{assert_eq!(parse(malformed,true).control.stop_status(Some(0)),Status::Failed,"{:?}",malformed);}
        let mut oversized=b"VRFUSION_STOP status=stopped".to_vec();oversized.extend(std::iter::repeat_n(b' ',LOG_LIMIT));oversized.push(b'\n');
        assert_eq!(parse(&oversized,true).control.stop_status(Some(0)),Status::Failed);
        assert_eq!(parse(b"VRFUSION_STOP status=stopped\n",false).control.stop_status(Some(0)),Status::Failed);
        let mut failed=Log::default();failed.event(PipeEvent::Record{stdout:true,line:"VRFUSION_STOP status=stopped".into(),terminated:true,oversized:false});
        failed.event(PipeEvent::StdoutReadFailed);assert_eq!(failed.control.stop_status(Some(0)),Status::Failed);
        let mut stderr=Log::default();stderr.event(PipeEvent::Record{stdout:false,line:"VRFUSION_STOP status=stopped".into(),terminated:true,oversized:false});stderr.event(PipeEvent::StdoutEof);
        assert_eq!(stderr.control.stop_status(Some(0)),Status::Failed);
        assert_eq!(parse(b"VRFUSION_START status=accepted\n",false).control.start_status(),Some(Status::Started));
        assert_eq!(parse(b"VRFUSION_START status=already_running\n",false).control.start_status(),None);
        assert_eq!(parse(b"VRFUSION_START status=already_running\r\n",true).control.start_status(),Some(Status::AlreadyRunning));
        for malformed in [b"VRFUSION_START status=accepted".as_slice(),b"VRFUSION_START status=accepted\r",b" VRFUSION_START status=accepted\n",b"VRFUSION_START status=accepted\nVRFUSION_START status=already_running\n"]{
            assert_eq!(parse(malformed,true).control.start_status(),None);
        }
    }

    #[test]
    fn exclusive_markers_require_lf_or_crlf_not_progress_cr(){
        let nonce="0123456789abcdef0123456789abcdef";
        let mut r=crate::exclusive_retirement::Receipt::new(true,Some(nonce));
        let bytes=format!("VRFUSION_START status=accepted\r\nVRFUSION_EXCLUSIVE_RETIRE_V1 {nonce} OK\r\n");
        bounded_records(BufReader::with_capacity(3,bytes.as_bytes()),|line,term,over|{r.record(true,std::str::from_utf8(line).unwrap(),term,over);}).unwrap();
        r.stdout_eof();assert_eq!(r.finish(true),Some(crate::exclusive_retirement::Evidence::Verified));
        let mut bad=crate::exclusive_retirement::Receipt::new(true,Some(nonce));
        let bytes=format!("VRFUSION_START status=accepted\rprogress\nVRFUSION_EXCLUSIVE_RETIRE_V1 {nonce} OK\r\n");
        bounded_records(BufReader::with_capacity(3,bytes.as_bytes()),|line,term,over|{bad.record(true,std::str::from_utf8(line).unwrap(),term,over);}).unwrap();
        bad.stdout_eof();assert_eq!(bad.finish(true),Some(crate::exclusive_retirement::Evidence::Unconfirmed));
    }

    struct Stub(PathBuf);

    fn allocate_stub_dir(mut candidate: impl FnMut() -> PathBuf) -> PathBuf {
        loop {
            let path = candidate();
            match fs::create_dir(&path) {
                Ok(()) => return path,
                // Windows can reuse a PID after a previous test process crashed.
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => panic!("cannot create test directory: {err}"),
            }
        }
    }

    impl Stub {
        fn new(body: &str) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = allocate_stub_dir(|| std::env::temp_dir().join(format!(
                "VRFusion test {} {}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )));
            let stub = Self(path);
            fs::write(stub.0.join("Start_VR_Session.ps1"), body).unwrap();
            stub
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
    fn stub_allocator_skips_existing_directory_without_touching_it() {
        let owner = Stub::new("original");
        let occupied = owner.0.clone();
        let fresh = owner.0.join("fresh");
        let mut candidates = [occupied.clone(), fresh.clone()].into_iter();
        assert_eq!(allocate_stub_dir(|| candidates.next().unwrap()), fresh);
        assert_eq!(fs::read_to_string(occupied.join("Start_VR_Session.ps1")).unwrap(), "original");
    }

    #[test]
    fn owned_start_keeps_stage_pipe_and_clears_on_exit() {
        let stub=Stub::new(r#"
Write-Output 'VRFUSION_START status=accepted'
Add-Type -Name Tick -Namespace StageTest -MemberDefinition '[System.Runtime.InteropServices.DllImport("kernel32.dll")] public static extern ulong GetTickCount64();'
Write-Output 'VRFUSION_STAGE_OWNER_V1 ff 2'
$t=[StageTest.Tick]::GetTickCount64()
[Console]::Error.WriteLine("VRFUSION_STAGE_V1 ff 2 99 2 $t 9 9 9 9")
[Console]::Error.WriteLine("VRFUSION_STAGE_AGE_DROPS_V1 ff 2 99 $t 9 9 END_DROPS")
Write-Output "VRFUSION_STAGE_V1 ff 2 3 2 $t 1 2 3 5"
Write-Output "VRFUSION_STAGE_AGE_DROPS_V1 ff 2 1 $t 2 3 END_DROPS"
Start-Sleep -Milliseconds 1000
"#);
        let stage=stage_telemetry::Session::default();
        let other=stage_telemetry::Session::default();
        let rx=run_owned_start(stub.0.clone(),None,None,AudioSelection::default(),stage.clone());
        assert_eq!(rx.recv_timeout(Duration::from_secs(15)).unwrap().status,Status::Started);
        let deadline=Instant::now()+Duration::from_secs(10);
        let (snapshot,age)=loop{
            if let (Some(s),Some(a))=stage.stage_and_age_with_clock(stage_telemetry::ticks){break (s,a);}
            assert!(Instant::now()<deadline,"owned stdout record not received");
            thread::sleep(POLL);
        };
        assert_eq!(snapshot.us,[1,2,3,5]);
        assert_eq!((age.before_encode,age.before_send),(2,3));
        assert_eq!(other.stage_and_age_with_clock(stage_telemetry::ticks),(None,None));
        let deadline=Instant::now()+Duration::from_secs(2);
        while stage.stage_and_age_with_clock(stage_telemetry::ticks)!=(None,None){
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
        let stdout_only=std::env::var_os("VRFUSION_SYNTHETIC_KEEP_STDERR").is_some();
        if stdout_only {
            let close_gate=gate.with_file_name("close-gate");
            let deadline=Instant::now()+Duration::from_secs(12);
            while !close_gate.exists()&&Instant::now()<deadline{thread::sleep(POLL);}
            if !close_gate.exists(){std::process::exit(8);}
        }
        let closed=unsafe{
            let out=GetStdHandle((-11i32) as u32);
            let err=GetStdHandle((-12i32) as u32);
            let a=CloseHandle(out)!=0;
            let b=stdout_only||CloseHandle(err)!=0;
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
    fn actual_stdout_only_eof_retires_reports_while_process_and_stderr_remain_open(){
        let stub=Stub::new("");
        let mut child=Command::new(std::env::current_exe().unwrap())
            .args(["--exact","session_control::tests::closed_pipes_child_fixture","--nocapture"])
            .env("VRFUSION_SYNTHETIC_EOF_GATE",stub.0.join("exit-gate"))
            .env("VRFUSION_SYNTHETIC_KEEP_STDERR","1")
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let (tx,rx)=mpsc::sync_channel(128);
        drain(child.stdout.take().unwrap(),Stream::Stdout,tx.clone()).unwrap();
        drain(child.stderr.take().unwrap(),Stream::Stderr,tx).unwrap();
        let deadline=Instant::now()+Duration::from_secs(8);
        loop {
            match rx.recv_timeout(POLL){
                Ok(PipeEvent::Record{stdout:true,line,..}) if line=="VRFUSION_START status=accepted"=>break,
                Ok(PipeEvent::StdoutEof|PipeEvent::StdoutReadFailed)|Err(RecvTimeoutError::Disconnected)=>panic!("fixture lost stdout before close gate"),
                Ok(_)|Err(RecvTimeoutError::Timeout)=>{},
            }
            assert!(Instant::now()<deadline,"fixture did not accept");
        }
        assert!(child.try_wait().unwrap().is_none());
        let owner=stage_telemetry::Session::default();let tick=stage_telemetry::ticks();
        owner.record("VRFUSION_STAGE_OWNER_V1 ff 2",tick);
        owner.record(&format!("VRFUSION_STAGE_V1 ff 2 1 1 {tick} 1 2 3 6"),tick);
        owner.record(&format!("VRFUSION_VRAM_V2 ff 2 1 {tick} high 950 0 1 1 END_VRAM"),tick);
        const NONCE:&str="0123456789abcdef0123456789abcdef";
        owner.arm_audio_clock(NONCE);
        owner.record_audio_clock_with_clock(true,&format!("VRFUSION_AUDIO_CLOCK_V1 {NONCE} {tick} 3 1 1 1 1"),true,false,||tick);
        assert!(owner.snapshot(tick).is_some()&&owner.vram_snapshot(tick).is_some());
        assert!(owner.audio_clock_snapshot_with_clock(||tick).is_some());
        let observer=owner.clone();
        let worker=thread::spawn(move||follow_owned_stages(child,rx,observer,Log::default()));
        fs::write(stub.0.join("close-gate"),b"go").unwrap();
        let deadline=Instant::now()+Duration::from_secs(1);
        while owner.snapshot(tick).is_some()||owner.vram_snapshot(tick).is_some()||owner.audio_clock_snapshot_with_clock(||tick).is_some(){
            // Fixed source time cannot expire via the 2.5/8-second TTLs.
            assert!(Instant::now()<deadline,"stdout-only EOF did not retire current reports");
            thread::sleep(POLL);
        }
        assert!(owner.ended().is_none(),"stdout EOF falsely declared process exit");
        fs::write(stub.0.join("exit-gate"),b"go").unwrap();
        worker.join().unwrap();
        assert_eq!(owner.ended(),Some(stage_telemetry::OwnedExit::Failed));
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
            format!("VRFUSION_DIAG_V1 {nonce} START 0202\n"),
            format!("VRFUSION_DIAG_V1 {nonce} START 0112\n"),
            format!("VRFUSION_DIAG_V1 {nonce} START 0207\n"),
            format!("VRFUSION_DIAG_V1 {nonce} START 208\n"),
            format!("VRFUSION_DIAG_V1 {} START 107\n","a".repeat(32)),
            format!("{valid}{}\n","x".repeat(LOG_LIMIT)),
            format!("VRFUSION_DIAG_V1 {nonce} START 107\u{fffd}\n"),
        ]{assert_eq!(check(bad.as_bytes(),true,Some(7),true),None);}
        for (id,code) in [("100",Code::AckTimeout),("110",Code::AdbSelectedUnavailable),("111",Code::AdbSelectionAmbiguous),("202",Code::DeviceRemoved),("112",Code::WindowsSleepBias),("113",Code::WindowsPowerClockUnknown),("114",Code::DirectLanUnavailable),("206",Code::VideoPeerReadyRejected),("207",Code::VideoPeerReadyTimeout)]{
            let line=format!("VRFUSION_DIAG_V1 {nonce} START {id}\n");
            assert_eq!(check(line.as_bytes(),true,Some(2),true),Some(code));
        }
        let invalid_then_valid=format!("VRFUSION_DIAG_V1 {nonce} START 0107\n{valid}\n");
        assert_eq!(check(invalid_then_valid.as_bytes(),true,Some(7),true),None);
    }

    #[test]
    fn owned_adapter_requires_complete_stdout_and_independent_attempt() {
        let owner=stage_telemetry::Session::default();
        let mut log=Log::default();
        let mut record=|stdout,line:&str,terminated|log.owned_event_with_clock(
            PipeEvent::Record{stdout,line:line.into(),terminated,oversized:false},&owner,||100);
        record(true,"VRFUSION_ADAPTER_V1 1 0 END_ADAPTER",true);
        record(false,"VRFUSION_ADAPTER_V1 2 201 END_ADAPTER",true);
        assert!(owner.adapter_failure().is_none());
        record(true,"VRFUSION_ADAPTER_V1 2 201 END_ADAPTER",false);
        assert!(owner.adapter_failure().is_none());
        record(true,"VRFUSION_ADAPTER_V1 2 201 END_ADAPTER",true);
        assert_eq!(owner.adapter_failure(),Some(Code::AdapterLuidMismatch));
        record(true,"VRFUSION_STAGE_CLEAR_V1",true);
        assert_eq!(owner.adapter_failure(),Some(Code::AdapterLuidMismatch));
        record(true,"VRFUSION_ADAPTER_V1 3 0 END_ADAPTER",true);
        assert!(owner.adapter_failure().is_none());
        record(true,"VRFUSION_ADAPTER_V1 4 200 END_ADAPTER",true);
        assert_eq!(owner.adapter_failure(),Some(Code::NoNvidiaAdapter));
        log.owned_event_with_clock(PipeEvent::StdoutEof,&owner,||101);
        assert!(owner.adapter_failure().is_none());
    }
    #[test]
    fn owned_vram_requires_complete_stdout_record_and_crlf_is_supported(){
        let owner=stage_telemetry::Session::default();
        let mut log=Log::default();
        let mut record=|data:&str,stdout:bool,now:u64|{
            bounded_records(BufReader::with_capacity(3,data.as_bytes()),|r,terminated,oversized|{
                log.owned_event_with_clock(PipeEvent::Record{stdout,line:String::from_utf8_lossy(r).into_owned(),terminated,oversized},&owner,||now);
            }).unwrap();
        };
        record("VRFUSION_STAGE_OWNER_V1 ff 2\r\n",true,100);
        let v="VRFUSION_VRAM_V2 ff 2 1 100 high 950 0 1 1 END_VRAM";
        for tail in [v.into(),format!("{v}\r"),format!("{v}\rprogress\n"),format!("{v}{}\n","x".repeat(LOG_LIMIT))]{
            record(&tail,true,100);assert!(owner.vram_snapshot(100).is_none());
        }
        record(&format!("{v}\r\n"),false,100);assert!(owner.vram_snapshot(100).is_none());
        record(&format!("{v}\r\n"),true,100);assert!(owner.vram_snapshot(100).is_some());
        record("VRFUSION_VRAM_V2 ff 2 2 101 normal 100 0 0 0\n",true,101);
        assert_eq!(owner.vram_snapshot(101).unwrap().pressure,stage_telemetry::VramPressure::High);
        record("VRFUSION_STAGE_EPOCH_V1 ff 3\n",true,102);assert!(owner.vram_snapshot(102).is_none());
    }

    #[test]
    fn stdout_terminal_events_immediately_retire_all_reports_and_fence_late_generations(){
        let event=|line:&str|PipeEvent::Record{stdout:true,line:line.into(),terminated:true,oversized:false};
        for before_accept in [false,true] {
            for close in [PipeEvent::StdoutEof,PipeEvent::StdoutReadFailed] {
                let mut log=Log::default();let owner=stage_telemetry::Session::default();
                let clone=owner.clone();
                let feed=|log:&mut Log,g:&str,at:u64|{
                    for line in [format!("VRFUSION_STAGE_OWNER_V1 {g} 2"),
                        format!("VRFUSION_STAGE_V1 {g} 2 1 1 {at} 1 2 3 6"),
                        format!("VRFUSION_VRAM_V2 {g} 2 1 {at} high 950 0 1 1 END_VRAM")] {
                        log.owned_event_with_clock(event(&line),&clone,||at);
                    }
                };
                if before_accept {log.preaccept_event(close,Some(&owner));}
                else {
                    feed(&mut log,"ff",100);
                    assert!(owner.snapshot(100).is_some()&&owner.vram_snapshot(100).is_some());
                    log.owned_event_with_clock(close,&owner,||100);
                }
                assert!(owner.snapshot(100).is_none()&&owner.vram_snapshot(100).is_none());
                assert!(owner.ended().is_none());
                log.owned_event_with_clock(event("VRFUSION_STAGE_CLEAR_V1"),&owner,||101);
                feed(&mut log,"fe",101);
                assert!(owner.snapshot(101).is_none()&&owner.vram_snapshot(101).is_none());
            }
        }
    }

    #[test]
    fn audio_age_namespace_uses_owned_stdout_and_no_log_nonce(){
        const NONCE:&str="0123456789abcdef0123456789abcdef";
        let make_log=||Log{diagnostic:TerminalDiagnostic{nonce:Some(NONCE.into()),..TerminalDiagnostic::default()},..Log::default()};
        let report=format!("VRFUSION_AUDIO_AGE_V1 {NONCE} 100 8 12 END_AGE");
        let event=|line:&str|PipeEvent::Record{stdout:true,line:line.into(),terminated:true,oversized:false};
        let owner=stage_telemetry::Session::default();owner.arm_audio_age(NONCE);
        let mut log=make_log();
        bounded_records(BufReader::with_capacity(3,format!("{report}\r\n").as_bytes()),|r,terminated,oversized|{
            log.owned_event_with_clock(PipeEvent::Record{stdout:true,line:String::from_utf8_lossy(r).into_owned(),terminated,oversized},&owner,||100);
        }).unwrap();
        assert_eq!(owner.audio_age_snapshot_with_clock(||100),Some((8,12)));
        assert!(!log.detail(String::new()).contains(NONCE));
        assert!(!log.detail(String::new()).contains("VRFUSION_AUDIO_AGE_"));
        log.owned_event_with_clock(event(&format!("VRFUSION_AUDIO_AGE_CLEAR_V1 {NONCE}")),&owner,||101);
        log.owned_event_with_clock(event(&report),&owner,||102);
        assert!(owner.audio_age_snapshot_with_clock(||102).is_none());
        let early=stage_telemetry::Session::default();let mut log=make_log();
        log.preaccept_event(event(&report),Some(&early));early.arm_audio_age(NONCE);
        log.owned_event_with_clock(event(&report),&early,||100);
        assert!(early.audio_age_snapshot_with_clock(||100).is_none());
        let owner=stage_telemetry::Session::default();owner.arm_audio_age(NONCE);
        log.owned_event_with_clock(event(&report),&owner,||100);
        log.owned_event(PipeEvent::StdoutEof,&owner);
        assert!(owner.audio_age_snapshot_with_clock(||101).is_none());
    }
    #[test]
    fn audio_namespace_isolated_from_terminal_diagnostic_and_fenced_by_owned_lifecycle(){
        const NONCE:&str="0123456789abcdef0123456789abcdef";
        const OTHER:&str="fedcba9876543210fedcba9876543210";
        let make_log=||Log{diagnostic:TerminalDiagnostic{nonce:Some(NONCE.into()),..TerminalDiagnostic::default()},..Log::default()};
        let report=format!("VRFUSION_AUDIO_CLOCK_V1 {NONCE} 100 3 1 1 1 1");
        let terminal=format!("VRFUSION_DIAG_V1 {NONCE} START 107");
        let event=|line:&str|PipeEvent::Record{stdout:true,line:line.into(),terminated:true,oversized:false};
        let owner=stage_telemetry::Session::default();owner.arm_audio_clock(NONCE);
        let mut log=make_log();
        // Actual splitter must recognize CRLF for both reserved namespaces,
        // and the audio record must not poison a later real I1 marker.
        bounded_records(BufReader::with_capacity(3,format!("{report}\r\n").as_bytes()),|r,terminated,oversized|{
            log.owned_event_with_clock(PipeEvent::Record{stdout:true,line:String::from_utf8_lossy(r).into_owned(),terminated,oversized},&owner,||100);
        }).unwrap();
        assert_eq!(owner.audio_clock_snapshot_with_clock(||100).unwrap().packets,3);
        assert!(!log.diagnostic.invalid);
        log.owned_event_with_clock(event(&terminal),&owner,||101);
        assert!(owner.audio_clock_snapshot_with_clock(||101).is_none());
        log.owned_event(PipeEvent::StdoutEof,&owner);
        assert_eq!(log.diagnostic.failed_code(Some(1)),Some(Code::ResourceBusy));
        assert!(!log.detail(String::new()).contains(NONCE));
        assert!(!log.detail(String::new()).contains(AUDIO_CLOCK_NAMESPACE));
        assert!(!log.detail(String::new()).contains(DIAG_NAMESPACE));
        // A later audio stdout line invalidates the terminal-last rule even
        // though it has its own grammar and cannot revive the retired owner.
        log.owned_event_with_clock(event(&report),&owner,||102);
        assert!(log.diagnostic.failed_code(Some(1)).is_none());
        assert!(owner.audio_clock_snapshot_with_clock(||102).is_none());
        for close in [PipeEvent::StdoutEof,PipeEvent::StdoutReadFailed]{
            let owner=stage_telemetry::Session::default();owner.arm_audio_clock(NONCE);
            let mut log=make_log();
            log.owned_event_with_clock(event(&report),&owner,||100);
            assert!(owner.audio_clock_snapshot_with_clock(||100).is_some());
            log.owned_event(close,&owner);
            log.owned_event_with_clock(event(&report),&owner,||101);
            assert!(owner.audio_clock_snapshot_with_clock(||101).is_none());
        }
        let early=stage_telemetry::Session::default();
        let mut log=make_log();
        log.preaccept_event(event(&report),Some(&early));
        early.arm_audio_clock(NONCE);
        log.owned_event_with_clock(event(&report),&early,||100);
        assert!(early.audio_clock_snapshot_with_clock(||100).is_none());
        let fresh=stage_telemetry::Session::default();
        let mut log=make_log();
        log.preaccept_event(event(&report.replace(NONCE,OTHER)),Some(&fresh));
        fresh.arm_audio_clock(NONCE);
        log.owned_event_with_clock(event(&report),&fresh,||100);
        assert!(fresh.audio_clock_snapshot_with_clock(||100).is_some());
        log.owned_event_with_clock(event(&format!("VRFUSION_AUDIO_CLOCK_CLEAR_V1 {NONCE}")),&fresh,||101);
        log.owned_event_with_clock(event(&report),&fresh,||102);
        assert!(fresh.audio_clock_snapshot_with_clock(||102).is_none());
        let false_request=stage_telemetry::Session::default();
        let mut log=make_log();
        log.owned_event_with_clock(event(&report),&false_request,||100);
        assert!(false_request.audio_clock_snapshot_with_clock(||100).is_none());
    }

    #[test]
    fn actual_owned_start_arms_clock_only_for_explicit_playback_without_mic(){
        // A synthetic launcher script only; no audio helper, phone or endpoint
        // is opened. A following ordinary video stage acts as a pipe-order
        // acknowledgement that the preceding audio record was consumed.
        for (request,mic,legacy,want_flag,want_report) in [
            (true,false,false,true,true),(false,false,false,false,false),
            (true,true,false,false,false),(true,false,true,true,false),
        ]{
            let stub=Stub::new(r#"
param([string]$AudioPlaybackEndpoint,[switch]$AudioMic,[switch]$AudioCaptureClockEvidence)
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'flag'),$(if($AudioCaptureClockEvidence){'1'}else{'0'}))
Write-Output 'VRFUSION_START status=accepted'
Add-Type -Name Tick -Namespace AudioClockTest -MemberDefinition '[System.Runtime.InteropServices.DllImport("kernel32.dll")] public static extern ulong GetTickCount64();'
$n=$env:VRFUSION_UI_DIAG_NONCE
$t=[AudioClockTest.Tick]::GetTickCount64()
if(Test-Path -LiteralPath (Join-Path $PSScriptRoot 'legacy-output')){
    Write-Output 'VRAUDIO_CAPTURE_CLOCK_V1 packets=3 pairs=1 unusable=1 no_delta=1 exact=1'
}else{Write-Output "VRFUSION_AUDIO_CLOCK_V1 $n $t 3 1 1 1 1"}
Write-Output 'VRFUSION_STAGE_OWNER_V1 ff 2'
Write-Output "VRFUSION_STAGE_V1 ff 2 3 2 $t 1 2 3 5"
$gate=Join-Path $PSScriptRoot 'exit-gate'
$clock=[Diagnostics.Stopwatch]::StartNew()
while(!(Test-Path -LiteralPath $gate) -and $clock.ElapsedMilliseconds -lt 10000){Start-Sleep -Milliseconds 40}
exit 0
"#);
            if legacy{fs::write(stub.0.join("legacy-output"),b"1").unwrap();}
            let owner=stage_telemetry::Session::default();
            let audio=AudioSelection{playback_endpoint:Some("fixture playback".into()),mic,mic_render_endpoint:None};
            let rx=run_owned_start_with_audio_clock(stub.0.clone(),None,None,audio,owner.clone(),request);
            let accepted=rx.recv_timeout(Duration::from_secs(15)).unwrap();
            assert_eq!(accepted.status,Status::Started);
            let deadline=Instant::now()+Duration::from_secs(8);
            while owner.snapshot(stage_telemetry::ticks()).is_none(){
                assert!(Instant::now()<deadline,"ordinary stage after audio report not received");
                thread::sleep(POLL);
            }
            assert_eq!(fs::read_to_string(stub.0.join("flag")).unwrap(),if want_flag{"1"}else{"0"});
            assert_eq!(owner.audio_clock_snapshot().map(|counts|counts.packets),want_report.then_some(3));
            owner.retire_audio_clock();
            assert!(owner.audio_clock_snapshot().is_none());
            fs::write(stub.0.join("exit-gate"),b"go").unwrap();
            let deadline=Instant::now()+Duration::from_secs(5);
            while owner.ended().is_none(){assert!(Instant::now()<deadline);thread::sleep(POLL);}
            assert!(owner.audio_clock_snapshot().is_none());
        }
    }

    #[test]
    fn actual_clock_flag_absent_for_nonowned_rng_failure_retired_stop_and_legacy_start(){
        const NONCE:&str="0123456789abcdef0123456789abcdef";
        let body=r#"
param([switch]$Stop,[string]$AudioPlaybackEndpoint,[switch]$AudioMic,[string]$AudioMicRenderEndpoint,[switch]$AudioCaptureClockEvidence)
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'flag'),$(if($AudioCaptureClockEvidence){'1'}else{'0'}))
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'nonce-present'),$(if($env:VRFUSION_UI_DIAG_NONCE){'1'}else{'0'}))
if($Stop){Write-Output 'VRFUSION_STOP status=stopped'}
else{Write-Output 'VRFUSION_START status=accepted'}
exit 0
"#;
        let playback=||AudioSelection{playback_endpoint:Some("fixture playback".into()),mic:false,mic_render_endpoint:None};
        for (op,owned,retired,rng_ok,audio) in [
            (Operation::Start,false,false,true,playback()), // no owned report state
            (Operation::Start,true,false,false,playback()), // RNG failure, still ordinary Start
            (Operation::Start,true,true,true,playback()), // prelaunch retirement
            (Operation::Start,true,false,true,AudioSelection::default()), // no playback
            (Operation::Start,true,false,true,AudioSelection{playback_endpoint:Some("   ".into()),..playback()}), // launcher rejects blank diagnostic source
            (Operation::Start,true,false,true,AudioSelection{mic:true,mic_render_endpoint:Some("fixture monitor".into()),..playback()}),
            (Operation::Stop,true,false,true,playback()),
        ]{
            let stub=Stub::new(body);
            let stages=owned.then(stage_telemetry::Session::default);
            if retired{stages.as_ref().unwrap().retire_audio_clock();}
            let rx=run_with_audio_timeout_with_nonce(stub.0.clone(),op,None,None,audio,wait_limit(op),stages.clone(),true,0,false,false,move||rng_ok.then(||NONCE.into()));
            let outcome=rx.recv_timeout(Duration::from_secs(15)).unwrap();
            assert_eq!(outcome.status,if op==Operation::Stop{Status::Stopped}else{Status::Started});
            assert_eq!(fs::read_to_string(stub.0.join("flag")).unwrap(),"0");
            assert_eq!(fs::read_to_string(stub.0.join("nonce-present")).unwrap(),if op==Operation::Start&&rng_ok{"1"}else{"0"});
            if let Some(stages)=stages.filter(|_|op==Operation::Start){
                let deadline=Instant::now()+Duration::from_secs(5);
                while stages.ended().is_none(){assert!(Instant::now()<deadline);thread::sleep(POLL);}
                assert!(stages.audio_clock_snapshot().is_none());
            }
        }
        // The preexisting owned Start entry point remains default-off.
        let stub=Stub::new(body);
        let stages=stage_telemetry::Session::default();
        let rx=run_owned_start(stub.0.clone(),None,None,playback(),stages.clone());
        assert_eq!(rx.recv_timeout(Duration::from_secs(15)).unwrap().status,Status::Started);
        assert_eq!(fs::read_to_string(stub.0.join("flag")).unwrap(),"0");
        let deadline=Instant::now()+Duration::from_secs(5);
        while stages.ended().is_none(){assert!(Instant::now()<deadline);thread::sleep(POLL);}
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
    fn launcher_supervisor_rejects_malformed_start_stop_receipts(){
        // Every stub is an isolated short-lived PowerShell process. Exercise
        // the actual piped supervisor rather than a duplicate parsing model.
        for (operation,body) in [
            (Operation::Start,"[Console]::Write('VRFUSION_START status=accepted')"),
            (Operation::Start,"Write-Output ' VRFUSION_START status=accepted'"),
            (Operation::Stop,"[Console]::Write('VRFUSION_STOP status=stopped')"),
            (Operation::Stop,"[Console]::Write(('VRFUSION_STOP status=stopped'+[char]13))"),
            (Operation::Stop,"Write-Output 'VRFUSION_STOP status=stopped'; Write-Output 'VRFUSION_STOP status=stopped'"),
            (Operation::Stop,"Write-Output 'VRFUSION_STOP status=stopped'; Write-Output 'late output'"),
        ]{
            let stub=Stub::new(&format!("param([switch]$Stop)\n{body}\nexit 0"));
            let result=stub.run(operation);
            assert_eq!(result.status,Status::Failed,"{}: {}",body,result.detail);
            assert!(result.detail.contains(if operation==Operation::Stop{"Stop not confirmed:"}else{"Start not confirmed:"}),"{}",result.detail);
        }
    }

    #[test]
    fn owned_contrast_stdout_reports_only_the_expected_scene_receipt(){
        let stub=Stub::new(r#"
param([int]$ExperimentalSdrContrastPercent=0)
Write-Output 'VRFUSION_START status=accepted'
Write-Output "VRFUSION_CONTRAST_V1 $ExperimentalSdrContrastPercent"
$clock=[Diagnostics.Stopwatch]::StartNew()
while(!(Test-Path -LiteralPath (Join-Path $PSScriptRoot 'exit-gate')) -and $clock.ElapsedMilliseconds -lt 10000){Start-Sleep -Milliseconds 40}
exit 0
"#);
        let owner=stage_telemetry::Session::default();
        let rx=run_owned_start_with_experiments(stub.0.clone(),None,None,AudioSelection::default(),owner.clone(),false,20,false);
        assert_eq!(rx.recv_timeout(Duration::from_secs(15)).unwrap().status,Status::Started);
        let deadline=Instant::now()+Duration::from_secs(5);
        while owner.contrast_snapshot()!=Some((20,true)){assert!(Instant::now()<deadline);thread::sleep(POLL);}
        fs::write(stub.0.join("exit-gate"),b"go").unwrap();
        let deadline=Instant::now()+Duration::from_secs(5);
        while owner.ended().is_none(){assert!(Instant::now()<deadline);thread::sleep(POLL);}
        assert_eq!(owner.contrast_snapshot(),None);
    }

    #[test]
    fn direct_lan_start_is_explicit_and_never_uses_adb_or_audio(){
        let body=r#"
param([switch]$DirectLan,[string]$PcAddress,[string]$PhoneAddress,[string]$AdbSerial)
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'mode'),"$DirectLan|$PcAddress|$PhoneAddress|$AdbSerial")
exit 0
"#;
        let stub=Stub::new(body);
        let source="192.168.4.2".parse().unwrap();
        let audio=AudioSelection::default();
        let (mut child,clock)=launch(&stub.0,Operation::Start,None,Some("192.168.4.5"),&audio,None,None,0,false,Some(source)).unwrap();
        assert!(!clock&&child.wait().unwrap().success());
        assert_eq!(fs::read_to_string(stub.0.join("mode")).unwrap(),"True|192.168.4.2|192.168.4.5|");
        for (op,serial,ip) in [(Operation::Stop,None,Some("192.168.4.5")),(Operation::Start,Some("USB"),Some("192.168.4.5")),
            (Operation::Start,None,Some("192.0.2.5")),(Operation::Start,None,None),(Operation::Start,None,Some("192.168.4.2"))]{
            assert!(launch(&stub.0,op,serial,ip,&audio,None,None,0,false,Some(source)).is_err());
        }
        let audio=AudioSelection{playback_endpoint:Some("fixture".into()),mic:false,mic_render_endpoint:None};
        assert!(launch(&stub.0,Operation::Start,None,Some("192.168.4.5"),&audio,None,None,0,false,Some(source)).is_err());
    }
    #[test]
    fn center_qp_launch_is_exclusive_and_explicit(){
        let body=r#"
param([switch]$Stop,[switch]$ExperimentalCenterQp,[int]$ExperimentalSdrContrastPercent=0)
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'qp'),[string]$ExperimentalCenterQp.IsPresent)
if($Stop){Write-Output 'VRFUSION_STOP status=stopped'}else{Write-Output 'VRFUSION_START status=accepted'}
exit 0
"#;
        for (op,pct,qp,ok) in [(Operation::Start,0,true,true),(Operation::Start,0,false,true),(Operation::Stop,0,true,false),(Operation::Start,20,true,false)]{
            let stub=Stub::new(body);
            let rx=run_with_audio_timeout(stub.0.clone(),op,None,None,AudioSelection::default(),wait_limit(op),None,false,pct,qp,false);
            let outcome=rx.recv_timeout(Duration::from_secs(15)).unwrap();
            if ok{assert_eq!(outcome.status,Status::Started);assert_eq!(fs::read_to_string(stub.0.join("qp")).unwrap(),if qp{"True"}else{"False"});}
            else{assert_eq!(outcome.status,Status::Failed);assert!(!stub.0.join("qp").exists());}
        }
    }

    #[test]
    fn hdr_pip_launch_requires_exact_adb_and_does_not_persist_flag(){
        let body=r#"
param([switch]$Stop,[string]$AdbSerial,[string]$Codec,[switch]$ExperimentalHdrPip)
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'l4'),("$AdbSerial|$Codec|"+[string]$ExperimentalHdrPip.IsPresent))
if($Stop){Write-Output 'VRFUSION_STOP status=stopped'}else{Write-Output 'VRFUSION_START status=accepted'}
exit 0
"#;
        for (op,serial,pct,qp,direct,hdr,ok) in [
            (Operation::Start,Some("fixture-serial"),0,false,false,true,true),
            (Operation::Start,Some("fixture-serial"),0,false,false,false,true),
            (Operation::Start,None,0,false,false,true,false),
            (Operation::Start,Some("fixture-serial"),20,false,false,true,false),
            (Operation::Start,Some("fixture-serial"),0,true,false,true,false),
            (Operation::Start,Some("fixture-serial"),0,false,true,true,false),
            (Operation::Stop,Some("fixture-serial"),0,false,false,true,false),
        ]{
            let stub=Stub::new(body);
            let result=run_with_mode_nonce(stub.0.clone(),op,serial.map(str::to_owned),None,
                AudioSelection::default(),wait_limit(op),None,false,pct,qp,direct,hdr,None,false,None,None,||None);
            let outcome=result.recv_timeout(Duration::from_secs(15)).unwrap();
            if ok{
                assert_eq!(outcome.status,Status::Started);
                assert_eq!(fs::read_to_string(stub.0.join("l4")).unwrap(),
                    if hdr{"fixture-serial|hevc_hdr10|True"}else{"fixture-serial||False"});
            }else{
                assert_eq!(outcome.status,Status::Failed);assert!(!stub.0.join("l4").exists());
            }
        }
    }
    #[test]
    fn exclusive_primary_launch_exact_opt_in_and_no_fallback(){
        let body=r#"
param([switch]$Stop,[string]$AdbSerial,[string]$Codec,[switch]$ExclusivePrimary)
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'exclusive'),("$AdbSerial|$Codec|"+[string]$ExclusivePrimary.IsPresent))
if($Stop){Write-Output 'VRFUSION_STOP status=stopped'}else{Write-Output 'VRFUSION_START status=accepted'}
exit 0
"#;
        for (op,serial,codec,clock,contrast,qp,hdr,ok) in [
            (Operation::Start,Some("fixture-serial"),Some(ExclusivePrimaryCodec::H264),false,0,false,false,true),
            (Operation::Start,Some("192.0.2.1:5555"),Some(ExclusivePrimaryCodec::Hevc),false,0,false,false,true),
            (Operation::Start,Some("fixture-serial"),None,false,0,false,false,true),
            (Operation::Start,None,Some(ExclusivePrimaryCodec::H264),false,0,false,false,false),
            (Operation::Start,Some("bad serial"),Some(ExclusivePrimaryCodec::H264),false,0,false,false,false),
            (Operation::Start,Some("fixture-serial"),Some(ExclusivePrimaryCodec::Hevc),true,0,false,false,false),
            (Operation::Start,Some("fixture-serial"),Some(ExclusivePrimaryCodec::H264),false,20,false,false,false),
            (Operation::Start,Some("fixture-serial"),Some(ExclusivePrimaryCodec::H264),false,0,true,false,false),
            (Operation::Start,Some("fixture-serial"),Some(ExclusivePrimaryCodec::H264),false,0,false,true,false),
            (Operation::Stop,Some("fixture-serial"),Some(ExclusivePrimaryCodec::H264),false,0,false,false,false),
        ]{
            let stub=Stub::new(body);
            let rx=run_with_mode_nonce(stub.0.clone(),op,serial.map(str::to_owned),None,AudioSelection::default(),wait_limit(op),None,clock,contrast,qp,false,hdr,None,false,None,codec,||None);
            let result=rx.recv_timeout(Duration::from_secs(15)).unwrap();
            if ok{assert_eq!(result.status,Status::Started);assert_eq!(fs::read_to_string(stub.0.join("exclusive")).unwrap(),format!("{}|{}|{}",serial.unwrap(),codec.map(ExclusivePrimaryCodec::as_arg).unwrap_or(""),if codec.is_some(){"True"}else{"False"}));}
            else{assert_eq!(result.status,Status::Failed);assert!(!stub.0.join("exclusive").exists());}
        }
    }
    #[test]
    fn exclusive_retirement_observed_from_exact_owned_launcher(){
        use crate::exclusive_retirement::Evidence;
        let nonce="0123456789abcdef0123456789abcdef";
        for (marker,exit,expect) in [
            ("Write-Output \"VRFUSION_EXCLUSIVE_RETIRE_V1 $token OK\"",0,Evidence::Verified),
            ("Write-Output 'VRFUSION_EXCLUSIVE_RETIRE_V1 11111111111111111111111111111111 OK'",0,Evidence::Unconfirmed),
            ("Write-Output 'ordinary clean shutdown'",0,Evidence::Unconfirmed),
            ("Write-Output \"VRFUSION_EXCLUSIVE_RETIRE_V1 $token OK\"",7,Evidence::Unconfirmed),
        ]{
            let body=format!(r#"
param([switch]$ExclusivePrimary,[string]$AdbSerial,[string]$Codec)
$token=$env:VRFUSION_UI_DIAG_NONCE
Write-Output 'VRFUSION_START status=accepted'
Start-Sleep -Milliseconds 250
{marker}
exit {exit}
"#);
            let stub=Stub::new(&body);let owner=stage_telemetry::Session::default();
            let rx=run_with_mode_nonce(stub.0.clone(),Operation::Start,Some("fixture-serial".into()),None,AudioSelection::default(),START_WAIT_LIMIT,Some(owner.clone()),false,0,false,false,false,None,false,None,Some(ExclusivePrimaryCodec::H264),move||Some(nonce.into()));
            let accepted=rx.recv_timeout(Duration::from_secs(15)).unwrap();assert_eq!(accepted.status,Status::Started);assert!(!accepted.detail.contains(nonce));
            let deadline=Instant::now()+Duration::from_secs(5);
            while owner.exclusive_retirement().is_none()&&Instant::now()<deadline{thread::sleep(Duration::from_millis(20));}
            assert_eq!(owner.exclusive_retirement(),Some(expect));
        }
    }
    #[test]
    fn exclusive_primary_validates_audio_and_codec(){
        let mut audio=AudioSelection::default();audio.mic=true;
        assert!(!valid_exclusive_primary(Operation::Start,Some("phone"),&audio,false,0,false,false,false,None,false,false,Some(ExclusivePrimaryCodec::H264)));
        assert_eq!(ExclusivePrimaryCodec::from_codec("hevc10"),None);
        assert_eq!(ExclusivePrimaryCodec::from_codec("hevc"),Some(ExclusivePrimaryCodec::Hevc));
    }
    #[test]
    fn companion_secret_only_in_exact_owned_start_environment(){
        let body=r#"
param([switch]$Stop,[string]$AdbSerial,[int]$ViewMenuSlot,[string]$CompanionSerial)
$valid=($env:VRFUSION_F1_CHALLENGE -cmatch '^0123456789abcdef0123456789abcdef$')
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'f1'),("$AdbSerial|$CompanionSerial|$ViewMenuSlot|$valid"))
if($Stop){Write-Output 'VRFUSION_STOP status=stopped'}else{Write-Output 'VRFUSION_START status=accepted'}
exit 0
"#;
        let token="0123456789abcdef0123456789abcdef";
        for (primary,slot,companion,ok) in [("primary",Some(2),true,true),("other",Some(2),true,false),("primary",Some(1),true,false),("primary",None,true,false),("primary",None,false,true)]{
            let stub=Stub::new(body);let req=companion.then(||crate::companion_ui::Request::new("primary","second",2,token.to_owned(),Instant::now()).unwrap());
            let rx=run_with_mode_nonce(stub.0.clone(),Operation::Start,Some(primary.to_owned()),None,AudioSelection::default(),START_WAIT_LIMIT,None,false,0,false,false,false,slot,false,req,None,||None);
            let result=rx.recv_timeout(Duration::from_secs(15)).unwrap();
            if ok{assert_eq!(result.status,Status::Started);assert_eq!(fs::read_to_string(stub.0.join("f1")).unwrap(),if companion{"primary|second|2|True"}else{"primary||0|False"});}
            else{assert_eq!(result.status,Status::Failed);assert!(!stub.0.join("f1").exists());}
        }
    }
    #[test]
    fn view_menu_argument_is_explicit_start_only(){
        let body=r#"
param([switch]$Stop,[int]$ViewMenuSlot,[string]$AdbSerial,[switch]$ViewMenuReadingLock)
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'menu'),("$($PSBoundParameters.ContainsKey('ViewMenuSlot'))|$ViewMenuSlot|$Stop|$ViewMenuReadingLock"))
if($Stop){Write-Output 'VRFUSION_STOP status=stopped'}else{Write-Output 'VRFUSION_START status=accepted'}
exit 0
"#;
        for (op,slot,pct,qp,direct,hdr,reading,ok) in [
            (Operation::Start,Some(0),0,false,false,false,false,true),
            (Operation::Start,Some(3),0,false,false,false,false,true),
            (Operation::Start,Some(2),0,false,false,false,true,true),
            (Operation::Start,None,0,false,false,false,true,false),
            (Operation::Stop,Some(2),0,false,false,false,true,false),
            (Operation::Start,Some(2),0,false,false,true,true,false),
            (Operation::Start,None,0,false,false,false,false,true),
            (Operation::Stop,None,0,false,false,false,false,true),
            (Operation::Stop,Some(1),0,false,false,false,false,false),
            (Operation::Start,Some(4),0,false,false,false,false,false),
            (Operation::Start,Some(1),20,false,false,false,false,false),
            (Operation::Start,Some(1),0,true,false,false,false,false),
            (Operation::Start,Some(1),0,false,false,true,false,false),
        ]{
            let stub=Stub::new(body);
            let rx=run_with_mode_nonce(stub.0.clone(),op,Some("fixture-serial".into()),None,AudioSelection::default(),wait_limit(op),None,false,pct,qp,direct,hdr,slot,reading,None,None,||None);
            let result=rx.recv_timeout(Duration::from_secs(15)).unwrap();
            if ok{assert_eq!(result.status,if op==Operation::Stop{Status::Stopped}else{Status::Started});
                let expected=format!("{}|{}|{}|{}",if slot.is_some(){"True"}else{"False"},slot.unwrap_or(0),if op==Operation::Stop{"True"}else{"False"},if reading{"True"}else{"False"});
                assert_eq!(fs::read_to_string(stub.0.join("menu")).unwrap(),expected);
            }else{assert_eq!(result.status,Status::Failed);assert!(!stub.0.join("menu").exists());}
        }
    }
    #[test]
    fn explicit_contrast_argument_is_one_start_only() {
        let body=r#"
param([switch]$Stop,[int]$ExperimentalSdrContrastPercent=0)
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'contrast'),[string]$ExperimentalSdrContrastPercent)
if($Stop){Write-Output 'VRFUSION_STOP status=stopped'}else{Write-Output 'VRFUSION_START status=accepted'}
exit 0
"#;
        for (op,percent,ok) in [(Operation::Start,20,true),(Operation::Start,0,true),(Operation::Stop,0,true),(Operation::Stop,20,false),(Operation::Start,41,false)]{
            let stub=Stub::new(body);
            let result=run_with_audio_timeout(stub.0.clone(),op,None,None,AudioSelection::default(),wait_limit(op),None,false,percent,false,false);
            let outcome=result.recv_timeout(Duration::from_secs(15)).unwrap();
            if ok{
                assert_eq!(outcome.status,if op==Operation::Stop{Status::Stopped}else{Status::Started});
                assert_eq!(fs::read_to_string(stub.0.join("contrast")).unwrap(),percent.to_string());
            }else{
                assert_eq!(outcome.status,Status::Failed);
                assert!(!stub.0.join("contrast").exists());
            }
        }
    }

    #[test]
    fn exited_process_has_drain_grace_and_leading_flags_never_launch() {
        let now = Instant::now();
        assert!(deadline_exceeded(None, now, now));
        assert!(deadline_exceeded(Some(now), now, now));
        assert!(deadline_exceeded(Some(now+POLL), now+POLL, now));
        assert!(!deadline_exceeded(Some(now-POLL), now + EXIT_DRAIN, now));
        assert!(!deadline_exceeded(None, now, now + POLL));
        let stub = Stub::new("throw 'must not run'");
        for (serial, address) in [(Some("-Stop"), None), (None, Some("-Stop"))] {
            let error = launch(&stub.0, Operation::Start, serial, address, &AudioSelection::default(),None,None,0,false,None).unwrap_err();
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
    fn expired_spawned_start_is_not_accepted_or_force_terminated() {
        let stub=Stub::new("Set-Content -LiteralPath 'owner-finished' -Value 'yes'\nWrite-Output 'VRFUSION_START status=accepted'\nexit 0");
        let (mut child,_)=launch(&stub.0,Operation::Start,None,None,&AudioSelection::default(),None,None,0,false,None).unwrap();
        // Observe an already exited synthetic owner with queued stdout. Its
        // late acceptance cannot become success even with a clean exit code.
        assert!(child.wait().unwrap().success());
        let (tx,rx)=mpsc::channel();
        supervise(child,Operation::Start,Instant::now()-POLL,tx,None,None,false,0,false);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap().status,Status::TimedOut);
        assert!(stub.0.join("owner-finished").exists());
    }

    #[test]
    fn expired_preparation_does_not_launch_or_accept_late_start() {
        let stub=Stub::new("Set-Content -LiteralPath 'launched' -Value 'yes'\nWrite-Output 'VRFUSION_START status=accepted'\nexit 0");
        let owner=stage_telemetry::Session::default();
        let result=run_with_audio_timeout_with_nonce(stub.0.clone(),Operation::Start,None,None,
            AudioSelection::default(),Duration::from_secs(2),Some(owner),false,0,false,false,||{
                thread::sleep(Duration::from_millis(2200));
                Some("0123456789abcdef0123456789abcdef".into())
            }).recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(result.status,Status::TimedOut);
        assert!(!stub.0.join("launched").exists(),"expired preparation must not launch even a synthetic child");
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
