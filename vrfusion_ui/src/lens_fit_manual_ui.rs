use crate::{lens_fit_manual::{fit,Manual,Eye,Channel,Rejection,Fit},manual_measurements_ui,text::Text};
use eframe::egui;
pub(crate) fn id()->egui::Id{egui::Id::new("lens_manual_reference")}
pub(crate) fn draw(ui:&mut egui::Ui,en:bool,d:&mut Manual,allowed:bool){
    if !manual_measurements_ui::editor(ui,en,d,allowed,id(),Text::LensManualHelp,Text::LensManualFormat,Text::LensManualConfirm,fit){return;}
    if let Some(result)=d.result{match result{
        Ok(f)=>{ui.label(Text::LensManualAccepted.get(en));let eye=match f.eye{Eye::Left=>Text::MountLeftEye,Eye::Right=>Text::MountRightEye};let channel=match f.channel{Channel::Red=>"R",Channel::Green=>"G",Channel::Blue=>"B"};ui.label(format!("{} / {} · {}: {}",eye.get(en),channel,Text::FloorFitManualRows.get(en),f.count));ui.monospace(format!("k1={:+.6}  k2={:+.6}  r≤{:.3}",f.k1,f.k2,f.max_r));ui.label(format!("RMS {:.6} · {} {:.6} · min dr′/dr {:.5} · cond {:.2}",f.rms,Text::FloorFitManualMax.get(en),f.max_residual,f.derivative,f.condition));radial_preview(ui,en,&f);},
        Err(e)=>{ui.colored_label(egui::Color32::YELLOW,match e{Rejection::Invalid=>Text::LensManualInvalid,Rejection::TooFew=>Text::LensManualTooFew,Rejection::Domain=>Text::LensManualDomain,Rejection::Degenerate=>Text::LensManualDegenerate,Rejection::Condition=>Text::LensManualCondition,Rejection::Coeff=>Text::LensManualCoeff,Rejection::NonMonotonic=>Text::LensManualMonotonic,Rejection::Residual=>Text::LensManualResidual}.get(en));}
    }}
}

fn radial_preview(ui:&mut egui::Ui,en:bool,f:&Fit){
    let curve=f.radial_delta_curve();
    ui.weak(if en{format!("Measured radius span: {:.3}–{:.3}; declared range: 0–{:.3}.",f.measured_min_r,f.measured_max_r,f.max_r)}else{format!("Измеренный диапазон радиуса: {:.3}–{:.3}; заданный: 0–{:.3}.",f.measured_min_r,f.measured_max_r,f.max_r)});
    ui.weak(if en{"Model r′ − r (normalized radius), zero = identity. Shaded region shows measured span; outside is extrapolation. Not applied."}else{"Модель r′ − r (нормализованный радиус), ноль — без коррекции. Заливка — диапазон измерений; вне него экстраполяция. Не применяется."});
    let width=ui.available_width().min(360.);if !width.is_finite()||width<120.{return;}
    let peak=curve.iter().map(|(_,d)|d.abs()).fold(0.001_f64,f64::max); // avoid visually amplifying numerical zero
    if !peak.is_finite()||f.max_r<=0.{return;}
    let (outer,_)=ui.allocate_exact_size(egui::vec2(width,96.),egui::Sense::hover());let p=ui.painter_at(outer);let r=outer.shrink(8.);
    let x=|radius:f64|r.left()+r.width()*(radius/f.max_r).clamp(0.,1.) as f32;
    let y=|delta:f64|r.center().y-r.height()*0.5*(delta/peak).clamp(-1.,1.) as f32;
    let measured=egui::Rect::from_min_max(egui::pos2(x(f.measured_min_r),r.top()),egui::pos2(x(f.measured_max_r),r.bottom()));
    p.rect_filled(measured,0.,egui::Color32::from_rgba_unmultiplied(73,190,228,35));
    p.rect_stroke(r,0.,egui::Stroke::new(1.,egui::Color32::from_gray(110)));
    p.line_segment([egui::pos2(r.left(),y(0.)),egui::pos2(r.right(),y(0.))],egui::Stroke::new(1.,egui::Color32::from_gray(150)));
    for segment in curve.windows(2){p.line_segment([egui::pos2(x(segment[0].0),y(segment[0].1)),egui::pos2(x(segment[1].0),y(segment[1].1))],egui::Stroke::new(2.,egui::Color32::from_rgb(73,190,228)));}
    ui.monospace(if en{format!("Plot scale: −{peak:.4} … +{peak:.4}")}else{format!("Масштаб графика: −{peak:.4} … +{peak:.4}")}); // not a measured residual
}
