//! Independent current obstacle and hand-coordinate evidence for G4.
//! An empty grid must not erase a separately reported current hand coordinate,
//! nor may a hand measurement make an unknown room map safe/visible.
use super::radar::{has_current_radar,lowest_hand,measured_hands,tracked_radar_head,ProximityAlert,VFRadarPacket,RADAR_MAX_AGE};
use std::time::Duration;
const HAND_WARN_Y:f32=0.35;

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub(super) enum Content {
    #[default]
    Unavailable,
    HandOnly,
    Radar,
}
impl Content {
    pub(super) fn requires_receipt(self)->bool{self!=Self::Unavailable}
}

#[derive(Clone,Copy,Debug,Default,PartialEq)]
pub(super) struct Evidence {
    pub radar_live:bool,
    pub hand_y:Option<f32>,
}
impl Evidence {
    pub(super) fn observe(pkt:&VFRadarPacket,age:Duration,has_grid:bool)->Self {
        let tracked=tracked_radar_head(pkt);
        Self{radar_live:has_current_radar(age,tracked,has_grid,pkt.min_obs_dist),
            hand_y:if age<RADAR_MAX_AGE&&tracked {lowest_hand(measured_hands(pkt))}else{None}}
    }
    pub(super) fn content(self)->Content {
        if self.radar_live{Content::Radar}else if self.hand_y.is_some(){Content::HandOnly}else{Content::Unavailable}
    }
}

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub(super) struct Visibility {pub hud:bool,pub floor:bool}

#[derive(Default)]
pub(super) struct ProximityChannels {
    obstacle:ProximityAlert,hand:ProximityAlert,last_now:Option<Duration>,
}
impl ProximityChannels {
    pub(super) fn reset(&mut self){*self=Self::default();}
    pub(super) fn reset_obstacle(&mut self){self.obstacle=ProximityAlert::default();}
    // Called for each accepted datagram, even ones superseded in the same
    // drain. Missing evidence retires a channel; a contradictory measured
    // far/raised sample breaks its consecutive hits but preserves a prior
    // visibility hold. The latest packet still contributes at most one hit
    // per render update; a burst alone cannot auto-confirm a warning.
    pub(super) fn observe_drained_packet(&mut self,evidence:Evidence,near_obstacle:bool) {
        if !evidence.radar_live{self.reset_obstacle();}
        else if !near_obstacle{self.obstacle.break_confirmation();}
        match evidence.hand_y {
            None=>self.hand=ProximityAlert::default(),
            Some(y) if y>=HAND_WARN_Y=>self.hand.break_confirmation(),
            Some(_)=>{},
        }
    }
    pub(super) fn update(&mut self,now:Duration,evidence:Evidence,new_packet:bool,near_obstacle:bool)->Visibility {
        if self.last_now.is_some_and(|last|now<last){self.reset();return Visibility::default();}
        self.last_now=Some(now);
        let obstacle=self.obstacle.update(now,evidence.radar_live,new_packet,evidence.radar_live&&near_obstacle);
        let hand=self.hand.update(now,evidence.hand_y.is_some(),new_packet,evidence.hand_y.is_some_and(|y|y<HAND_WARN_Y));
        let hud=obstacle||hand;
        Visibility{hud,floor:hud&&evidence.radar_live}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn t(ms:u64)->Duration {Duration::from_millis(ms)}
    fn packet()->VFRadarPacket {
        VFRadarPacket{magic:*b"VFRD",seq:1,head_x:0.0,head_y:1.6,head_z:0.0,
            lhand_x:0.0,lhand_y:1.6,lhand_z:0.0,rhand_x:0.2,rhand_y:0.12,rhand_z:0.0,
            min_obs_dist:99.0,nearest_obs_x:0.0,nearest_obs_z:0.0,floor_y:1.6,tilt_deg:0.0,
            kinect_tracking:1,imu_alive:1,grid_w:64,grid_h:64,grid:[0;4096]}
    }
    #[test]
    fn fresh_hand_only_never_materializes_an_unknown_grid(){
        let mut p=packet();let hand=Evidence::observe(&p,t(0),false);
        assert_eq!(hand, Evidence{radar_live:false,hand_y:Some(0.12)});
        assert_eq!(hand.content(),Content::HandOnly);
        let mut channels=ProximityChannels::default();
        for ms in [0,40,80]{channels.observe_drained_packet(hand,false);assert_eq!(channels.update(t(ms),hand,true,false),Visibility::default());}
        channels.observe_drained_packet(hand,false);
        assert_eq!(channels.update(t(120),hand,true,false),Visibility{hud:true,floor:false});
        assert_eq!(channels.update(t(160),hand,false,false),Visibility{hud:true,floor:false});
        assert_eq!(Evidence::observe(&p,RADAR_MAX_AGE,false).content(),Content::Unavailable);
        assert_eq!(channels.update(t(1000),Evidence::default(),false,false),Visibility::default());
        p.grid[1]=1;p.min_obs_dist=0.2;let radar=Evidence::observe(&p,t(0),true);
        assert_eq!(radar.content(),Content::Radar);
        assert_eq!(channels.update(t(1040),radar,true,true),Visibility::default());
    }
    #[test]
    fn missing_hands_invalid_flags_and_out_of_bound_values_are_unknown(){
        let mut p=packet();p.rhand_x=p.head_x;p.rhand_y=p.head_y;p.rhand_z=p.head_z;
        assert_eq!(Evidence::observe(&p,t(0),false).content(),Content::Unavailable);
        p.rhand_y=f32::NAN;assert!(Evidence::observe(&p,t(0),false).hand_y.is_none());
        p.rhand_y=0.1;p.rhand_x=11.0;assert!(Evidence::observe(&p,t(0),false).hand_y.is_none());
        p.rhand_x=0.3;p.kinect_tracking=2;assert_eq!(Evidence::observe(&p,t(0),true),Evidence::default());
        p.kinect_tracking=1;p.head_y=f32::INFINITY;assert_eq!(Evidence::observe(&p,t(0),true),Evidence::default());
    }
    #[test]
    fn superseded_raised_hand_breaks_near_confirmation(){
        let mut channels=ProximityChannels::default();
        let near=Evidence{radar_live:false,hand_y:Some(0.1)};
        let raised=Evidence{radar_live:false,hand_y:Some(0.9)};
        for ms in [0,40,80] {
            channels.observe_drained_packet(near,false);
            assert_eq!(channels.update(t(ms),near,true,false),Visibility::default());
        }
        // Both valid packets are drained in one render tick, so only the
        // last (low hand) contributes a hit. The earlier raised hand must
        // still disprove the three preceding consecutive near hits.
        channels.observe_drained_packet(raised,false);channels.observe_drained_packet(near,false);
        assert_eq!(channels.update(t(120),near,true,false),Visibility::default());
    }
    #[test]
    fn contradictory_obstacle_or_hand_burst_keeps_channels_independent_and_hold_bounded(){
        for (near,contrary,obstacle) in [
            (Evidence{radar_live:true,hand_y:None},Evidence{radar_live:true,hand_y:None},true),
            (Evidence{radar_live:false,hand_y:Some(0.1)},Evidence{radar_live:false,hand_y:Some(HAND_WARN_Y)},false),
        ] {
            let mut channels=ProximityChannels::default();
            let visible=Visibility{hud:true,floor:obstacle};
            for ms in [0,40,80] {
                // A burst of near samples counts once at the render tick.
                for _ in 0..64{channels.observe_drained_packet(near,obstacle);}
                assert_eq!(channels.update(t(ms),near,true,obstacle),Visibility::default());
            }
            channels.observe_drained_packet(contrary,false);channels.observe_drained_packet(near,obstacle);
            assert_eq!(channels.update(t(120),near,true,obstacle),Visibility::default());
            for ms in [160,200] {
                channels.observe_drained_packet(near,obstacle);
                assert_eq!(channels.update(t(ms),near,true,obstacle),Visibility::default());
            }
            channels.observe_drained_packet(near,obstacle);
            assert_eq!(channels.update(t(240),near,true,obstacle),visible);
            // A measured contradiction doesn't erase an existing hold,
            // but prevents a single recovered tick from extending it.
            channels.observe_drained_packet(contrary,false);channels.observe_drained_packet(near,obstacle);
            assert_eq!(channels.update(t(280),near,true,obstacle),visible);
            assert_eq!(channels.update(t(1439),near,false,obstacle),visible);
            assert_eq!(channels.update(t(1440),near,false,obstacle),Visibility::default());
        }
        // Raised hand in a superseded packet must not reset the independent
        // obstacle channel when its distance is still current and near.
        let both=Evidence{radar_live:true,hand_y:Some(0.1)};
        let raised=Evidence{radar_live:true,hand_y:Some(0.5)};
        let mut channels=ProximityChannels::default();
        for ms in [0,40,80]{channels.observe_drained_packet(both,true);assert!(!channels.update(t(ms),both,true,true).hud);}
        channels.observe_drained_packet(raised,true);channels.observe_drained_packet(both,true);
        assert_eq!(channels.update(t(120),both,true,true),Visibility{hud:true,floor:true});
        // Drop radar evidence: hand cannot inherit the obstacle's hold.
        let only_hand=Evidence{radar_live:false,hand_y:Some(0.1)};
        channels.observe_drained_packet(only_hand,false);
        assert_eq!(channels.update(t(160),only_hand,true,false),Visibility::default());
    }
    #[test]
    fn channel_confirmation_cannot_combine_alternating_evidence_or_stale_hold(){
        let mut channels=ProximityChannels::default();
        let radar=Evidence{radar_live:true,hand_y:None};
        let hand=Evidence{radar_live:false,hand_y:Some(0.1)};
        for i in 0..8 {
            let e=if i%2==0{radar}else{hand};channels.observe_drained_packet(e,true);
            assert_eq!(channels.update(t(i*40),e,true,true),Visibility::default());
        }
        for i in 8..11 {channels.observe_drained_packet(radar,true);assert_eq!(channels.update(t(i*40),radar,true,true),Visibility::default());}
        assert_eq!(channels.update(t(440),radar,true,true),Visibility{hud:true,floor:true});
        channels.observe_drained_packet(hand,false);assert_eq!(channels.update(t(480),hand,true,true),Visibility::default());
        for ms in [520,560,600]{channels.update(t(ms),hand,true,false);}
        assert_eq!(channels.update(t(610),hand,false,false),Visibility{hud:true,floor:false});
        // Intermediate loss in a drained burst revokes the hold even if the latest packet recovers.
        channels.observe_drained_packet(Evidence::default(),false);
        assert_eq!(channels.update(t(640),hand,true,false),Visibility::default());
        assert_eq!(channels.update(t(100),hand,true,false),Visibility::default());
    }
}
