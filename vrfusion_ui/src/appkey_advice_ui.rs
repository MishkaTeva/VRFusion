//! The visible F3 advisory: exact explicit manual input, never a live scene claim.
//! No clipboard/export action or Apply. Explicit local Save/Load and reviewed draft-only transfer; both key inputs are masked.
use crate::appkey_advice::{Field, Outcome};
use crate::appkey_manual::{MAX_KEY_CHARS,StorageNotice};
use crate::appkey_manual_profile::ManualAdvice;
use crate::text::Text;
use eframe::egui;
use std::time::Instant;

fn editor_id(rule: bool) -> egui::Id { egui::Id::new(if rule { "manual-appkey-rule" } else { "manual-appkey-candidate" }) }

/// Avoid an overlong paste turning into a valid exact prefix by TextEdit truncation.
/// The entire edit is rejected if the delivered insertion is invalid, even if undo
/// or a deletion would leave a syntactically plausible shorter value that frame.
struct KeyBuffer<'a> { text: &'a mut String, invalid: bool }
impl egui::TextBuffer for KeyBuffer<'_> {
    fn is_mutable(&self) -> bool { true }
    fn as_str(&self) -> &str { self.text.as_str() }
    fn insert_text(&mut self, text: &str, char_index: usize) -> usize {
        let room = (MAX_KEY_CHARS + 1).saturating_sub(self.text.chars().count());
        let bounded = if let Some((end,_)) = text.char_indices().nth(room) {
            self.invalid = true; &text[..end]
        } else { text };
        self.invalid |= !bounded.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'.'|b'_'|b'-'));
        let inserted = <String as egui::TextBuffer>::insert_text(self.text, bounded, char_index);
        self.invalid |= self.text.len() > MAX_KEY_CHARS;
        inserted
    }
    fn delete_char_range(&mut self, range: std::ops::Range<usize>) {
        <String as egui::TextBuffer>::delete_char_range(self.text, range);
    }
}

pub(crate) fn purge_editors(a: &mut ManualAdvice, ctx: &egui::Context) {
    for (rule, purge) in [(true,std::mem::take(&mut a.purge_rule)), (false,std::mem::take(&mut a.purge_candidate))] {
        if purge { let id=editor_id(rule); ctx.memory_mut(|m| {
            m.data.remove::<egui::text_edit::TextEditState>(id); m.surrender_focus(id);
        }); }
    }
}

fn key_editor(ui: &mut egui::Ui, en: bool, a: &mut ManualAdvice, rule: bool, now: Instant) {
    let (changed, invalid) = {
        let text = if rule { &mut a.rule_key } else { &mut a.candidate };
        let invalid = text.len() > MAX_KEY_CHARS || !text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'.'|b'_'|b'-'));
        let mut buffer = KeyBuffer { text, invalid };
        let edit=egui::TextEdit::singleline(&mut buffer).id(editor_id(rule)).password(true)
            .char_limit(MAX_KEY_CHARS+1).desired_width(f32::INFINITY)
            .hint_text(if rule { Text::AppKeyRuleInput.get(en) } else { Text::AppKeyCandidateInput.get(en) });
        let response=ui.add(edit);
        (response.changed(), buffer.invalid)
    };
    if changed { a.invalidate(); }
    if invalid { a.reject_editor(rule,now); }
}

fn field_label(en: bool, field: Field) -> String {
    let (label,value)=match field {
        Field::ViewScaleX100(v)=>(Text::AppKeyViewScale,v),
        Field::VerticalOffset(v)=>(Text::AppKeyVerticalOffset,v),
        Field::HudScaleX100(v)=>(Text::AppKeyHudScale,v),
    };
    format!("{}: {}",label.get(en),value)
}

/// Same entry point used by the real Optics card and headless egui tests.
pub(crate) fn draw(ui: &mut egui::Ui, en: bool, a: &mut ManualAdvice, allowed: bool, now: Instant) {
    a.reconcile(allowed && ui.is_enabled(), now);
    purge_editors(a,ui.ctx());
    ui.label(Text::AppKeyManualProvenance.get(en));
    ui.weak(Text::AppKeyManualPrivacy.get(en));
    let old_enabled=a.enabled;
    if ui.add_enabled(allowed,egui::Checkbox::new(&mut a.enabled,Text::AppKeyOptIn.get(en))).changed() && old_enabled && !a.enabled { a.clear(); }
    if !a.enabled { purge_editors(a,ui.ctx()); return; }
    ui.separator();
    key_editor(ui,en,a,true,now);
    let mut changed=false;
    ui.horizontal_wrapped(|ui| {
        changed |= ui.checkbox(&mut a.view_enabled,Text::AppKeyViewScale.get(en)).changed();
        changed |= ui.add_enabled(a.view_enabled,egui::DragValue::new(&mut a.view_scale).range(50..=150)).changed();
    });
    ui.horizontal_wrapped(|ui| {
        changed |= ui.checkbox(&mut a.offset_enabled,Text::AppKeyVerticalOffset.get(en)).changed();
        changed |= ui.add_enabled(a.offset_enabled,egui::DragValue::new(&mut a.offset).range(-400..=400)).changed();
    });
    ui.horizontal_wrapped(|ui| {
        changed |= ui.checkbox(&mut a.hud_enabled,Text::AppKeyHudScale.get(en)).changed();
        changed |= ui.add_enabled(a.hud_enabled,egui::DragValue::new(&mut a.hud_scale).range(50..=160)).changed();
    });
    if changed { a.invalidate(); }
    if ui.add_enabled(a.can_add(),egui::Button::new(Text::AppKeyAddRule.get(en))).clicked() { a.add_rule(now); }
    ui.weak(format!("{}: {} / 16",Text::AppKeyRuleCount.get(en),a.rule_count()));
    let mut remove=None;
    for idx in 0..a.rule_count() {
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("{} {}",Text::AppKeyRuleNumber.get(en),idx+1));
            if let Some(fields)=a.rule_fields(idx) { for field in fields { ui.weak(field_label(en,*field)); } }
            if ui.button(Text::AppKeyRemoveRule.get(en)).clicked(){ remove=Some(idx); }
        });
    }
    if let Some(idx)=remove { a.remove_rule(idx); }
    ui.separator();
    key_editor(ui,en,a,false,now);
    if ui.button(Text::AppKeyPreview.get(en)).clicked() { a.preview(now); }
    if let Some(outcome)=a.result(now) {
        match outcome {
            Outcome::Proposed(draft)=>{
                ui.label(egui::RichText::new(Text::AppKeyPreviewOnly.get(en)).strong());
                if let Some(v)=draft.view_scale_x100 { ui.label(field_label(en,Field::ViewScaleX100(v))); }
                if let Some(v)=draft.vertical_offset { ui.label(field_label(en,Field::VerticalOffset(v))); }
                if let Some(v)=draft.hud_scale_x100 { ui.label(field_label(en,Field::HudScaleX100(v))); }
            }
            Outcome::InvalidRuleSet=>{ui.weak(Text::AppKeyInvalidRule.get(en));}
            Outcome::AmbiguousRuleSet=>{ui.weak(Text::AppKeyDuplicateRule.get(en));}
            Outcome::InvalidSceneKey=>{ui.weak(Text::AppKeyInvalidCandidate.get(en));}
            Outcome::NoRule=>{ui.weak(Text::AppKeyNoExactRule.get(en));}
            _=>{ui.weak(Text::AppKeyNoExactRule.get(en));} // live-only outcomes cannot occur here
        }
    }
    if ui.button(Text::AppKeyClear.get(en)).clicked() { a.clear(); }
    purge_editors(a,ui.ctx());
}

/// Only a deliberate click accesses the fixed application-private file.
/// No startup load, automatic write, or access when the card is disabled.
pub(crate) fn draw_visible_draft(ui:&mut egui::Ui,en:bool,a:&mut ManualAdvice,allowed:bool,view:f32,offset:i32,hud:f32){
    if allowed&&a.enabled&&ui.button(if en{"Fill rule fields from current UI draft"}else{"Заполнить поля правила из текущих значений интерфейса"}).clicked(){
        a.fill_visible_draft(view,offset,hud);
    }
}

pub(crate) fn draw_storage(ui:&mut egui::Ui,en:bool,a:&mut ManualAdvice,allowed:bool){
    if !a.enabled||!allowed||!ui.is_enabled(){return;}
    ui.separator();
    ui.weak(if en{"Save stores manually entered exact AppKeys in a separate local file (not encrypted). No live scene key, no upload or auto-apply. Load replaces the current temporary rules. Clearing memory does not erase the file; save an empty set to remove saved entries."}
        else{"Сохранение записывает введённые вручную точные AppKey в отдельный локальный файл (без шифрования). Без ключа текущей сцены, отправки или автоприменения. Загрузка заменяет временные правила. Очистка памяти не удаляет файл; сохрани пустой набор, чтобы убрать записи."});
    if ui.button(if en{format!("Save / replace local rule set ({})",a.rule_count())}else{format!("Сохранить / заменить локальные правила ({})",a.rule_count())}).clicked(){
        let base=crate::config::local_profile_base();a.save_rules(base.as_deref());
    }
    if ui.button(if en{"Load saved rules (replace current)"}else{"Загрузить сохранённые правила (заменить текущие)"}).clicked(){
        let base=crate::config::local_profile_base();a.load_rules(base.as_deref());
    }
    if let Some(notice)=a.storage_notice{
        ui.small(match notice{
            StorageNotice::Saved(n)=>if en{format!("Saved {n} local rules.")}else{format!("Локально сохранено правил: {n}.")},
            StorageNotice::Loaded(n)=>if en{format!("Loaded {n} rules for advisory use only.")}else{format!("Загружено правил только для подсказок: {n}.")},
            StorageNotice::Missing=>if en{"No saved rule set.".into()}else{"Сохранённого набора нет.".into()},
            StorageNotice::Busy=>if en{"Local file is busy; no change.".into()}else{"Локальный файл занят; без изменений.".into()},
            StorageNotice::Refused=>if en{"Local storage refused; existing rules preserved.".into()}else{"Локальное хранилище недоступно; текущие правила сохранены.".into()},
        });
    }
    purge_editors(a,ui.ctx());
}

/// Explicit review of a manually entered match only; no sampled scene
/// authorization. The current selection and exact complete draft are frozen.
pub(super) fn draw_manual_load(ui:&mut egui::Ui,en:bool,a:&mut ManualAdvice,permit:Option<&crate::profile_session::ProfilePermit>,st:&crate::AppState)->bool{
    let permit=permit.filter(|p|ui.is_enabled()&&ui.ctx().input(|i|i.focused)&&p.valid_now());
    let base=crate::profile_recipe::Draft::capture(st);
    let revision=st.driver_binding_revision;
    let now=Instant::now();
    let review=a.load_review(permit,base,revision,now);
    if a.manual_proposal(now).is_none(){return false;}
    if let Some(d)=review{
        ui.small(Text::AppKeyDraftReviewHelp.get(en));
        egui::Grid::new("appkey_manual_draft_review").num_columns(3).show(ui,|ui|{
            ui.label("");ui.weak(Text::RecipeBefore.get(en));ui.weak(Text::AppKeyDraftProposed.get(en));ui.end_row();
            for (label,before,after) in [
                (Text::LensImageScale,format!("{:.3}",st.lens_scale),d.view_scale_x100.map(|v|format!("{:.2}",f32::from(v)/100.))),
                (Text::VerticalOffsetPx,st.offset_y.to_string(),d.vertical_offset.map(|v|v.to_string())),
                (Text::PhoneHUDScale,format!("{:.3}",st.hud_scale),d.hud_scale_x100.map(|v|format!("{:.2}",f32::from(v)/100.))),
            ]{
                if let Some(after)=after{ui.small(label.get(en));ui.monospace(before);ui.monospace(after);ui.end_row();}
            }
        });
        let mut confirmed=false;
        ui.horizontal_wrapped(|ui|{
            if ui.button(Text::RecipeLoadDraft.get(en)).clicked(){confirmed=true;}
            if ui.button(Text::RecipeCancel.get(en)).clicked(){a.cancel_load_review();confirmed=false;}
        });
        return confirmed;
    }
    if ui.add_enabled(permit.is_some(),egui::Button::new(Text::AppKeyDraftReview.get(en))).clicked(){
        if let Some(p)=permit{a.begin_load_review(p,base,revision,Instant::now());}
    }
    false
}

/// Separate explicit sampled-scene action; no raw key is displayed or copied
/// into the hypothetical editor. Returning true asks the owned worker once.
pub(super) fn draw_scene(ui:&mut egui::Ui,en:bool,a:&ManualAdvice,allowed:bool,now:Instant)->bool{
    if !a.enabled{return false;}
    ui.separator();
    ui.weak(Text::AppKeySceneProvenance.get(en));
    let request=ui.add_enabled(allowed&&a.rule_count()!=0&&!a.scene_waiting(),
        egui::Button::new(Text::AppKeySceneCompare.get(en))).clicked();
    if !allowed{return false;}
    if a.scene_waiting(){ui.label(Text::AppKeySceneReading.get(en));}
    if let Some(result)=a.scene_result(now){
        match result{
            Outcome::Proposed(draft)=>{
                ui.label(egui::RichText::new(Text::AppKeySceneSample.get(en)).strong());
                if let Some(v)=draft.view_scale_x100{ui.label(field_label(en,Field::ViewScaleX100(v)));}
                if let Some(v)=draft.vertical_offset{ui.label(field_label(en,Field::VerticalOffset(v)));}
                if let Some(v)=draft.hud_scale_x100{ui.label(field_label(en,Field::HudScaleX100(v)));}
            }
            Outcome::NoRule=>{ui.weak(Text::AppKeyNoExactRule.get(en));}
            _=>{ui.weak(Text::AppKeySceneUnavailable.get(en));}
        }
    }
    request
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::TextBuffer;
    #[test]
    fn bounded_buffer_rejects_truncation_and_invalid_paste() {
        let mut data="a".repeat(MAX_KEY_CHARS-1);
        let mut b=KeyBuffer{text:&mut data,invalid:false};
        b.insert_text("bcdef",MAX_KEY_CHARS-1);
        assert!(b.invalid); assert!(b.text.len()<=MAX_KEY_CHARS+1);
        b.delete_char_range(MAX_KEY_CHARS-1..b.text.chars().count());assert!(b.invalid);
        let mut data=String::new();let mut b=KeyBuffer{text:&mut data,invalid:false};
        b.insert_text("fixture.*",0);assert!(b.invalid);
    }
    #[test]
    fn actual_advisory_widget_uses_masked_exact_preview_and_no_apply() {
        let ctx=egui::Context::default();let now=Instant::now();let mut a=ManualAdvice::default();
        let draw_frame=|a:&mut ManualAdvice,events,allowed|ctx.run(egui::RawInput{
            screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1000.,700.))),events,..Default::default()
        },|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,true,a,allowed,now));});
        let pos=|out:&egui::FullOutput,label:&str|out.shapes.iter().find_map(|s|match &s.shape{
            egui::Shape::Text(t) if t.galley.text()==label=>Some(t.visual_bounding_rect().center()),_=>None
        }).expect("actual advisory control visible");
        let press=|pos,pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
        let click=|a:&mut ManualAdvice,p|{let _=draw_frame(a,vec![egui::Event::PointerMoved(p),press(p,true)],true);draw_frame(a,vec![press(p,false)],true)};
        let initial=draw_frame(&mut a,vec![],true); assert!(!a.enabled);
        let p=pos(&initial,Text::AppKeyOptIn.get(true));let _=click(&mut a,p);assert!(a.enabled);
        a.rule_key="fixture.Private-Key".into();a.view_enabled=true;a.view_scale=105;
        let p=pos(&draw_frame(&mut a,vec![],true),Text::AppKeyAddRule.get(true));let _=click(&mut a,p);assert_eq!(a.rule_count(),1);
        a.candidate="fixture.Private-Key".into();
        let before=draw_frame(&mut a,vec![],true);
        assert!(before.platform_output.copied_text.is_empty());
        let p=pos(&before,Text::AppKeyPreview.get(true));let out=click(&mut a,p);
        assert!(matches!(a.result(now),Some(Outcome::Proposed(_))));
        assert!(out.platform_output.copied_text.is_empty());
        let visible=|s:&str|out.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Text(t) if t.galley.text().contains(s)));
        assert!(visible(Text::AppKeyPreviewOnly.get(true)));assert!(!visible("fixture.Private-Key"));
        assert!(!visible(Text::ProfileApplyDraft.get(true)));
        let _=draw_frame(&mut a,vec![],false);assert!(!a.enabled);assert_eq!(a.rule_count(),0);assert_eq!(a.result(now),None);
    }
    #[test]
    fn actual_manual_load_requires_two_clicks_and_retires_changed_base(){
        let ctx=egui::Context::default();let now=Instant::now();let mut a=ManualAdvice::default();
        let mut st=crate::AppState::default();let mut session=crate::profile_session::ProfileSession::default();
        let pair=crate::profile_store::Pair::new("01234567-89ab-4cde-8f01-23456789abcd","headset").unwrap();
        session.observe(Some((1,now+std::time::Duration::from_secs(60))),Some((pair,now+std::time::Duration::from_secs(60))),now);
        let permit=session.profile_permit(now).unwrap();
        a.enabled=true;a.rule_key="fixture.Private-Key".into();a.hud_enabled=true;a.hud_scale=125;a.add_rule(now);
        a.candidate="fixture.Private-Key".into();a.preview(now);
        let frame=|a:&mut ManualAdvice,st:&crate::AppState,events,permit:Option<&crate::profile_session::ProfilePermit>|{
            let mut clicked=false;
            let out=ctx.run(egui::RawInput{focused:true,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(900.,500.))),events,..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{clicked=draw_manual_load(ui,true,a,permit,st);});
            });(out,clicked)
        };
        let pos=|out:&egui::FullOutput,label:&str|out.shapes.iter().find_map(|s|match &s.shape{
            egui::Shape::Text(t) if t.galley.text()==label=>Some(t.visual_bounding_rect().center()),_=>None
        });
        let press=|pos,pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
        let first=frame(&mut a,&st,vec![],Some(&permit));
        let p=pos(&first.0,Text::AppKeyDraftReview.get(true)).unwrap();
        assert!(!first.1&&pos(&first.0,Text::RecipeLoadDraft.get(true)).is_none());
        assert!(!frame(&mut a,&st,vec![egui::Event::PointerMoved(p),press(p,true)],Some(&permit)).1);
        assert!(!frame(&mut a,&st,vec![press(p,false)],Some(&permit)).1);
        let review=frame(&mut a,&st,vec![],Some(&permit));
        let p=pos(&review.0,Text::RecipeLoadDraft.get(true)).unwrap();
        assert!(!frame(&mut a,&st,vec![egui::Event::PointerMoved(p),press(p,true)],Some(&permit)).1);
        assert!(frame(&mut a,&st,vec![press(p,false)],Some(&permit)).1);
        assert_eq!(a.take_load_review(&permit,crate::profile_recipe::Draft::capture(&st),st.driver_binding_revision,Instant::now()).unwrap().hud_scale_x100,Some(125));
        assert!(a.manual_proposal(Instant::now()).is_none());
        a.candidate="fixture.Private-Key".into();a.preview(Instant::now());
        assert!(a.begin_load_review(&permit,crate::profile_recipe::Draft::capture(&st),st.driver_binding_revision,Instant::now()));
        st.lens_scale+=0.0001;
        let changed=frame(&mut a,&st,vec![],Some(&permit));
        assert!(pos(&changed.0,Text::RecipeLoadDraft.get(true)).is_none()&&!changed.1);
        assert!(a.take_load_review(&permit,crate::profile_recipe::Draft::capture(&st),st.driver_binding_revision,Instant::now()).is_none());
    }
    #[test]
    fn sampled_widget_shows_only_numeric_draft_and_never_the_observed_key(){
        let ctx=egui::Context::default();let now=Instant::now();let mut a=ManualAdvice::default();
        a.enabled=true;a.rule_key="fixture.Private-Key".into();a.hud_enabled=true;a.hud_scale=125;a.add_rule(now);
        let scope=crate::appkey_scene::Scope{owner:std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),revision:1};
        let job=a.begin_scene(scope.clone(),now).unwrap();
        job.run(||9,|_|{
            let key=b"fixture.Private-Key";let mut out=[0u8;crate::appkey_scene::KEY_CAPACITY];
            out[..key.len()].copy_from_slice(key);Some(out)
        });
        let received=Instant::now();a.reconcile_scene(Some(&scope),received);
        for en in [false,true]{
            let out=ctx.run(egui::RawInput::default(),|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{assert!(!draw_scene(ui,en,&a,true,received));});
            });
            let visible=|s:&str|out.shapes.iter().any(|entry|matches!(&entry.shape,egui::Shape::Text(t) if t.galley.text().contains(s)));
            assert!(visible(Text::AppKeySceneSample.get(en)));
            assert!(!visible("fixture.Private-Key")&&!visible(Text::ProfileApplyDraft.get(en)));
            assert!(out.platform_output.copied_text.is_empty());
        }
        a.reconcile_scene(None,received);assert!(a.scene_result(received).is_none());
    }
}
