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
    fn describe(self,en:bool)->String{
        let codec=match self.codec {"h264"=>"H.264","hevc"=>"HEVC","hevc10"=>"HEVC Main10","hevc_hdr10"=>"HDR10","hevc_hlg"=>"HLG","hevc_hdr10plus"=>"HDR10+",_=>"Dolby Vision P8.1"};
        let bitrate=if self.bitrate==0{"CQP".to_owned()}else{format!("{} {}",self.bitrate,Text::Mbps.get(en).trim())};
        format!("{codec} · {bitrate} · {} FPS",self.fps())
    }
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
#[derive(Default)]
pub(super) struct Panel { saved:Set,pending:Option<(u64,Set)>,unreadable:bool,notice:Option<Text> }
impl Panel {
    pub(super) fn from_disk(saved:Result<Set,()>)->Self{
        match saved {Ok(saved)=>Self{saved,..Default::default()},Err(())=>Self{unreadable:true,..Default::default()}}
    }
    /// A slot is visible as saved only after its exact durable receipt.
    pub(super) fn write(&mut self,action:Action,submit:impl FnOnce(String)->Option<u64>){
        if self.unreadable||self.pending.is_some(){return;}
        let mut next=self.saved;
        match action {Action::Save(i,p) if i<3=>next.0[i]=Some(p),Action::Clear(i) if i<3=>next.0[i]=None,_=>return}
        if next==self.saved{return;}
        match submit(self.saved.write_job(next)){Some(ticket)=>{self.pending=Some((ticket,next));self.notice=None;},None=>self.notice=Some(Text::StreamPresetWriteFailed)}
    }
    pub(super) fn complete(&mut self,done:Completion){
        if done.kind!=ConfigKind::Presets||!self.pending.is_some_and(|(ticket,_)|ticket==done.ticket){return;}
        let (_,next)=self.pending.take().unwrap();
        if done.success{self.saved=next;self.notice=Some(Text::StreamPresetSaved);}else{self.notice=Some(Text::StreamPresetWriteFailed);}
    }
    pub(super) fn draw(&self,ui:&mut egui::Ui,en:bool,enabled:bool,current:Option<Preset>,supported:impl Fn(&str)->bool)->Option<Action>{
        let mut action=None;
        ui.collapsing(Text::StreamUserPresets.get(en),|ui|{
            ui.small(Text::StreamUserPresetsHelp.get(en));
            let editable=enabled&&self.pending.is_none();
            if self.unreadable{ui.label(Text::StreamPresetReadFailed.get(en));}
            if ui.add_enabled(editable,egui::Button::new(Text::StreamPresetReload.get(en))).clicked(){action=Some(Action::Reload);}
            if self.unreadable{return;}
            if self.pending.is_some(){ui.spinner();ui.label(Text::StreamPresetSaving.get(en));ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));}
            if let Some(notice)=self.notice{ui.label(notice.get(en));}
            for (i,preset) in self.saved.0.iter().copied().enumerate(){
                ui.push_id(i,|ui|{
                    ui.label(format!("{} {}: {}",Text::StreamPresetSlot.get(en),i+1,preset.map(|p|p.describe(en)).unwrap_or_else(||Text::StreamPresetEmpty.get(en).into())));
                    ui.horizontal_wrapped(|ui|{
                        if let Some(preset)=preset{
                            let eligible=supported(preset.codec);
                            if ui.add_enabled(editable&&eligible,egui::Button::new(Text::StreamPresetLoad.get(en)))
                                .on_disabled_hover_text(Text::StreamPresetUnsupported.get(en)).clicked(){action=Some(Action::Load(preset));}
                        }
                        if ui.add_enabled(editable&&current.is_some()&&preset!=current,egui::Button::new(if preset.is_some(){Text::StreamPresetReplace.get(en)}else{Text::StreamPresetSave.get(en)})).clicked(){
                            if let Some(current)=current{action=Some(Action::Save(i,current));}
                        }
                        if preset.is_some()&&ui.add_enabled(editable,egui::Button::new(Text::StreamPresetClear.get(en))).clicked(){action=Some(Action::Clear(i));}
                    });
                });
            }
        });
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
    #[test]fn actual_panel_clicks_are_explicit_and_capability_gated(){
        let ctx=egui::Context::default();ctx.style_mut(|s|s.animation_time=0.0);
        let panel=Panel::from_disk(Ok(Set([Some(p()),None,None])));
        let current=Preset::new("h264",25,60.).unwrap();
        let frame=|enabled:bool,available:bool,events:Vec<egui::Event>|{
            let mut action=None;let output=ctx.run(egui::RawInput{focused:true,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(640.,500.))),events,..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{action=panel.draw(ui,true,enabled,Some(current),|_|available);});
            });(output,action)
        };
        let click=|label:Text,enabled,available|{
            let (output,action)=frame(enabled,available,vec![]);assert_eq!(action,None);
            let pos=output.shapes.iter().find_map(|s|match &s.shape{
                egui::Shape::Text(t) if t.galley.text()==label.get(true)=>Some(t.visual_bounding_rect().center()),_=>None
            }).expect("actual preset control visible");
            let press=|pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
            assert_eq!(frame(enabled,available,vec![egui::Event::PointerMoved(pos),press(true)]).1,None);
            frame(enabled,available,vec![press(false)]).1
        };
        assert_eq!(click(Text::StreamUserPresets,true,true),None);
        assert_eq!(click(Text::StreamPresetLoad,true,false),None);
        assert_eq!(click(Text::StreamPresetLoad,false,true),None);
        assert_eq!(click(Text::StreamPresetLoad,true,true),Some(Action::Load(p())));
        assert_eq!(click(Text::StreamPresetReplace,true,true),Some(Action::Save(0,current)));
        assert_eq!(click(Text::StreamPresetSave,true,true),Some(Action::Save(1,current)));
        assert_eq!(click(Text::StreamPresetClear,false,true),None);
        assert_eq!(click(Text::StreamPresetClear,true,true),Some(Action::Clear(0)));
        assert_eq!(click(Text::StreamPresetReload,true,true),Some(Action::Reload));
        assert_eq!(panel.saved,Set([Some(p()),None,None])); // UI only returns intent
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
