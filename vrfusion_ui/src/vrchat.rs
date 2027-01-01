use crate::text::Text;
use std::ffi::{c_char, c_void};
use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

const READ_INTERVAL: Duration = Duration::from_millis(750);
const MAX_SAMPLE_AGE: Duration = Duration::from_millis(1800);
const DEVICE_COUNT: usize = 64; // OpenVR k_unMaxTrackedDeviceCount
const VRCHAT_APP_KEY: &[u8] = b"steam.app.438100";

pub(super) const BODY_POINTS: [(&[u8], Text); 8] = [
    (b"vrfusion_tracker_waist", Text::TrackerWaist),
    (b"vrfusion_tracker_chest", Text::TrackerChest),
    (b"vrfusion_tracker_left_foot", Text::TrackerLeftFoot),
    (b"vrfusion_tracker_right_foot", Text::TrackerRightFoot),
    (b"vrfusion_tracker_left_knee", Text::TrackerLeftKnee),
    (b"vrfusion_tracker_right_knee", Text::TrackerRightKnee),
    (b"vrfusion_tracker_left_elbow", Text::TrackerLeftElbow),
    (b"vrfusion_tracker_right_elbow", Text::TrackerRightElbow),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Tracker {
    Missing,
    Untracked,
    StandingY(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Scene {
    Vrchat,
    OtherOrNone,
    Unknown,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Matrix34 {
    m: [[f32; 4]; 3],
}

// Shared by the actual Standing pose and the raw-to-Standing floor
// reference. OpenVR supplies a rigid, right-handed transform, not merely
// a finite Y coordinate. Keep the existing floor alignment tolerances.
fn rigid_transform(m:[[f32;4];3])->bool {
    if m.iter().flatten().any(|value|!value.is_finite()){return false;}
    for (i,row) in m.iter().enumerate(){
        for (j,other) in m.iter().enumerate(){
            let dot=(0..3).map(|k|row[k]*other[k]).sum::<f32>();
            let expected=if i==j{1.0}else{0.0};
            if !(0.0..=0.01).contains(&(dot-expected).abs()){return false;}
        }
    }
    let det=m[0][0]*(m[1][1]*m[2][2]-m[1][2]*m[2][1])
        -m[0][1]*(m[1][0]*m[2][2]-m[1][2]*m[2][0])
        +m[0][2]*(m[1][0]*m[2][1]-m[1][1]*m[2][0]);
    (0.99..=1.01).contains(&det)
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct DevicePose {
    device_to_absolute: Matrix34,
    velocity: [f32; 3],
    angular_velocity: [f32; 3],
    tracking_result: i32,
    pose_valid: u8,
    connected: u8,
}

const _: () = assert!(std::mem::size_of::<DevicePose>() == 80);
const _: () = assert!(std::mem::offset_of!(DevicePose, connected) == 77);

#[derive(Clone, Copy)]
pub(super) struct Reading {
    pub(super) scene: Scene,
    pub(super) trackers: [Tracker; BODY_POINTS.len()],
    raw_to_standing: Matrix34,
}

impl Reading {
    /// The VRFusion driver publishes floor-normalized raw poses plus its applied HEIGHT.
    /// Return the plane's Standing Y at raw X=Z=0 and its inclination to Standing Y=0.
    pub(super) fn floor_reference(self, applied_height: f32) -> Option<(f32, f32)> {
        let m = self.raw_to_standing.m;
        if !applied_height.is_finite()||!rigid_transform(m)||m[1][1]<=0.0{return None;}
        let center = m[1][1] * applied_height + m[1][3];
        let angle = m[0][1].hypot(m[2][1]).atan2(m[1][1]).to_degrees();
        (center*100.0).is_finite().then_some((center, angle))
    }
}

#[derive(Clone, Copy)]
pub(super) enum Sample {
    Unavailable,
    Reading(Reading),
}

pub(super) struct Probe {
    wake: SyncSender<Request>,
    results: Receiver<(Instant, Sample)>,
    latest: Option<(Instant, Sample)>,
    next_request: Instant,
}
enum Request{Trackers(Instant),Scene(crate::appkey_scene::Job)}

impl Probe {
    pub(super) fn start(now: Instant) -> Option<Self> {
        let (wake, requests) = mpsc::sync_channel::<Request>(1);
        let (results, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new().name("vrchat-diagnostics".into()).spawn(move || {
            // Keep the connection only while the panel is being read. An unresponsive
            // runtime can't block the UI or start a second worker/probe.
            let mut session = None;
            loop {
                match requests.recv_timeout(Duration::from_secs(3)) {
                    Ok(Request::Trackers(requested)) if Instant::now().checked_duration_since(requested).is_some_and(|age|age<MAX_SAMPLE_AGE) => {
                        let captured = Instant::now();
                        if session.is_none() { session = OpenVr::connect(); }
                        let reading = session.as_ref().and_then(OpenVr::read);
                        if reading.is_none() { session = None; }
                        let sample = reading.map(Sample::Reading).unwrap_or(Sample::Unavailable);
                        let _ = results.try_send((captured, sample));
                    }
                    Ok(Request::Scene(job))=>{
                        if !job.current(Instant::now()){continue;}
                        if session.is_none(){session=OpenVr::connect();}
                        if let Some(vr)=session.as_ref(){vr.compare_scene(job);}
                        else{job.unavailable();}
                    }
                    Ok(_) => {}
                    Err(RecvTimeoutError::Timeout) => { session = None; }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        }).ok()?;
        Some(Self { wake, results: rx, latest: None, next_request: now })
    }

    pub(super) fn poll(&mut self, now: Instant) -> Option<Sample> {
        while let Ok(sample) = self.results.try_recv() { self.latest = Some(sample); }
        if now >= self.next_request {
            self.next_request = now + READ_INTERVAL;
            let _ = self.wake.try_send(Request::Trackers(now));
        }
        current_sample(self.latest, now)
    }
    pub(super) fn request_scene(&self,job:crate::appkey_scene::Job){
        if let Err(mpsc::TrySendError::Full(Request::Scene(job))|mpsc::TrySendError::Disconnected(Request::Scene(job)))=self.wake.try_send(Request::Scene(job)){
            job.unavailable();
        }
    }
}

fn current_sample(sample: Option<(Instant, Sample)>, now: Instant) -> Option<Sample> {
    sample.filter(|(captured, _)| now.checked_duration_since(*captured).is_some_and(|age|age < MAX_SAMPLE_AGE))
        .map(|(_, reading)| reading)
}

fn body_index(serial: &[u8]) -> Option<usize> {
    BODY_POINTS.iter().position(|(id, _)| *id == serial)
}

fn tracker_pose(pose: DevicePose) -> Tracker {
    if pose.connected == 0 { return Tracker::Missing; }
    let y = pose.device_to_absolute.m[1][3];
    if pose.connected==1&&pose.pose_valid==1&&pose.tracking_result==200
        &&rigid_transform(pose.device_to_absolute.m)&&(y*100.0).is_finite(){
        Tracker::StandingY(y) // TrackingResult_Running_OK, not avatar or joint visibility.
    } else {
        Tracker::Untracked
    }
}

// Valve openvr_capi.h: IVRSystem_026 and IVRApplications_008, Windows FnTable ABI.
type GetPoses = unsafe extern "system" fn(i32, f32, *mut DevicePose, u32);
type RawToStanding = unsafe extern "system" fn() -> Matrix34;
type GetDeviceClass = unsafe extern "system" fn(u32) -> i32;
type GetStringProperty = unsafe extern "system" fn(u32, i32, *mut c_char, u32, *mut i32) -> u32;
type GetScenePid = unsafe extern "system" fn() -> u32;
type GetAppKey = unsafe extern "system" fn(u32, *mut c_char, u32) -> i32;
type GetInterface = unsafe extern "C" fn(*const c_char, *mut i32) -> *mut c_void;
type Init = unsafe extern "C" fn(*mut i32, i32) -> u32;
type Shutdown = unsafe extern "C" fn();

struct OpenVr {
    _dll: Dll,
    shutdown: Shutdown,
    poses: GetPoses,
    raw_to_standing: RawToStanding,
    device_class: GetDeviceClass,
    property: GetStringProperty,
    scene_pid: GetScenePid,
    app_key: GetAppKey,
}

impl OpenVr {
    fn connect() -> Option<Self> {
        let dll = runtime_dll()?;
        unsafe {
            let init: Init = dll.symbol(b"VR_InitInternal\0")?;
            let shutdown: Shutdown = dll.symbol(b"VR_ShutdownInternal\0")?;
            let interface: GetInterface = dll.symbol(b"VR_GetGenericInterface\0")?;
            let mut error = 0;
            init(&mut error, 3); // VRApplication_Background never starts SteamVR.
            if error != 0 { return None; }
            let api = (|| {
                let system = interface_table(interface, b"FnTable:IVRSystem_026\0")?;
                let apps = interface_table(interface, b"FnTable:IVRApplications_008\0")?;
                Some((
                    slot(system, 12)?, slot(system, 14)?, slot(system, 20)?, slot(system, 28)?,
                    slot(apps, 30)?, slot(apps, 5)?,
                ))
            })();
            let Some((poses, raw_to_standing, device_class, property, scene_pid, app_key)) = api else {
                shutdown();
                return None;
            };
            Some(Self { _dll: dll, shutdown, poses, raw_to_standing, device_class, property, scene_pid, app_key })
        }
    }

    fn scene(&self) -> Scene {
        sampled_scene(||unsafe{(self.scene_pid)()},|pid|{
            // A pre-zeroed buffer can falsely supply the terminator if the
            // accessor writes an incomplete key. Require the API's NUL.
            let mut buf=[0xff;SCENE_KEY_CAPACITY];
            let error=unsafe{(self.app_key)(pid,buf.as_mut_ptr().cast(),buf.len() as u32)};
            (error==0).then_some(buf)
        })
    }

    fn compare_scene(&self,job:crate::appkey_scene::Job){
        // Same single background OpenVR session, no pose or registered-app
        // enumeration for this explicit one-shot comparison.
        job.run(||unsafe{(self.scene_pid)()},|pid|{
            let mut buf=[0xff;crate::appkey_scene::KEY_CAPACITY];
            let error=unsafe{(self.app_key)(pid,buf.as_mut_ptr().cast(),buf.len() as u32)};
            (error==0).then_some(buf)
        });
    }

    fn read(&self) -> Option<Reading> {
        let mut poses = [DevicePose::default(); DEVICE_COUNT];
        unsafe { (self.poses)(1, 0.0, poses.as_mut_ptr(), DEVICE_COUNT as u32) }; // Standing, no prediction.
        let scene = self.scene();
        if scene != Scene::Vrchat && !poses.iter().any(|pose| pose.connected == 1) { return None; }
        let mut trackers = [Tracker::Missing; BODY_POINTS.len()];
        for (i, pose) in poses.into_iter().enumerate().filter(|(_, pose)| pose.connected == 1) {
            let device = i as u32;
            if unsafe { (self.device_class)(device) } != 3 { continue; } // GenericTracker.
            let mut buf = [0; 128];
            if self.property_string(device, 1000, &mut buf) != Some(b"VRFusion") { continue; }
            let Some(index) = self.property_string(device, 1002, &mut buf).and_then(body_index) else {
                continue;
            };
            trackers[index] = if trackers[index] == Tracker::Missing { tracker_pose(pose) } else { Tracker::Untracked };
        }
        Some(Reading {
            scene,
            trackers,
            raw_to_standing: unsafe { (self.raw_to_standing)() },
        })
    }

    fn property_string<'a>(&self, device: u32, property: i32, buf: &'a mut [u8]) -> Option<&'a [u8]> {
        buf.fill(0);
        let mut error = 0;
        let size = unsafe { (self.property)(device, property, buf.as_mut_ptr().cast(), buf.len() as u32, &mut error) };
        let text = buf.get(..size as usize)?;
        (error == 0).then(|| text.strip_suffix(&[0])).flatten()
    }
}

impl Drop for OpenVr {
    fn drop(&mut self) { unsafe { (self.shutdown)() }; }
}

const SCENE_KEY_CAPACITY:usize=128;
fn scene_key(buf:&[u8;SCENE_KEY_CAPACITY])->Option<&[u8]>{
    let key=&buf[..buf.iter().position(|&b|b==0)?];
    (!key.is_empty()&&key.iter().copied().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'_'|b'-'))).then_some(key)
}

// Read-only UI evidence. Two matching bounded observations around PID
// checks can reject seen changes; they do not prove a continuous scene
// epoch, authorize controls, or expose the process/key to the UI.
fn sampled_scene(mut pid:impl FnMut()->u32,mut key:impl FnMut(u32)->Option<[u8;SCENE_KEY_CAPACITY]>)->Scene{
    let first=pid();
    if first==0{return if pid()==0{Scene::OtherOrNone}else{Scene::Unknown};}
    let a=key(first);
    if pid()!=first{return Scene::Unknown;}
    let b=key(first);
    if pid()!=first{return Scene::Unknown;}
    let (Some(a),Some(b))=(a,b)else{return Scene::Unknown;};
    let (Some(a),Some(b))=(scene_key(&a),scene_key(&b))else{return Scene::Unknown;};
    if a!=b{return Scene::Unknown;}
    if a==VRCHAT_APP_KEY{Scene::Vrchat}else{Scene::OtherOrNone}
}

unsafe fn interface_table(interface: GetInterface, name: &[u8]) -> Option<*const *const c_void> {
    let mut error = 0;
    let ptr = interface(name.as_ptr().cast(), &mut error) as *const *const c_void;
    (error == 0 && !ptr.is_null()).then_some(ptr)
}

unsafe fn slot<T: Copy>(table: *const *const c_void, offset: usize) -> Option<T> {
    address_as(*table.add(offset))
}

unsafe fn address_as<T: Copy>(ptr: *const c_void) -> Option<T> {
    (!ptr.is_null() && std::mem::size_of::<T>() == std::mem::size_of_val(&ptr))
        .then(|| std::mem::transmute_copy(&ptr))
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
}

struct Dll(*mut c_void);

impl Dll {
    fn load(path: &Path) -> Option<Self> {
        if !path.is_absolute() || !path.is_file() { return None; }
        let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        // Search only this absolute DLL's directory and System32 for dependencies.
        let module = unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), 0x100 | 0x800) };
        (!module.is_null()).then(|| Self(module))
    }

    unsafe fn symbol<T: Copy>(&self, name: &[u8]) -> Option<T> {
        address_as(GetProcAddress(self.0 as isize, name.as_ptr()))
    }
}

impl Drop for Dll {
    fn drop(&mut self) { unsafe { FreeLibrary(self.0) }; }
}

fn runtime_dll() -> Option<Dll> {
    let mut registered = String::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        if let Ok(file) = std::fs::File::open(PathBuf::from(local).join(r"openvr\openvrpaths.vrpath")) {
            let _ = file.take(16 * 1024).read_to_string(&mut registered);
        }
    }
    runtime_roots(&registered).into_iter()
        .chain(std::env::var_os("ProgramFiles(x86)").map(|path| PathBuf::from(path).join(r"Steam\steamapps\common\SteamVR")))
        .find_map(|root| Dll::load(&root.join(r"bin\win64\openvr_api.dll")))
}

// Only Valve's runtime array, never app registrations, user profiles, or other fields.
fn runtime_roots(json: &str) -> Vec<PathBuf> {
    let Some(mut array) = json.split_once(r#""runtime""#).and_then(|(_, s)| {
        s.trim_start().strip_prefix(':')?.trim_start().strip_prefix('[')
    }) else { return Vec::new() };
    let mut roots = Vec::new();
    for _ in 0..16 {
        let Some((value, tail)) = quoted_path(array.trim_start()) else { break };
        let bytes = value.as_bytes();
        // OpenVR runtime is local; don't load from UNC/pipes or search a relative path.
        if bytes.first().is_some_and(u8::is_ascii_alphabetic) && bytes.get(1) == Some(&b':') {
            let path = PathBuf::from(value);
            if path.is_absolute() { roots.push(path); }
        }
        let Some(next) = tail.trim_start().strip_prefix(',') else { break };
        array = next;
    }
    roots
}

fn quoted_path(text: &str) -> Option<(String, &str)> {
    let text = text.strip_prefix('"')?;
    let mut value = String::new();
    let mut chars = text.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((value, &text[i + 1..])),
            '\\' => match chars.next()?.1 {
                c @ ('\\' | '"' | '/') => value.push(c),
                _ => return None,
            },
            c if !c.is_control() => value.push(c),
            _ => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_body_serial_and_running_pose_are_required() {
        assert_eq!(body_index(b"vrfusion_tracker_left_foot"), Some(2));
        assert_eq!(body_index(b"vrfusion_tracker_left_foot_extra"), None);
        let mut p = DevicePose::default();
        p.device_to_absolute.m=[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.12],[0.0,0.0,1.0,0.0]];
        assert_eq!(tracker_pose(p), Tracker::Missing);
        p.connected = 1;
        p.pose_valid = 1;
        assert_eq!(tracker_pose(p), Tracker::Untracked);
        p.tracking_result = 200;
        assert_eq!(tracker_pose(p), Tracker::StandingY(0.12));
        p.device_to_absolute.m[1][3] = f32::NAN;
        assert_eq!(tracker_pose(p), Tracker::Untracked);
    }

    #[test]
    fn finite_height_does_not_make_an_invalid_spatial_pose_ready(){
        let mut p=DevicePose::default();
        p.connected=1;p.pose_valid=1;p.tracking_result=200;
        // A genuine rotation (not necessarily upright) and translation.
        let (sn,cs)=37.0f32.to_radians().sin_cos();
        let good=[[cs,-sn,0.0,1.0],[sn,cs,0.0,-0.12],[0.0,0.0,1.0,2.0]];
        p.device_to_absolute.m=good;assert_eq!(tracker_pose(p),Tracker::StandingY(-0.12));
        let mut bad=good;bad[0][3]=f32::NAN;
        p.device_to_absolute.m=bad;assert_eq!(tracker_pose(p),Tracker::Untracked);
        bad=good;bad[2][3]=f32::INFINITY;
        p.device_to_absolute.m=bad;assert_eq!(tracker_pose(p),Tracker::Untracked);
        bad=good;bad[1][3]=f32::MAX;
        p.device_to_absolute.m=bad;assert_eq!(tracker_pose(p),Tracker::Untracked);
        bad=good;bad[0][0]*=2.0;
        p.device_to_absolute.m=bad;assert_eq!(tracker_pose(p),Tracker::Untracked);
        bad=good;bad[2][2]=-1.0;
        p.device_to_absolute.m=bad;assert_eq!(tracker_pose(p),Tracker::Untracked);
        bad=good;bad[1][0]=f32::NAN;
        p.device_to_absolute.m=bad;assert_eq!(tracker_pose(p),Tracker::Untracked);
        p.device_to_absolute.m=[[0.0,0.0,0.0,0.0],[0.0,0.0,0.0,0.12],[0.0,0.0,0.0,0.0]];
        assert_eq!(tracker_pose(p),Tracker::Untracked);
        p.device_to_absolute.m=good;p.connected=2;assert_eq!(tracker_pose(p),Tracker::Untracked);
        p.connected=1;p.pose_valid=2;assert_eq!(tracker_pose(p),Tracker::Untracked);
    }

    #[test]
    fn scene_status_requires_canonical_terminated_key_and_consistent_observations(){
        let buf=|key:&[u8]|{
            let mut b=[0xff;SCENE_KEY_CAPACITY];b[..key.len()].copy_from_slice(key);b[key.len()]=0;b
        };
        let vrchat=buf(VRCHAT_APP_KEY);let other=buf(b"steam.app.123");
        let run=|pids:&[u32],keys:&[Option<[u8;SCENE_KEY_CAPACITY]>]|{
            let mut p=pids.iter().copied();let mut k=keys.iter().copied();
            let result=sampled_scene(||p.next().unwrap(),|id|{assert_ne!(id,0);k.next().unwrap()});
            assert!(p.next().is_none()&&k.next().is_none());result
        };
        assert_eq!(run(&[1,1,1],&[Some(vrchat),Some(vrchat)]),Scene::Vrchat);
        assert_eq!(run(&[1,1,1],&[Some(other),Some(other)]),Scene::OtherOrNone);
        assert_eq!(run(&[0,0],&[]),Scene::OtherOrNone);
        assert_eq!(run(&[0,1],&[]),Scene::Unknown);
        assert_eq!(run(&[1,2],&[Some(vrchat)]),Scene::Unknown);
        assert_eq!(run(&[1,1,2],&[Some(vrchat),Some(vrchat)]),Scene::Unknown);
        assert_eq!(run(&[1,1,1],&[Some(vrchat),Some(other)]),Scene::Unknown);
        assert_eq!(run(&[1,1,1],&[Some(vrchat),None]),Scene::Unknown);
        let mut unterminated=[0xff;SCENE_KEY_CAPACITY];
        unterminated[..VRCHAT_APP_KEY.len()].copy_from_slice(VRCHAT_APP_KEY);
        assert_eq!(run(&[1,1,1],&[Some(unterminated),Some(unterminated)]),Scene::Unknown);
        for bad in [b"".as_slice(),b"steam app.438100",b"steam.app.438100\n",b"steam.app.\xff"]{
            let x=buf(bad);assert_eq!(run(&[1,1,1],&[Some(x),Some(x)]),Scene::Unknown);
        }
    }

    #[test]
    fn kinect_plane_uses_actual_height_and_valid_transform_at_named_origin() {
        let mut sample = Reading {
            scene: Scene::Vrchat, trackers: [Tracker::Missing; 8],
            raw_to_standing: Matrix34 { m: [
                [0.0, 0.0, 1.0, 14.0], [0.0, 1.0, 0.0, -0.02], [-1.0, 0.0, 0.0, 2.0],
            ] },
        };
        let (center, tilt) = sample.floor_reference(0.05).unwrap();
        assert!((center - 0.03).abs() < 1e-6);
        assert_eq!(tilt, 0.0);
        let (s, c) = 5_f32.to_radians().sin_cos();
        sample.raw_to_standing.m = [[c, -s, 0.0, 0.0], [s, c, 0.0, 0.07], [0.0, 0.0, 1.0, 0.0]];
        let (center, tilt) = sample.floor_reference(0.02).unwrap();
        assert!((center - (0.07 + c * 0.02)).abs() < 1e-6);
        assert!((tilt - 5.0).abs() < 1e-5);
        assert_eq!(sample.floor_reference(f32::NAN), None);
        sample.raw_to_standing.m[1][3]=f32::MAX;
        assert_eq!(sample.floor_reference(0.0),None);
        sample.raw_to_standing.m[1][3]=0.07;
        sample.raw_to_standing.m[1][1] = 0.0;
        assert_eq!(sample.floor_reference(0.0), None);
    }

    #[test]
    fn successful_readings_expire_and_runtime_paths_are_local() {
        let start = Instant::now();
        assert!(current_sample(Some((start, Sample::Unavailable)), start).is_some());
        assert!(current_sample(Some((start+Duration::from_millis(1),Sample::Unavailable)),start).is_none());
        assert!(current_sample(Some((start, Sample::Unavailable)), start + MAX_SAMPLE_AGE).is_none());
        let roots = runtime_roots(r#"{"runtime":["\\\\host\\share","D:\\Steam,VR","relative"],"config":["C:\\not-runtime"]}"#);
        assert_eq!(roots, [PathBuf::from(r"D:\Steam,VR")]);
    }
}
