//! Explicit visual-only scratch card. Paints the schematic in egui; no
//! send/apply/store action or real measurement source is present.
use crate::{mount_alignment::{Draft,Geometry},text::Text};
use eframe::egui;

pub(crate) fn draw(ui:&mut egui::Ui,en:bool,d:&mut Draft,allowed:bool) {
    let allowed=allowed&&ui.is_enabled();
    d.reconcile(allowed);
    ui.label(Text::MountPreviewHelp.get(en));
    if !d.enabled() {
        if ui.add_enabled(allowed,egui::Button::new(Text::MountPreviewOpen.get(en))).clicked(){d.open(allowed);}
        if !allowed {ui.weak(Text::MountPreviewIdle.get(en));}
        return;
    }
    let (mut pitch,mut disparity)=d.values();
    ui.horizontal_wrapped(|ui|{
        ui.label(Text::MountPitchHypothesis.get(en));
        ui.add(egui::Slider::new(&mut pitch,-10.0..=10.0).step_by(0.5).suffix("°"));
    });
    ui.horizontal_wrapped(|ui|{
        ui.label(Text::MountDisparityHypothesis.get(en));
        ui.add(egui::Slider::new(&mut disparity,-15.0..=15.0).step_by(0.5).suffix(" px"));
    });
    if !d.edit(allowed,pitch,disparity){return;}
    if let Some(g)=d.geometry() {
        ui.weak(Text::MountLocalAxes.get(en));
        paint_pitch(ui,&g);
        ui.weak(Text::MountEyeSchematic.get(en));
        ui.horizontal_wrapped(|ui|{
            ui.label(format!("{}: {:+.2} px",Text::MountLeftEye.get(en),g.left_px));
            ui.label(format!("{}: {:+.2} px",Text::MountRightEye.get(en),g.right_px));
        });
        paint_eyes(ui,&g);
    }
    if ui.button(Text::MountPreviewClose.get(en)).clicked(){d.clear();}
}

fn paint_pitch(ui:&mut egui::Ui,g:&Geometry) {
    let width=ui.available_width().min(360.0);
    if !width.is_finite()||width<120.0{return;}
    let (r,_)=ui.allocate_exact_size(egui::vec2(width,86.0),egui::Sense::hover());
    let painter=ui.painter_at(r);
    let c=egui::pos2(r.left()+24.0,r.center().y);
    let len=width.min(200.0)-42.0;
    let neutral=egui::pos2(c.x+len,c.y);
    let end=egui::pos2(c.x+len*g.forward as f32,c.y-len*g.up as f32);
    let idle=egui::Color32::from_gray(110);
    let accent=egui::Color32::from_rgb(73,190,228);
    painter.rect_stroke(r.shrink(1.0),6.0,egui::Stroke::new(1.0,idle));
    painter.line_segment([c,neutral],egui::Stroke::new(1.0,idle));
    painter.line_segment([c,end],egui::Stroke::new(2.5,accent));
    painter.circle_filled(c,3.0,idle);painter.circle_filled(end,4.0,accent);
}

fn paint_eyes(ui:&mut egui::Ui,g:&Geometry) {
    let width=ui.available_width().min(360.0);
    if !width.is_finite()||width<120.0{return;}
    let (r,_)=ui.allocate_exact_size(egui::vec2(width,116.0),egui::Sense::hover());
    let painter=ui.painter_at(r);
    let idle=egui::Color32::from_gray(110);
    let accent=egui::Color32::from_rgb(73,190,228);
    // Both eyes use the same exaggerated schematic scale, not physical dp.
    let scale=(r.height()-24.0)/15.0;
    let left=egui::Rect::from_min_max(r.min,egui::pos2(r.center().x-3.0,r.bottom())).shrink(1.0);
    let right=egui::Rect::from_min_max(egui::pos2(r.center().x+3.0,r.top()),r.max).shrink(1.0);
    for (eye,delta) in [(left,g.left_px),(right,g.right_px)] {
        painter.rect_stroke(eye,6.0,egui::Stroke::new(1.0,idle));
        let c=eye.center();
        painter.line_segment([egui::pos2(eye.left()+8.0,c.y),egui::pos2(eye.right()-8.0,c.y)],egui::Stroke::new(1.0,idle));
        let marker=egui::pos2(c.x,c.y+delta as f32*scale);
        painter.circle_stroke(marker,4.0,egui::Stroke::new(2.0,accent));
        painter.line_segment([egui::pos2(marker.x-10.0,marker.y),egui::pos2(marker.x+10.0,marker.y)],egui::Stroke::new(2.0,accent));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disabling_real_card_discards_draft_even_without_user_interaction() {
        let ctx=egui::Context::default();
        let mut d=Draft::default();d.open(true);d.edit(true,7.0,-14.5);
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,true,&mut d,true));});
        assert!(d.enabled());assert_eq!(d.values(),(7.0,-14.5));
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,false,&mut d,false));});
        assert!(!d.enabled());assert_eq!(d.values(),(0.0,0.0));
    }
}
