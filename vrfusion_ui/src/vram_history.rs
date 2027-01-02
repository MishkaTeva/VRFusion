//! Local opt-in view of existing verified native VRAM receipts. No new polling,
//! persistence, exports, or decisions; never join another owner/epoch/route.
use crate::{stage_telemetry::{self,AdviceGap,AdviceReceipt,Session,VramPressure},text::Text};
use eframe::egui;
use std::{collections::VecDeque,sync::Arc};

const WINDOW_MS:u64=60_000;
const MAX_ROWS:usize=60;
const CADENCE_MS:u64=1_000;
const USAGE:egui::Color32=egui::Color32::from_rgb(89,209,211);
const SHRINK:egui::Color32=egui::Color32::from_rgb(241,183,83);
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Row { emitted:u64, usage:u32, shrink:u32 }
#[derive(Default)]
pub(super) struct History {
    scope:Option<Arc<()>>,
    route:Option<u64>,
    floor:u64,
    now:u64,
    last:Option<(u64,u64)>,
    rows:VecDeque<Row>,
    unavailable:bool,
}
impl History {
    fn enabled(&self)->bool { self.scope.is_some() }
    pub(super) fn hide(&mut self){*self=Self::default();}
    fn invalidate(&mut self){self.hide();self.unavailable=true;}
    fn start(&mut self,route:u64,receipt:AdviceReceipt){
        self.hide();
        if route==0||route==u64::MAX||receipt.emitted>receipt.observed_now{self.invalidate();return;}
        self.scope=Some(receipt.scope);self.route=Some(route);self.now=receipt.observed_now;
        self.floor=receipt.observed_now;self.last=Some((receipt.sequence,receipt.emitted));
    }
    fn observe(&mut self,route:Option<u64>,receipt:Result<AdviceReceipt,AdviceGap>){
        if !self.enabled(){return;}
        let Ok(receipt)=receipt else{self.invalidate();return;};
        if self.route!=route||!self.scope.as_ref().is_some_and(|s|Arc::ptr_eq(s,&receipt.scope))
            ||receipt.observed_now<self.now||receipt.emitted>receipt.observed_now {self.invalidate();return;}
        self.now=receipt.observed_now;
        while self.rows.front().is_some_and(|r|self.now-r.emitted>=WINDOW_MS){self.rows.pop_front();}
        let pair=(receipt.sequence,receipt.emitted);
        if self.last==Some(pair){return;}
        if self.last.is_some_and(|(seq,emitted)|pair.0<=seq||pair.1<=emitted){self.invalidate();return;}
        self.last=Some(pair);
        if receipt.emitted<=self.floor||receipt.pressure==VramPressure::Unknown{return;}
        if self.rows.back().is_some_and(|r|receipt.emitted-r.emitted<CADENCE_MS){return;}
        if self.rows.len()==MAX_ROWS{self.rows.pop_front();}
        self.rows.push_back(Row{emitted:receipt.emitted,usage:receipt.usage_pm,shrink:receipt.shrink_pm});
    }
    fn ceiling(&self)->u64{
        let max=self.rows.iter().map(|r|u64::from(r.usage.max(r.shrink))).max().unwrap_or(0).max(1000);
        max.div_ceil(1000)*1000
    }
    fn plot(&self,ui:&mut egui::Ui,en:bool){
        if self.rows.is_empty(){ui.small(Text::VramHistoryWaiting.get(en));return;}
        let Some(last)=self.rows.back()else{return;};
        ui.small(format!("{:.1}% / −{:.1}%",last.usage as f64/10.,last.shrink as f64/10.));
        let width=ui.available_width().min(360.);if width<96.{return;}
        let (area,_)=ui.allocate_exact_size(egui::vec2(width,100.),egui::Sense::hover());
        let plot=egui::Rect::from_min_max(area.min+egui::vec2(38.,8.),area.max-egui::vec2(5.,16.));
        let painter=ui.painter_at(area);let ceiling=self.ceiling();
        for (f,l) in [(0.,"0%".to_owned()),(1.,format!("{}%",ceiling/10))]{
            let y=plot.bottom()-plot.height()*f;
            painter.line_segment([egui::pos2(plot.left(),y),egui::pos2(plot.right(),y)],egui::Stroke::new(1.,ui.visuals().widgets.noninteractive.bg_stroke.color));
            painter.text(egui::pos2(plot.left()-4.,y),egui::Align2::RIGHT_CENTER,l,egui::FontId::proportional(10.),ui.visuals().text_color());
        }
        painter.text(egui::pos2(plot.left(),area.bottom()),egui::Align2::LEFT_BOTTOM,"−60s",egui::FontId::proportional(10.),ui.visuals().text_color());
        painter.text(egui::pos2(plot.right(),area.bottom()),egui::Align2::RIGHT_BOTTOM,if en{"now"}else{"сейчас"},egui::FontId::proportional(10.),ui.visuals().text_color());
        for row in &self.rows{
            let x=plot.right()-plot.width()*(self.now-row.emitted) as f32/WINDOW_MS as f32;
            let y=|v:u32|plot.bottom()-plot.height()*v as f32/ceiling as f32;
            painter.circle_filled(egui::pos2(x,y(row.usage)),2.5,USAGE);
            painter.rect_filled(egui::Rect::from_center_size(egui::pos2(x,y(row.shrink)),egui::vec2(4.,4.)),0.,SHRINK);
        }
        ui.colored_label(USAGE,Text::VramHistoryUsage.get(en));ui.colored_label(SHRINK,Text::VramHistoryShrink.get(en));
    }
    pub(super) fn ui(&mut self,ui:&mut egui::Ui,en:bool,available:bool,owner:Option<&Session>,route:Option<u64>,native:bool){
        self.ui_with_clock(ui,en,available,owner,route,native,stage_telemetry::ticks);
    }
    fn ui_with_clock(&mut self,ui:&mut egui::Ui,en:bool,available:bool,owner:Option<&Session>,route:Option<u64>,native:bool,clock:impl FnOnce()->u64){
        let available=available&&native&&route.is_some_and(|r|r!=0&&r!=u64::MAX)&&owner.is_some();
        if !available{self.hide();}
        let clicked=ui.add_enabled(available,egui::Button::new(if self.enabled(){Text::VramHistoryStop.get(en)}else{Text::VramHistoryStart.get(en)}))
            .on_hover_text(Text::VramHistoryHint.get(en)).on_disabled_hover_text(Text::VramHistoryHint.get(en)).clicked();
        if clicked&&self.enabled(){self.hide();}
        else if available&&(clicked||self.enabled()){
            let receipt=owner.ok_or(AdviceGap::Owner).and_then(|o|o.advice_receipt(clock));
            if clicked{
                match (route,receipt){
                    (Some(route),Ok(receipt))=>self.start(route,receipt),
                    _=>self.invalidate(),
                }
            }else{self.observe(route,receipt);}
        }
        // Intentional stop is not a telemetry failure. Keep genuine loss
        // visible without sampling receipts again until an explicit retry.
        // The inactive entry stays compact on portrait/mobile-width layouts;
        // detailed explanation and legend belong to the opted-in graph.
        if self.enabled(){
            ui.label(egui::RichText::new(Text::VramHistoryTitle.get(en)).strong());
            self.plot(ui,en);ui.small(Text::VramHistoryHint.get(en));
        }else if !available||self.unavailable{ui.small(Text::VramHistoryUnavailable.get(en));}
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn receipt(scope:&Arc<()>,seq:u64,emitted:u64,now:u64,pressure:VramPressure,usage:u32,shrink:u32)->AdviceReceipt{
        AdviceReceipt{scope:scope.clone(),sequence:seq,emitted,observed_now:now,pressure,usage_pm:usage,shrink_pm:shrink}
    }
    #[test]fn no_backfill_duplicate_unknown_or_cross_owner(){
        let scope=Arc::new(());let other=Arc::new(());let mut h=History::default();
        h.start(7,receipt(&scope,1,100,150,VramPressure::Normal,10,5));
        h.observe(Some(7),Ok(receipt(&scope,2,140,170,VramPressure::Normal,20,5)));assert!(h.rows.is_empty());
        h.observe(Some(7),Ok(receipt(&scope,3,200,210,VramPressure::Unknown,0,0)));assert!(h.rows.is_empty());
        h.observe(Some(7),Ok(receipt(&scope,4,300,310,VramPressure::Normal,0,0)));assert_eq!(h.rows.len(),1);
        h.observe(Some(7),Ok(receipt(&scope,4,300,500,VramPressure::Normal,0,0)));assert_eq!(h.rows.len(),1);
        h.observe(Some(7),Ok(receipt(&scope,5,700,710,VramPressure::High,950,10)));assert_eq!(h.rows.len(),1);
        h.observe(Some(7),Ok(receipt(&scope,6,1300,1310,VramPressure::OverBudget,1550,100)));assert_eq!(h.rows.len(),2);assert_eq!(h.ceiling(),2000);
        h.observe(Some(7),Ok(receipt(&other,7,2300,2310,VramPressure::High,990,100)));assert!(!h.enabled());assert!(h.rows.is_empty());
    }
    #[test]fn expiry_bound_route_and_clock_failure_clear(){
        let scope=Arc::new(());let mut h=History::default();h.start(7,receipt(&scope,1,100,100,VramPressure::Normal,1,1));
        for i in 1..=90{let t=1000*i+100;h.observe(Some(7),Ok(receipt(&scope,i+1,t,t,VramPressure::Normal,100,1)));}
        assert_eq!(h.rows.len(),60);assert_eq!(h.rows.front().unwrap().emitted,31_100);
        h.observe(Some(8),Ok(receipt(&scope,92,91_100,91_100,VramPressure::Normal,100,1)));assert!(!h.enabled());
        h.start(7,receipt(&scope,1,200,200,VramPressure::Normal,1,1));h.observe(Some(7),Ok(receipt(&scope,2,200,199,VramPressure::Normal,1,1)));assert!(h.rows.is_empty());assert!(!h.enabled());
        h.start(7,receipt(&scope,1,200,200,VramPressure::Normal,1,1));h.observe(Some(7),Err(AdviceGap::Stale));assert!(!h.enabled());
    }
    struct Headless {
        ctx:egui::Context,
        history:History,
        owner:Option<Session>,
        route:Option<u64>,
        available:bool,
        native:bool,
        now:u64,
        reads:usize,
    }
    impl Headless {
        fn new()->Self{
            let owner=Session::default();
            owner.record("VRFUSION_STAGE_OWNER_V1 ff 2",1000);
            owner.record("VRFUSION_VRAM_V2 ff 2 1 1000 normal 100 0 0 0 END_VRAM",1000);
            Self{ctx:egui::Context::default(),history:History::default(),owner:Some(owner),route:Some(7),available:true,native:true,now:1000,reads:0}
        }
        fn frame(&mut self,events:Vec<egui::Event>)->egui::FullOutput{
            let Self{ctx,history,owner,route,available,native,now,reads}=self;
            ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(600.,600.))),events,..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|history.ui_with_clock(ui,true,*available,owner.as_ref(),*route,*native,||{*reads+=1;*now}));
            })
        }
        fn click(&mut self,label:Text)->(egui::FullOutput,usize){
            let output=self.frame(vec![]);
            let pos=output.shapes.iter().find_map(|s|match &s.shape{
                egui::Shape::Text(t) if t.galley.text()==label.get(true)=>Some(t.visual_bounding_rect().center()),_=>None,
            }).expect("actual VRAM control visible");
            let press=|pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
            self.frame(vec![egui::Event::PointerMoved(pos),press(true)]);
            let before_release=self.reads;
            (self.frame(vec![press(false)]),before_release)
        }
        fn next(&mut self,epoch:u64,sequence:u64){
            self.now+=1000;
            self.owner.as_ref().unwrap().record(&format!("VRFUSION_VRAM_V2 ff {epoch} {sequence} {} high 950 120 1 1 END_VRAM",self.now),self.now);
        }
    }
    fn shown(out:&egui::FullOutput,text:Text)->bool{
        out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==text.get(true)))
    }
    fn has_measurements(out:&egui::FullOutput)->bool{
        out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Circle(c) if c.fill==USAGE))&&
        out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.fill==SHRINK))
    }
    #[test]fn real_controls_opt_in_without_backfill_stop_without_error_or_reads(){
        let mut f=Headless::new();
        let off=f.frame(vec![]);assert!(shown(&off,Text::VramHistoryStart));assert_eq!(f.reads,0);
        assert!(!shown(&off,Text::VramHistoryTitle));assert!(!shown(&off,Text::VramHistoryHint));
        let (started,before)=f.click(Text::VramHistoryStart);
        assert_eq!(f.reads,before+1);assert!(f.history.enabled());assert!(f.history.rows.is_empty());
        assert!(shown(&started,Text::VramHistoryWaiting));assert!(shown(&started,Text::VramHistoryTitle));
        assert!(shown(&started,Text::VramHistoryHint));assert!(!has_measurements(&started));
        f.next(2,2);assert!(has_measurements(&f.frame(vec![])));assert_eq!(f.history.rows.len(),1);
        let (stopped,before)=f.click(Text::VramHistoryStop);
        assert_eq!(f.reads,before);assert!(!f.history.enabled());assert!(f.history.rows.is_empty());
        assert!(!shown(&stopped,Text::VramHistoryUnavailable));assert!(!has_measurements(&stopped));
        let off=f.frame(vec![]);assert!(shown(&off,Text::VramHistoryStart));
        assert!(!shown(&off,Text::VramHistoryUnavailable));assert_eq!(f.reads,before);
        // Re-enable consent creates a new floor; the previous plotted receipt
        // must never appear automatically after the user cleared it.
        assert!(shown(&f.click(Text::VramHistoryStart).0,Text::VramHistoryWaiting));
        assert!(f.history.rows.is_empty());
    }
    #[test]fn real_controls_clear_on_gate_route_epoch_and_owner_loss_without_auto_restart(){
        let mut f=Headless::new();
        f.click(Text::VramHistoryStart);f.next(2,2);f.frame(vec![]);assert_eq!(f.history.rows.len(),1);
        // The dashboard passes false on focus loss, close or update activity.
        f.available=false;let before=f.reads;
        let unavailable=f.frame(vec![]);assert!(shown(&unavailable,Text::VramHistoryUnavailable));
        assert!(!has_measurements(&unavailable));assert!(!f.history.enabled());assert!(f.history.rows.is_empty());
        f.available=true;f.frame(vec![]);assert_eq!(f.reads,before);assert!(!f.history.enabled());
        f.click(Text::VramHistoryStart);f.next(2,3);f.frame(vec![]);assert_eq!(f.history.rows.len(),1);
        f.route=Some(8);let lost=f.frame(vec![]);assert!(shown(&lost,Text::VramHistoryUnavailable));assert!(!f.history.enabled());
        let before=f.reads;assert!(shown(&f.frame(vec![]),Text::VramHistoryUnavailable));assert_eq!(f.reads,before);
        f.click(Text::VramHistoryStart);f.next(2,4);f.frame(vec![]);assert_eq!(f.history.rows.len(),1);
        // Even a new valid receipt with the same route cannot revive a new
        // producer epoch without explicit opt-in.
        f.owner.as_ref().unwrap().record("VRFUSION_STAGE_EPOCH_V1 ff 4",f.now);
        f.next(4,5);assert!(shown(&f.frame(vec![]),Text::VramHistoryUnavailable));assert!(!f.history.enabled());
        f.click(Text::VramHistoryStart);f.next(4,6);f.frame(vec![]);assert_eq!(f.history.rows.len(),1);
        let previous=f.owner.take().unwrap();previous.finish(stage_telemetry::OwnedExit::Clean);
        let before=f.reads;assert!(shown(&f.frame(vec![]),Text::VramHistoryUnavailable));
        assert_eq!(f.reads,before);assert!(f.history.rows.is_empty());assert!(!f.history.enabled());
        f.owner=Some(Session::default());f.native=false;f.frame(vec![]);assert_eq!(f.reads,before);
        f.native=true;f.route=Some(u64::MAX);
        assert!(shown(&f.frame(vec![]),Text::VramHistoryUnavailable));assert_eq!(f.reads,before);
        f.route=Some(8);let (failed,before)=f.click(Text::VramHistoryStart);
        assert!(shown(&failed,Text::VramHistoryUnavailable));assert!(!f.history.enabled());assert_eq!(f.reads,before+1);
        let before=f.reads;f.frame(vec![]);assert_eq!(f.reads,before);
    }
    #[test]fn headless_narrow_plot_has_both_measurements(){
        let scope=Arc::new(());let mut h=History::default();h.start(7,receipt(&scope,1,100,100,VramPressure::Normal,1,1));h.observe(Some(7),Ok(receipt(&scope,2,1100,1100,VramPressure::OverBudget,1200,120)));
        let ctx=egui::Context::default();let output=ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(150.,300.))),..Default::default()},|ctx|{egui::CentralPanel::default().show(ctx,|ui|h.plot(ui,true));});
        assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Circle(c) if c.fill==USAGE)));
        assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.fill==SHRINK)));
    }
}
