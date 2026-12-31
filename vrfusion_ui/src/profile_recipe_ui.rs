use crate::{profile_recipe::{self,Confirmed,Panel,MAX_BYTES},profile_session::ProfilePermit,profile_store::Optics,text::Text};
use eframe::egui;
use std::time::Instant;
fn id()->egui::Id{egui::Id::new("optical-portable-recipe")}
struct Buffer<'a>{text:&'a mut String,invalid:bool}
impl egui::TextBuffer for Buffer<'_>{
    fn is_mutable(&self)->bool{true}fn as_str(&self)->&str{self.text}
    fn insert_text(&mut self,text:&str,index:usize)->usize{
        if self.text.len().checked_add(text.len()).is_none_or(|n|n>MAX_BYTES)||!text.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b':'|b',')){
            self.invalid=true;return 0;
        }
        <String as egui::TextBuffer>::insert_text(self.text,text,index)
    }
    fn delete_char_range(&mut self,range:std::ops::Range<usize>){<String as egui::TextBuffer>::delete_char_range(self.text,range);}
}
pub(super) fn purge(panel:&mut Panel,ctx:&egui::Context){if std::mem::take(&mut panel.purge){ctx.memory_mut(|m|{m.data.remove::<egui::text_edit::TextEditState>(id());m.surrender_focus(id());});}}
pub(super) fn draw(ui:&mut egui::Ui,en:bool,panel:&mut Panel,active:Option<&ProfilePermit>,base:Optics)->Option<Confirmed>{
    let active=active.filter(|p|ui.is_enabled()&&p.valid_now());panel.reconcile(active,base,Instant::now());purge(panel,ui.ctx());
    ui.separator();ui.label(egui::RichText::new(Text::RecipeTitle.get(en)).strong());ui.small(Text::RecipeHelp.get(en));
    let Some(active)=active else{ui.weak(Text::RecipeUnavailable.get(en));return None;};
    let mut recipe_copy=profile_recipe::encode(base);
    ui.horizontal_wrapped(|ui|{
        if ui.add_enabled(recipe_copy.is_some(),egui::Button::new(Text::RecipeCopy.get(en))).clicked()&&active.valid_now(){if let Some(value)=recipe_copy.take(){ui.ctx().copy_text(value);}}
        if !panel.is_open()&&ui.button(Text::RecipeOpen.get(en)).clicked(){panel.open(active,Instant::now());}
    });
    if !panel.is_open(){return None;}
    let(changed,invalid)={let mut buf=Buffer{text:&mut panel.text,invalid:false};let response=ui.add(egui::TextEdit::multiline(&mut buf).id(id()).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).desired_rows(2).hint_text("VRFUSION-OPTICS-1:…"));(response.changed(),buf.invalid)};
    if changed{panel.edited();}if invalid{panel.reject_input();}purge(panel,ui.ctx());
    ui.horizontal_wrapped(|ui|{
        if ui.add_enabled(!panel.text.is_empty(),egui::Button::new(Text::RecipeReview.get(en))).clicked(){panel.prepare(active,base,Instant::now());}
        if ui.button(Text::RecipeCancel.get(en)).clicked(){panel.clear();}
    });purge(panel,ui.ctx());
    if panel.invalid{ui.weak(Text::RecipeInvalid.get(en));}
    if let Some(p)=panel.preview{
        let labels=[Text::InterpupillaryDistanceIPDMm,Text::HeadNeckPivotOffsetCm,Text::LensImageScale,Text::VerticalOffsetPx,Text::CenterDividerWidthPx,Text::PhoneIPDShiftPx,Text::PhoneHUDScale];
        let before=profile_recipe::values(p.before);let after=profile_recipe::values(p.after);
        let display=|i:usize,n:i16|match i{0|1=>format!("{:.1}",f32::from(n)/10.),2|6=>format!("{:.2}",f32::from(n)/100.),_=>n.to_string()};
        egui::Grid::new("optical_recipe_compare").num_columns(3).show(ui,|ui|{
            ui.label("");ui.weak(Text::RecipeBefore.get(en));ui.weak(Text::RecipeAfter.get(en));ui.end_row();
            for i in 0..7{ui.small(labels[i].get(en));ui.monospace(display(i,before[i]));if p.phone_only&&matches!(i,0|1|5){ui.weak(Text::RecipeNotProvided.get(en));}else{ui.monospace(display(i,after[i]));}ui.end_row();}
        });
        if ui.button(Text::RecipeLoadDraft.get(en)).clicked(){let result=panel.confirm(active,base,Instant::now());purge(panel,ui.ctx());return result;}
    }
    None
}
#[cfg(test)]mod tests{
    use super::*;use eframe::egui::TextBuffer;
    #[test]fn full_paste_cannot_be_truncated_into_recipe(){let mut s="VRFUSION-OPTICS-1:640,88,105,-20,8,12,110".to_owned();let old=s.clone();let at=s.len();let mut buf=Buffer{text:&mut s,invalid:false};assert_eq!(buf.insert_text(&"0".repeat(100),at),0);assert!(buf.invalid&&buf.as_str()==old);assert_eq!(buf.insert_text("\n",at),0);}
}
