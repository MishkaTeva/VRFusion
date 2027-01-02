use crate::{profile_recipe::{self,Confirmed,Panel,Preview,MAX_BYTES},profile_session::ProfilePermit,profile_store::Optics,text::Text};
use eframe::egui;
use std::time::Instant;

type PreviewKey=([i16;7],[i16;7],bool);

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct ToggleState{changed_only:bool,key:PreviewKey}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum FieldDiff{Changed(i32),Unchanged,Omitted}

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
struct DiffSummary{changed:usize,unchanged:usize,omitted:usize}

fn id()->egui::Id{egui::Id::new("optical-portable-recipe")}
fn toggle_id()->egui::Id{egui::Id::new("optical-portable-recipe-changed-only")}

fn preview_key(p:Preview)->PreviewKey{(profile_recipe::values(p.before),profile_recipe::values(p.after),p.phone_only)}

fn clear_toggle(ctx:&egui::Context){
    ctx.memory_mut(|m|{m.data.remove::<ToggleState>(toggle_id());});
}

fn load_toggle(ctx:&egui::Context,key:PreviewKey)->bool{
    ctx.memory_mut(|m|{
        match m.data.get_temp::<ToggleState>(toggle_id()){
            Some(state) if state.key==key=>state.changed_only,
            _=>{m.data.insert_temp(toggle_id(),ToggleState{changed_only:false,key});false}
        }
    })
}

fn store_toggle(ctx:&egui::Context,key:PreviewKey,changed_only:bool){
    ctx.memory_mut(|m|{m.data.insert_temp(toggle_id(),ToggleState{changed_only,key});});
}

fn format_delta(i:usize,before:i16,after:i16)->String{
    let diff=i32::from(after)-i32::from(before);
    if diff==0{
        return match i{0|1=>"0.0",2|6=>"0.00",_=>"0"}.to_owned();
    }
    let sign=if diff>0{"+"}else{"-"};
    let mag=diff.unsigned_abs();
    match i{
        0|1=>format!("{sign}{}.{}",mag/10,mag%10),
        2|6=>format!("{sign}{}.{:02}",mag/100,mag%100),
        _=>format!("{sign}{mag}"),
    }
}

fn compare_preview(p:Preview)->([FieldDiff;7],DiffSummary){
    let before=profile_recipe::values(p.before);
    let after=profile_recipe::values(p.after);
    let mut diffs=[FieldDiff::Unchanged;7];
    let mut summary=DiffSummary::default();
    for i in 0..7{
        if p.phone_only&&matches!(i,0|1|5){
            diffs[i]=FieldDiff::Omitted;
            summary.omitted+=1;
        }else{
            let delta=i32::from(after[i])-i32::from(before[i]);
            if delta!=0{
                diffs[i]=FieldDiff::Changed(delta);
                summary.changed+=1;
            }else{
                diffs[i]=FieldDiff::Unchanged;
                summary.unchanged+=1;
            }
        }
    }
    (diffs,summary)
}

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
pub(super) fn purge(panel:&mut Panel,ctx:&egui::Context){
    if std::mem::take(&mut panel.purge){
        ctx.memory_mut(|m|{
            m.data.remove::<egui::text_edit::TextEditState>(id());
            m.data.remove::<ToggleState>(toggle_id());
            m.surrender_focus(id());
        });
    }
}
pub(super) fn draw(ui:&mut egui::Ui,en:bool,panel:&mut Panel,active:Option<&ProfilePermit>,base:Optics)->Option<Confirmed>{
    let active=active.filter(|p|ui.is_enabled()&&p.valid_now());panel.reconcile(active,base,Instant::now());purge(panel,ui.ctx());
    ui.separator();ui.label(egui::RichText::new(Text::RecipeTitle.get(en)).strong());ui.small(Text::RecipeHelp.get(en));
    let Some(active)=active else{clear_toggle(ui.ctx());ui.weak(Text::RecipeUnavailable.get(en));return None;};
    let mut recipe_copy=profile_recipe::encode(base);
    ui.horizontal_wrapped(|ui|{
        if ui.add_enabled(recipe_copy.is_some(),egui::Button::new(Text::RecipeCopy.get(en))).clicked()&&active.valid_now(){if let Some(value)=recipe_copy.take(){ui.ctx().copy_text(value);}}
        if !panel.is_open()&&ui.button(Text::RecipeOpen.get(en)).clicked(){panel.open(active,Instant::now());}
    });
    if !panel.is_open(){clear_toggle(ui.ctx());return None;}
    let(changed,invalid)={let mut buf=Buffer{text:&mut panel.text,invalid:false};let response=ui.add(egui::TextEdit::multiline(&mut buf).id(id()).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).desired_rows(2).hint_text("VRFUSION-OPTICS-1:…"));(response.changed(),buf.invalid)};
    if changed{panel.edited();clear_toggle(ui.ctx());}if invalid{panel.reject_input();}purge(panel,ui.ctx());
    ui.horizontal_wrapped(|ui|{
        if ui.add_enabled(!panel.text.is_empty(),egui::Button::new(Text::RecipeReview.get(en))).clicked(){panel.prepare(active,base,Instant::now());clear_toggle(ui.ctx());}
        if ui.button(Text::RecipeCancel.get(en)).clicked(){panel.clear();clear_toggle(ui.ctx());}
    });purge(panel,ui.ctx());
    if panel.invalid{ui.weak(Text::RecipeInvalid.get(en));}
    if let Some(p)=panel.preview{
        let key=preview_key(p);
        let mut changed_only=load_toggle(ui.ctx(),key);
        let (diffs,summary)=compare_preview(p);
        let labels=[Text::InterpupillaryDistanceIPDMm,Text::HeadNeckPivotOffsetCm,Text::LensImageScale,Text::VerticalOffsetPx,Text::CenterDividerWidthPx,Text::PhoneIPDShiftPx,Text::PhoneHUDScale];
        let before=profile_recipe::values(p.before);let after=profile_recipe::values(p.after);
        let display=|i:usize,n:i16|match i{0|1=>format!("{:.1}",f32::from(n)/10.),2|6=>format!("{:.2}",f32::from(n)/100.),_=>n.to_string()};
        let changed_label_color=egui::Color32::from_rgb(245,200,96);
        let pos_color=egui::Color32::from_rgb(110,220,145);
        let neg_color=egui::Color32::from_rgb(245,165,96);
        ui.horizontal_wrapped(|ui|{
            ui.small(if en{
                format!("Changed: {} · Unchanged: {} · Omitted: {}",summary.changed,summary.unchanged,summary.omitted)
            }else{
                format!("Изменено: {} · Без изм.: {} · Не передано: {}",summary.changed,summary.unchanged,summary.omitted)
            });
            if ui.checkbox(&mut changed_only,if en{"Changed only"}else{"Только изменённые"}).changed(){
                store_toggle(ui.ctx(),key,changed_only);
            }
        });
        if changed_only&&summary.changed==0{
            ui.weak(if en{"No changed fields."}else{"Изменённых полей нет."});
        }else{
            egui::Grid::new("optical_recipe_compare").num_columns(4).spacing([6.0,3.0]).max_col_width(140.0).show(ui,|ui|{
                ui.label("");ui.weak(Text::RecipeBefore.get(en));ui.weak(Text::RecipeAfter.get(en));ui.weak("Δ");ui.end_row();
                for i in 0..7{
                    if changed_only&&!matches!(diffs[i],FieldDiff::Changed(_)){continue;}
                    match diffs[i]{
                        FieldDiff::Changed(delta)=>{
                            let tint=if delta>0{pos_color}else{neg_color};
                            ui.small(egui::RichText::new(labels[i].get(en)).strong().color(changed_label_color));
                            ui.monospace(display(i,before[i]));
                            ui.monospace(egui::RichText::new(display(i,after[i])).strong().color(tint));
                            ui.monospace(egui::RichText::new(format_delta(i,before[i],after[i])).strong().color(tint));
                        }
                        FieldDiff::Unchanged=>{
                            ui.small(labels[i].get(en));
                            ui.weak(egui::RichText::new(display(i,before[i])).monospace());
                            ui.weak(egui::RichText::new(display(i,after[i])).monospace());
                            ui.weak(egui::RichText::new(format_delta(i,before[i],after[i])).monospace());
                        }
                        FieldDiff::Omitted=>{
                            ui.small(labels[i].get(en));
                            ui.monospace(display(i,before[i]));
                            ui.weak(Text::RecipeNotProvided.get(en));
                            ui.weak("—");
                        }
                    }
                    ui.end_row();
                }
            });
        }
        if ui.button(Text::RecipeLoadDraft.get(en)).clicked(){let result=panel.confirm(active,base,Instant::now());purge(panel,ui.ctx());return result;}
    }else{
        clear_toggle(ui.ctx());
    }
    None
}
#[cfg(test)]mod tests{
    use super::*;
    use crate::{profile_session::ProfileSession,profile_store::Pair};
    use eframe::egui::TextBuffer;
    use std::time::Duration;

    fn sample_base()->Optics{
        Optics{ipd_mm_x10:640,neck_cm_x10:88,scale_x100:105,y:-20,divider:8,ipd_shift:12,hud_x100:110,flip:false,roll:false}
    }
    fn permit_now()->(ProfileSession<i32>,ProfilePermit){
        let now=Instant::now();
        let pair=Pair::new("01234567-89ab-4cde-8f01-23456789abcd","headset").unwrap();
        let mut session=ProfileSession::default();
        session.observe(Some((1,now+Duration::from_secs(60))),Some((pair,now+Duration::from_secs(60))),now);
        let permit=session.profile_permit(now).unwrap(); (session,permit)
    }
    fn collect_text(out:&egui::FullOutput)->String{
        let mut texts=Vec::new();
        for s in &out.shapes{
            if let egui::Shape::Text(t)=&s.shape{texts.push(t.galley.text().to_owned());}
        }
        texts.join("\n")
    }

    #[test]fn full_paste_cannot_be_truncated_into_recipe(){let mut s="VRFUSION-OPTICS-1:640,88,105,-20,8,12,110".to_owned();let old=s.clone();let at=s.len();let mut buf=Buffer{text:&mut s,invalid:false};assert_eq!(buf.insert_text(&"0".repeat(100),at),0);assert!(buf.invalid&&buf.as_str()==old);assert_eq!(buf.insert_text("\n",at),0);}

    #[test]fn delta_formatting_exact_units_signs_and_no_negative_zero(){
        assert_eq!(format_delta(0,640,645),"+0.5");
        assert_eq!(format_delta(0,640,632),"-0.8");
        assert_eq!(format_delta(0,640,640),"0.0");
        assert_eq!(format_delta(0,i16::MIN,i16::MAX),"+6553.5");
        assert_eq!(format_delta(1,88,80),"-0.8");
        assert_eq!(format_delta(2,105,120),"+0.15");
        assert_eq!(format_delta(2,105,100),"-0.05");
        assert_eq!(format_delta(2,105,105),"0.00");
        assert_eq!(format_delta(6,110,9),"-1.01");
        assert_eq!(format_delta(3,-20,25),"+45");
        assert_eq!(format_delta(3,25,-20),"-45");
        assert_eq!(format_delta(4,8,8),"0");
        assert_eq!(format_delta(5,12,15),"+3");
    }

    #[test]fn compare_preview_counts_equal_changed_and_omitted_phone_only(){
        let base=sample_base();
        let (d_eq,s_eq)=compare_preview(Preview{before:base,after:base,phone_only:false});
        assert_eq!(s_eq,DiffSummary{changed:0,unchanged:7,omitted:0});
        assert!(d_eq.iter().all(|v|*v==FieldDiff::Unchanged));

        let mut after=base;
        after.ipd_mm_x10=645;
        after.y=-65;
        let (d_mix,s_mix)=compare_preview(Preview{before:base,after,phone_only:false});
        assert_eq!(s_mix,DiffSummary{changed:2,unchanged:5,omitted:0});
        assert_eq!(d_mix[0],FieldDiff::Changed(5));
        assert_eq!(d_mix[3],FieldDiff::Changed(-45));
        assert_eq!(d_mix[1],FieldDiff::Unchanged);

        // Even if before/after differ on omitted fields (0, 1, 5), phone_only never counts them as changes.
        let mut phone_after=base;
        phone_after.ipd_mm_x10=700;
        phone_after.neck_cm_x10=120;
        phone_after.ipd_shift=40;
        phone_after.divider=12;
        let (d_po,s_po)=compare_preview(Preview{before:base,after:phone_after,phone_only:true});
        assert_eq!(s_po,DiffSummary{changed:1,unchanged:3,omitted:3});
        assert_eq!(d_po[0],FieldDiff::Omitted);
        assert_eq!(d_po[1],FieldDiff::Omitted);
        assert_eq!(d_po[5],FieldDiff::Omitted);
        assert_eq!(d_po[4],FieldDiff::Changed(4));
    }

    #[test]fn narrow_ru_en_ui_highlights_deltas_toggles_changed_only_and_clears_on_revoke(){
        let base=sample_base();
        let (_session,permit)=permit_now();
        let ctx=egui::Context::default();
        let render=|ctx:&egui::Context,en:bool,panel:&mut Panel,active:Option<&ProfilePermit>|{
            let input=egui::RawInput{
                screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(320.0,520.0))),
                ..Default::default()
            };
            collect_text(&ctx.run(input,|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{let _=draw(ui,en,panel,active,base);});
            }))
        };
        let mut panel=Panel::default();
        assert!(panel.open(&permit,Instant::now()));
        panel.text="VRFUSION-OPTICS-1:645,88,105,-65,8,12,110".into();
        panel.prepare(&permit,base,Instant::now()); purge(&mut panel,&ctx);
        assert!(panel.preview.is_some());
        for en in [false,true]{
            let txt=render(&ctx,en,&mut panel,Some(&permit));
            assert!(txt.contains(if en{"Changed: 2 · Unchanged: 5 · Omitted: 0"}else{"Изменено: 2 · Без изм.: 5 · Не передано: 0"}),"en={en} txt={txt}");
            assert!(txt.contains("Δ")&&txt.contains("+0.5")&&txt.contains("-45"),"en={en} txt={txt}");
            assert!(txt.contains("8.8")&&txt.contains("1.05"),"en={en} unchanged visible by default txt={txt}");

            // Explicit changed-only toggle hides unchanged rows while preserving changed deltas.
            store_toggle(&ctx,preview_key(panel.preview.unwrap()),true);
            let only=render(&ctx,en,&mut panel,Some(&permit));
            assert!(only.contains("+0.5")&&only.contains("-45"),"en={en} txt={only}");
            assert!(!only.contains("8.8")&&!only.contains("1.05"),"en={en} unchanged must hide txt={only}");
            store_toggle(&ctx,preview_key(panel.preview.unwrap()),false);
        }

        // New phone-only preview resets changed-only back to false (show all) and never counts omitted as changed.
        store_toggle(&ctx,preview_key(panel.preview.unwrap()),true);
        panel.text="VRFUSION-DISPLAY-1:120,-20,8,110".into();
        panel.prepare(&permit,base,Instant::now()); purge(&mut panel,&ctx);
        assert!(panel.preview.unwrap().phone_only);
        let po_txt=render(&ctx,true,&mut panel,Some(&permit));
        assert!(!load_toggle(&ctx,preview_key(panel.preview.unwrap())));
        assert!(po_txt.contains("Changed: 1 · Unchanged: 3 · Omitted: 3"),"txt={po_txt}");
        assert!(po_txt.contains("+0.15")&&po_txt.contains("—")&&po_txt.contains(Text::RecipeNotProvided.get(true)),"txt={po_txt}");

        // Equal preview with changed-only enabled renders explicit empty-diff notice.
        panel.text=profile_recipe::encode(base).unwrap();
        panel.prepare(&permit,base,Instant::now()); purge(&mut panel,&ctx);
        store_toggle(&ctx,preview_key(panel.preview.unwrap()),true);
        for en in [false,true]{
            let eq_txt=render(&ctx,en,&mut panel,Some(&permit));
            assert!(eq_txt.contains(if en{"No changed fields."}else{"Изменённых полей нет."}),"en={en} txt={eq_txt}");
        }

        // Revoke removes toggle memory and preview completely.
        let revoked=render(&ctx,true,&mut panel,None);
        assert!(ctx.memory(|m|m.data.get_temp::<ToggleState>(toggle_id()).is_none()));
        assert!(!revoked.contains("Changed:")&&!revoked.contains("+0.15"));
    }
}
