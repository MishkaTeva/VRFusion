use crate::{lens_fit_manual::{fit,Manual,Eye,Channel,Rejection},manual_measurements_ui,text::Text};
use eframe::egui;
pub(crate) fn id()->egui::Id{egui::Id::new("lens_manual_reference")}
pub(crate) fn draw(ui:&mut egui::Ui,en:bool,d:&mut Manual,allowed:bool){
    if !manual_measurements_ui::editor(ui,en,d,allowed,id(),Text::LensManualHelp,Text::LensManualFormat,Text::LensManualConfirm,fit){return;}
    if let Some(result)=d.result{match result{
        Ok(f)=>{ui.label(Text::LensManualAccepted.get(en));let eye=match f.eye{Eye::Left=>Text::MountLeftEye,Eye::Right=>Text::MountRightEye};let channel=match f.channel{Channel::Red=>"R",Channel::Green=>"G",Channel::Blue=>"B"};ui.label(format!("{} / {} · {}: {}",eye.get(en),channel,Text::FloorFitManualRows.get(en),f.count));ui.monospace(format!("k1={:+.6}  k2={:+.6}  r≤{:.3}",f.k1,f.k2,f.max_r));ui.label(format!("RMS {:.6} · {} {:.6} · min dr′/dr {:.5} · cond {:.2}",f.rms,Text::FloorFitManualMax.get(en),f.max_residual,f.derivative,f.condition));},
        Err(e)=>{ui.colored_label(egui::Color32::YELLOW,match e{Rejection::Invalid=>Text::LensManualInvalid,Rejection::TooFew=>Text::LensManualTooFew,Rejection::Domain=>Text::LensManualDomain,Rejection::Degenerate=>Text::LensManualDegenerate,Rejection::Condition=>Text::LensManualCondition,Rejection::Coeff=>Text::LensManualCoeff,Rejection::NonMonotonic=>Text::LensManualMonotonic,Rejection::Residual=>Text::LensManualResidual}.get(en));}
    }}
}
