//! Actual manual R7 calculator card; no runtime connection, sensor sampling,
//! file, clipboard, setting, or calibration write.
use crate::{floor_fit_manual::{Draft,Rejection,MAX_ROWS},text::Text};
use eframe::egui;

pub(crate) fn draw(ui:&mut egui::Ui,en:bool,d:&mut Draft,allowed:bool){
    let allowed=allowed&&ui.is_enabled();d.reconcile(allowed);
    ui.label(Text::FloorFitManualHelp.get(en));
    if !d.enabled(){
        if ui.add_enabled(allowed,egui::Button::new(Text::FloorFitManualOpen.get(en))).clicked(){d.open(allowed);}
        if !allowed{ui.weak(Text::FloorFitManualIdle.get(en));}return;
    }
    ui.weak(Text::FloorFitManualAxes.get(en));
    ui.horizontal_wrapped(|ui|{for (i,axis) in ["X","Y","Z"].iter().enumerate(){
        ui.label(*axis);if ui.add(egui::DragValue::new(&mut d.entry[i]).range(-10000..=10000).speed(1.).suffix(" mm")).changed(){d.confirmed=false;}
    }});
    ui.checkbox(&mut d.confirmed,Text::FloorFitManualConfirm.get(en));
    if let Some(i)=d.editing(){
        ui.weak(if en{format!("Correcting point {}. The original remains until you confirm.",i+1)}else{format!("Исправление точки {}. Исходная точка остаётся до подтверждения.",i+1)});
        if d.confirmed&&!d.can_replace(){ui.weak(Text::FloorFitManualInvalid.get(en));}
        ui.horizontal_wrapped(|ui|{
            if ui.add_enabled(d.can_replace(),egui::Button::new(if en{"Confirm correction"}else{"Подтвердить исправление"})).clicked(){d.replace(allowed);}
            if ui.button(if en{"Cancel correction"}else{"Отменить исправление"}).clicked(){d.cancel_edit(allowed);}
        });
    }else{
        if d.confirmed&&!d.can_add(){ui.weak(if d.points().len()>=MAX_ROWS{Text::FloorFitManualFull}else{Text::FloorFitManualInvalid}.get(en));}
        if ui.add_enabled(d.can_add(),egui::Button::new(Text::FloorFitManualAdd.get(en))).clicked(){d.add(allowed);}
    }
    ui.label(format!("{}: {} / {}",Text::FloorFitManualRows.get(en),d.points().len(),MAX_ROWS));
    let mut remove=None;let mut edit=None;let editing=d.editing();
    egui::ScrollArea::vertical().id_salt("floor_manual_points").max_height(172.).show(ui,|ui|{
        egui::Grid::new("floor_manual_grid").striped(true).show(ui,|ui|{
            for (i,p) in d.points().iter().enumerate(){let row=format!("{:2}.  X {:+}  Y {:+}  Z {:+}",i+1,p[0],p[1],p[2]);if editing==Some(i){ui.label(egui::RichText::new(row).strong());}else{ui.label(row);}
                if ui.add_enabled(editing.is_none(),egui::Button::new(if en{"Edit"}else{"Исправить"}).small()).clicked(){edit=Some(i);}
                if ui.add_enabled(editing.is_none(),egui::Button::new(Text::FloorFitManualRemove.get(en)).small()).clicked(){remove=Some(i);}ui.end_row();}
        });
    });
    if let Some(i)=edit{d.begin_edit(allowed,i);}else if let Some(i)=remove{d.remove(allowed,i);}
    if ui.add_enabled(d.editing().is_none()&&d.points().len()>=4,egui::Button::new(Text::FloorFitManualCalculate.get(en))).clicked(){d.calculate(allowed);}
    if let Some(r)=d.result().filter(|_|d.editing().is_none()){match r {
        Ok(f)=>{
            ui.label(Text::FloorFitManualAccepted.get(en));
            ui.monospace(format!("Y = {:+.5} X {:+.5} Z {:+.5} m",f.slope_x,f.slope_z,f.offset_m));
            ui.label(format!("{}: {:.2}° · RMS {:.1} mm · {} {:.1} mm",Text::FloorFitManualTilt.get(en),f.tilt_deg,f.rms_m*1000.,Text::FloorFitManualMax.get(en),f.max_m*1000.));
            ui.label(format!("{}: {:.1} mm",Text::FloorFitManualSpread.get(en),f.spread_m*1000.));
        },
        Err(e)=>{ui.colored_label(egui::Color32::YELLOW,match e{Rejection::TooFew=>Text::FloorFitManualTooFew,Rejection::Geometry=>Text::FloorFitManualGeometry,Rejection::Tilt=>Text::FloorFitManualTiltRejected,Rejection::Residual=>Text::FloorFitManualResidual,Rejection::Invalid=>Text::FloorFitManualInvalid}.get(en));}
    }}
    if ui.button(Text::FloorFitManualClose.get(en)).clicked(){d.clear();}
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn actual_card_retires_manual_points(){
        let ctx=egui::Context::default();let mut d=Draft::default();d.open(true);d.entry=[100,20,500];d.confirmed=true;assert!(d.add(true));
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,true,&mut d,true));});assert_eq!(d.points(),&[[100,20,500]]);
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,false,&mut d,false));});assert!(!d.enabled()&&d.points().is_empty());
    }
}
