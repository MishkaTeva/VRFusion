//! Shared bounded transient measurement editor. The only input path is a
//! user edit or paste; the only output is a local calculation result.
use crate::{manual_measurements::{Draft,MAX_BYTES},text::Text};
use eframe::egui;

pub(crate) fn purge<T,E>(d:&mut Draft<T,E>,ctx:&egui::Context,id:egui::Id){
    if std::mem::take(&mut d.purge_editor){ctx.memory_mut(|m|{m.data.remove::<egui::text_edit::TextEditState>(id);m.surrender_focus(id);});}
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn editor<T,E>(ui:&mut egui::Ui,en:bool,d:&mut Draft<T,E>,allowed:bool,id:egui::Id,
    help:Text,format:Text,confirm:Text,calculate:impl FnOnce(&str)->Result<T,E>)->bool{
    let allowed=allowed&&ui.is_enabled();d.reconcile(allowed);purge(d,ui.ctx(),id);
    ui.label(help.get(en));
    if !d.enabled{
        if ui.add_enabled(allowed,egui::Button::new(Text::ManualMeasureOpen.get(en))).clicked(){d.open(allowed);}
        if !allowed{ui.weak(Text::FloorFitManualIdle.get(en));}return false;
    }
    ui.monospace(format.get(en));
    ui.weak(Text::ManualMeasurePrivacy.get(en));
    if ui.add(egui::TextEdit::multiline(&mut d.text).id(id).font(egui::TextStyle::Monospace).char_limit(MAX_BYTES).desired_width(f32::INFINITY).desired_rows(6)).changed(){d.edited();purge(d,ui.ctx(),id);}
    ui.checkbox(&mut d.confirmed,confirm.get(en));
    ui.horizontal_wrapped(|ui|{
        if ui.add_enabled(d.can_calculate(),egui::Button::new(Text::ManualMeasureCalculate.get(en))).clicked(){d.calculate(allowed,calculate);purge(d,ui.ctx(),id);}
        if ui.button(Text::ManualMeasureClose.get(en)).clicked(){d.clear();purge(d,ui.ctx(),id);}
    });
    d.enabled
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn disabled_editor_retires_text_and_target_state(){let ctx=egui::Context::default();let id=egui::Id::new("measurement_test");let mut d=Draft::<usize,()>::default();d.open(true);d.text="synthetic input".into();d.confirmed=true;
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|{assert!(editor(ui,true,&mut d,true,id,Text::TwistManualHelp,Text::TwistManualFormat,Text::TwistManualConfirm,|s|Ok(s.len())));});});
        assert!(egui::text_edit::TextEditState::load(&ctx,id).is_some());
        d.clear();purge(&mut d,&ctx,id);assert!(d.text.is_empty()&&!d.enabled&&egui::text_edit::TextEditState::load(&ctx,id).is_none());}
}
