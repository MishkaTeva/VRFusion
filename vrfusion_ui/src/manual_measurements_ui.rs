//! Shared bounded transient measurement editor. The only input path is a
//! user edit or paste; the only output is a local calculation result.
use crate::{manual_measurements::{Draft,MAX_BYTES,valid_input},text::Text};
use eframe::egui;

struct Buffer<'a>{text:&'a mut String,rejected:bool}
impl egui::TextBuffer for Buffer<'_>{
    fn is_mutable(&self)->bool{true}
    fn as_str(&self)->&str{self.text}
    fn insert_text(&mut self,text:&str,index:usize)->usize{
        if self.rejected||self.text.len().checked_add(text.len()).is_none_or(|n|n>MAX_BYTES)||!valid_input(text){self.rejected=true;return 0;}
        <String as egui::TextBuffer>::insert_text(self.text,text,index)
    }
    fn delete_char_range(&mut self,range:std::ops::Range<usize>){<String as egui::TextBuffer>::delete_char_range(self.text,range);}
}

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
    let (changed,rejected)={let mut buf=Buffer{text:&mut d.text,rejected:false};
        let response=ui.add(egui::TextEdit::multiline(&mut buf).id(id).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).desired_rows(6));
        (response.changed(),buf.rejected)};
    if changed{d.edited();}if rejected{d.reject_input();}purge(d,ui.ctx(),id);
    if d.rejected_input{ui.colored_label(egui::Color32::YELLOW,if en{"Input rejected: too long or contains unsupported characters. Editor cleared; check the format and paste again."}else{"Ввод отклонён: слишком длинный текст или недопустимые символы. Редактор очищен; проверь формат и вставь заново."});}
    ui.checkbox(&mut d.confirmed,confirm.get(en));
    ui.horizontal_wrapped(|ui|{
        if ui.add_enabled(d.can_calculate(),egui::Button::new(Text::ManualMeasureCalculate.get(en))).clicked(){d.calculate(allowed,calculate);purge(d,ui.ctx(),id);}
        if ui.button(Text::ManualMeasureClose.get(en)).clicked(){d.clear();purge(d,ui.ctx(),id);}
    });
    d.enabled
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn oversized_and_invalid_insertions_never_truncate_into_measurement(){
        use egui::TextBuffer;
        let mut s="A\n".to_owned();{let mut b=Buffer{text:&mut s,rejected:false};assert_eq!(b.insert_text(&"A".repeat(MAX_BYTES),2),0);assert!(b.rejected);assert_eq!(b.as_str(),"A\n");assert_eq!(b.insert_text("B\n",2),0);}
        for bad in ["\0","\t","ю"]{let mut b=Buffer{text:&mut s,rejected:false};assert_eq!(b.insert_text(bad,2),0);assert!(b.rejected);assert_eq!(b.as_str(),"A\n");}
        let mut exact=String::new();let mut b=Buffer{text:&mut exact,rejected:false};assert_eq!(b.insert_text(&"A".repeat(MAX_BYTES-2),0),MAX_BYTES-2);assert_eq!(b.insert_text("\r\n",MAX_BYTES-2),2);assert!(!b.rejected&&b.as_str().len()==MAX_BYTES);assert_eq!(b.insert_text("x",MAX_BYTES),0);assert!(b.rejected&&b.as_str().len()==MAX_BYTES);
    }
    #[test]fn disabled_editor_retires_text_and_target_state(){let ctx=egui::Context::default();let id=egui::Id::new("measurement_test");let mut d=Draft::<usize,()>::default();d.open(true);d.text="synthetic input".into();d.confirmed=true;
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|{assert!(editor(ui,true,&mut d,true,id,Text::TwistManualHelp,Text::TwistManualFormat,Text::TwistManualConfirm,|s|Ok(s.len())));});});
        assert!(egui::text_edit::TextEditState::load(&ctx,id).is_some());
        d.clear();purge(&mut d,&ctx,id);assert!(d.text.is_empty()&&!d.enabled&&egui::text_edit::TextEditState::load(&ctx,id).is_none());}
}
