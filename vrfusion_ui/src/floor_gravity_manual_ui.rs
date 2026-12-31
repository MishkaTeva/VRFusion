use crate::{floor_fit_manual::Fit,floor_gravity_manual::{Draft,Status,Rejection,fit},manual_measurements_ui,text::Text};
use eframe::egui;
pub(crate) fn id()->egui::Id{egui::Id::new("floor_gravity_independent")}
pub(crate) fn purge(d:&mut Draft,ctx:&egui::Context){manual_measurements_ui::purge(&mut d.editor,ctx,id());}
pub(crate) fn draw(ui:&mut egui::Ui,en:bool,d:&mut Draft,allowed:bool,floor:Option<Fit>){
    let allowed=allowed&&ui.is_enabled();d.reconcile(allowed,floor);purge(d,ui.ctx());
    if ui.add_enabled(allowed&&floor.is_some(),egui::Button::new(Text::FloorGravityUseFit.get(en))).clicked(){d.use_floor(allowed,floor);}
    let linked=d.linked();if linked.is_some(){ui.weak(Text::FloorGravityLinkedHelp.get(en));}
    if !manual_measurements_ui::editor(ui,en,&mut d.editor,allowed,id(),Text::FloorGravityHelp,Text::FloorGravityFormat,Text::FloorGravityConfirm,|raw|fit(raw,linked)){return;}
    if let Some(result)=d.editor.result{match result{
        Ok(r)=>{let color=match r.status{Status::Consistent=>egui::Color32::LIGHT_GREEN,Status::Warning=>egui::Color32::YELLOW,Status::Critical=>egui::Color32::LIGHT_RED};
            ui.colored_label(color,format!("{}: {:.3}°",match r.status{Status::Consistent=>Text::FloorGravityConsistent,Status::Warning=>Text::FloorGravityWarning,Status::Critical=>Text::FloorGravityCritical}.get(en),r.angle_deg));ui.weak(Text::FloorGravityAdvisory.get(en));},
        Err(e)=>{ui.colored_label(egui::Color32::YELLOW,match e{Rejection::Invalid=>Text::FloorGravityInvalid,Rejection::LinkedFloorChanged=>Text::FloorGravityLinkedChanged}.get(en));}
    }}
}
