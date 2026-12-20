use std::time::{Duration, Instant};

const DRIVER_TTL: Duration = Duration::from_secs(2);
const RADAR_TTL: Duration = Duration::from_secs(1);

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
    pipe_write: Option<(u64, Duration)>,
    pipe_busy_us: Option<u64>,
    pipe_capture: Option<(u64, Duration)>,
    pipe_scene_fps: Option<(u64, Duration)>,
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
        let mut pipe_write_us = None;
        let mut pipe_age = None;
        let mut pipe_busy_us = None;
        let mut pipe_capture_us = None;
        let mut pipe_scene_fps = None;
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
                "PIPE_WRITE_US" => pipe_write_us = value.parse::<u64>().ok(),
                "PIPE_BUSY_US" => pipe_busy_us = value.parse::<u64>().ok(),
                "PIPE_CAPTURE_US" => pipe_capture_us = value.parse::<u64>().ok(),
                "PIPE_SCENE_FPS_MILLI" => pipe_scene_fps = value.parse::<u64>().ok(),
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
            pipe_write: pipe_write_us.zip(pipe_age),
            pipe_busy_us,
            pipe_capture: pipe_capture_us.zip(pipe_age),
            pipe_scene_fps: pipe_scene_fps.zip(pipe_age),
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
