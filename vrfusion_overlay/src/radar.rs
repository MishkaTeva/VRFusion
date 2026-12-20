use std::time::{Duration, Instant};

pub(super) const RADAR_MAX_AGE: Duration = Duration::from_secs(1);
pub(super) const CAMERA_MAX_AGE: Duration = Duration::from_millis(500);
const CONFIRM_GAP: Duration = Duration::from_millis(250);
const ALERT_HOLD: Duration = Duration::from_millis(1200);

pub(super) fn camera_frame_current(captured: Instant, enabled: Instant, now: Instant) -> bool {
    captured >= enabled && now.checked_duration_since(captured).is_some_and(|age| age < CAMERA_MAX_AGE)
}

pub(super) fn measured_hand(tracked: bool, head: [f32; 3], hand: [f32; 3]) -> Option<[f32; 3]> {
    // The driver encodes a missing hand as an exact copy of the head, keeping
    // VFRD compatible with older overlays. Other positions must be finite.
    (tracked && head.into_iter().all(f32::is_finite) && hand.into_iter().all(f32::is_finite)
        && hand != head).then_some(hand)
}

pub(super) fn accepts_sequence(previous: u32, next: u32, age: Duration) -> bool {
    let advance = next.wrapping_sub(previous);
    age >= RADAR_MAX_AGE || (advance > 0 && advance < (1 << 31))
}

#[derive(Default)]
pub(super) struct ProximityAlert {
    count: u8,
    last_near: Option<Duration>,
    hold_until: Option<Duration>,
}

impl ProximityAlert {
    pub(super) fn update(&mut self, now: Duration, fresh: bool, new_packet: bool, near: bool) -> bool {
        if !fresh {
            *self = Self::default();
            return false;
        }
        if new_packet {
            if near {
                if self.last_near.is_none_or(|last| now.saturating_sub(last) >= CONFIRM_GAP) {
                    self.count = 0;
                }
                self.count = self.count.saturating_add(1);
                self.last_near = Some(now);
                if self.count >= 4 { self.hold_until = Some(now + ALERT_HOLD); }
            } else {
                self.count = 0;
                self.last_near = None;
            }
        }
        self.hold_until.is_some_and(|until| now < until)
    }
}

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
    fn hands_at_the_head_and_nonfinite_positions_are_not_observations() {
        let head = [0.0, 1.65, 0.0];
        let low_hand = [0.0, 0.20, 0.0]; // Same XZ as head remains a valid hand.
        assert_eq!(measured_hand(true, head, low_hand), Some(low_hand));
        assert_eq!(measured_hand(false, head, low_hand), None);
        assert_eq!(measured_hand(true, head, head), None);
        let next_to_head = [0.0, f32::from_bits(head[1].to_bits() + 1), 0.0];
        assert_eq!(measured_hand(true, head, next_to_head), Some(next_to_head));
        for axis in 0..3 {
            for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                let mut bad = low_hand;
                bad[axis] = value;
                assert_eq!(measured_hand(true, head, bad), None);
                assert_eq!(measured_hand(true, bad, low_hand), None);
            }
        }
    }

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

    #[test]
    fn sequence_rejects_replays_and_accepts_wrap_or_restart() {
        assert!(accepts_sequence(u32::MAX, 0, Duration::ZERO));
        assert!(accepts_sequence(9, 12, Duration::ZERO));
        assert!(!accepts_sequence(9, 9, Duration::ZERO));
        assert!(!accepts_sequence(9, 8, Duration::ZERO));
        assert!(accepts_sequence(9, 0, RADAR_MAX_AGE));
    }

    #[test]
    fn alerts_need_four_distinct_packets_and_never_renew_on_render_ticks() {
        let ms = Duration::from_millis;
        let mut a = ProximityAlert::default();
        assert!(!a.update(ms(0), true, true, true));
        for i in [33, 66, 99] {
            assert!(!a.update(ms(i), true, false, true));
        }
        // The large gap invalidates the first isolated observation.
        for i in [300, 340, 380] { assert!(!a.update(ms(i), true, true, true)); }
        assert!(a.update(ms(420), true, true, true));
        assert!(a.update(ms(800), true, false, true));
        assert!(!a.update(ms(1620), true, false, true));
        assert!(!a.update(ms(1630), false, false, false));
        assert!(!a.update(ms(1640), true, true, true)); // No stale hold after loss of tracking.
    }

    #[test]
    fn losing_tracking_immediately_drops_a_confirmed_warning() {
        let mut a = ProximityAlert::default();
        for i in 0..4 { a.update(Duration::from_millis(i*40), true, true, true); }
        assert!(!a.update(Duration::from_millis(121), false, true, false));
        for i in [165, 205, 245] {
            assert!(!a.update(Duration::from_millis(i), true, true, true));
        }
        assert!(a.update(Duration::from_millis(285), true, true, true));
    }

    #[test]
    fn camera_never_reuses_previous_enablement_or_expired_frame() {
        let t = Instant::now();
        let enabled = t + Duration::from_millis(20);
        assert!(!camera_frame_current(t, enabled, enabled));
        assert!(camera_frame_current(enabled, enabled, enabled));
        assert!(!camera_frame_current(enabled, enabled, enabled + CAMERA_MAX_AGE));
        assert!(!camera_frame_current(enabled + CAMERA_MAX_AGE, enabled, enabled));
    }
}
