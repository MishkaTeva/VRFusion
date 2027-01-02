//! Actual manual R7 calculator card; no runtime connection, sensor sampling,
//! file, clipboard, setting, or calibration write.
use crate::{floor_fit_manual::{Draft,Rejection,ResidualReport,MAX_ROWS,RMS_LIMIT_M,MAX_RESIDUAL_M},text::Text};
use eframe::egui;

pub(crate) fn draw(ui:&mut egui::Ui,en:bool,d:&mut Draft,allowed:bool){
    let allowed=allowed&&ui.is_enabled();d.reconcile(allowed);
    ui.label(Text::FloorFitManualHelp.get(en));
    if !d.enabled(){
        if ui.add_enabled(allowed,egui::Button::new(Text::FloorFitManualOpen.get(en))).clicked(){d.open(allowed);}
        if !allowed{ui.weak(Text::FloorFitManualIdle.get(en));}return;
    }
    ui.weak(Text::FloorFitManualAxes.get(en));
    ui.horizontal_wrapped(|ui|{for (i,axis) in ["X","Y","Z"].iter().enumerate(){
        ui.label(*axis);if ui.add(egui::DragValue::new(&mut d.entry[i]).range(-10000..=10000).speed(1.).suffix(" mm")).changed(){d.confirmed=false;}
    }});
    ui.checkbox(&mut d.confirmed,Text::FloorFitManualConfirm.get(en));
    if let Some(i)=d.editing(){
        ui.weak(if en{format!("Correcting point {}. The original remains until you confirm.",i+1)}else{format!("Исправление точки {}. Исходная точка остаётся до подтверждения.",i+1)});
        if d.confirmed&&!d.can_replace(){ui.weak(Text::FloorFitManualInvalid.get(en));}
        ui.horizontal_wrapped(|ui|{
            if ui.add_enabled(d.can_replace(),egui::Button::new(if en{"Confirm correction"}else{"Подтвердить исправление"})).clicked(){d.replace(allowed);}
            if ui.button(if en{"Cancel correction"}else{"Отменить исправление"}).clicked(){d.cancel_edit(allowed);}
        });
    }else{
        if d.confirmed&&!d.can_add(){ui.weak(if d.points().len()>=MAX_ROWS{Text::FloorFitManualFull}else{Text::FloorFitManualInvalid}.get(en));}
        if ui.add_enabled(d.can_add(),egui::Button::new(Text::FloorFitManualAdd.get(en))).clicked(){d.add(allowed);}
    }
    ui.label(format!("{}: {} / {}",Text::FloorFitManualRows.get(en),d.points().len(),MAX_ROWS));
    paint_footprint(ui,en,d.points(),d.residuals());
    if let Some(report)=d.residuals(){
        let provisional=matches!(d.result(),Some(Err(Rejection::Residual)));
        ui.weak(if provisional{
            if en{"Rejected candidate: vertical disagreement only, not a usable floor."}else{"Отклонённая плоскость: только вертикальные отклонения, не готовая калибровка."}
        }else if en{"Vertical disagreement with the fitted manual plane."}else{"Вертикальные отклонения от рассчитанной ручной плоскости."});
        ui.label(format!("RMS {:.1} / {:.0} mm · {} {:.1} / {:.0} mm",
            report.rms_mm,RMS_LIMIT_M*1000.,Text::FloorFitManualMax.get(en),report.max_mm,MAX_RESIDUAL_M*1000.));
        if report.max_mm>=0.05{
            ui.label(if en{format!("Largest disagreement: point {}. Recheck; not proof of an incorrect measurement.",report.largest+1)}
                else{format!("Наибольшее отклонение: точка {}. Перепроверь, это не доказательство ошибки измерения.",report.largest+1)});
        }
    }
    let mut remove=None;let mut edit=None;let editing=d.editing();
    egui::ScrollArea::both().id_salt("floor_manual_points").max_height(172.).show(ui,|ui|{
        egui::Grid::new("floor_manual_grid").striped(true).show(ui,|ui|{
            for (i,p) in d.points().iter().enumerate(){let row=format!("{:2}.  X {:+}  Y {:+}  Z {:+}",i+1,p[0],p[1],p[2]);if editing==Some(i){ui.label(egui::RichText::new(row).strong());}else{ui.label(row);}
                if let Some(report)=d.residuals(){
                    let residual=report.signed_mm.get(i).copied().unwrap_or(f64::NAN);
                    let label=residual_label(residual,en);
                    if i==report.largest&&report.max_mm>=0.05{ui.colored_label(egui::Color32::YELLOW,label);}
                    else{ui.monospace(label);}
                }
                if ui.add_enabled(editing.is_none(),egui::Button::new(if en{"Edit"}else{"Исправить"}).small()).clicked(){edit=Some(i);}
                if ui.add_enabled(editing.is_none(),egui::Button::new(Text::FloorFitManualRemove.get(en)).small()).clicked(){remove=Some(i);}ui.end_row();}
        });
    });
    if let Some(i)=edit{d.begin_edit(allowed,i);}else if let Some(i)=remove{d.remove(allowed,i);}
    if ui.add_enabled(d.editing().is_none()&&d.points().len()>=4,egui::Button::new(Text::FloorFitManualCalculate.get(en))).clicked(){d.calculate(allowed);}
    if let Some(r)=d.result().filter(|_|d.editing().is_none()){match r {
        Ok(f)=>{
            ui.label(Text::FloorFitManualAccepted.get(en));
            ui.monospace(format!("Y = {:+.5} X {:+.5} Z {:+.5} m",f.slope_x,f.slope_z,f.offset_m));
            ui.label(format!("{}: {:.2}° · RMS {:.1} mm · {} {:.1} mm",Text::FloorFitManualTilt.get(en),f.tilt_deg,f.rms_m*1000.,Text::FloorFitManualMax.get(en),f.max_m*1000.));
            ui.label(format!("{}: {:.1} mm",Text::FloorFitManualSpread.get(en),f.spread_m*1000.));
        },
        Err(e)=>{ui.colored_label(egui::Color32::YELLOW,match e{Rejection::TooFew=>Text::FloorFitManualTooFew,Rejection::Geometry=>Text::FloorFitManualGeometry,Rejection::Tilt=>Text::FloorFitManualTiltRejected,Rejection::Residual=>Text::FloorFitManualResidual,Rejection::Invalid=>Text::FloorFitManualInvalid}.get(en));}
    }}
    if ui.button(Text::FloorFitManualClose.get(en)).clicked(){d.clear();}
}

fn residual_label(mm:f64,en:bool)->String{
    if !mm.is_finite(){return "—".into();}
    let shown=if mm.abs()<0.05{0.0}else{mm};
    format!("ΔY {shown:+.1} {}",if en{"mm"}else{"мм"})
}

// Center the measured X/Z footprint, preserving one scale for both axes.
// Collinear and single-point input remains visible; a narrow footprint is
// not inflated into a convincing-looking floor. This is not a room boundary.
fn footprint(points:&[[i32;3]],rect:egui::Rect)->Option<Vec<egui::Pos2>>{
    if points.is_empty()||points.len()>MAX_ROWS||![rect.min.x,rect.min.y,rect.max.x,rect.max.y].iter().all(|v|v.is_finite())||rect.width()<=0.||rect.height()<=0.{return None;}
    let mut lo=[f64::INFINITY;2];let mut hi=[f64::NEG_INFINITY;2];
    for p in points{
        for (i,v) in [f64::from(p[0]),f64::from(p[2])].into_iter().enumerate(){
            lo[i]=lo[i].min(v);hi[i]=hi[i].max(v);
        }
    }
    let span=[hi[0]-lo[0],hi[1]-lo[1]];
    let sx=if span[0]>0.{f64::from(rect.width())/span[0]}else{f64::INFINITY};
    let sz=if span[1]>0.{f64::from(rect.height())/span[1]}else{f64::INFINITY};
    let scale=sx.min(sz);
    let scale=if scale.is_finite(){scale}else{1.};
    let center=rect.center();
    let mapped=points.iter().map(|p|{
        let x=(f64::from(p[0])-(lo[0]+hi[0])*0.5)*scale;
        let z=(f64::from(p[2])-(lo[1]+hi[1])*0.5)*scale;
        // Correct at most pixel-level f32 rounding at the rectangle edge.
        egui::pos2((center.x+x as f32).clamp(rect.left(),rect.right()),
                   (center.y+z as f32).clamp(rect.top(),rect.bottom()))
    }).collect();
    Some(mapped)
}

fn paint_footprint(ui:&mut egui::Ui,en:bool,points:&[[i32;3]],report:Option<&ResidualReport>){
    let width=ui.available_width().min(360.);
    if points.is_empty()||!width.is_finite()||width<120.{return;}
    ui.weak(if en{"Entered X/Z points (same scale, +X right, +Z down). Schematic, not a room map."}
        else{"Введённые точки X/Z (единый масштаб, +X вправо, +Z вниз). Схема, не карта комнаты."});
    let (outer,_)=ui.allocate_exact_size(egui::vec2(width,176.),egui::Sense::hover());
    let inner=outer.shrink(22.);
    let Some(mapped)=footprint(points,inner)else{return;};
    let p=ui.painter_at(outer);
    let border=egui::Color32::from_gray(110);
    let accent=egui::Color32::from_rgb(73,190,228);
    p.rect_stroke(outer.shrink(1.),6.,egui::Stroke::new(1.0_f32,border));
    for (i,pos) in mapped.into_iter().enumerate(){
        let worst=report.is_some_and(|r|r.largest==i&&r.max_mm>=0.05);
        let color=if worst{egui::Color32::YELLOW}else{accent};
        p.circle_filled(pos,4.,color);
        if worst{p.circle_stroke(pos,7.,egui::Stroke::new(1.5_f32,color));}
        p.text(pos+egui::vec2(6.,-5.),egui::Align2::LEFT_CENTER,(i+1).to_string(),egui::FontId::proportional(11.),color);
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn footprint_preserves_equal_axis_scale_and_keeps_collinear_points(){
        let r=egui::Rect::from_min_max(egui::pos2(10.,20.),egui::pos2(210.,120.));
        let points=[[0,0,0],[1000,0,0],[0,0,1000],[1000,0,1000]];
        let map=footprint(&points,r).unwrap();
        assert_eq!(map.len(),4);assert_eq!(map[1].x-map[0].x,map[2].y-map[0].y);
        assert!(map.iter().all(|&p|r.contains(p)));
        let collinear=footprint(&[[-10000,0,0],[0,200,0],[10000,0,0]],r).unwrap();
        assert_eq!(collinear[0].y,collinear[2].y);
        assert!(collinear.iter().all(|&p|r.contains(p)));
        assert_eq!(footprint(&[[7,7,-4]],r).unwrap(),[r.center()]);
        assert!(footprint(&[],r).is_none());
        assert!(footprint(&points,egui::Rect::NOTHING).is_none());
        assert_eq!(residual_label(-0.02,true),"ΔY +0.0 mm");
        assert_eq!(residual_label(-12.2,false),"ΔY -12.2 мм");
        assert_eq!(residual_label(f64::NAN,true),"—");
    }
    #[test]fn actual_card_retires_manual_points(){
        let ctx=egui::Context::default();let mut d=Draft::default();d.open(true);
        for p in [[-1000,0,-1000],[1000,0,-1000],[-1000,0,1000],[1000,0,1000],[0,200,0]]{d.entry=p;d.confirmed=true;assert!(d.add(true));}
        d.calculate(true);
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,true,&mut d,true));});
        assert_eq!(d.points().len(),5);assert_eq!(d.residuals().unwrap().largest,4);
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,false,&mut d,false));});
        assert!(!d.enabled()&&d.points().is_empty()&&d.residuals().is_none());
    }
}
