//! Local Android Wireless debugging address guide. This module has no ADB,
//! network, settings or Save callback: the only outputs are draft intents.
use crate::{phone_target::exact_adb_target,Text};
use eframe::egui;
use std::net::{Ipv4Addr,SocketAddrV4};

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
enum InputError { Address,Port,Policy }
fn endpoint(ip:&str,port:&str)->Result<String,InputError>{
    if ip.len()>15||!ip.bytes().all(|b|b.is_ascii_digit()||b==b'.'){return Err(InputError::Address);}
    let ip=ip.parse::<Ipv4Addr>().map_err(|_|InputError::Address)?;
    if port.is_empty()||port.len()>5||!port.bytes().all(|b|b.is_ascii_digit()){return Err(InputError::Port);}
    let port=port.parse::<u16>().ok().filter(|p|*p>0).ok_or(InputError::Port)?;
    let target=SocketAddrV4::new(ip,port).to_string();
    // Do not widen the existing ADB target allowlist, or allow a USB token
    // to masquerade as an address. The exact existing validator is decisive.
    let (canonical,exact_ip)=exact_adb_target(&target).ok_or(InputError::Policy)?;
    if exact_ip!=Some(ip.into())||canonical!=target{return Err(InputError::Policy);}
    Ok(canonical)
}

/// Refuse the whole insertion, rather than truncating an overlong paste or
/// leaving a valid prefix of a six-digit pairing code in the port field.
struct NumericBuffer<'a>{text:&'a mut String,limit:usize,allow_dot:bool,rejected:bool}
impl egui::TextBuffer for NumericBuffer<'_>{
    fn is_mutable(&self)->bool{true}
    fn as_str(&self)->&str{self.text}
    fn insert_text(&mut self,text:&str,index:usize)->usize{
        if self.rejected||index>self.text.len()||self.text.len().checked_add(text.len()).is_none_or(|n|n>self.limit)
            ||!text.bytes().all(|b|b.is_ascii_digit()||(self.allow_dot&&b==b'.')){
            self.rejected=true;return 0;
        }
        if self.allow_dot {
            // Even the IP field must not retain an undotted pairing code.
            // Permit partial octets while editing, but not a fourth digit
            // in any octet or more than four octets in a candidate.
            let mut candidate=self.text.clone();candidate.insert_str(index,text);
            if candidate.split('.').count()>4||candidate.split('.').any(|part|part.len()>3){self.rejected=true;return 0;}
        }
        <String as egui::TextBuffer>::insert_text(self.text,text,index)
    }
    fn delete_char_range(&mut self,range:std::ops::Range<usize>){<String as egui::TextBuffer>::delete_char_range(self.text,range);}
}
fn ip_id()->egui::Id{egui::Id::new("adb-setup-ip")}
fn port_id()->egui::Id{egui::Id::new("adb-setup-port")}

#[derive(Debug,Eq,PartialEq)]
pub(super) enum Action { Fill(String),Revert }
#[derive(Default)]
pub(super) struct Guide { open:bool,ip:String,port:String,rejected:bool,purge_editor:bool }
impl Guide {
    pub(super) fn is_open(&self)->bool{self.open}
    pub(super) fn clear(&mut self){
        if self.open||!self.ip.is_empty()||!self.port.is_empty()||self.rejected{self.purge_editor=true;}
        self.open=false;self.ip.clear();self.port.clear();self.rejected=false;
    }
    pub(super) fn purge(&mut self,ctx:&egui::Context){
        if std::mem::take(&mut self.purge_editor){ctx.memory_mut(|m|{
            for id in [ip_id(),port_id()]{m.data.remove::<egui::text_edit::TextEditState>(id);m.surrender_focus(id);}
        });}
    }
    fn open_from(&mut self,draft:&str){
        self.clear();self.purge_editor=true;self.open=true;
        if let Some((canonical,Some(_)))=exact_adb_target(draft.trim()){
            if let Ok(value)=canonical.parse::<SocketAddrV4>(){
                self.ip=value.ip().to_string();self.port=value.port().to_string();
            }else if let Ok(value)=canonical.parse::<Ipv4Addr>(){self.ip=value.to_string();}
        }
    }
    fn edit(ui:&mut egui::Ui,text:&mut String,id:egui::Id,limit:usize,dot:bool,hint:&str)->(bool,bool){
        let mut buf=NumericBuffer{text,limit,allow_dot:dot,rejected:false};
        let response=ui.add(egui::TextEdit::singleline(&mut buf).id(id).hint_text(hint).desired_width(if dot{130.}else{80.}));
        let rejected=buf.rejected;
        if rejected{buf.text.clear();}
        (response.changed(),rejected)
    }
    pub(super) fn draw(&mut self,ui:&mut egui::Ui,en:bool,allowed:bool,draft:&str,committed:&str,direct_lan:bool)->Option<Action>{
        let allowed=allowed&&ui.is_enabled()&&ui.input(|i|i.focused);
        if !allowed||ui.input(|i|i.key_pressed(egui::Key::Escape)){self.clear();}
        self.purge(ui.ctx());
        let mode=if direct_lan{Text::AdbSetupCurrentLan}else{Text::AdbSetupCurrentAdb};
        let current=if committed.is_empty(){Text::AdbSetupNone.get(en)}else{committed};
        ui.add(egui::Label::new(format!("{} {current}",mode.get(en))).wrap());
        if direct_lan{ui.small(Text::AdbSetupLanSaveHint.get(en));}
        if draft!=committed{
            let description=if draft.trim().is_empty(){Text::AdbSetupDraftDisable.get(en).to_owned()}
                else if let Some((canonical,_))=exact_adb_target(draft.trim()){format!("{} {canonical}",Text::AdbSetupUnsaved.get(en))}
                else{Text::AdbSetupDraftInvalid.get(en).to_owned()};
            ui.add(egui::Label::new(description).wrap());
            if ui.add_enabled(allowed,egui::Button::new(Text::AdbSetupRevert.get(en)).wrap()).clicked(){
                self.clear();self.purge(ui.ctx());return Some(Action::Revert);
            }
        }
        let was_open=self.open;
        if ui.add_enabled(allowed,egui::Button::new(if self.open{Text::AdbSetupClose.get(en)}else{Text::AdbSetupOpen.get(en)}).wrap()).clicked(){
            if self.open{self.clear();}else{self.open_from(draft);}
            self.purge(ui.ctx());
        }
        if !self.open{return None;}
        ui.group(|ui|{
            ui.add(egui::Label::new(Text::AdbSetupInstructions.get(en)).wrap());
            ui.add(egui::Label::new(Text::AdbSetupPairingWarning.get(en)).wrap());
            let mut changed=false;let mut rejected=false;
            ui.horizontal_wrapped(|ui|{
                ui.label(Text::AdbSetupIp.get(en));let (c,r)=Self::edit(ui,&mut self.ip,ip_id(),15,true,"192.168.1.23");changed|=c;rejected|=r;
            });
            ui.horizontal_wrapped(|ui|{
                ui.label(Text::AdbSetupPort.get(en));let(c,r)=Self::edit(ui,&mut self.port,port_id(),5,false,"37123");changed|=c;rejected|=r;
            });
            if changed{self.rejected=false;}
            if rejected{self.rejected=true;self.purge_editor=true;self.purge(ui.ctx());}
            let parsed=endpoint(&self.ip,&self.port);
            if self.rejected{ui.add(egui::Label::new(Text::AdbSetupInputRejected.get(en)).wrap());}
            else if !self.ip.is_empty()||!self.port.is_empty(){match &parsed{
                Ok(value)=>{ui.add(egui::Label::new(format!("{} {value}",Text::AdbSetupAddressPreview.get(en))).wrap());},
                Err(InputError::Address)=>{ui.small(Text::AdbSetupBadIp.get(en));},
                Err(InputError::Port)=>{ui.small(Text::AdbSetupBadPort.get(en));},
                Err(InputError::Policy)=>{ui.small(Text::AdbSetupBlockedIp.get(en));},
            }}
            ui.small(Text::AdbSetupDraftOnly.get(en));
            if ui.add_enabled(allowed&&was_open&&!self.rejected&&parsed.is_ok(),egui::Button::new(Text::AdbSetupFill.get(en)).wrap()).clicked(){
                let value=parsed.ok()?;self.clear();self.purge(ui.ctx());return Some(Action::Fill(value));
            }
            None
        }).inner
    }
}

#[cfg(test)]mod tests {
    use super::*;
    #[test]fn exact_address_uses_existing_policy_and_rejects_pairing_code(){
        assert_eq!(endpoint("192.0.2.10","42875"),Ok("192.0.2.10:42875".into()));
        assert_eq!(endpoint("192.0.2.10","00371"),Ok("192.0.2.10:371".into()));
        for ip in ["","localhost","::1","192.0.2.256","192.0.2.10:5555","192.0.2.10 "," 192.0.2.10","-s","192.0.2.1\n","192.0.2.1000"]{
            assert_eq!(endpoint(ip,"42875"),Err(InputError::Address),"{ip:?}");
        }
        for ip in ["127.0.0.1","0.1.2.3","224.0.0.1","255.255.255.255","192.168.31.124"]{
            assert_eq!(endpoint(ip,"42875"),Err(InputError::Policy),"{ip}");
        }
        for port in ["","0","65536","123456","+5555","-1","１２３","5555 ","55.55","000000"]{
            assert_eq!(endpoint("192.0.2.10",port),Err(InputError::Port),"{port:?}");
        }
    }
    #[test]fn bounded_numeric_buffer_never_truncates_a_pairing_code_or_invalid_ip(){
        use egui::TextBuffer;
        let mut port="12".to_owned();{
            let mut buf=NumericBuffer{text:&mut port,limit:5,allow_dot:false,rejected:false};
            assert_eq!(buf.insert_text("3456",2),0);assert!(buf.rejected);assert_eq!(buf.as_str(),"12");
            assert_eq!(buf.insert_text("3",2),0); // whole-frame rejection
        }
        let mut ip=String::new();{
            let mut buf=NumericBuffer{text:&mut ip,limit:15,allow_dot:true,rejected:false};
            assert_eq!(buf.insert_text("192.0.2.10:5555",0),0);assert!(buf.rejected);assert!(buf.as_str().is_empty());
        }
        let mut ip=String::new();let mut buf=NumericBuffer{text:&mut ip,limit:15,allow_dot:true,rejected:false};
        assert_eq!(buf.insert_text("123456",0),0);assert!(buf.rejected);assert!(buf.as_str().is_empty());
    }
    struct Harness {ctx:egui::Context,guide:Guide,en:bool,allowed:bool,focused:bool,draft:String,committed:String,direct:bool}
    impl Harness {
        fn new(en:bool)->Self{let ctx=egui::Context::default();ctx.style_mut(|s|s.animation_time=0.0);Self{ctx,guide:Guide::default(),en,allowed:true,focused:true,draft:"USB_TEST".into(),committed:"USB_TEST".into(),direct:false}}
        fn frame(&mut self,events:Vec<egui::Event>)->(egui::FullOutput,Option<Action>){
            let mut action=None;let out=self.ctx.run(egui::RawInput{focused:self.focused,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(320.,800.))),events,..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{action=self.guide.draw(ui,self.en,self.allowed,&self.draft,&self.committed,self.direct);});
            });(out,action)
        }
        fn position(&mut self,needle:&str)->egui::Pos2{
            let (out,action)=self.frame(vec![]);assert_eq!(action,None);
            out.shapes.iter().find_map(|s|match &s.shape{
                egui::Shape::Text(t) if t.galley.text()==needle&&s.clip_rect.contains_rect(t.visual_bounding_rect())=>Some(t.visual_bounding_rect().center()),_=>None,
            }).unwrap_or_else(||panic!("missing actual guide control {needle}"))
        }
        fn click_label(&mut self,label:Text)->Option<Action>{self.click(label.get(self.en))}
        fn click(&mut self,needle:&str)->Option<Action>{
            let p=self.position(needle);let press=|pressed|egui::Event::PointerButton{pos:p,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
            assert_eq!(self.frame(vec![egui::Event::PointerMoved(p),press(true)]).1,None);
            self.frame(vec![press(false)]).1
        }
        fn visible(out:&egui::FullOutput,label:&str)->bool{out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label))}
        fn type_field(&mut self,hint:&str,value:&str){assert_eq!(self.click(hint),None);assert_eq!(self.frame(vec![egui::Event::Text(value.into())]).1,None);}
        fn assert_purged(&mut self){assert!(!self.guide.is_open()&&self.guide.ip.is_empty()&&self.guide.port.is_empty());for id in [ip_id(),port_id()]{assert!(egui::text_edit::TextEditState::load(&self.ctx,id).is_none());}}
    }
    #[test]fn actual_bilingual_guide_fills_only_draft_and_rejects_six_digit_code(){
        for en in [false,true] {
            let mut h=Harness::new(en);assert_eq!(h.click_label(Text::AdbSetupOpen),None);
            let (out,_)=h.frame(vec![]);assert!(Harness::visible(&out,Text::AdbSetupPairingWarning.get(en)));
            h.type_field("192.168.1.23","192.0.2.10");
            assert_eq!(h.click("37123"),None);
            // Actual paste of a pairing code is refused in full, never a
            // truncated five-digit candidate. It is not retained in the form.
            assert_eq!(h.frame(vec![egui::Event::Paste("123456".into())]).1,None);
            assert!(h.guide.port.is_empty()&&h.guide.rejected);
            let (out,_)=h.frame(vec![]);assert!(Harness::visible(&out,Text::AdbSetupInputRejected.get(en)));
            assert!(!Harness::visible(&out,"12345")&&!Harness::visible(&out,"123456"));
            assert_eq!(h.click_label(Text::AdbSetupFill),None);
            h.type_field("37123","42875");
            let (out,action)=h.frame(vec![]);assert_eq!(action,None);
            assert!(Harness::visible(&out,&format!("{} 192.0.2.10:42875",Text::AdbSetupAddressPreview.get(en))));
            // Enter in the guide does not emit a fill/Save action.
            assert_eq!(h.frame(vec![egui::Event::Key{key:egui::Key::Enter,physical_key:Some(egui::Key::Enter),pressed:true,repeat:false,modifiers:egui::Modifiers::NONE}]).1,None);
            for shape in &out.shapes{if let egui::Shape::Text(t)=&shape.shape{assert!(t.visual_bounding_rect().right()<=321.,"guide overflow: {:?}",t.galley.text());}}
            let action=h.click_label(Text::AdbSetupFill);assert_eq!(action,Some(Action::Fill("192.0.2.10:42875".into())));
            assert_eq!(h.draft,"USB_TEST");assert_eq!(h.committed,"USB_TEST");h.assert_purged();
            // Caller may apply the draft intent; the committed endpoint and
            // direct-LAN selection are not part of this action at all.
            if let Some(Action::Fill(value))=action{h.draft=value;}
            assert_eq!(h.click_label(Text::AdbSetupRevert),Some(Action::Revert));
            assert_eq!(h.draft,"192.0.2.10:42875");assert_eq!(h.committed,"USB_TEST");h.assert_purged();
            h.direct=true;let(out,_)=h.frame(vec![]);assert!(Harness::visible(&out,Text::AdbSetupLanSaveHint.get(en)));
        }
    }
    #[test]fn actual_guide_scope_loss_clears_inputs_editor_and_stale_release(){
        for en in [false,true]{
            let mut h=Harness::new(en);h.draft="192.0.2.10:5555".into();
            assert_eq!(h.click_label(Text::AdbSetupOpen),None);assert_eq!((&h.guide.ip[..],&h.guide.port[..]),("192.0.2.10","5555"));
            let p=h.position(Text::AdbSetupFill.get(en));let press=|pressed|egui::Event::PointerButton{pos:p,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
            assert_eq!(h.frame(vec![egui::Event::PointerMoved(p),press(true)]).1,None);
            h.allowed=false;assert_eq!(h.frame(vec![press(false)]).1,None);h.assert_purged();
            assert_eq!(h.click_label(Text::AdbSetupRevert),None); // draft cannot revert while locked
            h.allowed=true;assert_eq!(h.click_label(Text::AdbSetupOpen),None);
            h.focused=false;assert_eq!(h.frame(vec![]).1,None);h.assert_purged();
            h.focused=true;assert_eq!(h.click_label(Text::AdbSetupOpen),None);
            h.guide.clear();h.guide.purge(&h.ctx);h.assert_purged(); // tab/preview/close path
            assert_eq!(h.frame(vec![]).1,None);h.assert_purged();
        }
    }
}
