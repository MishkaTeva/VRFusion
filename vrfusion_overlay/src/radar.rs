use std::time::Duration;

pub(super) const RADAR_MAX_AGE: Duration = Duration::from_secs(1);

pub(super) fn has_current_radar(
    age: Duration,
    tracked: bool,
    has_measured_grid: bool,
    distance: f32,
) -> bool {
    age < RADAR_MAX_AGE && tracked && has_measured_grid && (0.0..=99.0).contains(&distance)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_current_measured_grid_can_show_radar() {
        let fresh = Duration::from_millis(30);
        assert!(has_current_radar(fresh, true, true, 0.42));
        assert!(has_current_radar(fresh, true, true, 99.0));
        assert!(!has_current_radar(RADAR_MAX_AGE, true, true, 0.42));
        assert!(!has_current_radar(fresh, false, true, 0.42));
        assert!(!has_current_radar(fresh, true, false, 99.0));
        assert!(!has_current_radar(fresh, true, true, f32::NAN));
    }
}
