//! Strict decoder for the eight canonical Java LocalDiagnosticExport V1 report kinds.
//! No generic JSON, paths, arbitrary keys, strings, device identity or I/O.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Occupancy { Inactive, Active, Settling, Unknown }
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub(super) enum Plug{Unknown,Unplugged,Ac,Usb,Wireless,Dock}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub(super) enum Charge{Unknown,Charging,Discharging,Full,NotCharging}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub(super) enum Thermal{Unknown,None,Light,Moderate,Severe,Critical,Emergency,Shutdown}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum RouteCategory{Speaker,Earpiece,Wired,Bluetooth,Usb,Hdmi,Other}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Report {
    Occupancy(Occupancy),
    Power{temp:Option<i64>,voltage:Option<i64>,plug:Plug,charge:Charge,thermal:Thermal},
    Playback{offered:i64,overflow:i64,written:i64,min:i64,max:i64},
    PlaybackRoute(RouteCategory),
    Timeline{min:i64,median:i64,gap:i64,deadlines:i64},
    Vsync{millihz:i64,median_us:i64,jitter_us:i64},
    GyroRest{pairs:i64,span_ms:i64,mean_urad_s:i64,rms_urad_s:i64,accel_mm_s2:i64},
    Magnetic{samples:i64,span_ms:i64,mean_nt:i64,spread_nt:i64,accuracy:i64},
}
const MAX:usize=512;
const PREFIX:&str="{\"schema_version\":1,\"scope\":\"android_local\",\"kind\":";
fn number(s:&str,key:&str,lo:i64,hi:i64)->Option<i64>{
    let (k,v)=s.split_once(':')?;if k.len()!=key.len()+2||!k.starts_with('"')||!k.ends_with('"')||&k[1..k.len()-1]!=key{return None;}
    let n=v.parse::<i64>().ok()?;if n.to_string()!=v||!(lo..=hi).contains(&n){return None;}Some(n)
}
fn nullable(s:&str,key:&str,lo:i64,hi:i64)->Option<Option<i64>>{
    if s==format!("\"{key}\":null"){Some(None)}else{number(s,key,lo,hi).map(Some)}
}
fn enum_field<'a>(s:&'a str,key:&str)->Option<&'a str>{let(k,v)=s.split_once(':')?;if k!=format!("\"{key}\""){return None;}v.strip_prefix('"')?.strip_suffix('"')}
pub(super) fn parse(text:&str)->Option<Report>{
    if text.len()>MAX||!text.is_ascii(){return None;}
    let body=text.trim_matches(|c|matches!(c,' '| '\r'|'\n'|'\t')).strip_prefix(PREFIX)?.strip_suffix('}')?;
    let mut f=body.split(',');let kind=f.next()?;
    let report=match kind{
        "\"local_session_occupancy\""=>{
            let state=match f.next()?{"\"state\":\"inactive\""=>Occupancy::Inactive,"\"state\":\"active_or_requested\""=>Occupancy::Active,"\"state\":\"settling\""=>Occupancy::Settling,"\"state\":\"unknown\""=>Occupancy::Unknown,_=>return None};
            if f.next()? != "\"remote_retirement_proof\":false"{return None;}Report::Occupancy(state)
        },
        "\"power_snapshot\""=>{
            let temp=nullable(f.next()?,"temperature_tenths_c",-400,1000)?;if temp==Some(0){return None;}
            let voltage=nullable(f.next()?,"voltage_mv",2000,6000)?;
            let plug=match enum_field(f.next()?,"plug")?{"unknown"=>Plug::Unknown,"unplugged"=>Plug::Unplugged,"ac"=>Plug::Ac,"usb"=>Plug::Usb,"wireless"=>Plug::Wireless,"dock"=>Plug::Dock,_=>return None};
            let charge=match enum_field(f.next()?,"charge")?{"unknown"=>Charge::Unknown,"charging"=>Charge::Charging,"discharging"=>Charge::Discharging,"full"=>Charge::Full,"not_charging"=>Charge::NotCharging,_=>return None};
            let thermal=match enum_field(f.next()?,"thermal")?{"unknown"=>Thermal::Unknown,"none"=>Thermal::None,"light"=>Thermal::Light,"moderate"=>Thermal::Moderate,"severe"=>Thermal::Severe,"critical"=>Thermal::Critical,"emergency"=>Thermal::Emergency,"shutdown"=>Thermal::Shutdown,_=>return None};
            if temp.is_none()&&voltage.is_none()&&plug==Plug::Unknown&&charge==Charge::Unknown&&thermal==Thermal::Unknown{return None;}
            Report::Power{temp,voltage,plug,charge,thermal}
        },
        "\"gyro_rest_observation\""=>{
            let pairs=number(f.next()?,"pair_count",32,512)?;let span_ms=number(f.next()?,"span_ms",1500,3000)?;
            let mean_urad_s=number(f.next()?,"gyro_mean_norm_urad_s",0,15000)?;let rms_urad_s=number(f.next()?,"gyro_rms_urad_s",0,5000)?;
            let accel_mm_s2=number(f.next()?,"accel_rms_mm_s2",0,120)?;
            Report::GyroRest{pairs,span_ms,mean_urad_s,rms_urad_s,accel_mm_s2}
        },
        "\"magnetic_magnitude_observation\""=>{
            let samples=number(f.next()?,"sample_count",16,512)?;let span_ms=number(f.next()?,"span_ms",1500,3000)?;
            let mean_nt=number(f.next()?,"mean_nt",0,2000000)?;let spread_nt=number(f.next()?,"spread_nt",0,2000000)?;
            let accuracy=number(f.next()?,"lowest_accuracy",1,3)?;
            Report::Magnetic{samples,span_ms,mean_nt,spread_nt,accuracy}
        },
        "\"playback_route_observation\""=>{
            let category=match enum_field(f.next()?,"category")?{
                "speaker"=>RouteCategory::Speaker,"earpiece"=>RouteCategory::Earpiece,"wired"=>RouteCategory::Wired,"bluetooth"=>RouteCategory::Bluetooth,"usb"=>RouteCategory::Usb,"hdmi"=>RouteCategory::Hdmi,"other"=>RouteCategory::Other,_=>return None};
            if f.next()? != "\"audible_output_proof\":false"{return None;}
            Report::PlaybackRoute(category)
        },
        "\"playback_queue\""=>{
            number(f.next()?,"window_ms",2000,2000)?;number(f.next()?,"sample_rate_hz",48000,48000)?;
            let offered=number(f.next()?,"offered_frames",1,960000)?;let overflow=number(f.next()?,"overflow_frames",0,960000)?;let written=number(f.next()?,"written_frames",1,960000)?;
            let min=number(f.next()?,"min_queue_frames",0,1920)?;let max=number(f.next()?,"max_queue_frames",min,1920)?;
            Report::Playback{offered,overflow,written,min,max}
        },
        "\"software_frame_timeline\""=>{
            number(f.next()?,"callback_count",60,60)?;let min=number(f.next()?,"min_slack_us",-250000,250000)?;
            let median=number(f.next()?,"median_slack_us",min,250000)?;let gap=number(f.next()?,"median_expected_gap_us",0,250000)?;let deadlines=number(f.next()?,"deadline_reached",0,60)?;
            Report::Timeline{min,median,gap,deadlines}
        },
        "\"software_vsync_callbacks\""=>{
            number(f.next()?,"interval_count",60,60)?;let millihz=number(f.next()?,"callback_millihz",4000,1000000)?;
            let median_us=number(f.next()?,"median_interval_us",1000,250000)?;let jitter_us=number(f.next()?,"jitter_p95_us",0,249000)?;
            // Java independently rounds the median (us) and frequency (mHz).
            // A half-microsecond median interval uncertainty plus mHz rounding.
            let t=median_us as f64;let hz=millihz as f64;
            if hz<(1e9/(t+0.5)).floor()-1.0||hz>(1e9/(t-0.5)).ceil()+1.0{return None;}
            Report::Vsync{millihz,median_us,jitter_us}
        },_=>return None
    };if f.next().is_some(){None}else{Some(report)}
}
#[cfg(test)]mod tests{
    use super::*;
    const P:&str=r#"{"schema_version":1,"scope":"android_local","kind":"playback_queue","window_ms":2000,"sample_rate_hz":48000,"offered_frames":96000,"overflow_frames":480,"written_frames":95520,"min_queue_frames":0,"max_queue_frames":1920}"#;
    const T:&str=r#"{"schema_version":1,"scope":"android_local","kind":"software_frame_timeline","callback_count":60,"min_slack_us":-1250,"median_slack_us":2500,"median_expected_gap_us":4125,"deadline_reached":7}"#;
    const V:&str=r#"{"schema_version":1,"scope":"android_local","kind":"software_vsync_callbacks","interval_count":60,"callback_millihz":50000,"median_interval_us":20000,"jitter_p95_us":1250}"#;
    const O:&str=r#"{"schema_version":1,"scope":"android_local","kind":"local_session_occupancy","state":"inactive","remote_retirement_proof":false}"#;
    #[test]fn exact_android_golden_records(){assert_eq!(parse(P),Some(Report::Playback{offered:96000,overflow:480,written:95520,min:0,max:1920}));assert_eq!(parse(T),Some(Report::Timeline{min:-1250,median:2500,gap:4125,deadlines:7}));assert_eq!(parse(V),Some(Report::Vsync{millihz:50000,median_us:20000,jitter_us:1250}));assert_eq!(parse(O),Some(Report::Occupancy(Occupancy::Inactive)));for (key,val) in [("active_or_requested",Occupancy::Active),("settling",Occupancy::Settling),("unknown",Occupancy::Unknown)]{assert_eq!(parse(&O.replace("inactive",key)),Some(Report::Occupancy(val)));}}
    #[test]fn rejects_untrusted_fields_and_bad_values(){
        for s in [P.replace("96000","096000"),P.replace("96000","960001"),P.replace("1920","1921"),P.replace("48000","44100"),P.replace("\"min_queue_frames\":0","\"min_queue_frames\":1921"),P.replace("\"window_ms\":2000","\"token\":2000"),T.replace("-1250","2501"),T.replace("\"deadline_reached\":7","\"deadline_reached\":61"),V.replace("50000","4000"),O.replace("false","true"),O.replace("inactive","personal_identifier"),O.replace("schema_version\":1","schema_version\":2"),format!("{}{}",O,O),format!("{},\"nonce\":1}}",O.trim_end_matches('}')),format!("{}{}",O," ".repeat(512))]{assert!(parse(&s).is_none());}
        assert_eq!(parse(&format!(" \r\n{O}\r\n")),parse(O));assert!(parse("☃").is_none());
    }
    #[test]fn exact_route_category_historical_only(){
        let wire=include_str!("../../tests/fixtures/android_local_report_v1.jsonl").lines().nth(8).unwrap();
        for (name,category) in [("speaker",RouteCategory::Speaker),("earpiece",RouteCategory::Earpiece),("wired",RouteCategory::Wired),("bluetooth",RouteCategory::Bluetooth),("usb",RouteCategory::Usb),("hdmi",RouteCategory::Hdmi),("other",RouteCategory::Other)]{assert_eq!(parse(&wire.replace("bluetooth",name)),Some(Report::PlaybackRoute(category)));}
        for bad in [wire.replace("bluetooth","unknown"),wire.replace("bluetooth","private phone"),wire.replace("false","true"),wire.replace("category","address"),format!("{},\"name\":\"phone\"}}",wire.trim_end_matches('}')),format!("{wire}{wire}")]{assert!(parse(&bad).is_none());}
    }
    #[test]fn shared_java_fixture_and_power_bounds(){
        let values:Vec<_>=include_str!("../../tests/fixtures/android_local_report_v1.jsonl").lines().collect();assert_eq!(values.len(),9);
        assert_eq!(&values[..4],&[P,T,V,O]);for v in &values{assert!(parse(v).is_some());}
        assert_eq!(parse(values[4]),Some(Report::Power{temp:Some(420),voltage:Some(4120),plug:Plug::Usb,charge:Charge::Charging,thermal:Thermal::Moderate}));
        assert_eq!(parse(values[5]),Some(Report::Power{temp:None,voltage:None,plug:Plug::Unknown,charge:Charge::Unknown,thermal:Thermal::Light}));
        assert_eq!(parse(values[6]),Some(Report::GyroRest{pairs:76,span_ms:1500,mean_urad_s:3742,rms_urad_s:1000,accel_mm_s2:20}));
        for s in [values[6].replace("\"pair_count\":76","\"pair_count\":31"),values[6].replace("1500","1499"),values[6].replace("3742","15001"),values[6].replace("1000","5001"),values[6].replace("\"accel_rms_mm_s2\":20","\"accel_rms_mm_s2\":121"),format!("{},\"raw_axis\":1}}",values[6].trim_end_matches('}'))]{assert!(parse(&s).is_none());}
        assert_eq!(parse(values[8]),Some(Report::PlaybackRoute(RouteCategory::Bluetooth)));
        assert_eq!(parse(values[7]),Some(Report::Magnetic{samples:16,span_ms:1500,mean_nt:40000,spread_nt:20000,accuracy:1}));
        for s in [values[7].replace("\"sample_count\":16","\"sample_count\":15"),values[7].replace("1500","3001"),values[7].replace("40000","2000001"),values[7].replace("20000","-1"),values[7].replace("\"lowest_accuracy\":1","\"lowest_accuracy\":4"),format!("{},\"heading\":1}}",values[7].trim_end_matches('}'))]{assert!(parse(&s).is_none());}
        for s in [values[4].replace("420", "0"),values[4].replace("420", "1001"),values[4].replace("4120", "6001"),values[4].replace("usb", "private"),values[5].replace("light", "unknown"),format!("{},\"current_raw\":123}}",values[4].trim_end_matches('}'))]{assert!(parse(&s).is_none());}
    }

}
