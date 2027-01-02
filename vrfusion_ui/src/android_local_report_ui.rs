//! One-shot explicit paste target. Raw paste never enters an edit buffer,
//! app state, logs, clipboard output, configuration, or network.
use crate::{android_local_report::{self,Report,Occupancy,Plug,Charge,Thermal,RouteCategory},text::Text};
use eframe::egui;

const AUDIO_QUEUE_MAX_FRAMES:i64=1920;
const TIMELINE_CALLBACKS:i64=60;

fn queue_interval_fractions(min_frames:i64,max_frames:i64)->Option<(f32,f32)>{
    if min_frames<0 || min_frames>max_frames || max_frames>AUDIO_QUEUE_MAX_FRAMES{return None;}
    Some((min_frames as f32/AUDIO_QUEUE_MAX_FRAMES as f32,max_frames as f32/AUDIO_QUEUE_MAX_FRAMES as f32))
}
fn timeline_deadline_fraction(deadlines:i64)->Option<(i64,f32)>{
    if !(0..=TIMELINE_CALLBACKS).contains(&deadlines){return None;}
    Some((deadlines,deadlines as f32/TIMELINE_CALLBACKS as f32))
}
fn draw_audio_queue_scale(ui:&mut egui::Ui,en:bool,min_frames:i64,max_frames:i64){
    let Some((lo,hi))=queue_interval_fractions(min_frames,max_frames)else{return;};
    let w=ui.available_width().clamp(160.0,260.0);
    let (rect,_)=ui.allocate_exact_size(egui::vec2(w,28.0),egui::Sense::hover());
    let p=ui.painter_at(rect);
    let pad=2.0_f32;
    let track=egui::Rect::from_min_max(
        egui::pos2(rect.left()+pad,rect.top()+4.0),
        egui::pos2(rect.right()-pad,rect.top()+14.0),
    );
    p.rect_filled(track,2.0,egui::Color32::from_rgb(38,42,50));
    p.rect_stroke(track,2.0,egui::Stroke::new(1.0,egui::Color32::from_rgb(80,86,96)));
    let tw=track.width();
    for frac in [0.0_f32,0.5,1.0]{
        let x=track.left()+frac*tw;
        p.line_segment([egui::pos2(x,track.top()),egui::pos2(x,track.bottom()+2.0)],egui::Stroke::new(1.0,egui::Color32::from_rgb(120,128,140)));
    }
    let raw_x0=track.left()+lo*tw;
    let raw_x1=track.left()+hi*tw;
    let min_vis=2.0_f32.min(tw);
    let (x0,x1)=if raw_x1-raw_x0<min_vis{
        let center=((raw_x0+raw_x1)*0.5).clamp(track.left()+min_vis*0.5,track.right()-min_vis*0.5);
        (center-min_vis*0.5,center+min_vis*0.5)
    }else{
        (raw_x0,raw_x1)
    };
    let span=egui::Rect::from_min_max(egui::pos2(x0,track.top()+1.0),egui::pos2(x1,track.bottom()-1.0));
    p.rect_filled(span,1.0,egui::Color32::from_rgb(86,152,214));
    let label_color=egui::Color32::from_rgb(160,168,180);
    let font=egui::FontId::monospace(9.5);
    let ly=track.bottom()+3.0;
    p.text(egui::pos2(track.left(),ly),egui::Align2::LEFT_TOP,"0",font.clone(),label_color);
    p.text(egui::pos2(track.center().x,ly),egui::Align2::CENTER_TOP,if en{"20 ms"}else{"20 мс"},font.clone(),label_color);
    p.text(egui::pos2(track.right(),ly),egui::Align2::RIGHT_TOP,if en{"40 ms"}else{"40 мс"},font,label_color);
    ui.small(if en{"Historical queue range (0–1920 frames / 0–40 ms)"}else{"Архивный диапазон очереди (0–1920 кадров / 0–40 мс)"});
}
fn draw_timeline_deadlines_bar(ui:&mut egui::Ui,en:bool,deadlines:i64){
    let Some((count,frac))=timeline_deadline_fraction(deadlines)else{return;};
    let w=ui.available_width().clamp(160.0,260.0);
    let (rect,_)=ui.allocate_exact_size(egui::vec2(w,14.0),egui::Sense::hover());
    let p=ui.painter_at(rect);
    let pad=2.0_f32;
    let track=egui::Rect::from_min_max(
        egui::pos2(rect.left()+pad,rect.top()+2.0),
        egui::pos2(rect.right()-pad,rect.top()+12.0),
    );
    p.rect_filled(track,2.0,egui::Color32::from_rgb(38,42,50));
    if frac>0.0{
        let fill_right=(track.left()+frac*track.width()).clamp(track.left(),track.right());
        let fill=egui::Rect::from_min_max(track.min,egui::pos2(fill_right,track.bottom()));
        p.rect_filled(fill,2.0,egui::Color32::from_rgb(138,152,170));
    }
    for k in 1..6{
        let x=track.left()+(k as f32/6.0)*track.width();
        p.line_segment([egui::pos2(x,track.top()),egui::pos2(x,track.bottom())],egui::Stroke::new(1.0,egui::Color32::from_rgb(28,32,38)));
    }
    p.rect_stroke(track,2.0,egui::Stroke::new(1.0,egui::Color32::from_rgb(80,86,96)));
    ui.small(if en{format!("Software callbacks reaching deadline: {count}/60 (historical)")}else{format!("Программных коллбэков на дедлайне: {count}/60 (архив)")});
}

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
            Report::PlaybackRoute(category)=>{
                let label=match category{RouteCategory::Speaker=>Text::AndroidRouteSpeaker,RouteCategory::Earpiece=>Text::AndroidRouteEarpiece,
                    RouteCategory::Wired=>Text::AndroidRouteWired,RouteCategory::Bluetooth=>Text::AndroidRouteBluetooth,
                    RouteCategory::Usb=>Text::AndroidRouteUsb,RouteCategory::Hdmi=>Text::AndroidRouteHdmi,RouteCategory::Other=>Text::AndroidRouteOther};
                ui.label(format!("{}: {}",Text::AndroidReportRoute.get(en),label.get(en)));
                ui.small(Text::AndroidReportRouteLimit.get(en));
            },
            Report::Playback{offered,overflow,written,min,max}=>{
                ui.label(Text::AndroidReportPlayback.get(en));
                ui.label(format!("{}: {offered} / {overflow} / {written}",Text::AndroidReportFrameCounts.get(en)));
                ui.label(format!("{}: {min}–{max} ({:.1}–{:.1} ms)",Text::AndroidReportQueue.get(en),min as f64/48.0,max as f64/48.0));
                draw_audio_queue_scale(ui,en,min,max);
            },
            Report::Timeline{min,median,gap,deadlines}=>{
                ui.label(Text::AndroidReportTimeline.get(en));
                ui.label(format!("{}: {:+.3} / {:+.3} ms",Text::AndroidReportSlack.get(en),min as f64/1000.0,median as f64/1000.0));
                ui.label(format!("{}: {:.3} ms | {deadlines}/60",Text::AndroidReportGapDeadline.get(en),gap as f64/1000.0));
                draw_timeline_deadlines_bar(ui,en,deadlines);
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
    #[test]fn queue_and_timeline_math_handles_zero_equal_max_and_invalid_bounds(){
        assert_eq!(queue_interval_fractions(0,0),Some((0.0,0.0)));
        assert_eq!(queue_interval_fractions(960,960),Some((0.5,0.5)));
        assert_eq!(queue_interval_fractions(1920,1920),Some((1.0,1.0)));
        assert_eq!(queue_interval_fractions(0,1920),Some((0.0,1.0)));
        assert_eq!(queue_interval_fractions(480,1440),Some((0.25,0.75)));
        assert_eq!(queue_interval_fractions(100,99),None);
        assert_eq!(queue_interval_fractions(-1,10),None);
        assert_eq!(queue_interval_fractions(0,1921),None);
        assert_eq!(timeline_deadline_fraction(0),Some((0,0.0)));
        assert_eq!(timeline_deadline_fraction(30),Some((30,0.5)));
        assert_eq!(timeline_deadline_fraction(60),Some((60,1.0)));
        assert_eq!(timeline_deadline_fraction(-1),None);
        assert_eq!(timeline_deadline_fraction(61),None);
    }
    #[test]fn historical_route_category_renders_and_retires_without_copy(){
        let ctx=egui::Context::default();for en in [false,true]{
            let mut p=Panel{armed:false,report:Some(Report::PlaybackRoute(RouteCategory::Bluetooth)),invalid:false};
            for allowed in [true,false]{
                let out=ctx.run(egui::RawInput{focused:true,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(260.,320.))),..Default::default()},|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,en,&mut p,allowed));});
                let texts=out.shapes.iter().filter_map(|s|match &s.shape{egui::Shape::Text(t)=>Some(t.galley.text()),_=>None}).collect::<Vec<_>>().join("\n");
                assert_eq!(p.report.is_some(),allowed);assert_eq!(texts.contains(Text::AndroidReportRoute.get(en)),allowed);
                if allowed{assert!(texts.contains(Text::AndroidReportHistorical.get(en))&&texts.contains(Text::AndroidReportRouteLimit.get(en))&&texts.contains("Bluetooth"));}
                assert!(out.platform_output.copied_text.is_empty());
            }
        }
    }
    #[test]fn playback_and_timeline_reports_render_narrow_ru_en_zero_equal_max_and_revoke(){
        let ctx=egui::Context::default();
        let queue_fill=egui::Color32::from_rgb(86,152,214);
        let timeline_fill=egui::Color32::from_rgb(138,152,170);
        let render=|report:Report,en:bool,allowed:bool|{
            let mut p=Panel{armed:false,report:Some(report),invalid:false};
            let out=ctx.run(egui::RawInput{
                focused:true,
                screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(300.0,420.0))),
                ..Default::default()
            },|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|draw(ui,en,&mut p,allowed));
            });
            let mut texts=Vec::new();
            let mut q_rects=Vec::new();
            let mut t_rects=Vec::new();
            let mut tracks=Vec::new();
            for s in &out.shapes{
                match &s.shape{
                    egui::Shape::Text(t)=>texts.push(t.galley.text().to_owned()),
                    egui::Shape::Rect(r)=>{
                        if r.fill==queue_fill{q_rects.push(r.rect);}
                        else if r.fill==timeline_fill{t_rects.push(r.rect);}
                        else if r.fill==egui::Color32::from_rgb(38,42,50){tracks.push(r.rect);}
                    }
                    _=>{}
                }
            }
            assert!(out.platform_output.copied_text.is_empty());
            (texts.join("\n"),q_rects,t_rects,tracks,p.report.is_some())
        };

        // Playback full range (0..1920), equal boundaries (0, 960, 1920), RU and EN narrow layout.
        for en in [false,true]{
            let (txt,q,_,tracks,alive)=render(Report::Playback{offered:96000,overflow:480,written:95520,min:0,max:1920},en,true);
            assert!(alive && q.len()==1 && tracks.len()==1,"en={en}");
            assert!((q[0].width()-tracks[0].width()).abs()<0.5,"en={en} full range");
            assert!(txt.contains("0–1920 (0.0–40.0 ms)"),"en={en} txt={txt}");
            assert!(txt.contains(if en{"20 ms"}else{"20 мс"}) && txt.contains(if en{"40 ms"}else{"40 мс"}),"en={en} txt={txt}");
            assert!(txt.contains(Text::AndroidReportHistorical.get(en)),"en={en}");
            assert!(!txt.contains('%'),"en={en} no loss percentage txt={txt}");

            for eq in [0,960,1920]{
                let (_,q,_,tracks,_)=render(Report::Playback{offered:100,overflow:0,written:100,min:eq,max:eq},en,true);
                assert_eq!(q.len(),1);
                assert!(q[0].width()>=1.9,"eq={eq} marker must stay visible");
                assert!(q[0].left()>=tracks[0].left()-0.01 && q[0].right()<=tracks[0].right()+0.01,"eq={eq} clamped inside track");
            }

            // Timeline 0/60 (empty fill), 7/60 (partial), 60/60 (full fill), RU and EN.
            let (ztxt,_,tz,_,_)=render(Report::Timeline{min:0,median:100,gap:1000,deadlines:0},en,true);
            assert!(tz.is_empty() && ztxt.contains("0/60") && !ztxt.contains('%'));
            let (ptxt,_,tp,ttracks,_)=render(Report::Timeline{min:-1250,median:2500,gap:4125,deadlines:7},en,true);
            assert_eq!(tp.len(),1);
            let frac=tp[0].width()/ttracks[0].width();
            assert!((frac-(7.0/60.0)).abs()<0.01,"frac={frac}");
            assert!(ptxt.contains("7/60") && ptxt.contains(Text::AndroidReportHistorical.get(en)) && !ptxt.contains('%'));
            let (ftxt,_,tf,ftracks,_)=render(Report::Timeline{min:-100,median:100,gap:1000,deadlines:60},en,true);
            assert_eq!(tf.len(),1);
            assert!((tf[0].width()-ftracks[0].width()).abs()<0.5);
            assert!(ftxt.contains("60/60") && !ftxt.contains('%'));
        }

        // Out-of-bounds fixture never draws invalid bar; revoke clears report completely.
        let (bad_txt,bq,_,_,_)=render(Report::Playback{offered:10,overflow:0,written:10,min:0,max:1921},true,true);
        assert!(bq.is_empty() && bad_txt.contains("0–1921"));
        let (_,_,bt,_,_)=render(Report::Timeline{min:0,median:0,gap:0,deadlines:61},true,true);
        assert!(bt.is_empty());
        let (rev_txt,rq,_,rtracks,alive)=render(Report::Playback{offered:96000,overflow:0,written:96000,min:100,max:500},true,false);
        assert!(!alive && rq.is_empty() && rtracks.is_empty() && !rev_txt.contains("100–500"));
    }

}
