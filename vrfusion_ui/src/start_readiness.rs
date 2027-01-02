//! Local Start button readiness only. No transport, setting mutation, hardware
//! checks, or launch authority beyond the existing Control Center predicate.
use crate::Text;
use eframe::egui;

#[derive(Clone,Copy)]
pub(super) struct Gates {
    pub exclusive_retirement_blocked:bool,
    pub preview:bool,
    pub update_in_progress:bool,
    pub operation_pending:bool,
    pub h2_busy:bool,
    pub selection_locked:bool,
    pub destination_available:bool,
    pub video_mode_available:bool,
    pub bitrate_valid:bool,
}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
#[repr(u16)]
enum Blocker {
    Preview=1<<0,
    Update=1<<1,
    Operation=1<<2,
    ExclusiveRetirement=1<<3,
    H2=1<<4,
    Selection=1<<5,
    Destination=1<<6,
    VideoMode=1<<7,
    Bitrate=1<<8,
}
impl Blocker {
    // Action priority, independent of the order of the old boolean predicate.
    const ALL:[Self;9]=[Self::Preview,Self::Update,Self::Operation,Self::ExclusiveRetirement,
        Self::H2,Self::Selection,Self::Destination,Self::VideoMode,Self::Bitrate];
    fn label(self)->Text{match self{
        Self::Preview=>Text::StartCheckPreview,
        Self::Update=>Text::StartCheckUpdate,
        Self::Operation=>Text::StartCheckOperation,
        Self::ExclusiveRetirement=>Text::StartCheckExclusive,
        Self::H2=>Text::StartCheckH2,
        Self::Selection=>Text::StartCheckSelection,
        Self::Destination=>Text::StartCheckDestination,
        Self::VideoMode=>Text::StartCheckVideo,
        Self::Bitrate=>Text::StartCheckBitrate,
    }}
    fn check(self)->Text{match self{
        Self::Preview=>Text::StartCheckPreviewHelp,
        Self::Update=>Text::StartCheckUpdateHelp,
        Self::Operation=>Text::StartCheckOperationHelp,
        Self::ExclusiveRetirement=>Text::StartCheckExclusiveHelp,
        Self::H2=>Text::StartCheckH2Help,
        Self::Selection=>Text::StartCheckSelectionHelp,
        Self::Destination=>Text::StartCheckDestinationHelp,
        Self::VideoMode=>Text::StartCheckVideoHelp,
        Self::Bitrate=>Text::StartCheckBitrateHelp,
    }}
}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(super) struct Readiness(u16);
impl Readiness {
    pub(super) fn evaluate(g:Gates)->Self{
        let flags=[(g.preview,Blocker::Preview),(g.update_in_progress,Blocker::Update),
            (g.operation_pending,Blocker::Operation),(g.exclusive_retirement_blocked,Blocker::ExclusiveRetirement),
            (g.h2_busy,Blocker::H2),(g.selection_locked,Blocker::Selection),
            (!g.destination_available,Blocker::Destination),(!g.video_mode_available,Blocker::VideoMode),
            (!g.bitrate_valid,Blocker::Bitrate)];
        Self(flags.into_iter().fold(0,|mask,(blocked,reason)|if blocked {mask|reason as u16}else{mask}))
    }
    pub(super) fn can_start(self)->bool{self.0==0}
    fn blocked(self)->impl Iterator<Item=Blocker>{Blocker::ALL.into_iter().filter(move|r|self.0&(*r as u16)!=0)}
    fn summary(self,en:bool)->String{
        let mut blockers=self.blocked();
        let Some(first)=blockers.next()else{return Text::StartCheckReady.get(en).into();};
        let more=blockers.count();
        if more==0 {first.label().get(en).into()}else{format!("{} +{more}",first.label().get(en))}
    }
    fn tooltip(self,en:bool)->String{
        let mut text=String::new();
        if self.can_start(){text.push_str(Text::StartCheckReady.get(en));}
        else{
            for reason in self.blocked(){
                if !text.is_empty(){text.push('\n');}
                text.push_str(reason.label().get(en));text.push_str(": ");text.push_str(reason.check().get(en));
            }
        }
        text.push_str("\n\n");text.push_str(Text::StartCheckScope.get(en));text
    }
    pub(super) fn start_button(self,ui:&mut egui::Ui,en:bool,button:egui::Button<'_>)->egui::Response{
        let response=ui.add_enabled(self.can_start(),button);
        if self.can_start(){response.on_hover_text(self.tooltip(en))}
        else{response.on_disabled_hover_text(self.tooltip(en))}
    }
    pub(super) fn details_ui(self,ui:&mut egui::Ui,en:bool){
        // Preview already labels the entire Control Center offline. Keep its
        // compact navigation and expose the exact disabled-button tooltip.
        if self.0&(Blocker::Preview as u16)!=0{return;}
        let header=egui::CollapsingHeader::new(self.summary(en)).id_salt("start-readiness-explanation")
            .default_open(false).show(ui,|ui|{
                ui.small(Text::StartCheckScope.get(en));
                for reason in self.blocked(){
                    ui.label(egui::RichText::new(reason.label().get(en)).strong());
                    ui.small(reason.check().get(en));
                }
            });
        let _=header.header_response.on_hover_text(Text::StartCheckScope.get(en));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn gates(flags:u16)->Gates{Gates{
        preview:flags&1!=0,update_in_progress:flags&2!=0,operation_pending:flags&4!=0,
        exclusive_retirement_blocked:flags&8!=0,h2_busy:flags&16!=0,selection_locked:flags&32!=0,
        destination_available:flags&64==0,video_mode_available:flags&128==0,bitrate_valid:flags&256==0,
    }}
    #[test]
    fn exact_old_start_truth_table_and_every_blocker(){
        for flags in 0..512 {
            let g=gates(flags);
            let old=!g.exclusive_retirement_blocked&&!g.preview&&!g.update_in_progress&&!g.operation_pending
                &&!g.h2_busy&&!g.selection_locked&&g.destination_available&&g.video_mode_available&&g.bitrate_valid;
            let r=Readiness::evaluate(g);
            assert_eq!(r.can_start(),old,"flags={flags}");
            assert_eq!(r.0,flags);
            assert_eq!(r.blocked().count(),flags.count_ones() as usize);
        }
    }
    #[test]
    fn all_reasons_have_distinct_actionable_bilingual_explanations(){
        for en in [false,true] {
            for reason in Blocker::ALL {
                let r=Readiness(reason as u16);let tooltip=r.tooltip(en);
                assert_eq!(r.summary(en),reason.label().get(en));
                assert!(tooltip.contains(reason.label().get(en))&&tooltip.contains(reason.check().get(en)));
                assert!(tooltip.contains(Text::StartCheckScope.get(en)));
                for other in Blocker::ALL.into_iter().filter(|v|*v!=reason){
                    assert_ne!(reason.label().get(en),other.label().get(en));
                    assert_ne!(reason.check().get(en),other.check().get(en));
                }
            }
            assert_eq!(Readiness(0).summary(en),Text::StartCheckReady.get(en));
            assert!(Readiness(0).tooltip(en).contains(Text::StartCheckScope.get(en)));
        }
    }
    #[test]
    fn headless_actual_start_click_and_narrow_explanation_refresh(){
        use std::cell::Cell;
        for en in [false,true] {
            let ctx=egui::Context::default();ctx.style_mut(|s|s.animation_time=0.0);
            let dispatched=Cell::new(0usize);
            let width=190.;
            let frame=|r:Readiness,events:Vec<egui::Event>|ctx.run(egui::RawInput{focused:true,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(width,1200.))),events,..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{
                    let b=egui::Button::new(Text::StartVR.get(en)).min_size(egui::vec2(ui.available_width().min(170.),40.));
                    if r.start_button(ui,en,b).clicked(){dispatched.set(dispatched.get()+1);}
                    r.details_ui(ui,en);
                });
            });
            let shown=|output:&egui::FullOutput,needle:&str|output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==needle));
            let click=|r:Readiness,label:&str|{
                let output=frame(r,vec![]);
                let pos=output.shapes.iter().find_map(|s|match &s.shape{
                    egui::Shape::Text(t) if t.galley.text()==label=>Some(t.visual_bounding_rect().center()),_=>None,
                }).expect("actual readiness control visible");
                let event=|pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
                frame(r,vec![egui::Event::PointerMoved(pos),event(true)]);
                frame(r,vec![event(false)]);
                frame(r,vec![egui::Event::PointerGone])
            };
            let blocked=Readiness::evaluate(gates(4|8|16|32|64|128|256));
            let initial=frame(blocked,vec![]);assert!(shown(&initial,&blocked.summary(en)));
            assert!(!shown(&initial,Blocker::H2.check().get(en)));
            click(blocked,Text::StartVR.get(en));assert_eq!(dispatched.get(),0);
            let expanded=click(blocked,&blocked.summary(en));
            for reason in blocked.blocked(){assert!(shown(&expanded,reason.check().get(en)),"missing {reason:?} en={en}");}
            assert!(shown(&expanded,Text::StartCheckScope.get(en)));
            for shape in expanded.shapes.iter(){if let egui::Shape::Text(t)=&shape.shape{
                assert!(t.visual_bounding_rect().right()<=width+1.,"overflow: {:?}",t.galley.text());
            }}
            let ready=Readiness::evaluate(gates(0));let current=frame(ready,vec![]);
            assert!(shown(&current,&ready.summary(en)));assert!(!shown(&current,Blocker::H2.check().get(en)));
            assert!(shown(&current,Text::StartCheckScope.get(en)));
            click(ready,Text::StartVR.get(en));assert_eq!(dispatched.get(),1);
            let preview=Readiness::evaluate(gates(1));let off=frame(preview,vec![]);
            assert!(!shown(&off,&preview.summary(en)));click(preview,Text::StartVR.get(en));assert_eq!(dispatched.get(),1);
        }
    }
}
