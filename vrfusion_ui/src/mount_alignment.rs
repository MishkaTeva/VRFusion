//! P3 local synthetic schematic. No phone identity, sensor input, profile,
//! driver pose or world horizon. The two independent hypotheses use the
//! conventions in driver_vrfusion/src/phone_mount_alignment.h: Rx(+pitch)
//! maps phone-mount axes into head-local axes; eye deltas are -d/2 and +d/2.

#[derive(Default)]
pub(crate) struct Draft {
    enabled: bool,
    pitch_deg: f64,
    disparity_px: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Geometry {
    /// Head-local components of the synthetic mount forward vector (-Z, +Y).
    pub forward: f64,
    pub up: f64,
    /// Signed synthetic source-row offsets, from a zero base (not settings).
    pub left_px: f64,
    pub right_px: f64,
}

impl Draft {
    pub(crate) fn enabled(&self) -> bool { self.enabled }
    pub(crate) fn clear(&mut self) { *self = Self::default(); }
    pub(crate) fn reconcile(&mut self, allowed: bool) { if !allowed { self.clear(); } }
    pub(crate) fn open(&mut self, allowed: bool) -> bool {
        self.clear();
        self.enabled=allowed;
        allowed
    }
    pub(crate) fn values(&self) -> (f64,f64) { (self.pitch_deg,self.disparity_px) }
    pub(crate) fn edit(&mut self, allowed: bool, pitch_deg: f64, disparity_px: f64) -> bool {
        if !allowed || !self.enabled || !pitch_deg.is_finite() || !disparity_px.is_finite()
            || pitch_deg.abs()>10.0 || disparity_px.abs()>15.0 {
            self.clear();
            return false;
        }
        self.pitch_deg=if pitch_deg==0.0 {0.0} else {pitch_deg};
        self.disparity_px=if disparity_px==0.0 {0.0} else {disparity_px};
        true
    }
    pub(crate) fn geometry(&self) -> Option<Geometry> {
        if !self.enabled { return None; }
        let (up,forward)=self.pitch_deg.to_radians().sin_cos();
        let half=self.disparity_px*0.5;
        Some(Geometry{forward,up,left_px:if half==0.0 {0.0} else {-half},right_px:half})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_local_hypotheses_are_independent_bounded_and_symmetric() {
        let mut d=Draft::default();
        assert!(d.geometry().is_none());
        assert!(!d.open(false));assert!(!d.enabled());
        assert!(d.open(true));assert!(d.enabled());
        assert_eq!(d.geometry(),Some(Geometry{forward:1.0,up:0.0,left_px:0.0,right_px:0.0}));
        for pitch_half in -20..=20 { for px_half in -30..=30 {
            let p=f64::from(pitch_half)*0.5;
            let px=f64::from(px_half)*0.5;
            assert!(d.edit(true,p,px));
            assert_eq!(d.values(),(p,px));
            let g=d.geometry().unwrap();
            assert!((g.forward*g.forward+g.up*g.up-1.0).abs()<2e-15);
            assert!((g.up.atan2(g.forward).to_degrees()-p).abs()<2e-14);
            assert_eq!(g.left_px+g.right_px,0.0);assert_eq!(g.right_px-g.left_px,px);
            assert!(g.left_px.abs()<=7.5&&g.right_px.abs()<=7.5);
        }}
    }
    #[test]
    fn old_or_invalid_draft_cannot_be_reused() {
        let mut d=Draft::default();
        assert!(!d.edit(true,2.0,4.0));
        for (p,s) in [(10.01,0.0),(-10.01,0.0),(0.0,15.01),(0.0,-15.01),(f64::NAN,0.0),(0.0,f64::INFINITY)] {
            assert!(d.open(true));assert!(d.edit(true,1.0,2.0));
            assert!(!d.edit(true,p,s));assert!(d.geometry().is_none());assert_eq!(d.values(),(0.0,0.0));
        }
        assert!(d.open(true));assert!(d.edit(true,-1.0,-2.0));d.reconcile(false);
        d.reconcile(true);assert!(!d.enabled());assert_eq!(d.values(),(0.0,0.0));
        assert!(d.open(true));assert!(!d.edit(false,0.0,0.0));assert!(!d.enabled());
    }
}
