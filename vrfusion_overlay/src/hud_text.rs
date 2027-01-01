//! User-facing copy for the OpenVR overlay. Radar uses the built-in ASCII bitmap font.

pub(super) const FLOOR_OVERLAY_NAME: &str = "VRFusion Floor & Obstacles";
pub(super) const RADAR_OVERLAY_NAME: &str = "VRFusion Room Radar HUD";
pub(super) const CAMERA_OVERLAY_NAME: &str = "VRFusion Kinect Camera";
pub(super) const RADAR_TITLE: &str = "VRFUSION ROOM RADAR";
pub(super) const RADAR_NO_DATA: &str = "NO CURRENT RADAR DATA";
pub(super) const RADAR_UNKNOWN_NOT_SAFE: &str = "UNKNOWN IS NOT SAFE";
// The unknown classification covers sparse grid OR unavailable distance.
pub(super) const RADAR_LOW_GRID: &str = "RADAR UNKNOWN";
pub(super) const HAND_REPORTED: &str = "HAND Y REPORTED";
pub(super) const MAP_ONLY: &str = "MAP ONLY";
pub(super) fn target(located:bool)->&'static str {
    if located {"TARGET:ON"} else {"TARGET:--"}
}

pub(super) fn object_near(meters: f32) -> String {
    format!("OBJECT NEAR: {meters:.2}M")
}

pub(super) fn obstacle(meters: Option<f32>) -> String {
    match meters {
        Some(value) => format!("OBS:{value:.2}M"),
        None => "OBS:--".to_string(),
    }
}

pub(super) fn height(meters: Option<f32>) -> String {
    match meters{Some(v)=>format!("HGT:{v:.2}M"),None=>"HGT:--".into()}
}

pub(super) fn tilt(degrees: Option<f32>) -> String {
    match degrees{Some(v)=>format!("TLT:{v:+.0}"),None=>"TLT:--".into()}
}

pub(super) fn kinect(tracked: bool) -> &'static str {
    if tracked { "KIN:OK" } else { "KIN:--" }
}

pub(super) fn imu(alive: bool) -> &'static str {
    if alive { "IMU:OK" } else { "IMU:--" }
}

pub(super) fn hand(meters: Option<f32>, warning: bool) -> String {
    match meters {
        Some(value) if warning => format!("HAND LOW: {value:.2}M"),
        Some(value) => format!("HAND Y: {value:.2}M"),
        None => "HAND: --".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_copy_preserves_values_and_placeholders() {
        assert_eq!(RADAR_LOW_GRID, "RADAR UNKNOWN");
        assert_eq!(MAP_ONLY, "MAP ONLY");
        assert_eq!(target(true), "TARGET:ON");
        assert_eq!(target(false), "TARGET:--");
        assert_eq!(object_near(0.55), "OBJECT NEAR: 0.55M");
        assert_eq!(obstacle(Some(1.0)), "OBS:1.00M");
        assert_eq!(obstacle(None), "OBS:--");
        assert_eq!(height(Some(-0.5)), "HGT:-0.50M");
        assert_eq!(height(None), "HGT:--");
        assert_eq!(tilt(Some(5.2)), "TLT:+5");
        assert_eq!(tilt(None), "TLT:--");
        assert_eq!(kinect(true), "KIN:OK");
        assert_eq!(kinect(false), "KIN:--");
        assert_eq!(imu(true), "IMU:OK");
        assert_eq!(imu(false), "IMU:--");
        assert_eq!(hand(Some(0.25), true), "HAND LOW: 0.25M");
        assert_eq!(hand(Some(1.25), false), "HAND Y: 1.25M");
        assert_eq!(hand(None, false), "HAND: --");
    }
}
