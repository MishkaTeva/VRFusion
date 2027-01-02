//! G4 first bounded P0 notice for the existing Auto radar HUD.
//! This indicates missing current radar data, not a physical safety boundary.
use std::time::Duration;

// UX candidates pending headset evaluation, not safety guarantees.
const NOTICE_TTL: Duration = Duration::from_secs(3);
const REARM_GAP: Duration = Duration::from_millis(250);
const REARM_TICKS: u8 = 4;
// Minimum nonzero cells in the 64x64 projected occupancy grid before
// drawing a clear/green ring. Prototype threshold, NOT physical depth %.
pub(super) const MIN_GRID_CELLS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GridSafety {
    Unknown,
    NearObstacle,
    MeasuredClear,
}

/// C2/F5 overlay-only classifier: never report MeasuredClear when distance
/// is invalid or the projected grid is sparse/empty. Real near-obstacle
/// measurements still raise NearObstacle even on sparse grids.
pub(super) fn grid_safety(grid: &[u8; 64 * 64], min_obs_dist: f32, alert_dist: f32) -> GridSafety {
    if !min_obs_dist.is_finite() || !alert_dist.is_finite() || alert_dist <= 0.0 || min_obs_dist < 0.0 || min_obs_dist >= 10.0 {
        return GridSafety::Unknown;
    }
    if min_obs_dist < alert_dist {
        return GridSafety::NearObstacle;
    }
    if grid.iter().filter(|&&v| v != 0).count() < MIN_GRID_CELLS {
        return GridSafety::Unknown;
    }
    GridSafety::MeasuredClear
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum HudNotice {
    #[default]
    None,
    P0RadarUnavailable,
}

/// One overlay-instance loss episode. No notice before a measured radar has
/// established its presence, no renewal from repeated missing samples, and no
/// rearm from cached/same render ticks. Recovery cancels the notice immediately.
#[derive(Default)]
pub(super) struct RadarLossNotice {
    last_now: Option<Duration>,
    last_measured_tick: Option<Duration>,
    measured_ticks: u8,
    armed: bool,
    expires: Option<Duration>,
    drained_interruption: bool,
}

impl RadarLossNotice {
    pub(super) fn reset(&mut self) { *self = Self::default(); }
    /// A loss or expired predecessor may be superseded by a recovered packet
    /// in this same drain. Do not count the burst as several render ticks or
    /// bridge a pre-loss confirmation across that hidden interruption.
    pub(super) fn observe_drained_packet(&mut self, radar_live:bool, predecessor_expired:bool) {
        self.drained_interruption |= !radar_live||predecessor_expired;
    }

    pub(super) fn update(&mut self, now: Duration, auto: bool, radar_live: bool,
        accepted_measured_tick: bool) -> HudNotice {
        if !auto || self.last_now.is_some_and(|last| now < last) {
            self.reset();
            return HudNotice::None;
        }
        self.last_now = Some(now);
        if std::mem::take(&mut self.drained_interruption) {
            self.measured_ticks=0;
            self.last_measured_tick=None;
            // A recovered final packet should not show a stale loss notice;
            // it must establish four new measured ticks to arm another one.
            // If the final packet is still missing, consume a prior arm below
            // so a real visible loss keeps its original bounded notice.
            if radar_live { self.armed=false; }
        }
        if radar_live {
            self.expires = None;
            if accepted_measured_tick && self.last_measured_tick != Some(now) {
                if self.last_measured_tick.is_none_or(|last| now.saturating_sub(last) >= REARM_GAP) {
                    self.measured_ticks = 0;
                }
                self.measured_ticks = self.measured_ticks.saturating_add(1).min(REARM_TICKS);
                self.last_measured_tick = Some(now);
                if self.measured_ticks == REARM_TICKS { self.armed = true; }
            }
            return HudNotice::None;
        }
        if self.armed {
            self.expires = now.checked_add(NOTICE_TTL);
            self.armed = false;
        }
        self.measured_ticks = 0;
        self.last_measured_tick = None;
        if self.expires.is_some_and(|until| now < until) {
            HudNotice::P0RadarUnavailable
        } else {
            self.expires = None;
            HudNotice::None
        }
    }
}

/// Preserve the existing Off/Always/proximity visibility rules. Only Auto can
/// opt into this local missing-radar notice, on the ordinary no-data canvas.
pub(super) fn radar_hud_target(mode: u8, show_auto: bool, notice: HudNotice) -> f32 {
    match mode {
        2 => 0.90,
        1 if show_auto || notice == HudNotice::P0RadarUnavailable => 0.92,
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn t(ms:u64)->Duration { Duration::from_millis(ms) }
    fn arm(n:&mut RadarLossNotice, at:u64) {
        for offset in [0,40,80,120] {
            assert_eq!(n.update(t(at+offset),true,true,true),HudNotice::None);
        }
    }
    #[test]
    fn initial_unknown_and_cached_or_duplicate_ticks_do_not_arm() {
        let mut n=RadarLossNotice::default();
        assert_eq!(n.update(t(0),true,false,false),HudNotice::None);
        for ms in 1..10 { assert_eq!(n.update(t(ms),true,true,false),HudNotice::None); }
        for _ in 0..10 { assert_eq!(n.update(t(10),true,true,true),HudNotice::None); }
        assert_eq!(n.update(t(20),true,false,true),HudNotice::None);
    }
    #[test]
    fn measured_loss_notifies_once_and_exact_ttl_expires() {
        let mut n=RadarLossNotice::default();arm(&mut n,0);
        assert_eq!(n.update(t(150),true,false,true),HudNotice::P0RadarUnavailable);
        for ms in [151,200,500,3149] {
            assert_eq!(n.update(t(ms),true,false,true),HudNotice::P0RadarUnavailable);
        }
        assert_eq!(n.update(t(3150),true,false,true),HudNotice::None);
        assert_eq!(n.update(t(6000),true,false,false),HudNotice::None);
    }
    #[test]
    fn real_recovery_cancels_then_stable_distinct_ticks_rearm() {
        let mut n=RadarLossNotice::default();arm(&mut n,0);
        assert_eq!(n.update(t(150),true,false,false),HudNotice::P0RadarUnavailable);
        assert_eq!(n.update(t(160),true,true,true),HudNotice::None);
        // One transient measured frame does not rearm another loss.
        assert_eq!(n.update(t(170),true,false,false),HudNotice::None);
        for ms in [200,240,490,530] {
            assert_eq!(n.update(t(ms),true,true,true),HudNotice::None);
        }
        assert_eq!(n.update(t(550),true,false,false),HudNotice::None); // exact 250 ms gap reset
        arm(&mut n,600);
        assert_eq!(n.update(t(730),true,false,false),HudNotice::P0RadarUnavailable);
    }
    #[test]
    fn off_clock_reset_or_new_stream_never_carries_loss_or_arm() {
        let mut n=RadarLossNotice::default();arm(&mut n,0);
        assert_eq!(n.update(t(150),true,false,false),HudNotice::P0RadarUnavailable);
        assert_eq!(n.update(t(151),false,false,false),HudNotice::None);
        assert_eq!(n.update(t(152),true,false,false),HudNotice::None);
        arm(&mut n,200);
        assert_eq!(n.update(t(100),true,false,false),HudNotice::None);
        arm(&mut n,400);n.reset();
        assert_eq!(n.update(t(530),true,false,false),HudNotice::None);
    }
    #[test]
    fn superseded_loss_or_expired_predecessor_cannot_bridge_notice_confirmation(){
        for expired in [false,true] {
            let mut n=RadarLossNotice::default();
            for ms in [0,40,80] { assert_eq!(n.update(t(ms),true,true,true),HudNotice::None); }
            // All accepted datagrams are observed, but only the latest can
            // contribute one measured tick. No display of superseded loss.
            n.observe_drained_packet(expired,expired);
            for _ in 0..64 {n.observe_drained_packet(true,false);}
            assert_eq!(n.update(t(120),true,true,true),HudNotice::None);
            assert_eq!(n.update(t(130),true,false,false),HudNotice::None);
            arm(&mut n,200);
            n.observe_drained_packet(false,false);n.observe_drained_packet(true,false);
            assert_eq!(n.update(t(330),true,true,true),HudNotice::None);
            assert_eq!(n.update(t(340),true,false,false),HudNotice::None);
            arm(&mut n,400);
            n.observe_drained_packet(false,true);
            assert_eq!(n.update(t(530),true,false,false),HudNotice::P0RadarUnavailable);
            // More missing packets cannot extend that original deadline.
            n.observe_drained_packet(false,true);
            assert_eq!(n.update(t(3529),true,false,false),HudNotice::P0RadarUnavailable);
            assert_eq!(n.update(t(3530),true,false,false),HudNotice::None);
        }
    }
    #[test]
    fn hud_target_preserves_off_always_and_proximity() {
        for notice in [HudNotice::None,HudNotice::P0RadarUnavailable] {
            for show in [false,true] {
                assert_eq!(radar_hud_target(0,show,notice),0.0);
                assert_eq!(radar_hud_target(2,show,notice),0.90);
            }
        }
        assert_eq!(radar_hud_target(1,false,HudNotice::None),0.0);
        assert_eq!(radar_hud_target(1,true,HudNotice::None),0.92);
        assert_eq!(radar_hud_target(1,false,HudNotice::P0RadarUnavailable),0.92);
    }
    #[test]
    fn grid_safety_never_reports_clear_from_sparse_or_invalid_data() {
        let mut grid = [0u8; 64 * 64];
        assert_eq!(grid_safety(&grid, 99.0, 0.85), GridSafety::Unknown);
        assert_eq!(grid_safety(&grid, 0.45, 0.85), GridSafety::NearObstacle);
        assert_eq!(grid_safety(&grid, f32::NAN, 0.85), GridSafety::Unknown);
        assert_eq!(grid_safety(&grid, -0.1, 0.85), GridSafety::Unknown);
        assert_eq!(grid_safety(&grid, 1.5, 0.0), GridSafety::Unknown);
        for i in 0..(MIN_GRID_CELLS - 1) { grid[i] = 1; }
        assert_eq!(grid_safety(&grid, 1.5, 0.85), GridSafety::Unknown);
        grid[MIN_GRID_CELLS - 1] = 1;
        assert_eq!(grid_safety(&grid, 1.5, 0.85), GridSafety::MeasuredClear);
        assert_eq!(grid_safety(&grid, 0.5, 0.85), GridSafety::NearObstacle);
        // Codex 401: >= 32 cells with sentinel 99.0 / >= 10.0 must stay Unknown.
        assert_eq!(grid_safety(&grid, 99.0, 0.85), GridSafety::Unknown);
        assert_eq!(grid_safety(&grid, 10.0, 0.85), GridSafety::Unknown);
        assert_eq!(grid_safety(&grid, 9.99, 0.85), GridSafety::MeasuredClear);
    }
}
