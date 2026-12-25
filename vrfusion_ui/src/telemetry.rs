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
pub(super) struct FbtFreezeInfo {pub status:FbtFreezeStatus,pub samples:u16,pub left:Duration,pub desktop_ready:bool,pub desktop_locked:bool}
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

#[derive(Clone, Copy)]
pub(super) struct DriverSample {
    received: Instant,
    imu_alive: bool,
    imu_age: Duration,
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
    pipe_write: Option<(u64, Duration)>,
    pipe_busy_us: Option<u64>,
    pipe_capture: Option<(u64, Duration)>,
    pipe_scene_fps: Option<(u64, Duration)>,
    native_active: Option<bool>,
    native_scene_fps: Option<(u64, Duration)>,
    native_published: Option<u64>,
    native_drops: Option<u64>,
    depth_coverage: Option<([u8; 3], Duration)>,
}

impl DriverSample {
    pub(super) fn parse(status: &str, received: Instant) -> Self {
        let mut imu_alive = false;
        let mut imu_age = Duration::ZERO;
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
        let mut native_active = None;
        let mut native_scene_fps = None;
        let mut native_scene_age = None;
        let mut native_published = None;
        let mut native_drops = None;
        let mut depth_coverage = None;
        let mut depth_age = None;
        for (key, value) in status.trim().split(';').filter_map(|p| p.split_once('=')) {
            match key {
                "IMU_ALIVE" => imu_alive = value == "1",
                "IMU_AGE" => {
                    imu_age = value
                        .parse::<u64>()
                        .map(Duration::from_millis)
                        .unwrap_or(DRIVER_TTL)
                }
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
                "GPU_NATIVE_ACTIVE" => native_active = match value { "0" => Some(false), "1" => Some(true), _ => None },
                // Driver reports -1 for no valid native scene publication, including black standby.
                "GPU_NATIVE_SCENE_FPS_MILLI" => native_scene_fps = value.parse::<u64>().ok().filter(|v| *v > 0),
                "GPU_NATIVE_AGE_MS" => native_scene_age = value.parse::<u64>().ok().map(Duration::from_millis),
                "GPU_NATIVE_PUBLISHED" => native_published = value.parse::<u64>().ok(),
                "GPU_NATIVE_DROPS" => native_drops = value.parse::<u64>().ok(),
                "PIPE_AGE_MS" => pipe_age = value.parse::<u64>().ok().map(Duration::from_millis),
                "DEPTH_COV" => {
                    let mut fields = value.split(',');
                    let mut next = || fields.next()?.parse::<u8>().ok().filter(|v| *v <= 100);
                    depth_coverage = match (next(), next(), next(), fields.next()) {
                        (Some(l), Some(c), Some(r), None) => Some([l, c, r]),
                        _ => None,
                    };
                }
                "DEPTH_AGE" => depth_age = value.parse::<u64>().ok().map(Duration::from_millis),
                _ => {}
            }
        }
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
            fbt_freeze: match(freeze_status,freeze_samples,freeze_left) {
                (Some(status),Some(samples),Some(left))=>Some(FbtFreezeInfo{status,samples,left,desktop_ready,desktop_locked}),_=>None,
            },
            fbt_xyz_diag: match (joints,segments,frames,applied,xyz_age) {
                (Some(joints),Some(segments),Some(frames),Some(applied),Some(age)) if segments&!joints==0 && frames&!segments==0 && applied&!frames==0 => Some(FbtXyzDiagnostic{joints,segments,frames,applied,age}),
                _=>None,
            },
            pipe_write: pipe_write_us.zip(pipe_age),
            pipe_busy_us,
            pipe_capture: pipe_capture_us.zip(pipe_age),
            pipe_scene_fps: pipe_scene_fps.zip(pipe_age),
            native_active,
            native_scene_fps: native_scene_fps.zip(native_scene_age),
            native_published,
            native_drops,
            depth_coverage: depth_coverage.zip(depth_age),
        }
    }

    pub(super) fn is_current(self, now: Instant) -> bool {
        now.saturating_duration_since(self.received) < DRIVER_TTL
    }

    pub(super) fn imu_is_current(self, now: Instant) -> bool {
        self.imu_alive
            && self
                .imu_age
                .saturating_add(now.saturating_duration_since(self.received))
                < DRIVER_TTL
    }

    pub(super) fn floor_distance(self, now: Instant) -> Option<f32> {
        self.floor
            .filter(|&(_, age)| {
                age.saturating_add(now.saturating_duration_since(self.received)) < RADAR_TTL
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
        (age.saturating_add(now.saturating_duration_since(self.received)) < RADAR_TTL).then_some(values)
    }

    // Sampled durations at the driver/encoder handoff, not FPS or headset latency.
    pub(super) fn pipe_timings_at_poll(self, now: Instant) -> (Option<f64>, Option<f64>) {
        let poll_age = now.saturating_duration_since(self.received);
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
        let elapsed = now.saturating_duration_since(self.received);
        (age.saturating_add(elapsed) < RADAR_TTL).then_some(us as f64 / 1000.0)
    }

    pub(super) fn pipe_scene_fps_at_poll(self, now: Instant) -> Option<f64> {
        let (milli_fps, age) = self.pipe_scene_fps?;
        let elapsed = now.saturating_duration_since(self.received);
        (age.saturating_add(elapsed) < RADAR_TTL).then_some(milli_fps as f64 / 1000.0)
    }

    /// Counts frame publications at the selected handoff, not unique rendered game
    /// frames or delivered/decoded video. Never use a stale CPU pipe sample for an
    /// active native path. Native validity is supplied by the driver itself (-1).
    pub(super) fn frame_delivery_at_poll(self, now: Instant) -> (Option<FrameDeliveryPath>, Option<f64>) {
        if now.saturating_duration_since(self.received) >= RADAR_TTL { return (None, None); }
        if self.native_active == Some(true) {
            let fps = self.native_scene_fps.filter(|&(_, age)| age.saturating_add(now.saturating_duration_since(self.received)) < NATIVE_SCENE_TTL)
                .map(|(v, _)| v as f64 / 1000.0);
            return (Some(FrameDeliveryPath::NativeGpu), fps);
        }
        let fps = self.pipe_scene_fps_at_poll(now).filter(|v| *v > 0.0);
        let (last_write, busy) = self.pipe_timings_at_poll(now);
        let path = (fps.is_some() || last_write.is_some() || busy.is_some()).then_some(FrameDeliveryPath::FFmpeg);
        (path, fps)
    }

    pub(super) fn native_counters_at_poll(self, now: Instant) -> Option<(u64, u64)> {
        if self.native_active != Some(true) || now.saturating_duration_since(self.received) >= RADAR_TTL { return None; }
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
    pub(super) fn fbt_freeze_at_poll(self,now:Instant)->Option<FbtFreezeInfo> {
        if !self.is_current(now) {return None;}
        let mut f=self.fbt_freeze?;
        f.left=f.left.saturating_sub(now.saturating_duration_since(self.received));
        Some(f)
    }
    pub(super) fn fbt_offsets_at_poll(self,now:Instant)->Option<(FbtOffsets,FbtXyzStatus)> {
        if !self.is_current(now) {return None;}
        self.fbt_xyz.zip(self.fbt_xyz_status)
    }
    pub(super) fn fbt_xyz_diagnostic_at_poll(self,now:Instant)->Option<FbtXyzDiagnostic> {
        let mut diag=self.fbt_xyz_diag?;
        diag.age=diag.age.saturating_add(now.saturating_duration_since(self.received));
        (diag.age<Duration::from_millis(250)).then_some(diag)
    }
    pub(super) fn fbt_legs_at_poll(self, now: Instant) -> Option<[LegQuality; 4]> {
        // The driver quality and the independent OpenVR position snapshot may differ in time.
        (now.saturating_duration_since(self.received) < RADAR_TTL).then_some(self.fbt_legs).flatten()
    }

    pub(super) fn obstacle_distance(self, now: Instant) -> Option<f32> {
        self.radar
            .filter(|&(_, age)| {
                age.saturating_add(now.saturating_duration_since(self.received)) < RADAR_TTL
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
fn freeze_telemetry_versioned_and_fresh() {
    let now=Instant::now();
    let s=DriverSample::parse("FBT_FREEZE=frozen;FBT_FREEZE_SAMPLES=24;FBT_FREEZE_LEFT_MS=299500",now);
    assert_eq!(s.fbt_freeze_at_poll(now),Some(FbtFreezeInfo{status:FbtFreezeStatus::Frozen,samples:24,left:Duration::from_millis(299500),desktop_ready:false,desktop_locked:false}));
    assert_eq!(s.fbt_freeze_at_poll(now+Duration::from_secs(1)).unwrap().left,Duration::from_millis(298500));
    assert_eq!(s.fbt_freeze_at_poll(now+Duration::from_secs(2)),None);
    let full=DriverSample::parse("FBT_FREEZE=frozen;FBT_FREEZE_SAMPLES=24;FBT_FREEZE_LEFT_MS=299500;FBT_DESKTOP_READY=1;FBT_DESKTOP_LOCKED=1",now).fbt_freeze_at_poll(now).unwrap();
    assert!(full.desktop_ready && full.desktop_locked);
    for bad in ["FBT_FREEZE=frozen;FBT_FREEZE_SAMPLES=24", "FBT_FREEZE=frozen;FBT_FREEZE_SAMPLES=24;FBT_FREEZE_LEFT_MS=300001", "FBT_FREEZE=bad;FBT_FREEZE_SAMPLES=24;FBT_FREEZE_LEFT_MS=0"] {assert_eq!(DriverSample::parse(bad,now).fbt_freeze_at_poll(now),None);}
}
