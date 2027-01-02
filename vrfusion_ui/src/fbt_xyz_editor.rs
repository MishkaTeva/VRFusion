//! Focused local XYZ draft editor for the eight existing FBT roles. This
//! module knows no driver commands, persistence or Apply/Reset authority.
use crate::{telemetry::{FbtOffsets,FbtXyzDiagnostic,valid_fbt_offsets},Text};
use eframe::egui;

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
#[repr(u8)]
enum Role { #[default] Waist,Chest,LeftFoot,RightFoot,LeftKnee,RightKnee,LeftArm,RightArm }
impl Role {
    const ALL:[Self;8]=[Self::Waist,Self::Chest,Self::LeftFoot,Self::RightFoot,Self::LeftKnee,Self::RightKnee,Self::LeftArm,Self::RightArm];
    fn index(self)->usize{self as usize}
    fn label(self)->Text{match self{
        Self::Waist=>Text::FbtWaist,Self::Chest=>Text::FbtChest,
        Self::LeftFoot=>Text::FbtLeftFoot,Self::RightFoot=>Text::FbtRightFoot,
        Self::LeftKnee=>Text::FbtLeftKnee,Self::RightKnee=>Text::FbtRightKnee,
        Self::LeftArm=>Text::FbtLeftArm,Self::RightArm=>Text::FbtRightArm,
    }}
    fn previous(self)->Option<Self>{self.index().checked_sub(1).map(|i|Self::ALL[i])}
    fn next(self)->Option<Self>{Self::ALL.get(self.index()+1).copied()}
}
fn row_length(row:[i8;3])->f64{(row.into_iter().map(|v|i32::from(v).pow(2)).sum::<i32>() as f64).sqrt()}
fn row_valid(row:[i8;3])->bool{
    let mut offsets=[[0;3];8];offsets[0]=row;
    valid_fbt_offsets(&offsets)
}
fn row_status(diag:Option<FbtXyzDiagnostic>,role:Role)->Option<[Text;3]>{
    let d=diag?;let bit=1u8<<role.index();
    Some([
        if d.joints&bit!=0{Text::FbtXyzMeasured}else{Text::FbtXyzMissing},
        if d.segments&bit!=0{Text::FbtXyzMeasured}else{Text::FbtXyzMissing},
        if d.applied&bit!=0{Text::FbtXyzApplied}else if d.frames&bit!=0{Text::FbtXyzMeasured}else{Text::FbtXyzFallback},
    ])
}
fn purge_numeric(ctx:&egui::Context,ids:&[egui::Id]){
    ctx.memory_mut(|m|for id in ids{
        m.data.remove::<String>(*id);m.data.remove::<f64>(*id);
        m.data.remove::<egui::text_edit::TextEditState>(*id);m.surrender_focus(*id);
    });
}
fn axis_value(ui:&mut egui::Ui,editable:bool,value:&mut i8,suffix:&str,ids:&mut Vec<egui::Id>){
    if !editable{
        // DragValue can commit its old text on lost focus, even when wrapped
        // in add_enabled(false). Never hand a read-only widget a draft value.
        ui.monospace(format!("{value}{suffix}"));return;
    }
    let mut local=*value;
    let response=ui.add(egui::DragValue::new(&mut local).range(-20..=20).speed(0.5).suffix(suffix));
    if response.changed(){*value=local;}
    ids.push(response.id);
}
#[derive(Default)]
pub(super) struct Editor { role:Role,table:bool,editors:Vec<egui::Id>,purge_pending:bool }
impl Editor {
    pub(super) fn clear(&mut self){self.role=Role::default();self.table=false;self.purge_pending|=!self.editors.is_empty();}
    pub(super) fn purge(&mut self,ctx:&egui::Context){if std::mem::take(&mut self.purge_pending){self.retire(ctx);}}
    pub(super) fn retire(&mut self,ctx:&egui::Context){purge_numeric(ctx,&self.editors);self.editors.clear();self.purge_pending=false;}
    pub(super) fn draw(&mut self,ui:&mut egui::Ui,en:bool,visible:bool,editable:bool,
                        confirmed:FbtOffsets,draft:&mut FbtOffsets,diag:Option<FbtXyzDiagnostic>){
        let visible=visible&&ui.is_enabled()&&ui.input(|i|i.focused);
        if !visible{self.clear();}
        let editable=visible&&editable;
        if !editable{self.purge_pending|=!self.editors.is_empty();}
        self.purge(ui.ctx());
        let old_role=self.role;let mut current_editors=Vec::new();
        ui.small(Text::FbtXyzFocusedHelp.get(en));
        ui.horizontal_wrapped(|ui|{
            if ui.add_enabled(visible&&self.role.previous().is_some(),egui::Button::new(Text::FbtXyzPrevious.get(en)).wrap()).clicked(){if let Some(role)=self.role.previous(){self.role=role;}}
            ui.label(format!("{}/8",self.role.index()+1));
            if ui.add_enabled(visible&&self.role.next().is_some(),egui::Button::new(Text::FbtXyzNext.get(en)).wrap()).clicked(){if let Some(role)=self.role.next(){self.role=role;}}
        });
        // A direct role picker remains available in addition to the linear
        // previous/next workflow. Static labels are the exact driver order.
        ui.add_enabled_ui(visible,|ui|{
            egui::ComboBox::from_id_salt("fbt-xyz-focused-role")
                .selected_text(self.role.label().get(en)).width((ui.available_width()-10.).max(40.))
                .show_ui(ui,|ui|{
                    for role in Role::ALL{ui.selectable_value(&mut self.role,role,role.label().get(en));}
                });
        });
        if old_role!=self.role{self.retire(ui.ctx());}
        let selected=self.role;let i=selected.index();
        ui.group(|ui|{
            ui.add(egui::Label::new(egui::RichText::new(selected.label().get(en)).strong()).wrap());
            for (j,axis) in ["X","Y","Z"].into_iter().enumerate(){
                ui.push_id((i,j),|ui|{
                    ui.horizontal_wrapped(|ui|{
                        ui.label(egui::RichText::new(axis).strong());
                        ui.small(format!("{} {:+} cm",Text::FbtXyzConfirmed.get(en),confirmed[i][j]));
                        if ui.add_enabled(editable&&draft[i][j]>-20,egui::Button::new("−1")).on_hover_text(Text::FbtXyzDecrease.get(en)).clicked(){
                            self.retire(ui.ctx());purge_numeric(ui.ctx(),&current_editors);draft[i][j]-=1;
                        }
                        axis_value(ui,editable,&mut draft[i][j]," cm",&mut current_editors);
                        if ui.add_enabled(editable&&draft[i][j]<20,egui::Button::new("+1")).on_hover_text(Text::FbtXyzIncrease.get(en)).clicked(){
                            self.retire(ui.ctx());purge_numeric(ui.ctx(),&current_editors);draft[i][j]+=1;
                        }
                    });
                });
            }
            // Display length is descriptive; the same exact integer validator
            // used by Apply decides validity, not a rounded floating display.
            let length=row_length(draft[i]);
            ui.label(format!("{} {:.1} / 25 cm",Text::FbtXyzOffsetLength.get(en),length));
            if !row_valid(draft[i]){ui.colored_label(egui::Color32::YELLOW,Text::FbtXyzFocusedInvalid.get(en));}
            ui.small(if draft[i]==confirmed[i]{Text::FbtXyzDraftMatches}else{Text::FbtXyzDraftChanged}.get(en));
            ui.horizontal_wrapped(|ui|{
                if ui.add_enabled(editable&&draft[i]!=confirmed[i],egui::Button::new(Text::FbtXyzRestoreRow.get(en)).wrap()).clicked(){self.retire(ui.ctx());purge_numeric(ui.ctx(),&current_editors);draft[i]=confirmed[i];}
                if ui.add_enabled(editable&&draft[i]!=[0;3],egui::Button::new(Text::FbtXyzZeroRow.get(en)).wrap()).clicked(){self.retire(ui.ctx());purge_numeric(ui.ctx(),&current_editors);draft[i]=[0;3];}
            });
            if let Some(statuses)=row_status(diag,selected){
                for (title,status) in [Text::FbtXyzRaw,Text::FbtXyzSegment,Text::FbtXyzBasis].into_iter().zip(statuses){
                    ui.horizontal_wrapped(|ui|{ui.small(format!("{}:",title.get(en)));ui.label(status.get(en));});
                }
            }else{ui.small(Text::FbtXyzNoFresh.get(en));}
        });
        let changed=draft.iter().zip(confirmed.iter()).filter(|(a,b)|a!=b).count();
        ui.label(format!("{} {changed}/8",Text::FbtXyzChangedTrackers.get(en)));
        ui.small(Text::FbtXyzDraftOnly.get(en));
        if ui.add_enabled(visible,egui::Button::new(if self.table{Text::FbtXyzHideTable.get(en)}else{Text::FbtXyzShowTable.get(en)}).wrap()).clicked(){
            if self.table{self.retire(ui.ctx());purge_numeric(ui.ctx(),&current_editors);}self.table=!self.table;
        }
        if self.table {
            // Same original advanced table and diagnostic columns. Both views
            // share the single existing draft; there is no duplicate profile.
            egui::ScrollArea::horizontal().id_salt("fbt_xyz_offsets_scroll").show(ui,|ui|{
                egui::Grid::new("fbt_xyz_offsets").striped(true).show(ui,|ui|{
                    ui.label("");ui.label("X");ui.label("Y");ui.label("Z");ui.label(Text::FbtXyzConfirmed.get(en));ui.label(Text::FbtXyzRaw.get(en));ui.label(Text::FbtXyzSegment.get(en));ui.label(Text::FbtXyzBasis.get(en));ui.end_row();
                    for role in Role::ALL{
                        let i=role.index();ui.label(role.label().get(en));
                        for j in 0..3{axis_value(ui,editable,&mut draft[i][j],"",&mut current_editors);}
                        ui.monospace(format!("{}/{}/{}",confirmed[i][0],confirmed[i][1],confirmed[i][2]));
                        if let Some(statuses)=row_status(diag,role){for status in statuses{ui.label(status.get(en));}}
                        else{ui.label("—");ui.label("—");ui.label("—");}
                        ui.end_row();
                    }
                });
            });
        }
        self.editors=current_editors;
    }
}

#[cfg(test)]mod tests {
    use super::*;
    use std::time::Duration;
    #[test]fn exact_role_order_mapping_and_current_diagnostic_bits(){
        let expected=[Text::FbtWaist,Text::FbtChest,Text::FbtLeftFoot,Text::FbtRightFoot,Text::FbtLeftKnee,Text::FbtRightKnee,Text::FbtLeftArm,Text::FbtRightArm];
        for (i,role) in Role::ALL.into_iter().enumerate(){
            assert_eq!(role.index(),i);for en in [false,true]{assert_eq!(role.label().get(en),expected[i].get(en));}
            assert_eq!(role.previous(),i.checked_sub(1).map(|p|Role::ALL[p]));assert_eq!(role.next(),Role::ALL.get(i+1).copied());
            let bit=1u8<<i;let d=FbtXyzDiagnostic{joints:bit,segments:bit,frames:bit,applied:bit,age:Duration::ZERO};
            for candidate in Role::ALL{
                let expected=if candidate==role{[Text::FbtXyzMeasured,Text::FbtXyzMeasured,Text::FbtXyzApplied]}else{[Text::FbtXyzMissing,Text::FbtXyzMissing,Text::FbtXyzFallback]};
                assert_eq!(row_status(Some(d),candidate).unwrap().map(|t|t.get(true)),expected.map(|t|t.get(true)));
            }
            let not_applied=FbtXyzDiagnostic{applied:0,..d};assert_eq!(row_status(Some(not_applied),role).unwrap()[2].get(true),Text::FbtXyzMeasured.get(true));
            assert!(row_status(None,role).is_none());
        }
    }
    #[test]fn exact_length_and_axis_bounds_use_existing_integer_validator(){
        assert_eq!(row_length([20,15,0]),25.);assert!(row_valid([20,15,0]));assert!(row_valid([-20,-15,0]));
        assert!(!row_valid([20,16,0]));assert!(!row_valid([21,0,0]));assert!(!row_valid([0,-21,0]));
        for x in -21i8..=21{for y in -21i8..=21{for z in -21i8..=21{
            let row=[x,y,z];let sum=row.into_iter().map(|v|i32::from(v).pow(2)).sum::<i32>();
            assert_eq!(row_valid(row),row.into_iter().all(|v|(-20..=20).contains(&v))&&sum<=625);
        }}}
    }
    struct Harness{ctx:egui::Context,editor:Editor,en:bool,visible:bool,editable:bool,focused:bool,confirmed:FbtOffsets,draft:FbtOffsets}
    impl Harness{
        fn new(en:bool)->Self{
            let ctx=egui::Context::default();ctx.style_mut(|s|s.animation_time=0.0);
            let confirmed=std::array::from_fn(|i|[i as i8+1,2,3]);
            Self{ctx,editor:Editor::default(),en,visible:true,editable:true,focused:true,confirmed,draft:confirmed}
        }
        fn frame(&mut self,events:Vec<egui::Event>)->egui::FullOutput{
            self.ctx.run(egui::RawInput{focused:self.focused,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(260.,1000.))),events,..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|self.editor.draw(ui,self.en,self.visible,self.editable,self.confirmed,&mut self.draft,None));
            })
        }
        fn visible_text(out:&egui::FullOutput,label:&str)->bool{out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label))}
        fn position(&mut self,label:&str,n:usize)->egui::Pos2{
            let out=self.frame(vec![]);
            out.shapes.iter().filter_map(|s|match &s.shape{
                egui::Shape::Text(t) if t.galley.text()==label&&s.clip_rect.contains_rect(t.visual_bounding_rect())=>Some(t.visual_bounding_rect().center()),_=>None
            }).nth(n).unwrap_or_else(||panic!("actual focused XYZ control visible: {label} #{n}"))
        }
        fn click(&mut self,label:&str,n:usize){let p=self.position(label,n);let press=|pressed|egui::Event::PointerButton{pos:p,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
            let _=self.frame(vec![egui::Event::PointerMoved(p),press(true)]);let _=self.frame(vec![press(false)]);}
        fn button(&mut self,label:Text){self.click(label.get(self.en),0);}
        fn assert_other_rows(&self,except:usize,before:FbtOffsets){for i in 0..8{if i!=except{assert_eq!(self.draft[i],before[i],"unrelated tracker {i} changed");}}}
    }
    #[test]fn actual_narrow_bilingual_role_navigation_and_draft_row_actions(){
        for en in [false,true]{
            let mut h=Harness::new(en);let baseline=h.confirmed;
            h.button(Text::FbtXyzPrevious);assert_eq!(h.editor.role,Role::Waist);
            h.button(Text::FbtXyzNext);assert_eq!(h.editor.role,Role::Chest);
            h.click("+1",0);h.click("−1",1);assert_eq!(h.draft[1],[3,1,3]);h.assert_other_rows(1,baseline);
            let out=h.frame(vec![]);assert!(Harness::visible_text(&out,Text::FbtXyzDraftChanged.get(en)));
            assert!(Harness::visible_text(&out,&format!("{} 1/8",Text::FbtXyzChangedTrackers.get(en))));
            for shape in &out.shapes{if let egui::Shape::Text(t)=&shape.shape{assert!(t.visual_bounding_rect().right()<=261.,"focused XYZ overflow: {:?}",t.galley.text());}}
            h.button(Text::FbtXyzZeroRow);assert_eq!(h.draft[1],[0;3]);h.assert_other_rows(1,baseline);
            h.button(Text::FbtXyzRestoreRow);assert_eq!(h.draft,baseline);
            for i in 2..8{h.button(Text::FbtXyzNext);assert_eq!(h.editor.role,Role::ALL[i]);}
            h.button(Text::FbtXyzNext);assert_eq!(h.editor.role,Role::RightArm);
            h.click("+1",2);assert_eq!(h.draft[7],[8,2,4]);h.assert_other_rows(7,baseline);
            h.button(Text::FbtXyzPrevious);assert_eq!(h.editor.role,Role::LeftArm);assert_eq!(h.draft[7],[8,2,4]);
            // Select a distant tracker directly using the real role chooser.
            h.click(Role::LeftArm.label().get(en),0);let _=h.frame(vec![]);
            h.click(Role::LeftFoot.label().get(en),0);assert_eq!(h.editor.role,Role::LeftFoot);
            h.click("+1",1);assert_eq!(h.draft[2],[3,3,3]);assert_eq!(h.draft[7],[8,2,4]);
            h.button(Text::FbtXyzRestoreRow);assert_eq!(h.draft[2],baseline[2]);
        }
    }
    #[test]fn actual_limits_invalid_draft_warning_and_readonly_retirement(){
        for en in [false,true]{
            let mut h=Harness::new(en);h.draft[0]=[20,15,0];
            h.click("+1",0);assert_eq!(h.draft[0],[20,15,0]);assert!(valid_fbt_offsets(&h.draft));
            h.click("+1",1);assert_eq!(h.draft[0],[20,16,0]);assert!(!valid_fbt_offsets(&h.draft));
            let out=h.frame(vec![]);assert!(Harness::visible_text(&out,Text::FbtXyzFocusedInvalid.get(en)));
            h.click("−1",1);assert_eq!(h.draft[0],[20,15,0]);assert!(valid_fbt_offsets(&h.draft));
            h.editable=false;let before=h.draft;h.click("−1",0);h.button(Text::FbtXyzZeroRow);h.button(Text::FbtXyzRestoreRow);assert_eq!(h.draft,before);
            // Inspect other rows while a live capture makes draft edits read-only.
            h.button(Text::FbtXyzNext);assert_eq!(h.editor.role,Role::Chest);assert_eq!(h.draft,before);
            h.visible=false;let _=h.frame(vec![]);assert_eq!(h.editor.role,Role::Waist);assert!(!h.editor.table);h.click("−1",0);assert_eq!(h.draft,before);
            h.visible=true;h.editable=true;h.button(Text::FbtXyzNext);assert_eq!(h.editor.role,Role::Chest);
            h.focused=false;let _=h.frame(vec![]);assert_eq!(h.editor.role,Role::Waist);assert_eq!(h.draft,before);
        }
    }
    #[test]fn actual_keyboard_edit_and_scope_loss_never_commit_stale_numeric_text(){
        for en in [false,true]{
            let mut h=Harness::new(en);let baseline=h.confirmed;
            h.click("1 cm",0);
            let key=|key,modifiers|egui::Event::Key{key,physical_key:Some(key),pressed:true,repeat:false,modifiers};
            let select_all=egui::Modifiers{ctrl:true,command:true,..egui::Modifiers::NONE};
            let _=h.frame(vec![key(egui::Key::A,select_all),egui::Event::Text("7".into())]);
            let _=h.frame(vec![key(egui::Key::Enter,egui::Modifiers::NONE)]);
            assert_eq!(h.draft[0],[7,2,3]);h.assert_other_rows(0,baseline);
            h.click("7 cm",0);
            let _=h.frame(vec![key(egui::Key::A,select_all),egui::Event::Text("12".into())]);
            let before=h.draft;let ids=h.editor.editors.clone();assert!(!ids.is_empty());
            h.editable=false;let _=h.frame(vec![key(egui::Key::ArrowUp,egui::Modifiers::NONE),key(egui::Key::Enter,egui::Modifiers::NONE)]);
            assert_eq!(h.draft,before);assert!(h.editor.editors.is_empty());
            for id in ids{assert!(h.ctx.data(|d|d.get_temp::<String>(id)).is_none());assert!(egui::text_edit::TextEditState::load(&h.ctx,id).is_none());}
            h.editable=true;let _=h.frame(vec![]);assert_eq!(h.draft,before);
            h.button(Text::FbtXyzRestoreRow);assert_eq!(h.draft,baseline);let _=h.frame(vec![]);assert_eq!(h.draft,baseline);
            // Old in-progress text cannot overwrite an explicitly reloaded draft.
            h.click("1 cm",0);let _=h.frame(vec![key(egui::Key::A,select_all),egui::Event::Text("9".into())]);
            h.editor.retire(&h.ctx);h.draft=h.confirmed;
            let _=h.frame(vec![key(egui::Key::Enter,egui::Modifiers::NONE)]);assert_eq!(h.draft,baseline);
        }
    }
    #[test]fn actual_table_and_focused_view_share_one_draft(){
        for en in [false,true]{
            let mut h=Harness::new(en);h.draft[0][0]=17; // unique table value
            h.button(Text::FbtXyzShowTable);assert!(h.editor.table);
            let out=h.frame(vec![]);assert!(Harness::visible_text(&out,"17"));assert!(Harness::visible_text(&out,"17 cm"));
            h.click("−1",0);let out=h.frame(vec![]);assert_eq!(h.draft[0][0],16);assert!(Harness::visible_text(&out,"16"));assert!(Harness::visible_text(&out,"16 cm"));
            h.button(Text::FbtXyzHideTable);assert!(!h.editor.table);assert_eq!(h.draft[0][0],16);
            h.button(Text::FbtXyzShowTable);h.visible=false;let _=h.frame(vec![]);assert!(!h.editor.table);assert_eq!(h.draft[0][0],16);
        }
    }
}
