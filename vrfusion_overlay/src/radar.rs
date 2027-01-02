use std::io::{self, Read};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub(super) const RADAR_MAX_AGE: Duration = Duration::from_secs(1);
pub(super) const CAMERA_MAX_AGE: Duration = Duration::from_millis(500);
#[cfg(test)]
const GRID_MEMORY_AGE: Duration = Duration::from_secs(2);

// VFRD wire packet (matches C++ driver_vrfusion.cpp #pragma pack(1)).
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub(super) struct VFRadarPacket {
    pub(super) magic: [u8; 4],
    pub(super) seq: u32,
    pub(super) head_x: f32,
    pub(super) head_y: f32,
    pub(super) head_z: f32,
    pub(super) lhand_x: f32,
    pub(super) lhand_y: f32,
    pub(super) lhand_z: f32,
    pub(super) rhand_x: f32,
    pub(super) rhand_y: f32,
    pub(super) rhand_z: f32,
    pub(super) min_obs_dist: f32,
    pub(super) nearest_obs_x: f32,
    pub(super) nearest_obs_z: f32,
    pub(super) floor_y: f32,
    pub(super) tilt_deg: f32,
    pub(super) kinect_tracking: u8,
    pub(super) imu_alive: u8,
    pub(super) grid_w: u8,
    pub(super) grid_h: u8,
    pub(super) grid: [u8; 64 * 64],
}

// This packed wire layout matches the driver's VFRD packet exactly.
const _: [(); 4164] = [(); std::mem::size_of::<VFRadarPacket>()];

/// Wire decoding only. Preserve every payload bit, including nonfinite floats:
/// measurement/render policy is checked separately, as before.
#[inline]
pub(super) fn decode_vfrd(bytes: &[u8]) -> Option<VFRadarPacket> {
    if bytes.len() != std::mem::size_of::<VFRadarPacket>() || &bytes[..4] != b"VFRD" {
        return None;
    }
    // SAFETY: the length check covers the entire packet; every bit pattern of
    // its integer, byte-array and f32 fields is valid. The packed layout has
    // no padding and the input need not be aligned. Native endian is unchanged
    // (supported driver and overlay targets are little-endian).
    Some(unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<VFRadarPacket>()) })
}

impl VFRadarPacket {
    #[inline]
    pub(super) fn accepts_after(&self, previous: u32, age: Duration) -> bool {
        accepts_sequence(previous, self.seq, age) && self.grid_w == 64 && self.grid_h == 64
    }
}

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

/// Historical per-cell retention experiment, tested offline only. Legacy
/// VFRD cannot prove a common coordinate frame; the live overlay uses
/// current_frame_grid instead, regardless of packet age/sequence continuity.
#[cfg(test)]
pub(super) struct GridMemory {
    values: [u8; 4096],
    seen: [Option<Instant>; 4096],
}

#[cfg(test)]
impl Default for GridMemory {
    fn default() -> Self {
        Self { values: [0; 4096], seen: [None; 4096] }
    }
}

#[cfg(test)]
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

/// Current accepted legacy VFRD grid only. Zero cells are unknown in this
/// packet; never inherit a prior projection. The caller has already checked
/// measured skeleton/grid/distance and packet freshness.
pub(super) fn current_frame_grid(packet: &VFRadarPacket, live: bool) -> [u8; 4096] {
    if live { packet.grid } else { [0; 4096] }
}

pub(super) fn map_grid_pixel(meters:f32,extent:isize)->Option<isize>{
    if extent<=0||!(-2.0..2.0).contains(&meters){return None;}
    // The upper representable in-domain coordinate can round to the last
    // boundary. Clamp only that in-domain pixel, never an outside location.
    Some((((f64::from(meters)+2.0)*0.25*extent as f64) as isize).min(extent-1))
}
pub(super) fn floor_ring(x: f32, z: f32, distance: f32, alert: f32,
                         w: isize, h: isize) -> Option<(isize, isize, bool)> {
    Some((map_grid_pixel(x,w)?,map_grid_pixel(z,h)?,
          distance.is_finite()&&distance>=0.0&&alert.is_finite()&&alert>0.0&&distance<alert))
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

/// VFRD producer uses exact Boolean bytes, not arbitrary nonzero values.
/// The wide coordinate bounds only reject implausible numeric corruption;
/// they are not a physical tracking/calibration or safety guarantee.
pub(super) fn tracked_radar_head(pkt:&VFRadarPacket)->bool {
    pkt.kinect_tracking==1 && pkt.head_y>0.25 && pkt.head_y<=10.0
        && [pkt.head_x,pkt.head_z].into_iter().all(|v|v.is_finite()&&v.abs()<=10.0)
}

pub(super) fn measured_hands(pkt:&VFRadarPacket)->[Option<[f32;3]>;2] {
    let head=[pkt.head_x,pkt.head_y,pkt.head_z];
    let tracked=tracked_radar_head(pkt);
    [
        measured_hand(tracked,head,[pkt.lhand_x,pkt.lhand_y,pkt.lhand_z]),
        measured_hand(tracked,head,[pkt.rhand_x,pkt.rhand_y,pkt.rhand_z]),
    ].map(|hand|hand.filter(|p|p.iter().all(|v|v.abs()<=10.0)))
}

/// Locate the reported nearest obstacle in the same measured VFRD map.
/// The producer computes horizontal distance to the head/hands only for
/// obstacle cells. Do not invent a location from a distance, a floor cell,
/// the unavailable sentinel, or incompatible coordinates. The caller must
/// already hold a current accepted radar receipt.
pub(super) fn nearest_obstacle_cell(pkt:&VFRadarPacket)->Option<(usize,usize)> {
    if !tracked_radar_head(pkt)||pkt.grid_w!=64||pkt.grid_h!=64{return None;}
    let reported=pkt.min_obs_dist;
    if !(0.0..10.0).contains(&reported){return None;}
    let x=pkt.nearest_obs_x;let z=pkt.nearest_obs_z;
    let axis=|v:f32|->Option<usize>{
        // Match C++ RadarGridAxis f32 rounding, including the upper edge.
        (-2.0..2.0).contains(&v).then(||(((v+2.0)*16.0) as usize).min(63))
    };
    let gx=axis(x)?;let gz=axis(z)?;
    if pkt.grid[gz*64+gx]<=1{return None;}
    let distance=|p:[f32;3]|(p[0]-x).hypot(p[2]-z);
    let measured=measured_hands(pkt).into_iter().flatten().map(distance)
        .fold(distance([pkt.head_x,pkt.head_y,pkt.head_z]),f32::min);
    // A small tolerance avoids rejecting float differences in sqrt/hypot;
    // it does not assert calibrated physical precision.
    ((measured-reported).abs()<=0.03).then_some((gx,gz))
}

pub(super) fn lowest_hand(hands:[Option<[f32;3]>;2])->Option<f32> {
    hands.into_iter().flatten().map(|p|p[1]).reduce(f32::min)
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
    // A real contrary measurement breaks consecutive confirmation, but
    // must not remove the already-confirmed, bounded visibility hold.
    pub(super) fn break_confirmation(&mut self) {
        self.count=0;self.last_near=None;
    }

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
                self.break_confirmation();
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
    fn sample_vfrd() -> [u8; 4164] {
        let mut bytes = [0u8; 4164];
        bytes[..4].copy_from_slice(b"VFRD");
        bytes[4..8].copy_from_slice(&0x0102_0304u32.to_le_bytes());
        // Position/telemetry values include nonfinite bit patterns. The old
        // wire parser accepted these and downstream observations reject them.
        let bits = [0x8000_0000u32, 0x7fc0_0001, 0x7f80_0000, 0xff80_0000,
            1, 0x3f80_0000, 0xbf80_0000, 0x4000_0000, 0xc000_0000,
            0x7fc0_0023, 0x7f7f_ffff, 0x0080_0000, 0x3f00_0000, 0x0000_0000];
        for (i, v) in bits.into_iter().enumerate() {
            bytes[8+4*i..12+4*i].copy_from_slice(&v.to_le_bytes());
        }
        bytes[64..68].copy_from_slice(&[1, 0, 64, 64]);
        for (i, byte) in bytes[68..].iter_mut().enumerate() { *byte = (i % 256) as u8; }
        bytes
    }

    #[test]
    fn nearest_obstacle_needs_matching_current_map_cell_and_distance() {
        let mut p:VFRadarPacket=unsafe{std::mem::zeroed()};
        p.grid_w=64;p.grid_h=64;p.kinect_tracking=1;p.head_y=1.6;
        p.lhand_y=p.head_y;p.rhand_y=p.head_y;
        p.nearest_obs_x=1.0;p.nearest_obs_z=0.0;p.min_obs_dist=1.0;
        assert_eq!(nearest_obstacle_cell(&p),None);
        p.grid[32*64+48]=1;assert_eq!(nearest_obstacle_cell(&p),None);
        p.grid[32*64+48]=100;assert_eq!(nearest_obstacle_cell(&p),Some((48,32)));
        p.min_obs_dist=99.0;assert_eq!(nearest_obstacle_cell(&p),None);
        p.min_obs_dist=0.2;assert_eq!(nearest_obstacle_cell(&p),None);
        p.rhand_x=0.8;assert_eq!(nearest_obstacle_cell(&p),Some((48,32)));
        p.min_obs_dist=f32::NAN;assert_eq!(nearest_obstacle_cell(&p),None);
        p.min_obs_dist=0.2;p.nearest_obs_x=f32::NAN;assert_eq!(nearest_obstacle_cell(&p),None);
        p.nearest_obs_x=2.0;assert_eq!(nearest_obstacle_cell(&p),None);
        p.nearest_obs_x=-2.0;p.nearest_obs_z=-2.0;p.min_obs_dist=8.0f32.sqrt();
        p.grid[0]=100;assert_eq!(nearest_obstacle_cell(&p),Some((0,0)));
        p.kinect_tracking=0;assert_eq!(nearest_obstacle_cell(&p),None);
        p.kinect_tracking=1;p.grid_w=63;assert_eq!(nearest_obstacle_cell(&p),None);
    }

    #[test]
    fn vfrd_wire_layout_and_payload_bits_unchanged() {
        use std::mem::{align_of, offset_of, size_of};
        assert_eq!(size_of::<VFRadarPacket>(), 4164);
        assert_eq!(align_of::<VFRadarPacket>(), 1);
        assert_eq!([
            offset_of!(VFRadarPacket, magic), offset_of!(VFRadarPacket, seq),
            offset_of!(VFRadarPacket, head_x), offset_of!(VFRadarPacket, head_y),
            offset_of!(VFRadarPacket, head_z), offset_of!(VFRadarPacket, lhand_x),
            offset_of!(VFRadarPacket, lhand_y), offset_of!(VFRadarPacket, lhand_z),
            offset_of!(VFRadarPacket, rhand_x), offset_of!(VFRadarPacket, rhand_y),
            offset_of!(VFRadarPacket, rhand_z), offset_of!(VFRadarPacket, min_obs_dist),
            offset_of!(VFRadarPacket, nearest_obs_x), offset_of!(VFRadarPacket, nearest_obs_z),
            offset_of!(VFRadarPacket, floor_y), offset_of!(VFRadarPacket, tilt_deg),
            offset_of!(VFRadarPacket, kinect_tracking), offset_of!(VFRadarPacket, imu_alive),
            offset_of!(VFRadarPacket, grid_w), offset_of!(VFRadarPacket, grid_h),
            offset_of!(VFRadarPacket, grid)
        ], [0,4,8,12,16,20,24,28,32,36,40,44,48,52,56,60,64,65,66,67,68]);
        let wire = sample_vfrd();
        let mut storage = [0u8; 4165];
        storage[1..].copy_from_slice(&wire);
        let pkt = decode_vfrd(&storage[1..]).unwrap();
        assert_eq!(pkt.magic, *b"VFRD");
        assert_eq!({ pkt.seq }, 0x0102_0304);
        let values = [pkt.head_x, pkt.head_y, pkt.head_z, pkt.lhand_x, pkt.lhand_y,
            pkt.lhand_z, pkt.rhand_x, pkt.rhand_y, pkt.rhand_z, pkt.min_obs_dist,
            pkt.nearest_obs_x, pkt.nearest_obs_z, pkt.floor_y, pkt.tilt_deg];
        for (i, v) in values.into_iter().enumerate() {
            assert_eq!(v.to_bits(), u32::from_le_bytes(wire[8+4*i..12+4*i].try_into().unwrap()));
        }
        assert_eq!([pkt.kinect_tracking,pkt.imu_alive,pkt.grid_w,pkt.grid_h], [1,0,64,64]);
        assert_eq!(pkt.grid.as_slice(), &wire[68..]);
        assert!(!has_current_radar(Duration::ZERO, true, true, pkt.min_obs_dist));
        assert!(measured_hand(true, [pkt.head_x,pkt.head_y,pkt.head_z],
            [pkt.lhand_x,pkt.lhand_y,pkt.lhand_z]).is_none());
    }

    #[test]
    fn vfrd_wire_size_magic_dimensions_and_sequence_fence() {
        let wire = sample_vfrd();
        for n in 0..wire.len() { assert!(decode_vfrd(&wire[..n]).is_none()); }
        let mut oversized = [0u8; 4608];
        oversized[..wire.len()].copy_from_slice(&wire);
        for n in wire.len()+1..=oversized.len() { assert!(decode_vfrd(&oversized[..n]).is_none()); }
        for i in 0..4 {
            for value in 0..=u8::MAX {
                if value == wire[i] { continue; }
                let mut bad = wire;
                bad[i] = value;
                assert!(decode_vfrd(&bad).is_none());
            }
        }
        for i in [66,67] {
            for value in 0..=u8::MAX {
                let mut changed = wire;
                changed[i] = value;
                let parsed = decode_vfrd(&changed).unwrap();
                assert_eq!(parsed.accepts_after(0x0102_0303, Duration::ZERO), value == 64);
                assert_eq!(parsed.accepts_after(0x0102_0304, RADAR_MAX_AGE), value == 64);
            }
        }
        let before_expiry = RADAR_MAX_AGE - Duration::from_nanos(1);
        for previous in [0u32,1,u32::MAX,0x8000_0000] {
            for delta in [0u32,1,0x7fff_ffff,0x8000_0000,u32::MAX] {
                let mut changed = wire;
                changed[4..8].copy_from_slice(&previous.wrapping_add(delta).to_le_bytes());
                let parsed = decode_vfrd(&changed).unwrap();
                assert_eq!(parsed.accepts_after(previous, before_expiry), delta > 0 && delta < 0x8000_0000);
                assert!(parsed.accepts_after(previous, RADAR_MAX_AGE));
            }
        }
    }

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
    fn legacy_live_grid_is_current_packet_only_across_projection_changes() {
        let mut a = decode_vfrd(&sample_vfrd()).unwrap();
        a.seq = u32::MAX;
        a.grid = [0; 4096];
        a.grid[3] = 1;
        a.grid[4] = 200;
        let mut b = a;
        b.seq = 0;
        b.grid = [0; 4096];
        b.grid[4] = 1; // Same location, different current classification.
        b.grid[9] = 180; // Disjoint new location; no invalid transition.
        assert!(b.accepts_after(a.seq, Duration::ZERO));
        assert_eq!(current_frame_grid(&a, true)[3], 1);
        let grid = current_frame_grid(&b, true);
        assert_eq!(grid[3], 0);
        assert_eq!(grid[4], 1);
        assert_eq!(grid[9], 180);
        assert_eq!(current_frame_grid(&b, true), grid); // Cached render of same current packet.
        assert!(!a.accepts_after(b.seq, Duration::ZERO));
        assert!(!b.accepts_after(b.seq, Duration::ZERO));
        assert_eq!(current_frame_grid(&b, false), [0; 4096]); // expired/unmeasured
        assert!(a.accepts_after(b.seq, RADAR_MAX_AGE)); // restart accepted after expiry
        let returned = current_frame_grid(&a, true);
        assert_eq!(returned[9], 0);
        assert_eq!(returned[4], 200);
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
        assert_eq!(floor_ring(-2.01,0.0,0.8,0.85,256,256),None);
        assert_eq!(floor_ring(2.0,0.0,0.8,0.85,256,256),None);
        assert_eq!(map_grid_pixel(-2.0,192),Some(0));
        assert_eq!(map_grid_pixel(f32::from_bits(2.0f32.to_bits()-1),192),Some(191));
        assert_eq!(map_grid_pixel(0.0,0),None);
        assert_eq!(floor_ring(0.0,0.0,-0.01,0.85,256,256).unwrap().2,false);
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
