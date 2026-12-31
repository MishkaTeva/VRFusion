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
impl Draft {
    pub(super) fn clear(&mut self){*self=Self::default();}
    pub(super) fn reconcile(&mut self,allowed:bool){if !allowed{self.clear();}}
    fn open(&mut self,allowed:bool){self.clear();self.open=allowed;}
    fn current(&self)->Option<Offset>{if self.open{calculate(self.height,self.lean,self.hold_ms)}else{None}}
}
pub(super) fn draw(ui:&mut egui::Ui,en:bool,d:&mut Draft,allowed:bool){
    let allowed=allowed&&ui.is_enabled();d.reconcile(allowed);
    ui.small(Text::SeatedPreviewHelp.get(en));
    if !d.open{
        if ui.add_enabled(allowed,egui::Button::new(Text::MountPreviewOpen.get(en))).clicked(){d.open(allowed);}
        if !allowed{ui.weak(Text::MountPreviewIdle.get(en));}return;
    }
    ui.horizontal_wrapped(|ui|{ui.label(Text::SeatedPreviewHeightAxis.get(en));ui.add(egui::Slider::new(&mut d.height,-1000..=1000).step_by(10.0));});
    ui.horizontal_wrapped(|ui|{ui.label(Text::SeatedPreviewLeanAxis.get(en));ui.add(egui::Slider::new(&mut d.lean,-1000..=1000).step_by(10.0));});
    ui.horizontal_wrapped(|ui|{ui.label(Text::SeatedPreviewHold.get(en));ui.add(egui::Slider::new(&mut d.hold_ms,0..=2000).step_by(50.0).suffix(" ms"));});
    if let Some(o)=d.current(){
        ui.label(format!("{}: {:+.1} cm | {}: {:+.2}°",Text::SeatedPreviewHeight.get(en),o.height_m*100.0,Text::SeatedPreviewLean.get(en),o.lean_deg));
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
    #[test]fn lost_eligibility_clears_actual_card(){let ctx=egui::Context::default();let mut d=Draft::default();d.open(true);d.height=-800;d.hold_ms=500;
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,true,&mut d,false));});
        assert!(d.current().is_none());d.open(true);assert_eq!(d.current(),Some(Offset{height_m:0.0,lean_deg:0.0}));}
}
