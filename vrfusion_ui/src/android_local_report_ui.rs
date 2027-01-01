//! One-shot explicit paste target. Raw paste never enters an edit buffer,
//! app state, logs, clipboard output, configuration, or network.
use crate::{android_local_report::{self,Report,Occupancy,Plug,Charge,Thermal},text::Text};
use eframe::egui;

#[derive(Default)]pub(super) struct Panel {armed:bool,report:Option<Report>,invalid:bool}
impl Panel {
    pub(super) fn clear(&mut self){*self=Self::default();}
    pub(super) fn reconcile(&mut self,allowed:bool){if !allowed{self.clear();}}
    fn arm(&mut self){self.clear();self.armed=true;}
    fn consume(&mut self,events:&mut Vec<egui::Event>){
        if !self.armed{return;}
        let mut count=0;let mut result=None;
        events.retain(|e|if let egui::Event::Paste(text)=e{count+=1;if count==1{result=android_local_report::parse(text);}false}else{true});
        if count>0{self.armed=false;self.report=if count==1{result}else{None};self.invalid=self.report.is_none();}
    }
}
pub(super) fn draw(ui:&mut egui::Ui,en:bool,p:&mut Panel,allowed:bool){
    let allowed=allowed&&ui.is_enabled();p.reconcile(allowed);
    ui.small(Text::AndroidReportHelp.get(en));
    let previously_armed=p.armed;
    let b=ui.add_enabled(allowed,egui::Button::new(if p.armed{Text::AndroidReportPasteNow.get(en)}else{Text::AndroidReportArm.get(en)}));
    if allowed&&previously_armed&&b.has_focus(){ui.input_mut(|i|p.consume(&mut i.events));}
    else if previously_armed&&!b.has_focus(){p.clear();}
    if b.clicked(){p.arm();b.request_focus();}
    if p.invalid{ui.weak(Text::AndroidReportInvalid.get(en));}
    if let Some(report)=p.report{
        ui.weak(Text::AndroidReportHistorical.get(en));
        match report{
            Report::Occupancy(state)=>{ui.label(match state{Occupancy::Inactive=>Text::AndroidReportInactive,Occupancy::Active=>Text::AndroidReportActive,Occupancy::Settling=>Text::AndroidReportSettling,Occupancy::Unknown=>Text::AndroidReportUnknown}.get(en));ui.small(Text::AndroidReportNoRetirement.get(en));},
            Report::Power{temp,voltage,plug,charge,thermal}=>{
                ui.label(Text::AndroidReportPower.get(en));
                let unknown=Text::AndroidReportUnknownValue.get(en);
                ui.label(format!("{}: {} | {}: {}",Text::AndroidReportTemperature.get(en),temp.map(|n|format!("{:.1} °C",n as f64/10.0)).unwrap_or_else(||unknown.into()),Text::AndroidReportVoltage.get(en),voltage.map(|n|format!("{n} mV")).unwrap_or_else(||unknown.into())));
                let plug=match plug{Plug::Unknown=>unknown,Plug::Unplugged=>if en{"Unplugged"}else{"Отключено"},Plug::Ac=>"AC",Plug::Usb=>"USB",Plug::Wireless=>if en{"Wireless"}else{"Беспроводная"},Plug::Dock=>if en{"Dock"}else{"Док-станция"}};
                let charge=match charge{Charge::Unknown=>unknown,Charge::Charging=>if en{"Charging"}else{"Заряжается"},Charge::Discharging=>if en{"Discharging"}else{"Разряжается"},Charge::Full=>if en{"Full"}else{"Полный заряд"},Charge::NotCharging=>if en{"Not charging"}else{"Не заряжается"}};
                let thermal=match thermal{Thermal::Unknown=>unknown,Thermal::None=>if en{"None"}else{"Нет"},Thermal::Light=>if en{"Light"}else{"Лёгкий"},Thermal::Moderate=>if en{"Moderate"}else{"Умеренный"},Thermal::Severe=>if en{"Severe"}else{"Сильный"},Thermal::Critical=>if en{"Critical"}else{"Критический"},Thermal::Emergency=>if en{"Emergency"}else{"Аварийный"},Thermal::Shutdown=>if en{"Shutdown"}else{"Отключение"}};
                ui.label(format!("{}: {plug} | {}: {charge}",Text::AndroidReportPlug.get(en),Text::AndroidReportCharge.get(en)));ui.label(format!("{}: {thermal}",Text::AndroidReportThermal.get(en)));ui.small(Text::AndroidReportNoWatts.get(en));
            },
            Report::Playback{offered,overflow,written,min,max}=>{
                ui.label(Text::AndroidReportPlayback.get(en));
                ui.label(format!("{}: {offered} / {overflow} / {written}",Text::AndroidReportFrameCounts.get(en)));
                ui.label(format!("{}: {min}–{max} ({:.1}–{:.1} ms)",Text::AndroidReportQueue.get(en),min as f64/48.0,max as f64/48.0));
            },
            Report::Timeline{min,median,gap,deadlines}=>{
                ui.label(Text::AndroidReportTimeline.get(en));
                ui.label(format!("{}: {:+.3} / {:+.3} ms",Text::AndroidReportSlack.get(en),min as f64/1000.0,median as f64/1000.0));
                ui.label(format!("{}: {:.3} ms | {deadlines}/60",Text::AndroidReportGapDeadline.get(en),gap as f64/1000.0));
            },
            Report::GyroRest{pairs,span_ms,mean_urad_s,rms_urad_s,accel_mm_s2}=>{
                ui.label(Text::AndroidReportGyroRest.get(en));
                ui.label(format!("{}: {pairs} | {:.3} s",Text::AndroidReportGyroPairs.get(en),span_ms as f64/1000.0));
                ui.label(format!("{}: {:.3} / {:.3} mrad/s",Text::AndroidReportGyroMeanRms.get(en),mean_urad_s as f64/1000.0,rms_urad_s as f64/1000.0));
                ui.label(format!("{}: {:.3} m/s²",Text::AndroidReportAccelRms.get(en),accel_mm_s2 as f64/1000.0));
                ui.small(Text::AndroidReportGyroLimit.get(en));
            },
            Report::Magnetic{samples,span_ms,mean_nt,spread_nt,accuracy}=>{
                ui.label(Text::AndroidReportMagnetic.get(en));
                ui.label(format!("{}: {samples} | {:.3} s",Text::AndroidReportMagneticSamples.get(en),span_ms as f64/1000.0));
                ui.label(format!("{}: {:.3} / {:.3} µT",Text::AndroidReportMagneticMagnitude.get(en),mean_nt as f64/1000.0,spread_nt as f64/1000.0));
                let quality=match accuracy{1=>if en{"Low"}else{"Низкая"},2=>if en{"Medium"}else{"Средняя"},_=>if en{"High"}else{"Высокая"}};
                ui.label(format!("{}: {quality}",Text::AndroidReportMagneticAccuracy.get(en)));ui.small(Text::AndroidReportMagneticLimit.get(en));
            },
            Report::Vsync{millihz,median_us,jitter_us}=>{
                ui.label(Text::AndroidReportVsync.get(en));
                ui.label(format!("{:.3} Hz | {:.3} ms | {:.3} ms",millihz as f64/1000.0,median_us as f64/1000.0,jitter_us as f64/1000.0));
                ui.small(Text::AndroidReportVsyncFields.get(en));
            }
        }
        ui.small(Text::AndroidReportNoLatency.get(en));
    }
    if (p.armed||p.invalid||p.report.is_some())&&ui.button(Text::AndroidReportClear.get(en)).clicked(){p.clear();}
}
#[cfg(test)]mod tests{
    use super::*;
    const GOOD:&str=r#"{"schema_version":1,"scope":"android_local","kind":"local_session_occupancy","state":"inactive","remote_retirement_proof":false}"#;
    #[test]fn explicit_single_paste_and_no_raw_retention(){let mut p=Panel::default();let mut es=vec![egui::Event::Paste(GOOD.into())];p.consume(&mut es);assert_eq!(es.len(),1);p.arm();p.consume(&mut es);assert!(es.is_empty());assert_eq!(p.report,Some(Report::Occupancy(Occupancy::Inactive)));assert!(!p.armed);p.arm();es.push(egui::Event::Paste(GOOD.into()));es.push(egui::Event::Paste("private unknown input".into()));p.consume(&mut es);assert!(es.is_empty()&&p.invalid&&p.report.is_none());p.reconcile(false);assert!(!p.armed&&!p.invalid&&p.report.is_none());}
    #[test]fn gyro_report_renders_aggregates_and_limit_without_raw_text(){
        let ctx=egui::Context::default();let mut p=Panel::default();
        let report=include_str!("../../tests/fixtures/android_local_report_v1.jsonl").lines().nth(6).unwrap();
        p.arm();let mut events=vec![egui::Event::Paste(report.into())];p.consume(&mut events);
        assert!(events.is_empty()&&!p.armed);assert!(matches!(p.report,Some(Report::GyroRest{pairs:76,..})));
        let out=ctx.run(egui::RawInput{focused:true,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(800.,500.))),..Default::default()},|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,true,&mut p,true));});
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==Text::AndroidReportGyroLimit.get(true))));
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text().contains("3.742 / 1.000 mrad/s"))));
        assert!(out.platform_output.copied_text.is_empty());p.reconcile(false);assert!(p.report.is_none());
    }
    #[test]fn magnetic_report_renders_only_aggregate_and_limit(){
        let ctx=egui::Context::default();let mut p=Panel::default();let record=include_str!("../../tests/fixtures/android_local_report_v1.jsonl").lines().nth(7).unwrap();
        p.arm();let mut events=vec![egui::Event::Paste(record.into())];p.consume(&mut events);assert!(events.is_empty()&&!p.armed);
        assert!(matches!(p.report,Some(Report::Magnetic{samples:16,..})));
        let out=ctx.run(egui::RawInput{focused:true,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(800.,500.))),..Default::default()},|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,true,&mut p,true));});
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==Text::AndroidReportMagneticLimit.get(true))));
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text().contains("40.000 / 20.000 µT"))));
        assert!(out.platform_output.copied_text.is_empty());p.reconcile(false);assert!(p.report.is_none());
    }
    #[test]fn real_egui_button_paste_and_focus_revocation(){
        let ctx=egui::Context::default();let mut p=Panel::default();
        let draw_frame=|p:&mut Panel,events:Vec<egui::Event>,allowed:bool|ctx.run(egui::RawInput{events,focused:true,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(800.,500.))),..Default::default()},|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,true,p,allowed));});
        let initial=draw_frame(&mut p,vec![egui::Event::Paste(GOOD.into())],true);assert!(p.report.is_none());
        let pos=initial.shapes.iter().find_map(|s|match &s.shape{egui::Shape::Text(t) if t.galley.text()==Text::AndroidReportArm.get(true)=>Some(t.visual_bounding_rect().center()),_=>None}).expect("real paste button");
        let click=|pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
        let _=draw_frame(&mut p,vec![egui::Event::PointerMoved(pos),click(true)],true);
        let _=draw_frame(&mut p,vec![click(false)],true);assert!(p.armed);
        let out=draw_frame(&mut p,vec![egui::Event::Paste(GOOD.into())],true);assert_eq!(p.report,Some(Report::Occupancy(Occupancy::Inactive)));assert!(!p.armed);assert!(out.platform_output.copied_text.is_empty());
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==Text::AndroidReportNoRetirement.get(true))));
        let _=draw_frame(&mut p,vec![],false);assert!(p.report.is_none());
        let _=draw_frame(&mut p,vec![egui::Event::Paste(GOOD.into())],true);assert!(p.report.is_none());
    }

}
