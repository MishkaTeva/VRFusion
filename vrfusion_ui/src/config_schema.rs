//! Strict flat config envelopes. Legacy unversioned objects are readable;
//! unsupported, duplicate, malformed or unfamiliar fields are never downgraded.
use crate::{config::ConfigKind, json_cursor::JsonCursor};
use std::collections::BTreeSet;

pub(crate) const MAX_BYTES: usize = 64 * 1024;
#[derive(Clone, Copy)]
enum Field { Version, Number, Bool, String, Codec, Array(usize) }
fn field(kind: ConfigKind,key:&str)->Option<Field> {
    use Field::*;
    if key=="schema_version" {return Some(Version);}
    Some(match kind {
        ConfigKind::Stream=>match key {
            "codec"=>Codec,"bitrate_mbps"|"fps"=>Number,_=>return None,
        },
        ConfigKind::Presets=>return None, // validated as a complete versioned envelope below
        ConfigKind::Window=>match key {
            "x"|"y"|"w"|"h"|"sidebar_width"=>Number,"max"=>Bool,_=>return None,
        },
        ConfigKind::Ui=>match key {
            "adb_target"|"audio_preferences_v1"=>String,
            "lan_selection"|"lang_en"|"auto_yaw_fix"|"kinect_seated"|"kinect_mirror"|
            "kinect_auto_tilt"|"kinect_motor_locked"|"flip_180"|"roll_inv"|"cam_vr"=>Bool,
            "ipd_mm"|"neck_offset_cm"|"ctrl_orient_mode"|"stick_deadzone"|"stick_sens"|
            "haptic_strength"|"kinect_smooth"|"kinect_center_z"|"kinect_height"|"cam_mode"|
            "ipd_shift"|"lens_scale"|"offset_y"|"divider_px"|"hud_scale"|"radar_mode"|
            "floor_mode"|"alert_dist"|"xinput_slot"|"left_stick_src"|"right_stick_src"=>Number,
            "stick_axis_map"|"stick_axis_inv"=>Array(4),"pad_map"=>Array(16),_=>return None,
        },
    })
}
pub(crate) fn canonical(kind:ConfigKind,text:&str,for_write:bool)->Option<String> {
    if kind==ConfigKind::Presets {return crate::stream_presets::Set::parse(text).map(|set|set.encode());}
    if text.len()>MAX_BYTES {return None;}
    let text=text.strip_prefix('﻿').unwrap_or(text);
    let mut cursor=JsonCursor::new(text);
    cursor.skip_ws();cursor.expect(b'{')?;cursor.skip_ws();
    let mut seen=BTreeSet::new();
    let mut entries=Vec::new();
    if cursor.peek()!=Some(b'}') {
        loop {
            cursor.skip_ws();
            let key_start=cursor.pos;
            let key=cursor.read_string(true)??;
            if text.get(key_start..cursor.pos)?!=format!("\"{key}\""){return None;}
            if !seen.insert(key.clone()) {return None;}
            let ty=field(kind,&key)?;
            cursor.skip_ws();cursor.expect(b':')?;cursor.skip_ws();
            let start=cursor.pos;
            match ty {
                Field::Version|Field::Number=>cursor.skip_number()?,
                Field::Bool=>{cursor.read_bool()?;},
                Field::String|Field::Codec=>{cursor.read_string(false)?;},
                Field::Array(_)=>{cursor.expect(b'[')?;cursor.pos-=1;cursor.skip_value(0)?;},
            }
            let raw=text.get(start..cursor.pos)?;
            match ty {
                Field::Version if raw!="1"=>return None,
                Field::Number if for_write && !raw.parse::<f64>().ok()?.is_finite()=>return None,
                Field::String|Field::Codec=>{
                    // Existing writers use plain, bounded ASCII strings; escaped
                    // or noncanonical strings require a future explicit migration.
                    let inner=raw.strip_prefix('"')?.strip_suffix('"')?;
                    if !inner.bytes().all(|b| (0x20..=0x7e).contains(&b)&&b!=b'\\'&&b!=b'"') {return None;}
                    if matches!(ty,Field::Codec)&&!matches!(inner,"h264"|"hevc"|"hevc10"|"hevc_hdr10"|"hevc_hlg"|"hevc_hdr10plus"|"hevc_dovi_p81"){return None;}
                },
                Field::Array(limit)=>{
                    let inner=raw.strip_prefix('[')?.strip_suffix(']')?.trim();
                    if !inner.is_empty()&&(inner.split(',').count()>limit||!inner.split(',').all(|n|n.trim().parse::<i32>().is_ok())) {return None;}
                },
                _=>{},
            }
            entries.push(format!("\"{key}\":{raw}"));
            cursor.skip_ws();
            if cursor.peek()==Some(b'}'){break;}
            cursor.expect(b',')?;
        }
    }
    cursor.expect(b'}')?;cursor.skip_ws();
    if cursor.peek().is_some(){return None;}
    Some(format!("{{{}}}",entries.join(",")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_flat_profiles_only() {
        use ConfigKind::*;
        assert_eq!(canonical(Stream,r#"{"fps" : 90,"codec":"hevc"}"#,false).unwrap(),r#"{"fps":90,"codec":"hevc"}"#);
        for bad in [r#"{"schema_version":2}"#,r#"{"schema_version":1.0}"#,r#"{"schema_version":"1"}"#,
                    r#"{"fps":90,"f\u0070s":60}"#,r#"{"f\u0070s":60}"#,r#"{"fps":60,"extra":1}"#,r#"{"fps":{"fps":60}}"#,
                    r#"{"fps":NaN}"#,r#"{"fps":01}"#,r#"{"fps":1,}"#,r#"{"fps":90}{}"#,
                    r#"{"codec":"hevc\u0031"}"#,r#"{"codec":"other"}"#] {
            assert!(canonical(Stream,bad,false).is_none(),"{bad}");
        }
        assert!(canonical(Stream,r#"{"fps":1e309}"#,false).is_some());
        assert!(canonical(Stream,r#"{"fps":1e309}"#,true).is_none());
        assert!(canonical(Ui,r#"{"schema_version":1,"pad_map":[0,1,-1],"ipd_mm":65.2}"#,true).is_some());
        assert!(canonical(Ui,r#"{"pad_map":[{}]}"#,false).is_none());
        assert!(canonical(Ui,r#"{"lang_en":truex}"#,false).is_none());
        assert!(canonical(Ui,r#"{"lang_en":"true"}"#,false).is_none());
        assert!(canonical(Window,r#"{"schema_version":1,"x":1,"y":0,"w":1024,"h":800,"max":false}"#,true).is_some());
        assert_eq!(canonical(Window,r#"{"schema_version":1,"sidebar_width":340.5}"#,true).as_deref(),Some(r#"{"schema_version":1,"sidebar_width":340.5}"#));
        for bad in [r#"{"sidebar_width":"340"}"#,r#"{"sidebar_width":200,"sidebar_width":340}"#,r#"{"sidebar_width":1e309}"#]{assert!(canonical(Window,bad,true).is_none());}
    }
}
