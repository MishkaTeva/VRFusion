//! Explicit next-session video presets. No route, audio, phone identity,
//! credentials, or live-session effects are stored in the preset file.
use crate::{config::{valid_profile_bitrate,valid_fps_cap,Completion,ConfigKind},json_cursor::JsonCursor,Text};
use eframe::egui;

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(super) struct Preset { pub codec:&'static str,pub bitrate:i32,fps_milli:u32 }
impl Preset {
    pub(super) fn new(codec:&str,bitrate:i32,fps:f64)->Option<Self>{
        let codec=["h264","hevc","hevc10","hevc_hdr10","hevc_hlg","hevc_hdr10plus","hevc_dovi_p81"]
            .into_iter().find(|c|*c==codec)?;
        let fps=valid_fps_cap(fps)?;
        valid_profile_bitrate(codec,bitrate).then_some(Self{codec,bitrate,fps_milli:(fps*1000.).round() as u32})
    }
    pub(super) fn fps(self)->f64{self.fps_milli as f64/1000.}
    fn encode(self)->String{format!("{},{},{}",self.codec,self.bitrate,self.fps_milli)}
    fn parse(value:&str)->Option<Self>{
        let mut fields=value.split(',');let codec=fields.next()?;
        let bitrate=fields.next()?.parse::<i32>().ok()?;
        let milli=fields.next()?.parse::<u32>().ok()?;
        if fields.next().is_some(){return None;}
        let preset=Self::new(codec,bitrate,milli as f64/1000.)?;
        (preset.encode()==value).then_some(preset)
    }
    fn codec_label(self)->&'static str{match self.codec {"h264"=>"H.264","hevc"=>"HEVC","hevc10"=>"HEVC Main10","hevc_hdr10"=>"HDR10","hevc_hlg"=>"HLG","hevc_hdr10plus"=>"HDR10+",_=>"Dolby Vision P8.1"}}
    fn bitrate_label(self,en:bool)->String{if self.bitrate==0{"CQP".to_owned()}else{format!("{} {}",self.bitrate,Text::Mbps.get(en).trim())}}
    fn fps_label(self)->String{format!("{} FPS",self.fps())}
    fn describe(self,en:bool)->String{format!("{} · {} · {}",self.codec_label(),self.bitrate_label(en),self.fps_label())}
}

#[derive(Clone,Copy,Debug,Default,Eq,PartialEq)]
pub(super) struct Set([Option<Preset>;3]);
impl Set {
    pub(super) fn parse(text:&str)->Option<Self>{
        if text.len()>512{return None;}
        let text=text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut c=JsonCursor::new(text);c.skip_ws();c.expect(b'{')?;let mut seen=[false;4];let mut slots=[None;3];
        loop{
            c.skip_ws();let start=c.pos;let key=c.read_string(true)??;
            if text.get(start..c.pos)?!=format!("\"{key}\""){return None;}
            let index=match key.as_str(){"schema_version"=>0,"slot1"=>1,"slot2"=>2,"slot3"=>3,_=>return None};
            if seen[index]{return None;}seen[index]=true;c.skip_ws();c.expect(b':')?;c.skip_ws();
            if index==0 {c.expect(b'1')?;}
            else {let start=c.pos;let value=c.read_string(true)??;
                if text.get(start..c.pos)?!=format!("\"{value}\""){return None;}
                if !value.is_empty(){slots[index-1]=Some(Preset::parse(&value)?);}
            }
            c.skip_ws();if c.peek()==Some(b'}'){c.expect(b'}')?;break;}c.expect(b',')?;
        }
        c.skip_ws();(seen.into_iter().all(|v|v)&&c.peek().is_none()).then_some(Self(slots))
    }
    /// Internal worker request: expected disk state followed by replacement.
    /// Only the second canonical object is written to the actual settings file.
    pub(super) fn write_job(self,next:Self)->String{format!("{}{}",self.encode(),next.encode())}
    pub(super) fn parse_job(payload:&str)->Option<(Self,Self)>{
        if payload.len()>1024{return None;}
        let mut lines=payload.split_terminator('\n');
        let expected=Self::parse(lines.next()?)?;let next=Self::parse(lines.next()?)?;
        if lines.next().is_some()||payload!=expected.write_job(next){return None;}
        Some((expected,next))
    }
    pub(super) fn encode(self)->String{
        let slots=self.0.map(|v|v.map(Preset::encode).unwrap_or_default());
        format!("{{\"schema_version\":1,\"slot1\":\"{}\",\"slot2\":\"{}\",\"slot3\":\"{}\"}}\n",slots[0],slots[1],slots[2])
    }
}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(super) enum Action { Load(Preset),Save(usize,Preset),Clear(usize),Reload }
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
enum ReviewKind { Load,Replace,Clear }
/// Memory-only review of the exact slot and the exact current draft. Nothing
/// is sent to the config writer until a new explicit confirmation click.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Review { kind:ReviewKind,slot:usize,saved:Preset,current:Option<Preset> }
impl Review {
    fn still_valid(self,slots:Set,current:Option<Preset>,supported:&impl Fn(&str)->bool)->bool{
        slots.0.get(self.slot).copied().flatten()==Some(self.saved)&&current==self.current&&match self.kind {
            ReviewKind::Load=>current!=Some(self.saved)&&supported(self.saved.codec),
            ReviewKind::Replace=>current.is_some()&&current!=Some(self.saved),
            ReviewKind::Clear=>true,
        }
    }
    fn action(self)->Option<Action>{match self.kind {
        ReviewKind::Load=>Some(Action::Load(self.saved)),
        ReviewKind::Replace=>Some(Action::Save(self.slot,self.current?)),
        ReviewKind::Clear=>Some(Action::Clear(self.slot)),
    }}
    fn heading(self)->Text{match self.kind {ReviewKind::Load=>Text::StreamPresetReviewLoad,ReviewKind::Replace=>Text::StreamPresetReviewReplace,ReviewKind::Clear=>Text::StreamPresetReviewClear}}
    fn confirm(self)->Text{match self.kind {ReviewKind::Load=>Text::StreamPresetConfirmLoad,ReviewKind::Replace=>Text::StreamPresetConfirmReplace,ReviewKind::Clear=>Text::StreamPresetConfirmClear}}
    fn values(self)->(Option<Preset>,Option<Preset>){match self.kind {
        ReviewKind::Load=>(self.current,Some(self.saved)),
        ReviewKind::Replace=>(Some(self.saved),self.current),
        ReviewKind::Clear=>(Some(self.saved),None),
    }}
    fn draw_values(self,ui:&mut egui::Ui,en:bool){
        let (before,after)=self.values();
        let old_none=Text::StreamPresetReviewUnknown.get(en);let new_none=Text::StreamPresetEmpty.get(en);
        let fields=|p:Option<Preset>,missing:&str|p.map(|v|[v.codec_label().to_owned(),v.bitrate_label(en),v.fps_label()]).unwrap_or_else(||std::array::from_fn(|_|missing.to_owned()));
        let old=fields(before,old_none);let new=fields(after,new_none);
        ui.add(egui::Label::new(egui::RichText::new(format!("{} · {} {}",self.heading().get(en),Text::StreamPresetSlot.get(en),self.slot+1)).strong()).wrap());
        ui.small(if self.kind==ReviewKind::Load{Text::StreamPresetReviewNextStart}else{Text::StreamPresetReviewLocalSlot}.get(en));
        for (i,label) in [Text::StreamPresetReviewCodec,Text::StreamPresetReviewBitrate,Text::StreamPresetReviewFps].into_iter().enumerate(){
            let changed=old[i]!=new[i];
            ui.horizontal_wrapped(|ui|{
                ui.label(egui::RichText::new(label.get(en)).strong());
                // Accessible textual delta, not color-only. Wrap even at the
                // minimum-width stacked Control Center layout.
                let delta=if changed{format!("{} → {}",old[i],new[i])}else{old[i].clone()};
                ui.add(egui::Label::new(if changed{egui::RichText::new(delta).strong()}else{egui::RichText::new(delta)}).wrap());
                ui.small(if changed{Text::StreamPresetChanged}else{Text::StreamPresetUnchanged}.get(en));
            });
        }
    }
}
#[derive(Default)]
pub(super) struct Panel { saved:Set,pending:Option<(u64,Set)>,unreadable:bool,notice:Option<Text>,review:Option<Review>,review_stale:bool }
impl Panel {
    pub(super) fn from_disk(saved:Result<Set,()>)->Self{
        match saved {Ok(saved)=>Self{saved,..Default::default()},Err(())=>Self{unreadable:true,..Default::default()}}
    }
    pub(super) fn clear_review(&mut self){self.review=None;self.review_stale=false;}
    fn reconcile(&mut self,editable:bool,current:Option<Preset>,supported:&impl Fn(&str)->bool){
        if !editable{self.clear_review();return;}
        if self.review.is_some_and(|r|!r.still_valid(self.saved,current,supported)){
            self.review=None;self.review_stale=true;
        }
    }
    fn open_review(&mut self,kind:ReviewKind,slot:usize,saved:Preset,current:Option<Preset>){
        self.review=Some(Review{kind,slot,saved,current});self.review_stale=false;
    }
    fn confirm_review(&mut self,editable:bool,current:Option<Preset>,supported:&impl Fn(&str)->bool)->Option<Action>{
        self.reconcile(editable,current,supported);
        self.review.take()?.action()
    }
    /// A slot is visible as saved only after its exact durable receipt.
    pub(super) fn write(&mut self,action:Action,submit:impl FnOnce(String)->Option<u64>){
        if self.unreadable||self.pending.is_some(){return;}
        let mut next=self.saved;
        match action {Action::Save(i,p) if i<3=>next.0[i]=Some(p),Action::Clear(i) if i<3=>next.0[i]=None,_=>return}
        self.clear_review();
        if next==self.saved{return;}
        match submit(self.saved.write_job(next)){Some(ticket)=>{self.pending=Some((ticket,next));self.notice=None;},None=>self.notice=Some(Text::StreamPresetWriteFailed)}
    }
    pub(super) fn complete(&mut self,done:Completion){
        if done.kind!=ConfigKind::Presets||!self.pending.is_some_and(|(ticket,_)|ticket==done.ticket){return;}
        let (_,next)=self.pending.take().unwrap();
        self.clear_review();
        if done.success{self.saved=next;self.notice=Some(Text::StreamPresetSaved);}else{self.notice=Some(Text::StreamPresetWriteFailed);}
    }
    pub(super) fn draw(&mut self,ui:&mut egui::Ui,en:bool,enabled:bool,current:Option<Preset>,supported:impl Fn(&str)->bool)->Option<Action>{
        let mut action=None;
        let editable=enabled&&ui.is_enabled()&&ui.input(|i|i.focused)&&self.pending.is_none();
        self.reconcile(editable&&!self.unreadable,current,&supported);
        if ui.input(|i|i.key_pressed(egui::Key::Escape)){self.clear_review();}
        let visible=ui.collapsing(Text::StreamUserPresets.get(en),|ui|{
            ui.small(Text::StreamUserPresetsHelp.get(en));
            // Reload is still allowed after an unreadable file: it replaces the
            // local view only, and the existing CAS writer remains authoritative.
            if self.unreadable{ui.label(Text::StreamPresetReadFailed.get(en));}
            if ui.add_enabled(editable,egui::Button::new(Text::StreamPresetReload.get(en))).clicked(){self.clear_review();action=Some(Action::Reload);}
            if self.unreadable{return;}
            if self.pending.is_some(){ui.spinner();ui.label(Text::StreamPresetSaving.get(en));ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));}
            if let Some(notice)=self.notice{ui.label(notice.get(en));}
            if self.review_stale{ui.small(Text::StreamPresetReviewStale.get(en));}
            for (i,preset) in self.saved.0.into_iter().enumerate(){
                ui.push_id(i,|ui|{
                    ui.label(format!("{} {}: {}",Text::StreamPresetSlot.get(en),i+1,preset.map(|p|p.describe(en)).unwrap_or_else(||Text::StreamPresetEmpty.get(en).into())));
                    if preset.is_some()&&preset==current{ui.small(Text::StreamPresetCurrentMatch.get(en));}
                    // A review opened on this frame cannot also confirm itself:
                    // the confirm widget belongs to a prior visible review.
                    let prior=self.review;
                    ui.horizontal_wrapped(|ui|{
                        if let Some(preset)=preset{
                            let eligible=supported(preset.codec);
                            if ui.add_enabled(editable&&action.is_none()&&eligible,egui::Button::new(Text::StreamPresetLoad.get(en)).wrap())
                                .on_disabled_hover_text(Text::StreamPresetUnsupported.get(en)).clicked(){
                                if current==Some(preset){self.clear_review();action=Some(Action::Load(preset));}
                                else{self.open_review(ReviewKind::Load,i,preset,current);}
                            }
                        }
                        if ui.add_enabled(editable&&action.is_none()&&current.is_some()&&preset!=current,egui::Button::new(if preset.is_some(){Text::StreamPresetReplace.get(en)}else{Text::StreamPresetSave.get(en)}).wrap()).clicked(){
                            if let Some(current_value)=current{
                                if let Some(saved)=preset{self.open_review(ReviewKind::Replace,i,saved,current);}
                                else{self.clear_review();action=Some(Action::Save(i,current_value));}
                            }
                        }
                        if let Some(saved)=preset {
                            if ui.add_enabled(editable&&action.is_none(),egui::Button::new(Text::StreamPresetClear.get(en)).wrap()).clicked(){self.open_review(ReviewKind::Clear,i,saved,current);}
                        }
                    });
                    if let Some(review)=self.review.filter(|r|r.slot==i){
                        ui.group(|ui|{
                            // Direction is always old → new; a cleared slot is
                            // explicitly shown as empty, never as unknown.
                            review.draw_values(ui,en);
                            ui.horizontal_wrapped(|ui|{
                                if ui.add_enabled(editable&&action.is_none()&&prior==Some(review),egui::Button::new(review.confirm().get(en)).wrap()).clicked(){
                                    action=self.confirm_review(editable,current,&supported);
                                }
                                if ui.add(egui::Button::new(Text::StreamPresetReviewCancel.get(en)).wrap()).clicked(){self.clear_review();}
                            });
                        });
                    }
                });
            }
        });
        // Clear immediately on a header click, even during close animation.
        if visible.header_response.clicked()||visible.body_returned.is_none(){self.clear_review();action=None;}
        action
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn p()->Preset{Preset::new("hevc",50,59.94).unwrap()}
    #[test]fn exact_roundtrip_and_strict_schema(){
        let set=Set([Some(p()),None,Some(Preset::new("hevc_dovi_p81",150,240.).unwrap())]);
        let encoded=set.encode();assert_eq!(Set::parse(&encoded),Some(set));assert_eq!(p().fps(),59.94);
        for bad in ["", "{}", &encoded.replace("\"schema_version\":1","\"schema_version\":2"),&encoded.replace("\"slot2\"","\"slot1\""),&encoded.replace("hevc,50,59940","hevc,4,59940"),&encoded.replace("hevc,50,59940","hevc,050,59940"),&encoded.replace("hevc,50,59940","bogus,50,59940"),&encoded.replace("hevc,50,59940","hevc,50,999"),&encoded.replace("hevc_dovi_p81,150,240000","hevc_dovi_p81,0,240000"),&encoded.replace("slot3","foreign"),&encoded.replace("slot2","sl\\u006ft2"),&format!("{encoded}{{}}")]{assert!(Set::parse(bad).is_none(),"{bad}");}
        assert!(Preset::new("hevc",20,f64::NAN).is_none());
        let job=Set::default().write_job(set);assert_eq!(Set::parse_job(&job),Some((Set::default(),set)));
        assert!(Set::parse_job(&encoded).is_none());assert!(Set::parse_job(&format!("{job}\n")).is_none());
    }
    struct TestPanel {
        ctx:egui::Context,panel:Panel,en:bool,enabled:bool,available:bool,focused:bool,current:Option<Preset>,
    }
    impl TestPanel {
        fn new(en:bool)->Self{
            let ctx=egui::Context::default();ctx.style_mut(|s|s.animation_time=0.0);
            Self{ctx,panel:Panel::from_disk(Ok(Set([Some(p()),None,None]))),en,enabled:true,available:true,focused:true,current:Preset::new("h264",25,60.)}
        }
        fn frame(&mut self,events:Vec<egui::Event>)->(egui::FullOutput,Option<Action>){
            let mut action=None;
            let output=self.ctx.run(egui::RawInput{focused:self.focused,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(260.,1000.))),events,..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{
                    action=self.panel.draw(ui,self.en,self.enabled,self.current,|_|self.available);
                });
            });
            (output,action)
        }
        fn shown(out:&egui::FullOutput,label:&str)->bool{out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label))}
        fn position(&mut self,label:Text,n:usize)->egui::Pos2{
            let (output,action)=self.frame(vec![]);assert_eq!(action,None);
            let needle=label.get(self.en);
            output.shapes.iter().filter_map(|s|match &s.shape{
                egui::Shape::Text(t) if t.galley.text()==needle&&s.clip_rect.contains_rect(t.visual_bounding_rect())=>Some(t.visual_bounding_rect().center()),_=>None
            }).nth(n).unwrap_or_else(||panic!("actual preset control visible: {needle} #{n}"))
        }
        fn click_nth(&mut self,label:Text,n:usize)->Option<Action>{
            let pos=self.position(label,n);
            let press=|pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
            assert_eq!(self.frame(vec![egui::Event::PointerMoved(pos),press(true)]).1,None);
            self.frame(vec![press(false)]).1
        }
        fn click(&mut self,label:Text)->Option<Action>{self.click_nth(label,0)}
        fn assert_closed(&mut self,confirm:Text){
            let (out,action)=self.frame(vec![]);assert_eq!(action,None);assert!(self.panel.review.is_none());
            assert!(!Self::shown(&out,confirm.get(self.en)),"retired review control must be absent");
        }
    }
    #[test]fn actual_panel_clicks_are_explicit_and_capability_gated(){
        for en in [false,true] {
            let mut ui=TestPanel::new(en);let current=ui.current.unwrap();
            assert_eq!(ui.click(Text::StreamUserPresets),None);
            ui.available=false;assert_eq!(ui.click(Text::StreamPresetLoad),None);ui.assert_closed(Text::StreamPresetConfirmLoad);
            ui.available=true;ui.enabled=false;assert_eq!(ui.click(Text::StreamPresetLoad),None);ui.assert_closed(Text::StreamPresetConfirmLoad);
            ui.enabled=true;
            assert_eq!(ui.click(Text::StreamPresetLoad),None); // explicit first click only opens review
            assert_eq!(ui.panel.review,Some(Review{kind:ReviewKind::Load,slot:0,saved:p(),current:Some(current)}));
            let (out,action)=ui.frame(vec![]);assert_eq!(action,None);
            for label in ["H.264 → HEVC","60 FPS → 59.94 FPS",Text::StreamPresetChanged.get(en),Text::StreamPresetReviewNextStart.get(en)]{
                assert!(TestPanel::shown(&out,label),"missing review content: {label}");
            }
            for shape in &out.shapes{if let egui::Shape::Text(t)=&shape.shape{assert!(t.visual_bounding_rect().right()<=260.+1.,"review overflow: {:?}",t.galley.text());}}
            assert_eq!(ui.click(Text::StreamPresetConfirmLoad),Some(Action::Load(p())));ui.assert_closed(Text::StreamPresetConfirmLoad);
            assert_eq!(ui.click(Text::StreamPresetReplace),None);
            assert_eq!(ui.panel.review.unwrap().values(),(Some(p()),Some(current)));
            assert_eq!(ui.click(Text::StreamPresetConfirmReplace),Some(Action::Save(0,current)));ui.assert_closed(Text::StreamPresetConfirmReplace);
            assert_eq!(ui.click(Text::StreamPresetSave),Some(Action::Save(1,current))); // empty slot remains one click
            ui.enabled=false;assert_eq!(ui.click(Text::StreamPresetClear),None);ui.assert_closed(Text::StreamPresetConfirmClear);
            ui.enabled=true;assert_eq!(ui.click(Text::StreamPresetClear),None);
            assert_eq!(ui.panel.review.unwrap().values(),(Some(p()),None));
            assert_eq!(ui.click(Text::StreamPresetConfirmClear),Some(Action::Clear(0)));ui.assert_closed(Text::StreamPresetConfirmClear);
            assert_eq!(ui.click(Text::StreamPresetReload),Some(Action::Reload));
            ui.current=Some(p());let (out,_)=ui.frame(vec![]);assert!(TestPanel::shown(&out,Text::StreamPresetCurrentMatch.get(en)));
            assert_eq!(ui.click(Text::StreamPresetLoad),Some(Action::Load(p()))); // unchanged draft retains existing action
            assert_eq!(ui.panel.saved,Set([Some(p()),None,None])); // UI only returns intent
        }
    }
    #[test]fn actual_review_discards_stale_draft_slot_capability_focus_and_panel(){
        for en in [false,true]{
            let mut ui=TestPanel::new(en);let original=ui.current;
            assert_eq!(ui.click(Text::StreamUserPresets),None);
            assert_eq!(ui.click(Text::StreamPresetLoad),None);assert!(ui.panel.review.is_some());
            ui.current=Preset::new("h264",30,60.);ui.assert_closed(Text::StreamPresetConfirmLoad);
            let (out,_)=ui.frame(vec![]);assert!(TestPanel::shown(&out,Text::StreamPresetReviewStale.get(en)));
            ui.current=original;ui.assert_closed(Text::StreamPresetConfirmLoad); // restoring draft cannot rearm
            assert_eq!(ui.click(Text::StreamPresetLoad),None);
            ui.available=false;ui.assert_closed(Text::StreamPresetConfirmLoad);ui.available=true;ui.assert_closed(Text::StreamPresetConfirmLoad);
            assert_eq!(ui.click(Text::StreamPresetReplace),None);
            ui.panel.saved.0[0]=Preset::new("hevc",55,59.94);ui.assert_closed(Text::StreamPresetConfirmReplace);
            ui.panel.saved.0[0]=Some(p());ui.assert_closed(Text::StreamPresetConfirmReplace);
            assert_eq!(ui.click(Text::StreamPresetClear),None);
            ui.enabled=false;ui.assert_closed(Text::StreamPresetConfirmClear);ui.enabled=true;ui.assert_closed(Text::StreamPresetConfirmClear);
            assert_eq!(ui.click(Text::StreamPresetClear),None);
            ui.focused=false;ui.assert_closed(Text::StreamPresetConfirmClear);ui.focused=true;ui.assert_closed(Text::StreamPresetConfirmClear);
            assert_eq!(ui.click(Text::StreamPresetClear),None);
            assert_eq!(ui.click(Text::StreamUserPresets),None);ui.assert_closed(Text::StreamPresetConfirmClear);
            assert_eq!(ui.click(Text::StreamUserPresets),None);ui.assert_closed(Text::StreamPresetConfirmClear);
            assert_eq!(ui.click(Text::StreamPresetClear),None);
            assert_eq!(ui.click(Text::StreamPresetReviewCancel),None);ui.assert_closed(Text::StreamPresetConfirmClear);
            assert_eq!(ui.click(Text::StreamPresetClear),None);
            ui.panel.clear_review();ui.assert_closed(Text::StreamPresetConfirmClear); // navigation/close retirement
        }
    }
    #[test]fn actual_second_slot_review_marks_equal_cqp_and_fractional_fps(){
        for en in [false,true] {
            let mut ui=TestPanel::new(en);let target=Preset::new("hevc",0,59.94).unwrap();
            ui.panel.saved.0[1]=Some(target);ui.current=Preset::new("h264",0,59.94);
            assert_eq!(ui.click(Text::StreamUserPresets),None);
            assert_eq!(ui.click_nth(Text::StreamPresetLoad,1),None);
            assert_eq!(ui.panel.review,Some(Review{kind:ReviewKind::Load,slot:1,saved:target,current:ui.current}));
            let (out,action)=ui.frame(vec![]);assert_eq!(action,None);
            for label in ["H.264 → HEVC","CQP","59.94 FPS",Text::StreamPresetUnchanged.get(en)]{
                assert!(TestPanel::shown(&out,label),"missing exact second-slot value: {label}");
            }
            assert_eq!(out.shapes.iter().filter(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==Text::StreamPresetUnchanged.get(en))).count(),2);
            let heading=format!("{} · {} 2",Text::StreamPresetReviewLoad.get(en),Text::StreamPresetSlot.get(en));assert!(TestPanel::shown(&out,&heading));
            assert_eq!(ui.click(Text::StreamPresetConfirmLoad),Some(Action::Load(target)));
        }
    }
    #[test]fn actual_confirm_release_cannot_consume_a_retired_review(){
        for en in [false,true] {
            let mut ui=TestPanel::new(en);let original=ui.current;
            assert_eq!(ui.click(Text::StreamUserPresets),None);assert_eq!(ui.click(Text::StreamPresetLoad),None);
            let pos=ui.position(Text::StreamPresetConfirmLoad,0);
            let press=|pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
            assert_eq!(ui.frame(vec![egui::Event::PointerMoved(pos),press(true)]).1,None);
            ui.current=Preset::new("h264",26,60.); // draft drift between physical down/up
            assert_eq!(ui.frame(vec![press(false)]).1,None);ui.assert_closed(Text::StreamPresetConfirmLoad);
            ui.current=original;ui.assert_closed(Text::StreamPresetConfirmLoad);
        }
    }
    #[test]fn reviewed_write_intent_keeps_existing_exact_cas_and_receipt(){
        let saved=Set([Some(p()),None,None]);let current=Preset::new("h264",0,60.).unwrap();
        let mut panel=Panel::from_disk(Ok(saved));let supported=|_:&str|true;
        panel.open_review(ReviewKind::Replace,0,p(),Some(current));
        let action=panel.confirm_review(true,Some(current),&supported).unwrap();
        assert_eq!(action,Action::Save(0,current));assert!(panel.confirm_review(true,Some(current),&supported).is_none());
        let next=Set([Some(current),None,None]);
        panel.write(action,|payload|{assert_eq!(Set::parse_job(&payload),Some((saved,next)));Some(3)});
        assert_eq!(panel.saved,saved);panel.complete(Completion{kind:ConfigKind::Presets,ticket:3,success:false});assert_eq!(panel.saved,saved);
        panel.open_review(ReviewKind::Clear,0,p(),Some(current));
        let action=panel.confirm_review(true,Some(current),&supported).unwrap();
        panel.write(action,|payload|{assert_eq!(Set::parse_job(&payload),Some((saved,Set::default())));Some(4)});
        panel.complete(Completion{kind:ConfigKind::Presets,ticket:4,success:true});assert_eq!(panel.saved,Set::default());
    }
    #[test]fn exact_durable_receipt_no_false_success_or_overwrite(){
        let mut panel=Panel::default();panel.write(Action::Save(0,p()),|payload|{assert_eq!(Set::parse_job(&payload),Some((Set::default(),Set([Some(p()),None,None]))));Some(8)});
        assert_eq!(panel.saved,Set::default());panel.write(Action::Save(1,p()),|_|panic!("pending replacement"));
        panel.complete(Completion{kind:ConfigKind::Stream,ticket:8,success:true});assert!(panel.pending.is_some());
        panel.complete(Completion{kind:ConfigKind::Presets,ticket:7,success:true});assert!(panel.pending.is_some());
        panel.complete(Completion{kind:ConfigKind::Presets,ticket:8,success:false});assert_eq!(panel.saved,Set::default());
        panel.write(Action::Save(0,p()),|_|Some(9));panel.complete(Completion{kind:ConfigKind::Presets,ticket:9,success:true});assert_eq!(panel.saved.0[0],Some(p()));
        panel.write(Action::Clear(0),|_|None);assert_eq!(panel.saved.0[0],Some(p()));
        panel.write(Action::Clear(0),|_|Some(10));panel.complete(Completion{kind:ConfigKind::Presets,ticket:10,success:true});assert_eq!(panel.saved,Set::default());
        let mut broken=Panel::from_disk(Err(()));broken.write(Action::Save(0,p()),|_|panic!("damaged file must not be overwritten"));
    }
}
