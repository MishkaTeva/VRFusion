use std::time::{Duration, Instant};

const DRIVER_TTL: Duration = Duration::from_secs(2);
const RADAR_TTL: Duration = Duration::from_secs(1);

#[derive(Clone, Copy)]
pub(super) struct DriverSample {
    received: Instant,
    imu_alive: bool,
    imu_age: Duration,
    radar: Option<(f32, Duration)>,
    floor: Option<(f32, Duration)>,
}

impl DriverSample {
    pub(super) fn parse(status: &str, received: Instant) -> Self {
        let mut imu_alive = false;
        let mut imu_age = Duration::ZERO;
        let mut distance = None;
        let mut age = None;
        let mut floor_m = None;
        let mut floor_age = None;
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
                _ => {}
            }
        }
        Self {
            received,
            imu_alive,
            imu_age,
            radar: distance.zip(age),
            floor: floor_m.zip(floor_age),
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
