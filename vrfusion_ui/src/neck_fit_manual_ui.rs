use crate::{manual_measurements_ui,neck_fit_manual::{fit,Manual,Rejection},text::Text};
use eframe::egui;
pub(crate) fn id()->egui::Id{egui::Id::new("neck_manual_reference")}
pub(crate) fn draw(ui:&mut egui::Ui,en:bool,d:&mut Manual,allowed:bool){
    if !manual_measurements_ui::editor(ui,en,d,allowed,id(),Text::NeckManualHelp,Text::NeckManualFormat,Text::NeckManualConfirm,fit){return;}
    if let Some(result)=d.result{match result{
        Ok(f)=>{ui.label(Text::NeckManualAccepted.get(en));ui.monospace(format!("{}: {:.2} cm",Text::HeadNeckPivotOffsetCm.get(en),f.offset_m*100.));
            ui.label(format!("RMS {:.2} mm · {} {:.2} mm · {} {:.2} mm · {} {:.3}",f.rms_m*1000.,Text::FloorFitManualMax.get(en),f.max_m*1000.,Text::NeckManualTorso.get(en),f.torso_span_m*1000.,Text::NeckManualExcitationLabel.get(en),f.excitation));
            if f.offset_m>0.15{ui.colored_label(egui::Color32::YELLOW,Text::NeckManualSliderRange.get(en));}
        },
        Err(e)=>{ui.colored_label(egui::Color32::YELLOW,match e{Rejection::Invalid=>Text::NeckManualInvalid,Rejection::Excitation=>Text::NeckManualExcitation,Rejection::MovingTorso=>Text::NeckManualMotion,Rejection::Range=>Text::NeckManualRange,Rejection::Residual=>Text::NeckManualResidual,Rejection::Ambiguous=>Text::NeckManualAmbiguous}.get(en));}
    }}
}
