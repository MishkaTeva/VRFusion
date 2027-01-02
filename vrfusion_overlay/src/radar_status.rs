//! Typed local receipt diagnostics for the headset HUD. No protocol change,
//! physical-clearance inference, or extrapolation from stale data.
use super::hud_evidence::Content;
use super::radar::{tracked_radar_head,VFRadarPacket,RADAR_MAX_AGE};
use std::time::Duration;

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub(super) enum Availability {
    #[default]
    Waiting,
    Stale,
    HeadUnavailable,
    GridMissing,
    DistanceInvalid,
    Radar,
}
impl Availability {
    pub(super) fn observe(pkt:&VFRadarPacket,age:Duration,received:bool,has_grid:bool)->Self {
        if !received { Self::Waiting }
        else if age>=RADAR_MAX_AGE { Self::Stale }
        else if !tracked_radar_head(pkt) { Self::HeadUnavailable }
        else if !has_grid { Self::GridMissing }
        else if !(0.0..=99.0).contains(&{pkt.min_obs_dist}) { Self::DistanceInvalid }
        else { Self::Radar }
    }
    // These are claims about a current receipt, even when no map or hand is
    // drawn. They expire at the same boundary as the existing radar evidence.
    fn requires_receipt(self)->bool { !matches!(self,Self::Waiting|Self::Stale) }
}

/// Cache identity must include the reason, not just map/hand presence. A
/// reason-only canvas may be cached across fresh identical receipts; live map
/// or hand content still redraws for every accepted render tick as before.
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub(super) struct Presentation {
    pub(super) availability:Availability,
    pub(super) content:Content,
}
impl Presentation {
    pub(super) fn requires_receipt(self)->bool {
        self.availability.requires_receipt()||self.content.requires_receipt()
    }
    pub(super) fn changed_from(self,previous:Self,got_packet:bool)->bool {
        self!=previous||(got_packet&&self.content.requires_receipt())
    }
}

/// Used only after the existing grid classifier returns Unknown on a live
/// map. A sparse map can still report a real near obstacle; this helper does
/// not classify that case as unknown or change any alert thresholds.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum UnknownMap {Range, Sparse, Other}
pub(super) fn unknown_map(distance:f32,alert_dist:f32)->UnknownMap {
    if !(0.0..10.0).contains(&distance){UnknownMap::Range}
    else if !alert_dist.is_finite()||alert_dist<=0.0{UnknownMap::Other}
    else{UnknownMap::Sparse}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud_evidence::Evidence;
    fn packet()->VFRadarPacket {
        let mut p:VFRadarPacket=unsafe{std::mem::zeroed()};
        p.kinect_tracking=1;p.head_y=1.6;p.min_obs_dist=99.0;p.grid[0]=1;p
    }
    #[test]
    fn receipt_reason_priority_and_exact_expiry_match_existing_live_gate(){
        use Availability::*;
        let mut p=packet();let fresh=RADAR_MAX_AGE-Duration::from_nanos(1);
        assert_eq!(Availability::observe(&p,fresh,false,true),Waiting);
        assert_eq!(Availability::observe(&p,RADAR_MAX_AGE,true,true),Stale);
        assert_eq!(Availability::observe(&p,fresh,true,true),Radar);
        p.kinect_tracking=0;assert_eq!(Availability::observe(&p,fresh,true,false),HeadUnavailable);
        p.kinect_tracking=2;p.head_y=f32::NAN;assert_eq!(Availability::observe(&p,fresh,true,true),HeadUnavailable);
        p.kinect_tracking=1;p.head_y=1.6;p.min_obs_dist=f32::NAN;
        assert_eq!(Availability::observe(&p,fresh,true,false),GridMissing);
        assert_eq!(Availability::observe(&p,fresh,true,true),DistanceInvalid);
        for distance in [f32::NAN,f32::INFINITY,-0.01,100.0,0.0,0.5,9.99,10.0,99.0] {
            p.min_obs_dist=distance;
            for tracked in [0,1,2] {p.kinect_tracking=tracked;
                for grid in [false,true] {for age in [Duration::ZERO,fresh,RADAR_MAX_AGE] {
                    let status=Availability::observe(&p,age,true,grid);
                    assert_eq!(status==Radar,Evidence::observe(&p,age,grid).radar_live);
                }}
            }
        }
        assert_eq!(Availability::observe(&p,RADAR_MAX_AGE,true,false),Stale);
    }
    #[test]
    fn reason_only_transitions_redraw_without_renewing_static_uploads(){
        use Availability::*;
        let states=[Waiting,HeadUnavailable,GridMissing,DistanceInvalid,Stale];
        let mut previous=Presentation::default();
        for (i,availability) in states.into_iter().enumerate(){
            let current=Presentation{availability,content:Content::Unavailable};
            assert_eq!(current.changed_from(previous,false),i!=0);
            assert!(!current.changed_from(current,true));
            assert_eq!(current.requires_receipt(),!matches!(availability,Waiting|Stale));
            previous=current;
        }
        let hand=Presentation{availability:GridMissing,content:Content::HandOnly};
        let radar=Presentation{availability:Radar,content:Content::Radar};
        for p in [hand,radar]{assert!(p.changed_from(p,true));assert!(!p.changed_from(p,false));assert!(p.requires_receipt());}
        assert!(hand.changed_from(previous,false));assert!(radar.changed_from(hand,false));
    }
    #[test]
    fn unknown_live_map_explains_range_before_sparse_without_claiming_clearance(){
        for distance in [f32::NAN,f32::INFINITY,-0.1,10.0,99.0]{assert_eq!(unknown_map(distance,0.85),UnknownMap::Range);}
        assert_eq!(unknown_map(1.0,0.85),UnknownMap::Sparse);
        assert_eq!(unknown_map(1.0,f32::NAN),UnknownMap::Other);
        assert_eq!(unknown_map(1.0,0.0),UnknownMap::Other);
    }
}
