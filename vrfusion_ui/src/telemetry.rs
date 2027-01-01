use std::time::{Duration, Instant};

const DRIVER_TTL: Duration = Duration::from_secs(2);
const RADAR_TTL: Duration = Duration::from_secs(1);
const NATIVE_SCENE_TTL: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum LegQuality {
    Measured,
    Held,
    Unavailable,
}

fn leg_report(value: &str) -> Option<[LegQuality; 4]> {
    fn parse(b: u8) -> Option<LegQuality> {
        match b {
            b'M' => Some(LegQuality::Measured),
            b'H' => Some(LegQuality::Held),
            b'-' => Some(LegQuality::Unavailable),
            _ => None,
        }
    }
    // Same exact order as the four named SteamVR rows: L/R feet, then L/R knees.
    let &[lf, rf, lk, rk] = value.as_bytes() else { return None };
    Some([parse(lf)?, parse(rf)?, parse(lk)?, parse(rk)?])
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FbtCalibration { Idle, Sampling, Ready, FitLimited, BadFit, Timeout, SaveError }
fn fbt_profile(value: &str) -> Option<[u8; 8]> {
    let v: Vec<_> = value.split(',').map(|s| s.parse::<u8>().ok().filter(|x| *x <= 100)).collect::<Option<_>>()?;
    v.try_into().ok()
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(super) enum FbtFreezeStatus {Idle,Capturing,Frozen,Timeout,Expired}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(super) struct FbtFreezeInfo {pub status:FbtFreezeStatus,pub samples:u16,pub left:Duration,pub desktop_ready:bool,pub desktop_locked:bool,pub id:Option<u64>}

// Display values retain their legacy semantics. Mutations need independent
// evidence that the freeze fields describe one unambiguous state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FreezeControl { Unknown, Inactive, Capturing, Frozen }

fn freeze_fields_valid(status: &str) -> bool {
    const STATE: u8 = 1;
    const SAMPLES: u8 = 2;
    const LEFT: u8 = 4;
    const ID: u8 = 8;
    const READY: u8 = 16;
    const LOCKED: u8 = 32;
    const REQUIRED: u8 = STATE | SAMPLES | LEFT;
    const DESKTOP: u8 = READY | LOCKED;
    let mut seen = 0u8;
    let mut frozen = false;
    let mut ready = false;
    let mut locked = false;
    for field in status.split(';') {
        let (key, value) = field.split_once('=').unwrap_or((field, ""));
        let bit = match key.trim() {
            "FBT_FREEZE" => { frozen = value == "frozen"; STATE }
            "FBT_FREEZE_SAMPLES" | "FBT_FREEZE_LEFT_MS" | "FBT_FREEZE_ID" => {
                if !value.bytes().all(|b| b.is_ascii_digit()) || (value.len() > 1 && value.starts_with('0')) {
                    return false;
                }
                match key {
                    "FBT_FREEZE_SAMPLES" => SAMPLES,
                    "FBT_FREEZE_LEFT_MS" => LEFT,
                    "FBT_FREEZE_ID" if value.parse::<u64>().is_ok_and(|id| id > 0) => ID,
                    _ => return false,
                }
            }
            "FBT_DESKTOP_READY" | "FBT_DESKTOP_LOCKED" => {
                if !matches!(value, "0" | "1") { return false; }
                if key == "FBT_DESKTOP_READY" { ready = value == "1"; READY }
                else { locked = value == "1"; LOCKED }
            }
            _ => continue,
        };
        if seen & bit != 0 || key != key.trim() || value.is_empty() || value != value.trim() {
            return false;
        }
        seen |= bit;
    }
    // Older drivers may omit both desktop fields and the snapshot ID.
    seen & REQUIRED == REQUIRED && matches!(seen & DESKTOP, 0 | DESKTOP)
        && (!locked || ready) && (frozen || (!ready && seen & ID == 0))
}

// Only the comparison key needs this ID. Keep the existing status/controls
// even when ambiguous input makes comparing a frozen snapshot unsafe.
fn fbt_comparison_id(status: &str) -> Option<u64> {
    let mut seen = 0u8;
    let mut id = None;
    for field in status.split(';') {
        let (key, value) = field.split_once('=').unwrap_or((field, ""));
        let bit = match key.trim() {
            "FBT_FREEZE_ID" => 1,
            "FBT_FREEZE" => 2,
            "FBT_FREEZE_SAMPLES" => 4,
            "FBT_FREEZE_LEFT_MS" => 8,
            "FBT_PROFILE" => 16,
            "FBT_CAL" => 32,
            "FBT_OFFSETS_CM" => 64,
            "FBT_XYZ_STATUS" => 128,
            _ => continue,
        };
        if seen & bit != 0 || key != key.trim() || value.is_empty()
            || value != value.trim() || value.contains('=') {
            return None;
        }
        seen |= bit;
        if key == "FBT_FREEZE_ID" {
            if value.starts_with('0') || !value.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            id = Some(value.parse().ok()?);
        }
    }
    id
}

pub(super) type FbtOffsets = [[i8;3];8];
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FbtXyzStatus { Idle, Saved, SaveError, InvalidSaved }
pub(super) fn valid_fbt_offsets(offsets:&FbtOffsets)->bool {
    offsets.iter().all(|row| row.iter().all(|v|(-20..=20).contains(v)) && row.iter().map(|v|i32::from(*v).pow(2)).sum::<i32>()<=625)
}
pub(super) fn format_fbt_offsets(offsets:&FbtOffsets)->String {
    offsets.iter().flatten().map(|v|v.to_string()).collect::<Vec<_>>().join(",")
}
fn fbt_offsets(value:&str)->Option<FbtOffsets> {
    if value.len()>160 {return None;}
    let v:Vec<i8>=value.split(',').map(|s|s.parse::<i8>().ok()).collect::<Option<_>>()?;
    if v.len()!=24 {return None;}
    let mut rows=[[0;3];8];
    for (i,p) in v.chunks_exact(3).enumerate() {rows[i].copy_from_slice(p);}
    valid_fbt_offsets(&rows).then_some(rows)
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(super) struct FbtXyzDiagnostic {pub joints:u8,pub segments:u8,pub frames:u8,pub applied:u8,pub age:Duration}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FrameDeliveryPath { NativeGpu, FFmpeg }

/// One accepted local STAT observation, not an encoder/display measurement.
/// The monotonic receipt stays internal for history cadence and relative age.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PcObservation {
    pub received: Instant,
    pub path: Option<FrameDeliveryPath>,
    pub publication_rate_millifps: Option<u32>,
}

#[derive(Clone, Copy)]
pub(super) struct DriverSample {
    received: Instant,
    imu_alive: bool,
    imu_age: Option<Duration>,
    radar: Option<(f32, Duration)>,
    floor: Option<(f32, Duration)>,
    floor_height_offset: Option<f32>,
    floor_side_deg: Option<f32>,
    fbt_legs: Option<[LegQuality; 4]>,
    fbt_profile: Option<[u8; 8]>,
    fbt_cal: Option<FbtCalibration>,
    fbt_avatar: Option<bool>,
    fbt_error_pm: Option<u16>,
    fbt_limits: Option<u8>,
    fbt_errors_pm: Option<[u16;8]>,
    fbt_xyz: Option<FbtOffsets>,
    fbt_xyz_status: Option<FbtXyzStatus>,
    fbt_xyz_diag: Option<FbtXyzDiagnostic>,
    fbt_freeze: Option<FbtFreezeInfo>,
    freeze_fields_valid: bool,
    pipe_write: Option<(u64, Duration)>,
    pipe_busy_us: Option<u64>,
    pipe_capture: Option<(u64, Duration)>,
    pipe_scene_fps: Option<(u64, Duration)>,
    pipe_stale_drops: Option<u64>,
    native_active: Option<bool>,
    native_scene_fps: Option<(u64, Duration)>,
    native_published: Option<u64>,
    native_drops: Option<u64>,
    depth_coverage: Option<([u8; 3], Duration)>,
    depth_grid9: Option<([u8; 9], u8, Duration)>,
    depth_stability: Option<super::depth_quality::Stability>,
    depth_pair:Option<super::depth_quality::PairCadence>,
    raw_pip:Option<super::depth_quality::RawPip>,
    fbt_submission: Option<super::fbt_submission::Receipt>,
    sole_reference: Option<super::sole_reference::Receipt>,
    yaw_neutral_ready: Option<bool>,
}

impl DriverSample {
    pub(super) fn parse(status: &str, received: Instant) -> Self {
        let mut imu_alive_raw=None;
        let mut imu_age_raw=None;
        let mut imu_invalid=false;
        // Parse the status-only pair from the original text so whitespace,
        // missing separators and duplicate fields cannot become canonical.
        for field in status.split(';'){
            if matches!(field,"IMU_ALIVE"|"IMU_AGE"){imu_invalid=true;continue;}
            if let Some((key,value))=field.split_once('='){
                match key {
                    "IMU_ALIVE"=>{if imu_alive_raw.replace(value).is_some()||!matches!(value,"0"|"1"){imu_invalid=true;}}
                    "IMU_AGE"=>{if imu_age_raw.replace(value).is_some(){imu_invalid=true;}}
                    _=>{}
                }
            }
        }
        let mut distance = None;
        let mut age = None;
        let mut floor_m = None;
        let mut floor_age = None;
        let mut floor_height_offset = None;
        let mut floor_side_deg = None;
        let mut fbt_legs = None;
        let mut profile = None;
        let mut fbt_cal = None;
        let mut fbt_avatar = None;
        let mut fbt_error_pm = None;
        let mut fbt_limits = None;
        let mut fbt_errors_pm = None;
        let mut fbt_xyz=None;
        let mut fbt_xyz_status=None;
        let (mut freeze_status,mut freeze_samples,mut freeze_left)=(None,None,None);
        let (mut desktop_ready,mut desktop_locked)=(false,false);
        let (mut joints,mut segments,mut frames,mut applied,mut xyz_age)=(None,None,None,None,None);
        let mut pipe_write_us = None;
        let mut pipe_age = None;
        let mut pipe_busy_us = None;
        let mut pipe_capture_us = None;
        let mut pipe_scene_fps = None;
        let mut pipe_stale_drops=None;let mut pipe_stale_seen=false;
        let mut native_active = None;
        let mut native_scene_fps = None;
        let mut native_scene_age = None;
        let mut native_published = None;
        let mut native_drops = None;
        let mut depth_coverage = None;
        let mut depth_grid9 = None;
        let mut depth_stability = None;
        let mut depth_pair=None;
        let mut raw_pip=None;let mut raw_pip_seen=false;
        let mut fbt_submission=None;
        let mut fbt_submission_seen=false;
        let mut sole_reference=None;let mut sole_reference_seen=false;
        let mut yaw_neutral_ready = None;
        let mut yaw_neutral_seen = false;
        let mut depth_edge_bits = None;
        let mut depth_age = None;
        // Depth components are independent except for their shared age. A
        // repeated or malformed component cannot recover within this reply.
        let mut depth_seen = 0u8;
        for field in status.trim().split(';') {
            let (key, value) = match field.split_once('=') {
                Some((key, value)) => (key, Some(value)),
                None => (field, None),
            };
            if key.trim()=="RAW_PIP" {
                let first=!raw_pip_seen;raw_pip_seen=true;
                raw_pip=value.filter(|_|first&&key==key.trim()).and_then(super::depth_quality::RawPip::parse);continue;
            }
            if key.trim()=="SOLE_REFERENCE" {
                let first=!sole_reference_seen;sole_reference_seen=true;
                sole_reference=value.filter(|_|first&&key==key.trim()).and_then(super::sole_reference::Receipt::parse);continue;
            }
            if key.trim()=="FBT_SUBMISSION" {
                let first=!fbt_submission_seen;fbt_submission_seen=true;
                fbt_submission=value.filter(|_|first&&key==key.trim()).and_then(super::fbt_submission::Receipt::parse);
                continue;
            }
            let depth_component = match key.trim() {
                "DEPTH_COV" => 1,
                "DEPTH_AGE" => 2,
                "DEPTH_GRID9" => 4,
                "DEPTH_EDGE_BITS" => 8,
                "DEPTH_STABILITY" => 16,
                "DEPTH_PAIR" => 32,
                _ => 0,
            };
            if depth_component != 0 {
                let first = depth_seen & depth_component == 0;
                depth_seen |= depth_component;
                let value = value.filter(|_| first && key == key.trim());
                // Only unsigned decimal components are valid; no sign,
                // whitespace or empty component. Unknown unrelated keys
                // remain ignored as before.
                let decimal = |v: &str| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit());
                let percent = |v: &str| decimal(v).then(|| v.parse::<u8>().ok().filter(|v| *v <= 100)).flatten();
                match depth_component {
                    1 => depth_coverage = value.and_then(|v| {
                        let mut fields = v.split(',');
                        let mut next = || percent(fields.next()?);
                        match (next(), next(), next(), fields.next()) {
                            (Some(l), Some(c), Some(r), None) => Some([l, c, r]),
                            _ => None,
                        }
                    }),
                    2 => depth_age = value.filter(|v| decimal(v))
                        .and_then(|v| v.parse::<u64>().ok()).map(Duration::from_millis),
                    4 => depth_grid9 = value.and_then(|v| {
                        let mut fields = v.split(',');
                        let mut cells = [0; 9];
                        for cell in &mut cells { *cell = percent(fields.next()?)?; }
                        fields.next().is_none().then_some(cells)
                    }),
                    8 => depth_edge_bits = value.filter(|v| decimal(v))
                        .and_then(|v| v.parse::<u8>().ok()).filter(|v| *v <= 15),
                    16 => depth_stability = value.and_then(super::depth_quality::Stability::parse),
                    32 => depth_pair=value.and_then(super::depth_quality::PairCadence::parse),
                    _ => unreachable!(),
                }
                continue;
            }
            let Some(value) = value else { continue; };
            match key {
                "OBS" => {
                    distance = value
                        .parse::<f32>()
                        .ok()
                        .filter(|d| (0.0..=99.0).contains(d))
                }
                "OBS_AGE" => age = value.parse::<u64>().ok().map(Duration::from_millis),
                "FLOOR_DIST" => {
                    floor_m = value
                        .parse::<f32>()
                        .ok()
                        .filter(|d| d.is_finite() && *d > 0.0)
                }
                "FLOOR_AGE" => floor_age = value.parse::<u64>().ok().map(Duration::from_millis),
                "HEIGHT" => floor_height_offset = value.parse::<f32>().ok().filter(|v| v.is_finite()),
                "FLOOR_SIDE_DEG" => floor_side_deg = value.parse::<f32>().ok().filter(|v| (-90.0..=90.0).contains(v)),
                "FBT_LEGS" => fbt_legs = leg_report(value),
                "FBT_PROFILE" => profile = fbt_profile(value),
                "FBT_CAL" => fbt_cal = match value {
                    "idle" => Some(FbtCalibration::Idle),
                    "sampling" => Some(FbtCalibration::Sampling),
                    "ready" => Some(FbtCalibration::Ready),
                    "fit_limited" => Some(FbtCalibration::FitLimited),
                    "bad_fit" => Some(FbtCalibration::BadFit),
                    "timeout" => Some(FbtCalibration::Timeout),
                    "save_error" => Some(FbtCalibration::SaveError),
                    _ => None,
                },
                "FBT_MODE" => fbt_avatar = match value { "avatar"=>Some(true), "body"=>Some(false), _=>None },
                "FBT_ERROR_PM" => fbt_error_pm = value.parse::<u16>().ok().filter(|v| *v<=2500),
                "FBT_LIMITS" => fbt_limits = value.parse::<u8>().ok(),
                "FBT_ERRORS_PM" => fbt_errors_pm = value.split(',').map(|v| v.parse::<u16>().ok().filter(|n| *n<=2500)).collect::<Option<Vec<_>>>().and_then(|v| v.try_into().ok()),
                "FBT_DESKTOP_READY"=>desktop_ready=value=="1",
                "FBT_DESKTOP_LOCKED"=>desktop_locked=value=="1",
                "FBT_FREEZE"=>freeze_status=match value {"idle"=>Some(FbtFreezeStatus::Idle),"capturing"=>Some(FbtFreezeStatus::Capturing),"frozen"=>Some(FbtFreezeStatus::Frozen),"timeout"=>Some(FbtFreezeStatus::Timeout),"expired"=>Some(FbtFreezeStatus::Expired),_=>None},
                "FBT_FREEZE_SAMPLES"=>freeze_samples=value.parse::<u16>().ok().filter(|v|*v<=256),
                "FBT_FREEZE_LEFT_MS"=>freeze_left=value.parse::<u64>().ok().filter(|v|*v<=300000).map(Duration::from_millis),
                "FBT_OFFSETS_CM" => fbt_xyz=fbt_offsets(value),
                "FBT_XYZ_STATUS" => fbt_xyz_status=match value { "idle"=>Some(FbtXyzStatus::Idle), "saved"=>Some(FbtXyzStatus::Saved), "save_error"=>Some(FbtXyzStatus::SaveError), "invalid_saved"=>Some(FbtXyzStatus::InvalidSaved),_=>None },
                "FBT_JOINTS" => joints=value.parse::<u8>().ok(),
                "FBT_SEGMENTS" => segments=value.parse::<u8>().ok(),
                "FBT_FRAMES" => frames=value.parse::<u8>().ok(),
                "FBT_XYZ_APPLIED" => applied=value.parse::<u8>().ok(),
                "FBT_POSE_AGE_MS" => xyz_age=value.parse::<u64>().ok().map(Duration::from_millis),
                "PIPE_WRITE_US" => pipe_write_us = value.parse::<u64>().ok(),
                "PIPE_BUSY_US" => pipe_busy_us = value.parse::<u64>().ok(),
                "PIPE_CAPTURE_US" => pipe_capture_us = value.parse::<u64>().ok(),
                "PIPE_SCENE_FPS_MILLI" => pipe_scene_fps = value.parse::<u64>().ok(),
                "PIPE_STALE_DROPS" => {
                    pipe_stale_drops=if pipe_stale_seen||value.is_empty()||!value.bytes().all(|b|b.is_ascii_digit()) {None}else{value.parse::<u64>().ok()};
                    pipe_stale_seen=true;
                },
                "GPU_NATIVE_ACTIVE" => native_active = match value { "0" => Some(false), "1" => Some(true), _ => None },
                // Driver reports -1 for no valid native scene publication, including black standby.
                "GPU_NATIVE_SCENE_FPS_MILLI" => native_scene_fps = value.parse::<u64>().ok().filter(|v| *v > 0),
                "GPU_NATIVE_AGE_MS" => native_scene_age = value.parse::<u64>().ok().map(Duration::from_millis),
                "GPU_NATIVE_PUBLISHED" => native_published = value.parse::<u64>().ok(),
                "GPU_NATIVE_DROPS" => native_drops = value.parse::<u64>().ok(),
                "PIPE_AGE_MS" => pipe_age = value.parse::<u64>().ok().map(Duration::from_millis),
                "YAW_NEUTRAL_READY" => {
                    yaw_neutral_ready = if yaw_neutral_seen { None } else {
                        match value { "0" => Some(false), "1" => Some(true), _ => None }
                    };
                    yaw_neutral_seen = true;
                }
                _ => {}
            }
        }
        let imu_age=imu_age_raw.and_then(|value|value.parse::<u64>().ok()
            .filter(|n|*n<=i32::MAX as u64&&value==n.to_string()).map(Duration::from_millis));
        let imu_alive=!imu_invalid&&imu_alive_raw==Some("1")&&(imu_age_raw.is_none()||imu_age.is_some());
        Self {
            received,
            imu_alive,
            imu_age,
            radar: distance.zip(age),
            floor: floor_m.zip(floor_age),
            floor_height_offset,
            floor_side_deg,
            fbt_legs,
            fbt_profile: profile,
            fbt_cal,
            fbt_avatar, fbt_error_pm, fbt_limits, fbt_errors_pm,
            fbt_xyz, fbt_xyz_status,
            freeze_fields_valid: freeze_fields_valid(status),
            fbt_freeze: match(freeze_status,freeze_samples,freeze_left) {
                (Some(state),Some(samples),Some(left))=>Some(FbtFreezeInfo{
                    status:state,samples,left,desktop_ready,desktop_locked,id:fbt_comparison_id(status)
                }),_=>None,
            },
            fbt_xyz_diag: match (joints,segments,frames,applied,xyz_age) {
                (Some(joints),Some(segments),Some(frames),Some(applied),Some(age)) if segments&!joints==0 && frames&!segments==0 && applied&!frames==0 => Some(FbtXyzDiagnostic{joints,segments,frames,applied,age}),
                _=>None,
            },
            pipe_write: pipe_write_us.zip(pipe_age),
            pipe_busy_us,
            pipe_capture: pipe_capture_us.zip(pipe_age),
            pipe_scene_fps: pipe_scene_fps.zip(pipe_age),
            pipe_stale_drops,
            native_active,
            native_scene_fps: native_scene_fps.zip(native_scene_age),
            native_published,
            native_drops,
            depth_coverage: depth_coverage.zip(depth_age),
            depth_grid9: match (depth_grid9, depth_edge_bits, depth_age) {
                (Some(g), Some(b), Some(a)) => Some((g, b, a)),
                _ => None,
            },
            depth_stability,
            depth_pair,
            raw_pip,
            fbt_submission,
            sole_reference,
            yaw_neutral_ready,
        }
    }

    pub(super) fn is_current(self, now: Instant) -> bool {
        now.checked_duration_since(self.received).is_some_and(|age| age < DRIVER_TTL)
    }

    /// Legacy status-only liveness hint. Missing age is unknown, not zero
    /// measured packet age, and must never authorize a device action.
    pub(super) fn imu_is_current(self, now: Instant) -> bool {
        self.imu_alive && now.checked_duration_since(self.received).is_some_and(|elapsed|match self.imu_age {
            Some(age)=>age.saturating_add(elapsed)<DRIVER_TTL,
            None=>elapsed<DRIVER_TTL,
        })
    }

    /// The displayed STAT pose belongs to a reported packet age, not modern
    /// exact route authority. Still no claim of fresh gyro/physical pose.
    pub(super) fn imu_reported_age_current(self,now:Instant)->bool{
        self.imu_age.is_some()&&self.imu_is_current(now)
    }

    pub(super) fn floor_distance(self, now: Instant) -> Option<f32> {
        let elapsed = now.checked_duration_since(self.received)?;
        self.floor
            .filter(|&(_, age)| {
                age.saturating_add(elapsed) < RADAR_TTL
            })
            .map(|(distance, _)| distance)
    }

    pub(super) fn measured_floor_offset(self, now: Instant) -> Option<f32> {
        self.floor_distance(now)?;
        self.floor_height_offset
    }

    pub(super) fn floor_side_tilt(self, now: Instant) -> Option<f32> {
        self.floor_distance(now)?;
        self.floor_side_deg
    }

    pub(super) fn depth_coverage(self, now: Instant) -> Option<[u8; 3]> {
        let (values, age) = self.depth_coverage?;
        (age.saturating_add(now.checked_duration_since(self.received)?) < RADAR_TTL).then_some(values)
    }

    pub(super) fn yaw_neutral_ready(self, now: Instant) -> bool {
        self.yaw_neutral_ready == Some(true)
            && now.checked_duration_since(self.received).is_some_and(|age| age < RADAR_TTL)
    }

    pub(super) fn depth_grid9(self, now: Instant) -> Option<([u8; 9], u8)> {
        let (values, bits, age) = self.depth_grid9?;
        (age.saturating_add(now.checked_duration_since(self.received)?) < RADAR_TTL).then_some((values, bits))
    }

    pub(super) fn sole_reference(self,now:Instant)->Option<super::sole_reference::Receipt>{self.sole_reference?.at_poll(self.received,now)}

    pub(super) fn fbt_submission(self,now:Instant)->Option<super::fbt_submission::Receipt>{self.fbt_submission?.at_poll(self.received,now)}

    pub(super) fn depth_stability(self,now:Instant)->Option<super::depth_quality::Stability>{
        self.depth_stability?.at_poll(self.received,now)
    }

    pub(super) fn depth_pair(self,now:Instant)->Option<super::depth_quality::PairCadence>{self.depth_pair?.at_poll(self.received,now)}
    pub(super) fn raw_pip(self,now:Instant)->Option<super::depth_quality::RawPip>{self.raw_pip?.at_poll(self.received,now)}

    // Sampled durations at the driver/encoder handoff, not FPS or headset latency.
    pub(super) fn pipe_timings_at_poll(self, now: Instant) -> (Option<f64>, Option<f64>) {
        let Some(poll_age) = now.checked_duration_since(self.received) else { return (None, None); };
        let last = self.pipe_write
            .filter(|&(_, age)| age.saturating_add(poll_age) < RADAR_TTL)
            .map(|(us, _)| us as f64 / 1000.0);
        let busy = self.pipe_busy_us
            .filter(|_| poll_age < RADAR_TTL)
            .map(|us| us as f64 / 1000.0);
        (last, busy)
    }

    // Age of the last successfully handed-off SteamVR frame at write start.
    pub(super) fn pipe_capture_at_poll(self, now: Instant) -> Option<f64> {
        let (us, age) = self.pipe_capture?;
        let elapsed = now.checked_duration_since(self.received)?;
        (age.saturating_add(elapsed) < RADAR_TTL).then_some(us as f64 / 1000.0)
    }

    // Cumulative scene admission drops in this driver run; independent of
    // the last completed raw write, so all-stale input can still be diagnosed.
    pub(super) fn pipe_stale_drops_at_poll(self,now:Instant)->Option<u64>{
        if self.native_active!=Some(false)||now.checked_duration_since(self.received)? >= RADAR_TTL{return None;}
        self.pipe_stale_drops
    }

    pub(super) fn pipe_scene_fps_at_poll(self, now: Instant) -> Option<f64> {
        let (milli_fps, age) = self.pipe_scene_fps?;
        let elapsed = now.checked_duration_since(self.received)?;
        (age.saturating_add(elapsed) < RADAR_TTL).then_some(milli_fps as f64 / 1000.0)
    }

    /// Counts frame publications at the selected handoff, not unique rendered game
    /// frames or delivered/decoded video. Never use a stale CPU pipe sample for an
    /// active native path. Native validity is supplied by the driver itself (-1).
    pub(super) fn frame_delivery_at_poll(self, now: Instant) -> (Option<FrameDeliveryPath>, Option<f64>) {
        let Some(elapsed) = now.checked_duration_since(self.received) else { return (None, None); };
        if elapsed >= RADAR_TTL { return (None, None); }
        if self.native_active == Some(true) {
            let fps = self.native_scene_fps.filter(|&(_, age)| age.saturating_add(elapsed) < NATIVE_SCENE_TTL)
                .map(|(v, _)| v as f64 / 1000.0);
            return (Some(FrameDeliveryPath::NativeGpu), fps);
        }
        let fps = self.pipe_scene_fps_at_poll(now).filter(|v| *v > 0.0);
        let (last_write, busy) = self.pipe_timings_at_poll(now);
        let path = (fps.is_some() || last_write.is_some() || busy.is_some()).then_some(FrameDeliveryPath::FFmpeg);
        (path, fps)
    }

    // History needs the actual receipt to distinguish new polls from repainting
    // a cached sample. Do not refresh stale or future observations at paint time.
    pub(super) fn fresh_pc_observation_at(self, now: Instant, floor: Option<Instant>) -> Option<PcObservation> {
        if now.checked_duration_since(self.received)? >= RADAR_TTL { return None; }
        let (path, rate) = self.frame_delivery_at_poll(now);
        // A newly received STAT may still carry an earlier publication window.
        // Keep the observed route but omit rate if its reported source time,
        // with one millisecond of age quantization allowance, predates consent.
        let rate_age = if path == Some(FrameDeliveryPath::NativeGpu) {
            self.native_scene_fps.map(|(_,age)|age)
        } else { self.pipe_scene_fps.map(|(_,age)|age) };
        let source_at = rate_age.and_then(|age| self.received.checked_sub(age.saturating_add(Duration::from_millis(1))));
        let publication_rate_millifps = rate.filter(|v| v.is_finite() && (0.0..=240.0).contains(v)
            && source_at.is_some_and(|at| floor.is_none_or(|floor| at > floor)))
            .map(|v| (v * 1000.0).round() as u32);
        Some(PcObservation { received: self.received, path, publication_rate_millifps })
    }

    pub(super) fn native_counters_at_poll(self, now: Instant) -> Option<(u64, u64)> {
        if self.native_active != Some(true) || now.checked_duration_since(self.received)? >= RADAR_TTL { return None; }
        self.native_published.zip(self.native_drops)
    }

    pub(super) fn fbt_profile_at_poll(self, now: Instant) -> Option<([u8; 8], FbtCalibration)> {
        if !self.is_current(now) { return None; }
        self.fbt_profile.zip(self.fbt_cal)
    }
    pub(super) fn fbt_avatar_fit_at_poll(self, now: Instant) -> Option<(bool,u16,u8)> {
        if !self.is_current(now) { return None; }
        Some((self.fbt_avatar?,self.fbt_error_pm?,self.fbt_limits?))
    }
    pub(super) fn fbt_errors_at_poll(self, now: Instant) -> Option<[u16;8]> {
        if !self.is_current(now) || self.fbt_avatar!=Some(true) { return None; }
        self.fbt_errors_pm
    }
    // None means no current driver sample. Unknown still permits explicit
    // Release, but must never be treated as evidence that capture is idle.
    pub(super) fn freeze_control(self, now: Instant) -> Option<FreezeControl> {
        let age = now.checked_duration_since(self.received)?;
        if age >= DRIVER_TTL { return None; }
        use FbtFreezeStatus::*;
        let Some(f) = self.fbt_freeze.filter(|_| self.freeze_fields_valid) else {
            return Some(FreezeControl::Unknown);
        };
        // Check the original interval as well as local expiry. An impossible
        // duration cannot become valid by waiting for the countdown to drop.
        let active = f.left > age;
        Some(match f.status {
            Capturing if active && f.left <= Duration::from_secs(15) => FreezeControl::Capturing,
            // FbtFreeze::Observe requires at least six samples for desktop capture.
            Frozen if active && f.samples >= 6 => FreezeControl::Frozen,
            Idle | Timeout | Expired if f.left.is_zero() && f.samples == 0 => FreezeControl::Inactive,
            _ => FreezeControl::Unknown,
        })
    }

    pub(super) fn fbt_freeze_at_poll(self,now:Instant)->Option<FbtFreezeInfo> {
        if !self.is_current(now) {return None;}
        let mut f=self.fbt_freeze?;
        f.left=f.left.saturating_sub(now.checked_duration_since(self.received)?);
        Some(f)
    }
    pub(super) fn fbt_offsets_at_poll(self,now:Instant)->Option<(FbtOffsets,FbtXyzStatus)> {
        if !self.is_current(now) {return None;}
        self.fbt_xyz.zip(self.fbt_xyz_status)
    }
    pub(super) fn fbt_xyz_diagnostic_at_poll(self,now:Instant)->Option<FbtXyzDiagnostic> {
        let mut diag=self.fbt_xyz_diag?;
        diag.age=diag.age.saturating_add(now.checked_duration_since(self.received)?);
        (diag.age<Duration::from_millis(250)).then_some(diag)
    }
    pub(super) fn fbt_legs_at_poll(self, now: Instant) -> Option<[LegQuality; 4]> {
        // The driver quality and the independent OpenVR position snapshot may differ in time.
        (now.checked_duration_since(self.received)? < RADAR_TTL).then_some(self.fbt_legs).flatten()
    }

    pub(super) fn obstacle_distance(self, now: Instant) -> Option<f32> {
        let elapsed = now.checked_duration_since(self.received)?;
        self.radar
            .filter(|&(_, age)| {
                age.saturating_add(elapsed) < RADAR_TTL
            })
            .map(|(distance, _)| distance)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn scene_fps_is_not_inferred_from_capture_age_or_old_samples() {
        let now = Instant::now();
        let sample = DriverSample::parse("PIPE_SCENE_FPS_MILLI=59750;PIPE_AGE_MS=0", now);
        assert_eq!(sample.pipe_scene_fps_at_poll(now), Some(59.75));
        assert_eq!(sample.pipe_scene_fps_at_poll(now + RADAR_TTL), None);
        for unknown in ["PIPE_SCENE_FPS_MILLI=-1;PIPE_AGE_MS=0", "PIPE_CAPTURE_US=4000;PIPE_AGE_MS=0", "PIPE_SCENE_FPS_MILLI=59750"] {
            assert_eq!(DriverSample::parse(unknown, now).pipe_scene_fps_at_poll(now), None);
        }
    }

    #[test]
    fn native_delivery_supersedes_cpu_pipe_but_never_invents_unique_game_fps() {
        let now = Instant::now();
        let native = DriverSample::parse("GPU_NATIVE_ACTIVE=1;GPU_NATIVE_SCENE_FPS_MILLI=119150;GPU_NATIVE_AGE_MS=0;GPU_NATIVE_PUBLISHED=500;GPU_NATIVE_DROPS=2;PIPE_SCENE_FPS_MILLI=61070;PIPE_AGE_MS=0", now);
        assert_eq!(native.frame_delivery_at_poll(now), (Some(FrameDeliveryPath::NativeGpu), Some(119.15)));
        assert_eq!(native.native_counters_at_poll(now), Some((500, 2)));
        assert_eq!(native.frame_delivery_at_poll(now + RADAR_TTL), (None, None));
        assert_eq!(native.native_counters_at_poll(now + RADAR_TTL), None);
        for invalid in ["-1", "0", "NaN"] {
            let idle = DriverSample::parse(&format!("GPU_NATIVE_ACTIVE=1;GPU_NATIVE_SCENE_FPS_MILLI={invalid};GPU_NATIVE_AGE_MS=0;PIPE_SCENE_FPS_MILLI=61070;PIPE_AGE_MS=0"), now);
            assert_eq!(idle.frame_delivery_at_poll(now), (Some(FrameDeliveryPath::NativeGpu), None));
        }
        for age in ["-1", "1500", "NaN"] {
            let stale = DriverSample::parse(&format!("GPU_NATIVE_ACTIVE=1;GPU_NATIVE_SCENE_FPS_MILLI=119150;GPU_NATIVE_AGE_MS={age}"), now);
            assert_eq!(stale.frame_delivery_at_poll(now), (Some(FrameDeliveryPath::NativeGpu), None));
        }
        let missing_age = DriverSample::parse("GPU_NATIVE_ACTIVE=1;GPU_NATIVE_SCENE_FPS_MILLI=119150", now);
        assert_eq!(missing_age.frame_delivery_at_poll(now), (Some(FrameDeliveryPath::NativeGpu), None));
        let aging = DriverSample::parse("GPU_NATIVE_ACTIVE=1;GPU_NATIVE_SCENE_FPS_MILLI=119150;GPU_NATIVE_AGE_MS=1400", now);
        assert_eq!(aging.frame_delivery_at_poll(now + Duration::from_millis(100)), (Some(FrameDeliveryPath::NativeGpu), None));
        let fallback = DriverSample::parse("GPU_NATIVE_ACTIVE=0;GPU_NATIVE_SCENE_FPS_MILLI=120000;GPU_NATIVE_PUBLISHED=500;GPU_NATIVE_DROPS=2;PIPE_SCENE_FPS_MILLI=61070;PIPE_AGE_MS=0", now);
        assert_eq!(fallback.frame_delivery_at_poll(now), (Some(FrameDeliveryPath::FFmpeg), Some(61.07)));
        assert_eq!(fallback.native_counters_at_poll(now), None);
        let legacy = DriverSample::parse("PIPE_SCENE_FPS_MILLI=59750;PIPE_AGE_MS=0", now);
        assert_eq!(legacy.frame_delivery_at_poll(now), (Some(FrameDeliveryPath::FFmpeg), Some(59.75)));
        let idle = DriverSample::parse("GPU_NATIVE_ACTIVE=0;GPU_NATIVE_SCENE_FPS_MILLI=-1;PIPE_SCENE_FPS_MILLI=-1;PIPE_AGE_MS=1000", now);
        assert_eq!(idle.frame_delivery_at_poll(now), (None, None));
    }

    #[test]
    fn raw_scene_drops_require_current_non_native_driver(){
        let now=Instant::now();let sample=DriverSample::parse("GPU_NATIVE_ACTIVE=0;PIPE_STALE_DROPS=19",now);
        assert_eq!(sample.pipe_stale_drops_at_poll(now),Some(19));
        assert_eq!(sample.pipe_stale_drops_at_poll(now+RADAR_TTL),None);
        assert_eq!(DriverSample::parse("GPU_NATIVE_ACTIVE=0;PIPE_STALE_DROPS=0",now).pipe_stale_drops_at_poll(now),Some(0));
        for bad in ["GPU_NATIVE_ACTIVE=1;PIPE_STALE_DROPS=19","PIPE_STALE_DROPS=19","GPU_NATIVE_ACTIVE=0;PIPE_STALE_DROPS=-1","GPU_NATIVE_ACTIVE=0;PIPE_STALE_DROPS=1;PIPE_STALE_DROPS=2"]{
            assert_eq!(DriverSample::parse(bad,now).pipe_stale_drops_at_poll(now),None,"{bad}");
        }
    }
    #[test]
    fn pc_capture_age_is_explicit_and_expires() {
        let now = Instant::now();
        let sample = DriverSample::parse("PIPE_CAPTURE_US=8321;PIPE_AGE_MS=0", now);
        assert_eq!(sample.pipe_capture_at_poll(now), Some(8.321));
        assert_eq!(sample.pipe_capture_at_poll(now + RADAR_TTL), None);
        for invalid in ["PIPE_CAPTURE_US=-1;PIPE_AGE_MS=0", "PIPE_CAPTURE_US=12", "PIPE_AGE_MS=0"] {
            assert_eq!(DriverSample::parse(invalid, now).pipe_capture_at_poll(now), None);
        }
    }

    use super::*;

    #[test]
    fn missing_or_invalid_radar_age_is_not_clear() {
        let now = Instant::now();
        for status in [
            "IMU_ALIVE=1;OBS=99",
            "OBS=99;OBS_AGE=-1",
            "OBS=NaN;OBS_AGE=12",
            "OBS=99;OBS_AGE=99999",
        ] {
            assert_eq!(
                DriverSample::parse(status, now).obstacle_distance(now),
                None
            );
        }
    }

    #[test]
    fn floor_measurement_needs_valid_distance_and_age() {
        let now = Instant::now();
        let sample = DriverSample::parse("FLOOR_DIST=1.35;FLOOR_AGE=500", now);
        assert_eq!(sample.floor_distance(now), Some(1.35));
        assert_eq!(
            sample.floor_distance(now + Duration::from_millis(500)),
            None
        );
        for bad in [
            "FLOOR_DIST=1.20",
            "FLOOR_DIST=0;FLOOR_AGE=5",
            "FLOOR_DIST=NaN;FLOOR_AGE=5",
            "FLOOR_DIST=1.20;FLOOR_AGE=99999",
        ] {
            assert_eq!(DriverSample::parse(bad, now).floor_distance(now), None);
        }
    }

    #[test]
    fn floor_projection_needs_current_plane_and_finite_driver_height() {
        let now = Instant::now();
        let data = DriverSample::parse("FLOOR_AGE=500;FLOOR_DIST=0.81;HEIGHT=-0.04", now);
        assert_eq!(data.measured_floor_offset(now), Some(-0.04));
        assert_eq!(data.measured_floor_offset(now + Duration::from_millis(500)), None);
        for bad in ["HEIGHT=0.07", "FLOOR_AGE=0;FLOOR_DIST=0.81", "FLOOR_AGE=0;FLOOR_DIST=0.81;HEIGHT=NaN"] {
            assert_eq!(DriverSample::parse(bad, now).measured_floor_offset(now), None);
        }
    }

    #[test]
    fn floor_side_tilt_requires_fresh_finite_measurement() {
        let now = Instant::now();
        let data = DriverSample::parse("FLOOR_AGE=500;FLOOR_DIST=0.81;FLOOR_SIDE_DEG=-4.25", now);
        assert_eq!(data.floor_side_tilt(now), Some(-4.25));
        assert_eq!(data.floor_side_tilt(now + Duration::from_millis(500)), None);
        for bad in ["FLOOR_SIDE_DEG=6", "FLOOR_AGE=0;FLOOR_DIST=0.81;FLOOR_SIDE_DEG=NaN",
                    "FLOOR_AGE=0;FLOOR_DIST=0.81;FLOOR_SIDE_DEG=120"] {
            assert_eq!(DriverSample::parse(bad, now).floor_side_tilt(now), None);
        }
    }

    #[test]
    fn pipe_timings_distinguish_last_completed_write_from_in_progress() {
        let now = Instant::now();
        let sample = DriverSample::parse("PIPE_WRITE_US=4250;PIPE_AGE_MS=800;PIPE_BUSY_US=125000", now);
        assert_eq!(sample.pipe_timings_at_poll(now), (Some(4.25), Some(125.0)));
        assert_eq!(sample.pipe_timings_at_poll(now + Duration::from_millis(200)), (None, Some(125.0)));
        assert_eq!(sample.pipe_timings_at_poll(now + Duration::from_secs(1)), (None, None));
        for status in ["", "PIPE_WRITE_US=-1;PIPE_AGE_MS=-1;PIPE_BUSY_US=-1", "PIPE_WRITE_US=11"] {
            assert_eq!(DriverSample::parse(status, now).pipe_timings_at_poll(now), (None, None));
        }
    }

    #[test]
    fn depth_coverage_can_be_zero_and_expires_without_a_new_poll() {
        let now = Instant::now();
        let sample = DriverSample::parse("DEPTH_COV=90,75,0;DEPTH_AGE=500", now);
        assert_eq!(sample.depth_coverage(now), Some([90, 75, 0]));
        assert_eq!(sample.depth_coverage(now + Duration::from_millis(500)), None);
        for bad in ["DEPTH_COV=90,75,60", "DEPTH_COV=90,101,60;DEPTH_AGE=0",
                    "DEPTH_COV=90,-1,60;DEPTH_AGE=0", "DEPTH_COV=90,0,60,80;DEPTH_AGE=0"] {
            assert_eq!(DriverSample::parse(bad, now).depth_coverage(now), None);
        }
    }

    #[test]
    fn leg_report_is_optional_exact_order_and_not_retained_as_current() {
        let now = Instant::now();
        use LegQuality::{Held, Measured, Unavailable};
        let sample = DriverSample::parse("KINECT=1;FBT_LEGS=MH-M", now);
        assert_eq!(sample.fbt_legs_at_poll(now + Duration::from_millis(999)),
                   Some([Measured, Held, Unavailable, Measured]));
        assert_eq!(sample.fbt_legs_at_poll(now + Duration::from_secs(1)), None);
        for bad in ["KINECT=1", "FBT_LEGS=MH-", "FBT_LEGS=MH-M-", "FBT_LEGS=MH?M"] {
            assert_eq!(DriverSample::parse(bad, now).fbt_legs_at_poll(now), None);
        }
    }

    #[test]
    fn fresh_radar_ages_without_waiting_for_another_poll() {
        let now = Instant::now();
        let sample = DriverSample::parse("OBS_AGE=80;OBS=0.42;IMU_ALIVE=1", now);
        assert_eq!(sample.obstacle_distance(now), Some(0.42));
        assert_eq!(
            sample.obstacle_distance(now + Duration::from_millis(920)),
            None
        );
        assert!(sample.is_current(now));
        assert!(!sample.is_current(now + DRIVER_TTL));
        assert!(sample.imu_is_current(now));
        assert!(!sample.imu_is_current(now + DRIVER_TTL));
        assert!(!sample.imu_reported_age_current(now),"legacy flag is only an age-unknown hint");
        for bad in ["IMU_ALIVE=1;IMU_AGE=0;IMU_AGE=0","IMU_ALIVE=1;IMU_ALIVE=1;IMU_AGE=0",
            "IMU_ALIVE=1;IMU_AGE=-1","IMU_ALIVE=1;IMU_AGE=00","IMU_ALIVE=1;IMU_AGE=0 ",
            "IMU_ALIVE=1;IMU_AGE","IMU_ALIVE=1;IMU_AGE=2147483648","IMU_ALIVE=1;IMU_AGE=NaN"]{
            let malformed=DriverSample::parse(bad,now);
            assert!(!malformed.imu_is_current(now),"{bad}");
            assert!(!malformed.imu_reported_age_current(now),"{bad}");
        }
        let measured=DriverSample::parse("IMU_ALIVE=1;IMU_AGE=0",now);
        assert!(measured.imu_reported_age_current(now));
        assert!(!measured.imu_reported_age_current(now-Duration::from_millis(1)));

        let nearly_expired = DriverSample::parse("IMU_AGE=1999;IMU_ALIVE=1", now);
        assert!(nearly_expired.imu_is_current(now));
        assert!(!nearly_expired.imu_is_current(now + Duration::from_millis(1)));
    }
}

#[cfg(test)]
#[test]
fn fbt_profile_is_versioned_and_fresh() {
    let now = Instant::now();
    let good = DriverSample::parse("FBT_PROFILE=0,30,0,0,25,25,40,40;FBT_CAL=ready", now);
    assert_eq!(good.fbt_profile_at_poll(now), Some(([0,30,0,0,25,25,40,40], FbtCalibration::Ready)));
    assert_eq!(good.fbt_profile_at_poll(now + Duration::from_secs(2)), None);
    for bad in ["FBT_CAL=ready", "FBT_PROFILE=0,1,2,3,4,5,6,101;FBT_CAL=ready",
        "FBT_PROFILE=0,1,2,3,4,5,6;FBT_CAL=ready", "FBT_PROFILE=0,1,2,3,4,5,6,7;FBT_CAL=unknown"] {
        assert_eq!(DriverSample::parse(bad, now).fbt_profile_at_poll(now), None);
    }
}

#[cfg(test)]
#[test]
fn avatar_fit_telemetry_is_fresh_bounded_and_optional() {
    let now=Instant::now();
    let status="FBT_PROFILE=0,30,0,0,25,25,40,40;FBT_CAL=fit_limited;FBT_MODE=avatar;FBT_ERROR_PM=71;FBT_LIMITS=32;FBT_ERRORS_PM=1,2,3,4,5,71,7,8";
    let sample=DriverSample::parse(status,now);
    assert_eq!(sample.fbt_profile_at_poll(now).unwrap().1,FbtCalibration::FitLimited);
    assert_eq!(sample.fbt_avatar_fit_at_poll(now),Some((true,71,32)));
    assert_eq!(sample.fbt_errors_at_poll(now),Some([1,2,3,4,5,71,7,8]));
    assert_eq!(sample.fbt_avatar_fit_at_poll(now+Duration::from_secs(2)),None);
    assert_eq!(DriverSample::parse("FBT_CAL=ready;FBT_MODE=avatar;FBT_ERROR_PM=71;FBT_LIMITS=256",now).fbt_avatar_fit_at_poll(now),None);
}

#[cfg(test)]
#[test]
fn xyz_profile_and_diagnostic_validation() {
    let mut offsets=[[0i8;3];8]; offsets[0]=[-10,4,7];offsets[7]=[20,0,-15];
    let value=format_fbt_offsets(&offsets);
    assert_eq!(fbt_offsets(&value),Some(offsets));
    assert_eq!(fbt_offsets(&format!("{value},0")),None);
    offsets[1]=[20,20,20];assert!(!valid_fbt_offsets(&offsets));assert_eq!(fbt_offsets(&format_fbt_offsets(&offsets)),None);
    offsets[1]=[-21,0,0];assert!(!valid_fbt_offsets(&offsets));
    let now=Instant::now();
    let status=format!("FBT_OFFSETS_CM={value};FBT_XYZ_STATUS=saved;FBT_JOINTS=255;FBT_SEGMENTS=31;FBT_FRAMES=15;FBT_XYZ_APPLIED=3;FBT_POSE_AGE_MS=80");
    offsets[1]=[0;3];
    let sample=DriverSample::parse(&status,now);
    assert_eq!(sample.fbt_offsets_at_poll(now),Some((offsets,FbtXyzStatus::Saved)));
    assert_eq!(sample.fbt_offsets_at_poll(now+Duration::from_secs(2)),None);
    assert_eq!(sample.fbt_xyz_diagnostic_at_poll(now).unwrap().applied,3);
    assert_eq!(sample.fbt_xyz_diagnostic_at_poll(now+Duration::from_millis(170)),None);
    let corrupt=DriverSample::parse("FBT_JOINTS=1;FBT_SEGMENTS=2;FBT_FRAMES=1;FBT_XYZ_APPLIED=1;FBT_POSE_AGE_MS=0",now);
    assert_eq!(corrupt.fbt_xyz_diagnostic_at_poll(now),None);
    assert_eq!(DriverSample::parse("FBT_PROFILE=0,0,0,0,0,0,0,0;FBT_CAL=idle",now).fbt_offsets_at_poll(now),None);
}

#[cfg(test)]
#[test]
fn comparison_id_requires_unambiguous_raw_fields_without_changing_freeze_controls() {
    let now = Instant::now();
    let fields = [
        "FBT_FREEZE=frozen", "FBT_FREEZE_SAMPLES=24", "FBT_FREEZE_LEFT_MS=1200",
        "FBT_PROFILE=10,20,30,40,50,60,70,80", "FBT_CAL=ready",
        "FBT_OFFSETS_CM=0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0",
        "FBT_XYZ_STATUS=saved", "FBT_FREEZE_ID=7",
    ];
    let base = fields.join(";");
    let parse = |body: &str| DriverSample::parse(&format!(
        " DEPTH_COV=90,80,70;IMU_ALIVE=1;IMU_AGE=100;{body};FBT_DESKTOP_READY=1;FBT_DESKTOP_LOCKED=1;\
         DEPTH_GRID9=90,80,70,60,50,40,30,20,10;DEPTH_EDGE_BITS=6;DEPTH_AGE=100\r\n"
    ), now);
    let valid = parse(&base);
    let mut expected = valid.fbt_freeze_at_poll(now).unwrap();
    assert_eq!(expected.id, Some(7));
    expected.id = None;
    for field in fields {
        let key = field.split_once('=').unwrap().0;
        for extra in [field.to_owned(), key.to_owned(), format!(" {field}"), format!("{key} =x")] {
            for body in [format!("{extra};{base}"), format!("{base};{extra}"), format!("{base};{extra};{field}")] {
                let sample = parse(&body);
                assert_eq!(sample.fbt_freeze_at_poll(now), Some(expected), "{body}");
                assert_eq!(sample.fbt_profile_at_poll(now), valid.fbt_profile_at_poll(now));
                assert_eq!(sample.fbt_offsets_at_poll(now), valid.fbt_offsets_at_poll(now));
                assert!(sample.imu_reported_age_current(now));
                assert_eq!(sample.depth_coverage(now), Some([90,80,70]));
                assert_eq!(sample.depth_grid9(now), Some(([90,80,70,60,50,40,30,20,10],6)));
            }
        }
    }
    // Display and busy state keep their existing last-value semantics.
    for (before, after) in [("capturing", "frozen"), ("frozen", "capturing")] {
        let body = format!("FBT_FREEZE={before};{}", base.replace("=frozen", &format!("={after}")));
        let sample = parse(&body);
        let f = sample.fbt_freeze_at_poll(now + Duration::from_millis(100)).unwrap();
        assert_eq!(f.id, None);
        assert_eq!(f.status, if after == "capturing" { FbtFreezeStatus::Capturing } else { FbtFreezeStatus::Frozen });
        assert_eq!(f.left, Duration::from_millis(1100));
        assert!(f.desktop_ready && f.desktop_locked);
        assert_eq!(sample.fbt_freeze_at_poll(now + DRIVER_TTL), None);
    }
}

#[cfg(test)]
#[test]
fn comparison_id_is_optional_and_canonical_even_at_message_edges() {
    let now = Instant::now();
    let base = "FBT_FREEZE=frozen;FBT_FREEZE_SAMPLES=24;FBT_FREEZE_LEFT_MS=1200";
    let freeze = |text: &str| DriverSample::parse(text, now).fbt_freeze_at_poll(now).unwrap();
    let legacy = freeze(base);
    assert_eq!(legacy.id, None);
    for field in ["FBT_FREEZE_ID", "FBT_FREEZE_ID=", "FBT_FREEZE_ID=+7", "FBT_FREEZE_ID=07",
                  "FBT_FREEZE_ID=0", "FBT_FREEZE_ID=18446744073709551616", "FBT_FREEZE_ID= 7",
                  "FBT_FREEZE_ID=7 ", " FBT_FREEZE_ID=7", "FBT_FREEZE_ID=7\r\n"] {
        assert_eq!(freeze(&format!("{base};{field}")), legacy);
        assert_eq!(freeze(&format!("{field};{base}")), legacy);
    }
    assert_eq!(freeze(&format!("{base};FBT_FREEZE_ID={};OTHER;OTHER", u64::MAX)).id, Some(u64::MAX));
}

#[cfg(test)]
#[test]
fn freeze_telemetry_versioned_and_fresh() {
    let now=Instant::now();
    let s=DriverSample::parse("FBT_FREEZE=frozen;FBT_FREEZE_SAMPLES=24;FBT_FREEZE_LEFT_MS=299500",now);
    assert_eq!(s.fbt_freeze_at_poll(now),Some(FbtFreezeInfo{status:FbtFreezeStatus::Frozen,samples:24,left:Duration::from_millis(299500),desktop_ready:false,desktop_locked:false,id:None}));
    assert_eq!(s.fbt_freeze_at_poll(now+Duration::from_secs(1)).unwrap().left,Duration::from_millis(298500));
    assert_eq!(s.fbt_freeze_at_poll(now+Duration::from_secs(2)),None);
    let full=DriverSample::parse("FBT_FREEZE=frozen;FBT_FREEZE_SAMPLES=24;FBT_FREEZE_LEFT_MS=299500;FBT_DESKTOP_READY=1;FBT_DESKTOP_LOCKED=1",now).fbt_freeze_at_poll(now).unwrap();
    assert!(full.desktop_ready && full.desktop_locked);
    for bad in ["FBT_FREEZE=frozen;FBT_FREEZE_SAMPLES=24", "FBT_FREEZE=frozen;FBT_FREEZE_SAMPLES=24;FBT_FREEZE_LEFT_MS=300001", "FBT_FREEZE=bad;FBT_FREEZE_SAMPLES=24;FBT_FREEZE_LEFT_MS=0"] {assert_eq!(DriverSample::parse(bad,now).fbt_freeze_at_poll(now),None);}
}

#[cfg(test)]
#[test]
fn depth_grid9_parses_fresh_and_rejects_stale_or_invalid() {
    let now = Instant::now();
    let ok = DriverSample::parse("DEPTH_AGE=100;DEPTH_GRID9=90,80,70,60,50,40,30,20,10;DEPTH_EDGE_BITS=6;UNKNOWN_KEY=foo", now);
    assert_eq!(ok.depth_grid9(now), Some(([90, 80, 70, 60, 50, 40, 30, 20, 10], 6)));
    assert_eq!(ok.depth_grid9(now + Duration::from_millis(900)), None);
    let ok_zero = DriverSample::parse("DEPTH_AGE=100;DEPTH_GRID9=90,80,70,60,50,40,30,20,10;DEPTH_EDGE_BITS=0", now);
    assert_eq!(ok_zero.depth_grid9(now), Some(([90, 80, 70, 60, 50, 40, 30, 20, 10], 0)));
    let ok_all = DriverSample::parse("DEPTH_AGE=100;DEPTH_GRID9=0,0,0,0,0,0,0,0,0;DEPTH_EDGE_BITS=15", now);
    assert_eq!(ok_all.depth_grid9(now), Some(([0; 9], 15)));
    for bad in [
        "DEPTH_AGE=100;DEPTH_GRID9=-1,-1,-1,-1,-1,-1,-1,-1,-1;DEPTH_EDGE_BITS=0",
        "DEPTH_AGE=100;DEPTH_GRID9=90,80,70;DEPTH_EDGE_BITS=0",
        "DEPTH_AGE=100;DEPTH_GRID9=101,80,70,60,50,40,30,20,10;DEPTH_EDGE_BITS=0",
        "DEPTH_GRID9=90,80,70,60,50,40,30,20,10;DEPTH_EDGE_BITS=2",
        "DEPTH_AGE=100;DEPTH_GRID9=90,80,70,60,50,40,30,20,10",
        "DEPTH_AGE=100;DEPTH_GRID9=90,80,70,60,50,40,30,20,10;DEPTH_EDGE_BITS=16",
        "DEPTH_AGE=100;DEPTH_GRID9=90,80,70,60,50,40,30,20,10;DEPTH_EDGE_BITS=-1",
        "DEPTH_AGE=100;DEPTH_GRID9=90,80,70,60,50,40,30,20,10;DEPTH_EDGE_BITS=foo",
    ] {
        assert_eq!(DriverSample::parse(bad, now).depth_grid9(now), None, "{bad}");
    }
}

#[cfg(test)]
#[test]
fn depth_components_fail_closed_independently_on_duplicate_or_malformed_reply() {
    let now = Instant::now();
    let cov = "DEPTH_COV=90,80,70";
    let grid = "DEPTH_GRID9=90,80,70,60,50,40,30,20,10";
    let edge = "DEPTH_EDGE_BITS=6";
    let age = "DEPTH_AGE=100";
    let parse = |fields: &[&str]| DriverSample::parse(&fields.join(";"), now);
    let valid_cov = Some([90,80,70]);
    let valid_grid = Some(([90,80,70,60,50,40,30,20,10],6));

    let valid = parse(&[cov,grid,edge,age,"UNKNOWN_KEY=foo","UNRELATED_BARE","UNKNOWN_KEY=bar"]);
    assert_eq!(valid.depth_coverage(now), valid_cov);
    assert_eq!(valid.depth_grid9(now), valid_grid);
    let legacy = parse(&[cov,age]);
    assert_eq!(legacy.depth_coverage(now), valid_cov);
    assert_eq!(legacy.depth_grid9(now), None);

    for bad_age in ["DEPTH_AGE=5000", "DEPTH_AGE=0", "DEPTH_AGE=bad",
                    "DEPTH_AGE", "DEPTH_AGE =100", "DEPTH_AGE=+100", age] {
        for fields in [vec![cov,grid,edge,age,bad_age,age], vec![cov,grid,edge,bad_age,age]] {
            let sample = parse(&fields);
            assert_eq!(sample.depth_coverage(now), None, "{fields:?}");
            assert_eq!(sample.depth_grid9(now), None, "{fields:?}");
        }
    }
    for bad_cov in ["DEPTH_COV=1,2", "DEPTH_COV=101,0,0", "DEPTH_COV",
                    "DEPTH_COV =90,80,70", "DEPTH_COV=+90,80,70", cov] {
        let sample = parse(&[cov,bad_cov,cov,grid,edge,age]);
        assert_eq!(sample.depth_coverage(now), None, "{bad_cov}");
        assert_eq!(sample.depth_grid9(now), valid_grid, "{bad_cov}");
    }
    for bad_grid in ["DEPTH_GRID9=1,2", "DEPTH_GRID9=101,0,0,0,0,0,0,0,0",
                     "DEPTH_GRID9", "DEPTH_GRID9 =90,80,70,60,50,40,30,20,10", grid] {
        let sample = parse(&[cov,grid,bad_grid,grid,edge,age]);
        assert_eq!(sample.depth_coverage(now), valid_cov, "{bad_grid}");
        assert_eq!(sample.depth_grid9(now), None, "{bad_grid}");
    }
    for bad_edge in ["DEPTH_EDGE_BITS=16", "DEPTH_EDGE_BITS", "DEPTH_EDGE_BITS =6",
                     "DEPTH_EDGE_BITS=+6", edge] {
        let sample = parse(&[cov,grid,edge,bad_edge,edge,age]);
        assert_eq!(sample.depth_coverage(now), valid_cov, "{bad_edge}");
        assert_eq!(sample.depth_grid9(now), None, "{bad_edge}");
    }
    let malformed = parse(&[cov,grid,edge,"DEPTH_AGE=+100"]);
    assert_eq!(malformed.depth_coverage(now), None);
    assert_eq!(malformed.depth_grid9(now), None);

    let received = now + Duration::from_millis(1);
    let sample = DriverSample::parse(&[cov,grid,edge,age].join(";"), received);
    assert_eq!(sample.depth_coverage(now), None);
    assert_eq!(sample.depth_grid9(now), None);
    assert_eq!(sample.depth_coverage(received), valid_cov);
    assert_eq!(sample.depth_grid9(received), valid_grid);
    assert_eq!(sample.depth_coverage(received + Duration::from_millis(899)), valid_cov);
    assert_eq!(sample.depth_grid9(received + Duration::from_millis(899)), valid_grid);
    assert_eq!(sample.depth_coverage(received + Duration::from_millis(900)), None);
    assert_eq!(sample.depth_grid9(received + Duration::from_millis(900)), None);
}

#[cfg(test)]
#[test]
fn max_length_get_stat_fits_2048_bytes_without_truncation() {
    let now = Instant::now();
    // Worst-case full loopback GET_STAT matching driver_vrfusion.cpp:3862-3924.
    let full = concat!(
        "STAT:YAW=-179.9;PITCH=-89.9;ROLL=-179.9;IPD=100.0;SHIFT=-100;KINECT=1;KMIRROR=1;TILT=-27;SEATED=1;HEIGHT=-2.00;AUTOTILT=1;CAM=4;",
        "KX=-9.99;KY=-9.99;KZ=-9.99;KPITCH=-90.0;KROLL=-90.0;MLOCK=1;PHONE_IP=255.255.255.255;IMU_ALIVE=1;IMU_AGE=100;",
        "OBS=99.00;OBS_AGE=100;NECK=0.20;CMODE=3;BACK=1;YAWFIX=-19.9;FLOOR_AGE=100;FLOOR_DIST=12.345;FBT_LEGS=MMHH;",
        "PIPE_WRITE_US=999999;PIPE_BUSY_US=999999;PIPE_AGE_MS=100;PIPE_CAPTURE_US=999999;PIPE_SCENE_FPS_MILLI=120000;",
        "FLOOR_SIDE_DEG=-90.00;DEPTH_COV=100,100,100;DEPTH_AGE=100;YAW_NEUTRAL_READY=1;",
        "GPU_NATIVE_ACTIVE=1;GPU_NATIVE_SCENE_FPS_MILLI=120000;GPU_NATIVE_AGE_MS=100;GPU_NATIVE_PUBLISHED=999999999;GPU_NATIVE_DROPS=999999999;",
        "CAM_READY=1;CAM_FRAME_AGE_MS=100;FBT_PROFILE=100,100,100,100,100,100,100,100;FBT_CAL=fit_limited;FBT_SAMPLES=999;",
        "FBT_REASON=insufficient_valid_frames;FBT_MODE=avatar;FBT_ERROR_PM=2500;FBT_LIMITS=255;",
        "FBT_ERRORS_PM=2500,2500,2500,2500,2500,2500,2500,2500;",
        "DEPTH_GRID9=100,100,100,100,100,100,100,100,100;DEPTH_EDGE_BITS=15;",
        "FBT_FREEZE=frozen;FBT_FREEZE_ID=18446744073709551615;FBT_FREEZE_SAMPLES=256;FBT_FREEZE_LEFT_MS=300000;FBT_FREEZE_REASON=waiting_for_tracking;FBT_DESKTOP_READY=1;FBT_DESKTOP_LOCKED=1;",
        "FBT_OFFSETS_CM=-20,-20,-20,-20,-20,-20,-20,-20,-20,-20,-20,-20,-20,-20,-20,-20,-20,-20,-20,-20,-20,-20,-20,-20;",
        "FBT_XYZ_STATUS=invalid_saved;FBT_JOINTS=255;FBT_SEGMENTS=255;FBT_FRAMES=255;FBT_XYZ_APPLIED=255;FBT_POSE_AGE_MS=100"
    );
    assert!(full.len() < 2048, "GET_STAT length {} exceeds 2048 B buffer", full.len());
    let sample = DriverSample::parse(full, now);
    assert_eq!(sample.depth_coverage(now), Some([100, 100, 100]));
    assert_eq!(sample.depth_grid9(now), Some(([100; 9], 15)));
    assert!(sample.yaw_neutral_ready(now));
    assert_eq!(sample.fbt_profile_at_poll(now), Some(([100; 8], FbtCalibration::FitLimited)));
    assert_eq!(sample.native_counters_at_poll(now), Some((999999999, 999999999)));
    assert_eq!(sample.fbt_freeze_at_poll(now).unwrap().status, FbtFreezeStatus::Frozen);
    assert_eq!(sample.fbt_freeze_at_poll(now).unwrap().id,Some(u64::MAX));
    assert_eq!(sample.fbt_xyz_diagnostic_at_poll(now).unwrap().applied, 255);
}

#[test]
fn neutral_yaw_readiness_is_optional_and_expires() {
    let now = Instant::now();
    for invalid in ["", "YAW_NEUTRAL_READY=0", "YAW_NEUTRAL_READY=2", "YAW_NEUTRAL_READY=true", "YAW_NEUTRAL_READY=0;YAW_NEUTRAL_READY=1"] {
        assert!(!DriverSample::parse(invalid, now).yaw_neutral_ready(now));
    }
    let sample=DriverSample::parse("YAW_NEUTRAL_READY=1", now);
    assert!(sample.yaw_neutral_ready(now));
    assert!(!sample.yaw_neutral_ready(now + RADAR_TTL));
}

#[cfg(test)]
#[test]
fn driver_receipt_in_the_future_is_never_current() {
    let now = Instant::now();
    let received = now + Duration::from_millis(1);
    let sample = DriverSample::parse(concat!(
        "OBS=0.42;OBS_AGE=0;FLOOR_DIST=1.5;FLOOR_AGE=0;HEIGHT=0.2;FLOOR_SIDE_DEG=3;",
        "DEPTH_COV=90,80,70;DEPTH_AGE=0;DEPTH_GRID9=90,80,70,60,50,40,30,20,10;DEPTH_EDGE_BITS=2;",
        "YAW_NEUTRAL_READY=1;IMU_ALIVE=1;IMU_AGE=0;FBT_LEGS=MMHH;",
        "PIPE_WRITE_US=4250;PIPE_BUSY_US=125000;PIPE_AGE_MS=0;PIPE_CAPTURE_US=4000;PIPE_SCENE_FPS_MILLI=59750;",
        "GPU_NATIVE_ACTIVE=1;GPU_NATIVE_SCENE_FPS_MILLI=120000;GPU_NATIVE_AGE_MS=0;GPU_NATIVE_PUBLISHED=99;GPU_NATIVE_DROPS=5;",
        "FBT_PROFILE=100,100,100,100,100,100,100,100;FBT_CAL=fit_limited;FBT_MODE=avatar;FBT_ERROR_PM=0;FBT_LIMITS=0;",
        "FBT_ERRORS_PM=0,0,0,0,0,0,0,0;FBT_XYZ_STATUS=invalid_saved;FBT_JOINTS=255;FBT_SEGMENTS=255;",
        "FBT_FRAMES=255;FBT_XYZ_APPLIED=255;FBT_POSE_AGE_MS=0"
    ), received);
    // Confirm each field actually supplies evidence at the exact receipt time.
    assert!(sample.is_current(received));
    assert!(sample.imu_reported_age_current(received));
    assert_eq!(sample.floor_distance(received), Some(1.5));
    assert_eq!(sample.measured_floor_offset(received), Some(0.2));
    assert_eq!(sample.floor_side_tilt(received), Some(3.0));
    assert!(sample.depth_coverage(received).is_some());
    assert!(sample.depth_grid9(received).is_some());
    assert!(sample.yaw_neutral_ready(received));
    assert_eq!(sample.pipe_timings_at_poll(received), (Some(4.25), Some(125.0)));
    assert_eq!(sample.pipe_capture_at_poll(received), Some(4.0));
    assert_eq!(sample.pipe_scene_fps_at_poll(received), Some(59.75));
    assert_eq!(sample.frame_delivery_at_poll(received), (Some(FrameDeliveryPath::NativeGpu), Some(120.0)));
    assert_eq!(sample.native_counters_at_poll(received), Some((99,5)));
    assert!(sample.fbt_profile_at_poll(received).is_some());
    assert!(sample.fbt_avatar_fit_at_poll(received).is_some());
    assert!(sample.fbt_errors_at_poll(received).is_some());
    assert!(sample.fbt_xyz_diagnostic_at_poll(received).is_some());
    assert!(sample.fbt_legs_at_poll(received).is_some());
    assert_eq!(sample.obstacle_distance(received), Some(0.42));
    // A caller may have captured its Instant before a newer poll completed.
    // This is unknown evidence, not the zero-age observation of saturating_sub.
    assert!(!sample.is_current(now));
    assert!(!sample.imu_reported_age_current(now));
    assert_eq!(sample.floor_distance(now), None);
    assert_eq!(sample.measured_floor_offset(now), None);
    assert_eq!(sample.floor_side_tilt(now), None);
    assert_eq!(sample.depth_coverage(now), None);
    assert_eq!(sample.depth_grid9(now), None);
    assert!(!sample.yaw_neutral_ready(now));
    assert_eq!(sample.pipe_timings_at_poll(now), (None, None));
    assert_eq!(sample.pipe_capture_at_poll(now), None);
    assert_eq!(sample.pipe_scene_fps_at_poll(now), None);
    assert_eq!(sample.frame_delivery_at_poll(now), (None, None));
    assert_eq!(sample.native_counters_at_poll(now), None);
    assert_eq!(sample.fbt_profile_at_poll(now), None);
    assert_eq!(sample.fbt_avatar_fit_at_poll(now), None);
    assert_eq!(sample.fbt_errors_at_poll(now), None);
    assert!(sample.fbt_xyz_diagnostic_at_poll(now).is_none());
    assert!(sample.fbt_legs_at_poll(now).is_none());
    assert_eq!(sample.obstacle_distance(now), None);
    let cpu = DriverSample::parse("PIPE_SCENE_FPS_MILLI=60000;PIPE_AGE_MS=0;GPU_NATIVE_ACTIVE=0", received);
    assert_eq!(cpu.frame_delivery_at_poll(received), (Some(FrameDeliveryPath::FFmpeg), Some(60.0)));
    assert_eq!(cpu.frame_delivery_at_poll(now), (None, None));
}