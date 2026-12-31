use crate::{manual_measurements_ui,twist_fit_manual::{fit,Manual,Rejection},text::Text};
use eframe::egui;
pub(crate) fn id()->egui::Id{egui::Id::new("twist_manual_reference")}
pub(crate) fn draw(ui:&mut egui::Ui,en:bool,d:&mut Manual,allowed:bool){
    if !manual_measurements_ui::editor(ui,en,d,allowed,id(),Text::TwistManualHelp,Text::TwistManualFormat,Text::TwistManualConfirm,fit){return;}
    if let Some(result)=d.result{match result{
        Ok(f)=>{ui.label(Text::TwistManualAccepted.get(en));ui.monospace(format!("({:+.6}, {:+.6}, {:+.6})",f.axis[0],f.axis[1],f.axis[2]));ui.label(format!("{}: {:.2}° · RMS {:.2}° · {}: {}",Text::TwistManualSweepLabel.get(en),f.sweep_deg,f.rms_deg,Text::FloorFitManualRows.get(en),f.count));},
        Err(e)=>{ui.colored_label(egui::Color32::YELLOW,match e{Rejection::Invalid=>Text::TwistManualInvalid,Rejection::Ambiguous=>Text::TwistManualAmbiguous,Rejection::TooFew=>Text::TwistManualTooFew,Rejection::Sweep=>Text::TwistManualSweep,Rejection::Wobble=>Text::TwistManualWobble}.get(en));}
    }}
}
