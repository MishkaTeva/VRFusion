use std::io::{self, Read};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub(super) const RADAR_MAX_AGE: Duration = Duration::from_secs(1);
pub(super) const CAMERA_MAX_AGE: Duration = Duration::from_millis(500);
const GRID_MEMORY_AGE: Duration = Duration::from_secs(2);

// Each actual on/off transition changes the generation; odd means enabled.
// Only the control thread changes it; readers can detect a complete off/on
// cycle even if a blocking pipe read spans both transitions.
pub(super) fn set_camera_enabled(state: &AtomicU64, enabled: bool) {
    let old = state.load(Ordering::Acquire);
    if (old & 1 != 0) != enabled {
        state.store(old.wrapping_add(1), Ordering::Release);
    }
}

pub(super) fn read_current_camera_frame(
    reader: &mut impl Read, buffer: &mut [u8], state: &AtomicU64,
    epoch: u64, now: impl FnOnce() -> Instant,
) -> io::Result<Option<Instant>> {
    if epoch & 1 == 0 || state.load(Ordering::Acquire) != epoch {
        return Ok(None);
    }
    reader.read_exact(buffer)?;
    let completed = now();
    Ok((state.load(Ordering::Acquire) == epoch).then_some(completed))
}

pub(super) struct GridMemory {
    values: [u8; 4096],
    seen: [Option<Instant>; 4096],
}

impl Default for GridMemory {
    fn default() -> Self {
        Self { values: [0; 4096], seen: [None; 4096] }
    }
}

impl GridMemory {
    pub(super) fn clear(&mut self) {
        self.values.fill(0);
        self.seen.fill(None);
    }

    pub(super) fn observe(&mut self, measured: &[u8; 4096], now: Instant) {
        // Only fresh measurements renew a cell. Cached output must never
        // feed back into this method.
        for (i, &v) in measured.iter().enumerate() {
            if v != 0 {
                self.values[i] = v;
                self.seen[i] = Some(now);
            }
        }
    }

    pub(super) fn rendered(&mut self, now: Instant) -> &[u8; 4096] {
        for (i, t) in self.seen.iter_mut().enumerate() {
            if t.is_some_and(|seen| now.saturating_duration_since(seen) >= GRID_MEMORY_AGE) {
                *t = None;
                self.values[i] = 0;
            }
        }
        &self.values
    }
}

pub(super) fn floor_ring(x: f32, z: f32, distance: f32, alert: f32,
                         w: isize, h: isize) -> Option<(isize, isize, bool)> {
    if !x.is_finite() || !z.is_finite() { return None; }
    Some((((x + 2.0) / 4.0 * w as f32).clamp(0.0, w as f32) as isize,
          ((z + 2.0) / 4.0 * h as f32).clamp(0.0, h as f32) as isize,
          distance.is_finite() && distance < alert))
}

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
    fn camera_timestamps_completion_and_rejects_an_entire_enable_cycle() {
        struct FakeRead<'a> {
            state: &'a AtomicU64, toggle: bool, fail: bool,
        }
        impl Read for FakeRead<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if self.fail { return Err(io::Error::from(io::ErrorKind::UnexpectedEof)); }
                if self.toggle {
                    set_camera_enabled(self.state, false);
                    set_camera_enabled(self.state, true);
                }
                buf.fill(42);
                Ok(buf.len())
            }
        }
        let state = AtomicU64::new(0);
        set_camera_enabled(&state, true);
        let epoch = state.load(Ordering::Acquire);
        set_camera_enabled(&state, true);
        assert_eq!(state.load(Ordering::Acquire), epoch);
        let start = Instant::now();
        let completed = start + Duration::from_secs(1);
        let mut buf = [0; 4];
        let mut reader = FakeRead { state: &state, toggle: false, fail: false };
        let captured = read_current_camera_frame(&mut reader, &mut buf, &state, epoch, || completed)
            .unwrap().unwrap();
        assert_eq!(captured, completed);
        assert!(camera_frame_current(captured, start, completed));
        reader.toggle = true;
        assert_eq!(read_current_camera_frame(&mut reader, &mut buf, &state, epoch, || completed).unwrap(), None);
        let current = state.load(Ordering::Acquire);
        reader.toggle = false;
        reader.fail = true;
        assert!(read_current_camera_frame(&mut reader, &mut buf, &state, current, || completed).is_err());
    }

    #[test]
    fn grid_memory_uses_elapsed_time_and_never_renews_from_rendering() {
        for hz in [10u64, 30, 120] {
            let t = Instant::now();
            let mut m = GridMemory::default();
            let mut observed = [0; 4096];
            observed[3] = 255;
            m.observe(&observed, t);
            observed[3] = 0;
            observed[4] = 1;
            for i in 1..(2 * hz) {
                let now = t + Duration::from_millis(i * 1000 / hz);
                m.observe(&observed, now);
                assert_eq!(m.rendered(now)[3], 255);
            }
            assert_eq!(m.rendered(t + GRID_MEMORY_AGE)[3], 0);
            assert_eq!(m.rendered(t + GRID_MEMORY_AGE)[4], 1);
            m.clear();
            assert!(m.rendered(t + GRID_MEMORY_AGE).iter().all(|&v| v == 0));
        }
    }

    #[test]
    fn floor_ring_key_tracks_only_actual_pixel_and_warning_changes() {
        let ring = floor_ring(0.0, 0.0, 0.8, 0.85, 256, 256);
        assert_eq!(ring, floor_ring(0.001, 0.001, 0.7, 0.85, 256, 256));
        assert_ne!(ring, floor_ring(0.03, 0.0, 0.8, 0.85, 256, 256));
        assert_ne!(ring, floor_ring(0.0, 0.0, 0.9, 0.85, 256, 256));
        assert_eq!(floor_ring(f32::NAN, 0.0, 0.8, 0.85, 256, 256), None);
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
