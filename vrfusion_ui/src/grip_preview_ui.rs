//! User-operable manual R2 visual draft in Control Center. Layout-only;
//! never reads a physical hand pose or writes settings.
use crate::{grip_preview::{Axis,Draft,Geometry,Hand},text::Text};
use eframe::egui;

pub(super) fn draw(ui:&mut egui::Ui,en:bool,d:&mut Draft,allowed:bool){
    let allowed=allowed&&ui.is_enabled();d.reconcile(allowed);
    ui.label(Text::GripPreviewHelp.get(en));
    if !d.enabled(){
        if ui.add_enabled(allowed,egui::Button::new(Text::GripPreviewOpen.get(en))).clicked(){d.open(allowed);}
        if !allowed{ui.weak(Text::GripPreviewIdle.get(en));}return;
    }
    let mut i=d.input();
    ui.horizontal_wrapped(|ui|{
        ui.selectable_value(&mut i.hand,Hand::Left,Text::GripLeft.get(en));
        ui.selectable_value(&mut i.hand,Hand::Right,Text::GripRight.get(en));
    });
    for (n,label) in ["X","Y","Z"].iter().enumerate(){
        ui.horizontal_wrapped(|ui|{ui.label(*label);ui.add(egui::Slider::new(&mut i.offset_cm[n],-15.0..=15.0).clamping(egui::SliderClamping::Edits).step_by(0.5).suffix(" cm"));});
    }
    ui.horizontal_wrapped(|ui|{
        ui.label(Text::GripAxis.get(en));
        for (axis,name) in [(Axis::X,"X"),(Axis::Y,"Y"),(Axis::Z,"Z")]{ui.selectable_value(&mut i.axis,axis,name);}
        ui.add(egui::Slider::new(&mut i.angle_deg,-30.0..=30.0).step_by(1.0).suffix("°"));
    });
    if !d.edit(allowed,i){return;}
    let Some(budget)=d.offset_budget()else{return;};
    ui.horizontal_wrapped(|ui|{
        if ui.add_enabled(budget.exceeds(),egui::Button::new(if en{"Fit vector to 15 cm"}else{"Уложить вектор в 15 см"})).clicked(){d.fit_offset(allowed);}
        if ui.add_enabled(budget.length_cm>0.0,egui::Button::new(if en{"Zero offset"}else{"Обнулить смещение"})).clicked(){d.zero_offset(allowed);}
    });
    let Some(budget)=d.offset_budget()else{return;};
    let unit=if en{"cm"}else{"см"};
    let title=if en{"Combined offset"}else{"Длина вектора смещения"};
    ui.label(format!("{title}: {:.2} / 15 {unit}",budget.length_cm));
    ui.add(egui::ProgressBar::new((budget.length_cm/15.).clamp(0.,1.) as f32).show_percentage());
    if budget.exceeds(){
        ui.colored_label(egui::Color32::YELLOW,if en{format!("Exceeds draft limit by {:.2} cm; adjust or fit explicitly.",-budget.remaining_cm)}
            else{format!("Превышение предела черновика на {:.2} см; исправь или уложи вектор явно.",-budget.remaining_cm)});
    }else{
        ui.weak(if en{format!("Remaining offset length: {:.2} cm",budget.remaining_cm)}
            else{format!("Остаток длины смещения: {:.2} см",budget.remaining_cm)});
    }
    if let Some(g)=d.geometry(){
        ui.weak(Text::GripAxes.get(en));
        ui.weak(if en{"F = forward · U = up (projected arrows)"}else{"F = вперёд · U = вверх (стрелки в проекции)"});
        let width=ui.available_width().min(132.0);
        ui.horizontal_wrapped(|ui|{for (x,y,label) in [(0,2,"X / Z"),(1,2,"Y / Z"),(0,1,"X / Y")]{projection(ui,&g,x,y,label,width);}});
        ui.label(format!("{}: ({:+.1}, {:+.1}, {:+.1}) cm",Text::GripOffset.get(en),g.offset_cm[0],g.offset_cm[1],g.offset_cm[2]));
    }else{ui.weak(Text::GripOffsetTooLarge.get(en));}
    ui.horizontal_wrapped(|ui|{
        if ui.button(Text::GripReset.get(en)).clicked(){d.open(allowed);}
        if ui.button(Text::GripPreviewClose.get(en)).clicked(){d.clear();}
    });
}

fn projection(ui:&mut egui::Ui,g:&Geometry,x:usize,y:usize,label:&str,width:f32){
    if !width.is_finite()||width<100.0{return;}
    let (r,_)=ui.allocate_exact_size(egui::vec2(width,132.0),egui::Sense::hover());
    let p=ui.painter_at(r);let c=r.center()+egui::vec2(0.,6.);
    let scale=(width.min(r.height())-34.)/48.;
    let neutral=egui::Color32::from_gray(110);
    let accent=egui::Color32::from_rgb(73,190,228);
    let up=egui::Color32::from_rgb(120,210,165);
    p.rect_stroke(r.shrink(1.),6.,egui::Stroke::new(1.0_f32,neutral));
    p.text(r.center_top()+egui::vec2(0.,5.),egui::Align2::CENTER_TOP,label,egui::FontId::proportional(11.),neutral);
    p.line_segment([egui::pos2(r.left()+6.,c.y),egui::pos2(r.right()-6.,c.y)],egui::Stroke::new(1.0_f32,neutral));
    p.line_segment([egui::pos2(c.x,r.top()+20.),egui::pos2(c.x,r.bottom()-6.)],egui::Stroke::new(1.0_f32,neutral));
    let pos=c+egui::vec2(g.offset_cm[x] as f32,-g.offset_cm[y] as f32)*scale;
    p.line_segment([c,pos],egui::Stroke::new(1.5_f32,accent));
    p.circle_filled(c,3.,neutral);p.circle_filled(pos,4.,accent);
    for (v,color,label) in [(g.forward,accent,"F"),(g.up,up,"U")]{
        let delta=egui::vec2(v[x] as f32,-v[y] as f32)*(8.*scale);
        if delta.length_sq()>0.01{
            p.arrow(pos,delta,egui::Stroke::new(2.0_f32,color));
            let tip=pos+delta;
            let unit=delta.normalized();
            let sign=if label=="F"{1.0}else{-1.0};
            p.text(tip+egui::vec2(-unit.y,unit.x)*6.*sign,egui::Align2::CENTER_CENTER,label,egui::FontId::proportional(10.),color);
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn actual_card_retires_when_disabled(){
        let ctx=egui::Context::default();let mut d=Draft::default();assert!(d.open(true));
        let mut i=d.input();i.offset_cm=[15.,-15.,7.];assert!(d.edit(true,i));
        assert!(d.geometry().is_none()&&d.offset_budget().unwrap().exceeds());
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,true,&mut d,true));});
        assert!(d.enabled());assert_eq!(d.input(),i);
        assert!(d.fit_offset(true)&&d.geometry().is_some());
        let exact=d.input();
        // Non-grid-aligned fitted coordinates must survive ordinary render
        // frames: only a user edit rounds a half-centimeter slider value.
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,true,&mut d,true));});
        assert_eq!(d.input(),exact);assert!(d.geometry().is_some());
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,false,&mut d,false));});
        assert!(!d.enabled());assert!(d.geometry().is_none());
    }
}
