//! Explicit hypothetical constant-axis hold, with no live pose, input, or settings.
use crate::text::Text;
use eframe::egui;

#[derive(Default)]
pub(super) struct Draft {
    open: bool,
    height: i16,
    lean: i16,
    hold_ms: u16,
}

#[derive(Debug,PartialEq)]
struct Offset { height_m: f64, lean_deg: f64 }

// Closed form for a neutral-start constant-axis synthetic trace. The native
// seated preview integrates fresh 50ms samples; no actual sample is acquired.
fn calculate(height:i16,lean:i16,hold_ms:u16)->Option<Offset>{
    if !(-1000..=1000).contains(&height)||!(-1000..=1000).contains(&lean)
        ||hold_ms>2000||hold_ms%50!=0{return None;}
    let axis=|v:i16|if v.abs()<80{0.0}else{f64::from(v)/1000.0};
    let seconds=f64::from(hold_ms)/1000.0;
    Some(Offset{height_m:(axis(height)*0.60*seconds).clamp(-0.55,0.25),
        lean_deg:(axis(lean)*35.0*seconds).clamp(-25.0,25.0)})
}
// Local schematic explanation of the existing 50ms integrator. Integer
// units (micrometers / microdegrees) avoid floating-point ceil drift at
// exact sample boundaries; this never describes real physical movement.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum AxisKind{Height,Lean}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum AxisReport{Neutral,DeadZone,NoHold{limit_ms:u32},Moving{remaining_ms:u32},AtLimit{limit_ms:u32}}

fn axis_report(kind:AxisKind,axis:i16,hold_ms:u16)->Option<AxisReport>{
    if !(-1000..=1000).contains(&axis)||hold_ms>2000||hold_ms%50!=0{return None;}
    if axis==0{return Some(AxisReport::Neutral);}
    let magnitude=u32::from(axis.unsigned_abs());
    if magnitude<80{return Some(AxisReport::DeadZone);}
    // 0.60 m/s x 50 ms = 30 micrometers per permille.
    // 35 deg/s x 50 ms = 1750 microdegrees per permille.
    let (limit,step):(u32,u32)=match kind{
        AxisKind::Height=>(if axis>0{250_000}else{550_000},magnitude*30),
        AxisKind::Lean=>(25_000_000,magnitude*1750),
    };
    let limit_ms=limit.div_ceil(step)*50;
    let elapsed=u32::from(hold_ms);
    Some(if elapsed==0{AxisReport::NoHold{limit_ms}}
        else if elapsed>=limit_ms{AxisReport::AtLimit{limit_ms}}
        else{AxisReport::Moving{remaining_ms:limit_ms-elapsed}})
}

impl AxisReport{
    fn describe(self,en:bool)->String{
        match self{
            Self::Neutral=>if en{"Neutral".into()}else{"Нейтраль".into()},
            Self::DeadZone=>if en{"Dead zone (below 8%)".into()}else{"Мёртвая зона (менее 8%)".into()},
            Self::NoHold{limit_ms}=>if en{format!("No hold; limit at {limit_ms} ms")}else{format!("Нет удержания; предел через {limit_ms} мс")},
            Self::Moving{remaining_ms}=>if en{format!("{remaining_ms} ms to limit")}else{format!("До предела {remaining_ms} мс")},
            Self::AtLimit{limit_ms}=>if en{format!("Limit reached at {limit_ms} ms")}else{format!("Предел достигнут на {limit_ms} мс")},
        }
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Example{Raise,Lower,LeanPositive,LeanNegative}
impl Example{
    fn axes(self)->(i16,i16){
        match self{Self::Raise=>(500,0),Self::Lower=>(-500,0),Self::LeanPositive=>(0,500),Self::LeanNegative=>(0,-500)}
    }
    fn label(self,en:bool)->&'static str{
        match (self,en){
            (Self::Raise,true)=>"Raise 50%",(Self::Raise,false)=>"Поднять 50%",
            (Self::Lower,true)=>"Lower 50%",(Self::Lower,false)=>"Опустить 50%",
            (Self::LeanPositive,true)=>"Lean +50%",(Self::LeanPositive,false)=>"Наклон +50%",
            (Self::LeanNegative,true)=>"Lean -50%",(Self::LeanNegative,false)=>"Наклон -50%",
        }
    }
}

impl Draft {
    pub(super) fn clear(&mut self){*self=Self::default();}
    pub(super) fn reconcile(&mut self,allowed:bool){if !allowed{self.clear();}}
    fn open(&mut self,allowed:bool){self.clear();self.open=allowed;}
    fn current(&self)->Option<Offset>{if self.open{calculate(self.height,self.lean,self.hold_ms)}else{None}}
    fn example(&mut self,allowed:bool,example:Example)->bool{
        self.reconcile(allowed);
        if !self.open{return false;}
        (self.height,self.lean)=example.axes();self.hold_ms=500;true
    }
}
pub(super) fn draw(ui:&mut egui::Ui,en:bool,d:&mut Draft,allowed:bool){
    let allowed=allowed&&ui.is_enabled();d.reconcile(allowed);
    ui.small(Text::SeatedPreviewHelp.get(en));
    if !d.open{
        if ui.add_enabled(allowed,egui::Button::new(Text::MountPreviewOpen.get(en))).clicked(){d.open(allowed);}
        if !allowed{ui.weak(Text::MountPreviewIdle.get(en));}return;
    }
    // Explicit hypothetical examples; no live input, pose or settings.
    ui.small(if en{"Examples (500 ms synthetic hold)"}else{"Примеры (условное удержание 500 мс)"});
    ui.horizontal_wrapped(|ui|{
        for example in [Example::Raise,Example::Lower,Example::LeanPositive,Example::LeanNegative]{
            if ui.button(example.label(en)).clicked(){d.example(allowed,example);}
        }
    });
    ui.horizontal_wrapped(|ui|{ui.label(Text::SeatedPreviewHeightAxis.get(en));ui.add(egui::Slider::new(&mut d.height,-1000..=1000).step_by(10.0));});
    ui.horizontal_wrapped(|ui|{ui.label(Text::SeatedPreviewLeanAxis.get(en));ui.add(egui::Slider::new(&mut d.lean,-1000..=1000).step_by(10.0));});
    ui.horizontal_wrapped(|ui|{ui.label(Text::SeatedPreviewHold.get(en));ui.add(egui::Slider::new(&mut d.hold_ms,0..=2000).step_by(50.0).suffix(" ms"));});
    if let Some(o)=d.current(){
        ui.label(format!("{}: {:+.1} cm | {}: {:+.2}°",Text::SeatedPreviewHeight.get(en),o.height_m*100.0,Text::SeatedPreviewLean.get(en),o.lean_deg));
        // Explain why a slider changes nothing, or why holding longer is
        // clamped. Both the units and elapsed interval are simulated.
        ui.weak(if en{"Simulated limits: height -55...+25 cm, lean +/-25°; 50 ms steps."}else{"Условные пределы: высота -55...+25 см, наклон +/-25°; шаг 50 мс."});
        for (kind,axis,label) in [(AxisKind::Height,d.height,Text::SeatedPreviewHeight),(AxisKind::Lean,d.lean,Text::SeatedPreviewLean)]{
            if let Some(report)=axis_report(kind,axis,d.hold_ms){
                ui.label(format!("{}: {:+.1}% — {}",label.get(en),f32::from(axis)/10.0,report.describe(en)));
            }
        }
        paint(ui,&o);
    }
    ui.horizontal(|ui|{
        if ui.button(Text::SeatedPreviewReset.get(en)).clicked(){d.open(true);}
        if ui.button(Text::MountPreviewClose.get(en)).clicked(){d.clear();}
    });
}
fn paint(ui:&mut egui::Ui,o:&Offset){
    let w=ui.available_width().min(360.0);if !w.is_finite()||w<120.0{return;}
    let(r,_)=ui.allocate_exact_size(egui::vec2(w,166.0),egui::Sense::hover());
    let p=ui.painter_at(r);let base=egui::pos2(r.left()+24.0,r.top()+70.0);
    let shifted=egui::pos2(base.x,base.y-(o.height_m*70.0)as f32);
    let length=(w-50.0).min(100.0);let angle=o.lean_deg.to_radians();
    let tip=shifted+egui::vec2(length*angle.cos()as f32,length*angle.sin()as f32);
    let idle=egui::Color32::from_gray(110);let accent=egui::Color32::from_rgb(73,190,228);
    p.rect_stroke(r.shrink(1.0),6.0,egui::Stroke::new(1.0,idle));
    p.line_segment([base,base+egui::vec2(length,0.0)],egui::Stroke::new(1.0,idle));
    p.circle_stroke(base,4.0,egui::Stroke::new(1.0,idle));
    p.line_segment([base,shifted],egui::Stroke::new(1.0,accent));
    p.line_segment([shifted,tip],egui::Stroke::new(2.5,accent));
    p.circle_filled(shifted,4.0,accent);
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn neutral_and_bounds(){
        assert_eq!(calculate(79,-79,2000),Some(Offset{height_m:0.0,lean_deg:0.0}));
        assert_eq!(calculate(-1000,1000,50),Some(Offset{height_m:-0.03,lean_deg:1.75}));
        assert_eq!(calculate(-1000,1000,2000),Some(Offset{height_m:-0.55,lean_deg:25.0}));
        assert_eq!(calculate(1000,-1000,2000),Some(Offset{height_m:0.25,lean_deg:-25.0}));
        for (h,l,t) in [(1001,0,50),(0,-1001,50),(0,0,2001),(0,0,49)]{assert!(calculate(h,l,t).is_none());}
    }
    #[test]fn simulated_constant_axes_match_step_integrator(){
        for h in [-1000,-500,-80,-79,0,79,80,500,1000]{for l in [-1000,-80,-79,0,79,80,1000]{
            let(mut y,mut a)=(0.0f64,0.0f64);for n in 0..=40{
                let o=calculate(h,l,n*50).unwrap();assert!((o.height_m-y).abs()<1e-12&&(o.lean_deg-a).abs()<1e-12);
                y=(y+if i16::abs(h)>=80{f64::from(h)*0.00003}else{0.0}).clamp(-0.55,0.25);
                a=(a+if i16::abs(l)>=80{f64::from(l)*0.00175}else{0.0}).clamp(-25.0,25.0);
            }
        }}
    }
    #[test]fn axis_status_exact_deadzone_and_asymmetric_limit_samples(){
        use AxisReport::*;
        for kind in [AxisKind::Height,AxisKind::Lean]{
            assert_eq!(axis_report(kind,0,500),Some(Neutral));
            for axis in [-79,-1,1,79]{assert_eq!(axis_report(kind,axis,500),Some(DeadZone));}
            for axis in [-80,80]{assert!(matches!(axis_report(kind,axis,0),Some(NoHold{..})));}
            for (axis,hold) in [(1001,500),(-1001,500),(500,49),(500,2001)]{assert!(axis_report(kind,axis,hold).is_none());}
        }
        assert_eq!(axis_report(AxisKind::Height,1000,0),Some(NoHold{limit_ms:450}));
        assert_eq!(axis_report(AxisKind::Height,1000,400),Some(Moving{remaining_ms:50}));
        assert_eq!(axis_report(AxisKind::Height,1000,450),Some(AtLimit{limit_ms:450}));
        assert_eq!(axis_report(AxisKind::Height,-1000,900),Some(Moving{remaining_ms:50}));
        assert_eq!(axis_report(AxisKind::Height,-1000,950),Some(AtLimit{limit_ms:950}));
        assert_eq!(axis_report(AxisKind::Lean,-1000,700),Some(Moving{remaining_ms:50}));
        assert_eq!(axis_report(AxisKind::Lean,-1000,750),Some(AtLimit{limit_ms:750}));
        assert_eq!(axis_report(AxisKind::Height,80,0),Some(NoHold{limit_ms:5250}));
        // Compare report to the unchanged model at every valid preview tick.
        for axis in [-1000,-500,-80,80,500,1000]{for hold in (0..=2000).step_by(50){
            let o=calculate(axis,axis,hold).unwrap();
            let height_limit=if axis>0{0.25}else{-0.55};
            let lean_limit=if axis>0{25.0}else{-25.0};
            assert_eq!(matches!(axis_report(AxisKind::Height,axis,hold),Some(AtLimit{..})),(o.height_m-height_limit).abs()<1e-12);
            assert_eq!(matches!(axis_report(AxisKind::Lean,axis,hold),Some(AtLimit{..})),(o.lean_deg-lean_limit).abs()<1e-12);
        }}
        assert!(DeadZone.describe(true).contains("8%")&&DeadZone.describe(false).contains("8%"));
        assert!(AtLimit{limit_ms:450}.describe(true).contains("450"));
        assert!(AtLimit{limit_ms:450}.describe(false).contains("450"));
    }
    #[test]fn examples_are_transient_and_explain_one_axis_at_a_time(){
        let mut d=Draft::default();
        assert!(!d.example(true,Example::Raise)&&d.current().is_none());
        d.open(true);
        for (example,height,lean) in [(Example::Raise,0.15,0.0),(Example::Lower,-0.15,0.0),
                (Example::LeanPositive,0.0,8.75),(Example::LeanNegative,0.0,-8.75)]{
            assert!(d.example(true,example));assert_eq!(d.hold_ms,500);
            assert_eq!(d.current(),Some(Offset{height_m:height,lean_deg:lean}));
            assert_ne!(example.label(true),example.label(false));
        }
        assert!(!d.example(false,Example::Raise)&&d.current().is_none());
        d.open(true);assert_eq!(d.current(),Some(Offset{height_m:0.0,lean_deg:0.0}));
    }
    #[test]fn lost_eligibility_clears_actual_card(){let ctx=egui::Context::default();let mut d=Draft::default();d.open(true);assert!(d.example(true,Example::Lower));
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,true,&mut d,false));});
        assert!(d.current().is_none());d.open(true);assert_eq!(d.current(),Some(Offset{height_m:0.0,lean_deg:0.0}));}
}
