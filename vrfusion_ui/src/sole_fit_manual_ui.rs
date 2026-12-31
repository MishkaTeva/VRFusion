use crate::{sole_fit_manual::{counts,Draft,Rejection,MAX_ROWS},text::Text};
use eframe::egui;

pub(crate) fn draw(ui:&mut egui::Ui,en:bool,d:&mut Draft,allowed:bool){
    let allowed=allowed&&ui.is_enabled();d.reconcile(allowed);
    ui.label(Text::SoleFitManualHelp.get(en));
    if !d.enabled(){if ui.add_enabled(allowed,egui::Button::new(Text::SoleFitManualOpen.get(en))).clicked(){d.open(allowed);}
        if !allowed{ui.weak(Text::FloorFitManualIdle.get(en));}return;}
    ui.weak(Text::SoleFitManualBounds.get(en));
    ui.horizontal_wrapped(|ui|{
        for (label,v,lo,hi) in [(Text::SoleFitManualDepth,&mut d.entry.depth_mm,1500,3200),(Text::SoleFitManualFoot,&mut d.entry.foot_y_mm,-10000,10000),(Text::SoleFitManualFloor,&mut d.entry.floor_y_mm,-10000,10000)]{
            ui.label(label.get(en));if ui.add(egui::DragValue::new(v).range(lo..=hi).speed(1.).suffix(" mm")).changed(){d.confirmed=false;}
        }
    });
    ui.checkbox(&mut d.confirmed,Text::SoleFitManualConfirmed.get(en));
    if d.confirmed&&!d.can_add(){ui.weak(if d.rows().len()>=MAX_ROWS{Text::FloorFitManualFull}else{Text::SoleFitManualInvalid}.get(en));}
    if ui.add_enabled(d.can_add(),egui::Button::new(Text::FloorFitManualAdd.get(en))).clicked(){d.add(allowed);}
    let c=counts(d.rows());ui.label(format!("{}: {} / {} · {}: {} / {} / {} / {}",Text::FloorFitManualRows.get(en),d.rows().len(),MAX_ROWS,Text::SoleFitManualBins.get(en),c[0],c[1],c[2],c[3]));
    let mut remove=None;
    egui::ScrollArea::vertical().id_salt("sole_manual_points").max_height(172.).show(ui,|ui|{
        egui::Grid::new("sole_manual_grid").striped(true).show(ui,|ui|{for(i,r)in d.rows().iter().enumerate(){ui.label(format!("{:2}. {} mm · ΔY {:+} mm",i+1,r.depth_mm,r.foot_y_mm-r.floor_y_mm));if ui.small_button(Text::FloorFitManualRemove.get(en)).clicked(){remove=Some(i);}ui.end_row();}});
    });
    if let Some(i)=remove{d.remove(allowed,i);}
    if ui.add_enabled(counts(d.rows()).iter().all(|&n|n>=2),egui::Button::new(Text::SoleFitManualCalculate.get(en))).clicked(){d.calculate(allowed);}
    if let Some(r)=d.result(){match r {
        Ok(f)=>{ui.label(Text::SoleFitManualAccepted.get(en));for i in 0..4{ui.monospace(format!("{:.1} mm → {:+.1} mm",f.depth_mm[i],f.offset_mm[i]));}
            ui.label(format!("RMS {:.1} mm · {} {:.1} mm",f.rms_mm,Text::FloorFitManualMax.get(en),f.max_mm));},
        Err(e)=>{ui.colored_label(egui::Color32::YELLOW,match e{Rejection::Invalid=>Text::SoleFitManualInvalid,Rejection::Coverage=>Text::SoleFitManualCoverage,Rejection::Residual=>Text::SoleFitManualResidual}.get(en));}
    }}
    if ui.button(Text::FloorFitManualClose.get(en)).clicked(){d.clear();}
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn actual_card_clears_on_disable(){let ctx=egui::Context::default();let mut d=Draft::default();d.open(true);d.entry.foot_y_mm=10;d.confirmed=true;assert!(d.add(true));
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,true,&mut d,true));});assert_eq!(d.rows().len(),1);
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,false,&mut d,false));});assert!(!d.enabled()&&d.rows().is_empty());}
}
