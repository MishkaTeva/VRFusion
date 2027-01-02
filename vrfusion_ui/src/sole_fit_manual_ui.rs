use crate::{sole_fit_manual::{counts,next_missing_band,Draft,Fit,Rejection,ResidualReport,Row,DEPTH_BANDS,MAX_ROWS},text::Text};
use eframe::egui;

fn row_label(row:Row,en:bool)->String{
    format!("{} {} mm · {} {:+} mm · {} {:+} mm · ΔY {:+} mm",Text::SoleFitManualDepth.get(en),row.depth_mm,
        Text::SoleFitManualFoot.get(en),row.foot_y_mm,Text::SoleFitManualFloor.get(en),row.floor_y_mm,row.foot_y_mm-row.floor_y_mm)
}
fn coverage(ui:&mut egui::Ui,en:bool,rows:&[Row]){
    let c=counts(rows);ui.label(format!("{}: {} / {}",Text::FloorFitManualRows.get(en),rows.len(),MAX_ROWS));
    // All four exact bands are visible; advice never assigns a depth or a
    // measured height to the editor. Distinct actual entries remain mandatory.
    for (i,(lo,hi)) in DEPTH_BANDS.into_iter().enumerate(){
        ui.horizontal_wrapped(|ui|{
            ui.label(format!("{lo}–{hi} mm: {} / 2",c[i]));
            ui.small(if c[i]>=2{Text::SoleFitBandReady}else{Text::SoleFitBandNeed}.get(en));
        });
    }
    if let Some(i)=next_missing_band(rows){let(lo,hi)=DEPTH_BANDS[i];
        ui.add(egui::Label::new(egui::RichText::new(format!("{} {lo}–{hi} mm",Text::SoleFitNextBand.get(en))).strong()).wrap());
    }else{ui.small(Text::SoleFitCoverageReady.get(en));}
    ui.small(Text::SoleFitActualDepthOnly.get(en));
}

/// Shared fixed-unit plot: full entered domain on X, ±200 mm on Y, positive
/// vertical difference points up. No fake depth points or extrapolated data.
fn plot_point(rect:egui::Rect,depth:f64,offset:f64)->Option<egui::Pos2>{
    if !depth.is_finite()||!offset.is_finite()||!(1500.0..=3200.0).contains(&depth)||!(-200.0..=200.0).contains(&offset)
        ||!rect.is_finite()||rect.width()<=0.||rect.height()<=0.{return None;}
    let x=rect.left()+rect.width()*((depth-1500.)/1700.) as f32;
    let y=rect.bottom()-rect.height()*((offset+200.)/400.) as f32;
    Some(egui::pos2(x,y))
}
fn paint_plot(ui:&mut egui::Ui,en:bool,rows:&[Row],fit:Option<Fit>,residuals:Option<&ResidualReport>){
    if rows.is_empty(){return;}
    let width=ui.available_width().min(360.);if !width.is_finite()||width<140.{return;}
    ui.add(egui::Label::new(Text::SoleFitPlotHelp.get(en)).wrap());
    ui.small(if fit.is_some(){Text::SoleFitPlotAccepted}else{Text::SoleFitPlotMeasuredOnly}.get(en));
    let (outer,_)=ui.allocate_exact_size(egui::vec2(width,176.),egui::Sense::hover());
    let r=egui::Rect::from_min_max(egui::pos2(outer.left()+32.,outer.top()+13.),egui::pos2(outer.right()-9.,outer.bottom()-23.));
    let painter=ui.painter_at(outer);let grid=egui::Color32::from_gray(96);let labels=ui.visuals().text_color();
    let input=egui::Color32::from_rgb(73,190,228);let curve=egui::Color32::from_rgb(112,201,131);let font=egui::FontId::proportional(10.);
    painter.rect_stroke(r,3.,egui::Stroke::new(1.,grid));
    for depth in [1925.,2350.,2775.]{if let(Some(a),Some(b))=(plot_point(r,depth,-200.),plot_point(r,depth,200.)){painter.line_segment([a,b],egui::Stroke::new(1.,grid));}}
    if let(Some(a),Some(b))=(plot_point(r,1500.,0.),plot_point(r,3200.,0.)){painter.line_segment([a,b],egui::Stroke::new(1.,grid));}
    for (offset,label) in [(200.,"+200"),(0.,"0"),(-200.,"−200")]{if let Some(p)=plot_point(r,1500.,offset){painter.text(egui::pos2(r.left()-3.,p.y),egui::Align2::RIGHT_CENTER,label,font.clone(),labels);}}
    painter.text(egui::pos2(r.left(),r.bottom()+3.),egui::Align2::LEFT_TOP,"1500",font.clone(),labels);
    painter.text(egui::pos2(r.right(),r.bottom()+3.),egui::Align2::RIGHT_TOP,"3200 mm",font,labels);
    // Accepted solver output only: the four actual measured-average knots,
    // then its existing constant-outside envelope, within the measured domain.
    if let Some(f)=fit{
        let depths=[1500.,f.depth_mm[0],f.depth_mm[1],f.depth_mm[2],f.depth_mm[3],3200.];
        let points:Vec<_>=depths.into_iter().filter_map(|z|plot_point(r,z,f.at(z))).collect();
        if points.len()==depths.len(){painter.add(egui::Shape::line(points,egui::Stroke::new(2.,curve)));}
    }
    for (i,row) in rows.iter().enumerate(){
        if let Some(p)=row.offset().and_then(|offset|plot_point(r,row.depth_mm as f64,offset)){
            painter.circle_filled(p,3.,input);
            if residuals.is_some_and(|rr|rr.largest==i&&rr.max_mm>=0.05){painter.circle_stroke(p,6.,egui::Stroke::new(1.5,egui::Color32::YELLOW));}
        }
    }
}

pub(crate) fn draw(ui:&mut egui::Ui,en:bool,d:&mut Draft,allowed:bool){
    let allowed=allowed&&ui.is_enabled()&&ui.input(|i|i.focused);d.reconcile(allowed);
    ui.label(Text::SoleFitManualHelp.get(en));
    if !d.enabled(){if ui.add_enabled(allowed,egui::Button::new(Text::SoleFitManualOpen.get(en))).clicked(){d.open(allowed);}
        if !allowed{ui.weak(Text::FloorFitManualIdle.get(en));}return;}
    ui.weak(Text::SoleFitManualBounds.get(en));
    // New input identity for every added/replaced/cancelled or scope-retired
    // row, so numeric text from a prior entry cannot leak into this one.
    ui.push_id(("sole-measured-entry",d.entry_revision()),|ui|{
        for (label,v,lo,hi) in [(Text::SoleFitManualDepth,&mut d.entry.depth_mm,1500,3200),(Text::SoleFitManualFoot,&mut d.entry.foot_y_mm,-10000,10000),(Text::SoleFitManualFloor,&mut d.entry.floor_y_mm,-10000,10000)]{
            ui.horizontal_wrapped(|ui|{ui.label(label.get(en));if ui.add(egui::DragValue::new(v).range(lo..=hi).speed(1.).suffix(" mm")).changed(){d.confirmed=false;}});
        }
        ui.checkbox(&mut d.confirmed,Text::SoleFitManualConfirmed.get(en));
    });
    let mut return_row=None;
    if let Some(i)=d.editing(){
        ui.add(egui::Label::new(format!("{} {}. {}",Text::SoleFitCorrecting.get(en),i+1,Text::SoleFitOriginalRetained.get(en))).wrap());
        if let Some(&row)=d.rows().get(i){ui.add(egui::Label::new(format!("{} {}",Text::SoleFitOriginalRow.get(en),row_label(row,en))).wrap());}
        if d.confirmed&&!d.can_replace(){ui.weak(Text::SoleFitManualInvalid.get(en));}
        ui.horizontal_wrapped(|ui|{
            if ui.add_enabled(d.can_replace(),egui::Button::new(Text::SoleFitConfirmCorrection.get(en)).wrap()).clicked()&&d.replace(allowed){return_row=Some(i);}
            if ui.add(egui::Button::new(Text::SoleFitCancelCorrection.get(en)).wrap()).clicked()&&d.cancel_edit(allowed){return_row=Some(i);}
        });
    }else{
        if d.confirmed&&!d.can_add(){ui.weak(if d.rows().len()>=MAX_ROWS{Text::FloorFitManualFull}else{Text::SoleFitManualInvalid}.get(en));}
        if ui.add_enabled(d.can_add(),egui::Button::new(Text::FloorFitManualAdd.get(en))).clicked(){d.add(allowed);}
    }
    coverage(ui,en,d.rows());
    let editing=d.editing();let residuals=d.residuals();let mut remove=None;let mut edit=None;
    egui::ScrollArea::vertical().id_salt("sole_manual_points").max_height(240.).animated(return_row.is_none()).show(ui,|ui|{
        for(i,&row)in d.rows().iter().enumerate(){let response=ui.push_id(i,|ui|{
            let label=format!("{}. {}",i+1,row_label(row,en));
            ui.add(egui::Label::new(if editing==Some(i){egui::RichText::new(label).strong()}else{egui::RichText::new(label)}).wrap());
            if let Some(report)=residuals.as_ref(){
                let residual=report.signed_mm[i];let shown=if residual.abs()<0.05{0.}else{residual};
                let label=format!("{} {shown:+.1} mm",Text::SoleFitNumericalResidual.get(en));
                if report.largest==i&&report.max_mm>=0.05{ui.colored_label(egui::Color32::YELLOW,label);}else{ui.small(label);}
            }
            ui.horizontal_wrapped(|ui|{
                if ui.add_enabled(editing.is_none(),egui::Button::new(format!("{} {}",Text::SoleFitEditRow.get(en),i+1)).small()).clicked(){edit=Some(i);}
                if ui.add_enabled(editing.is_none(),egui::Button::new(format!("{} {}",Text::FloorFitManualRemove.get(en),i+1)).small()).clicked(){remove=Some(i);}
            });ui.separator();
        });
        // A confirmed/cancelled correction returns to that exact row once,
        // rather than leaving the list at an unrelated shifted scroll offset.
        if return_row==Some(i){ui.scroll_to_rect_animation(response.response.rect,Some(egui::Align::TOP),egui::style::ScrollAnimation::none());}
        }
    });
    if let Some(i)=edit{d.begin_edit(allowed,i);}else if let Some(i)=remove{d.remove(allowed,i);}
    if ui.add_enabled(d.editing().is_none()&&next_missing_band(d.rows()).is_none(),egui::Button::new(Text::SoleFitManualCalculate.get(en))).clicked(){d.calculate(allowed);}
    let fit=d.result().and_then(Result::ok);let residuals=d.residuals();
    paint_plot(ui,en,d.rows(),fit,residuals.as_ref());
    if let Some(r)=d.result(){match r {
        Ok(f)=>{ui.label(Text::SoleFitManualAccepted.get(en));for i in 0..4{ui.monospace(format!("{:.1} mm → {:+.1} mm",f.depth_mm[i],f.offset_mm[i]));}
            ui.label(format!("RMS {:.1} mm · {} {:.1} mm",f.rms_mm,Text::FloorFitManualMax.get(en),f.max_mm));
            if let Some(report)=residuals.filter(|rr|rr.max_mm>=0.05){
                ui.add(egui::Label::new(format!("{} {}: {:.1} mm. {}",Text::SoleFitLargestResidual.get(en),report.largest+1,report.max_mm,Text::SoleFitRecheck.get(en))).wrap());
            }
        },
        Err(e)=>{ui.colored_label(egui::Color32::YELLOW,match e{Rejection::Invalid=>Text::SoleFitManualInvalid,Rejection::Coverage=>Text::SoleFitManualCoverage,Rejection::Residual=>Text::SoleFitManualResidual}.get(en));}
    }}
    if ui.button(Text::FloorFitManualClose.get(en)).clicked(){d.clear();}
}

#[cfg(test)]mod tests{
    use super::*;
    fn row(depth_mm:i32,delta:i32)->Row{Row{depth_mm,foot_y_mm:1000+delta,floor_y_mm:1000}}
    #[test]fn exact_plot_coordinates_positive_up_and_valid_domain(){
        let r=egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(170.,400.));
        assert_eq!(plot_point(r,1500.,-200.),Some(egui::pos2(0.,400.)));assert_eq!(plot_point(r,3200.,200.),Some(egui::pos2(170.,0.)));
        assert_eq!(plot_point(r,2350.,0.),Some(egui::pos2(85.,200.)));
        for(depth,offset)in [(1499.,0.),(3201.,0.),(2000.,201.),(2000.,-201.),(f64::NAN,0.),(2000.,f64::INFINITY)]{assert!(plot_point(r,depth,offset).is_none());}
    }
    struct Harness{ctx:egui::Context,d:Draft,en:bool,allowed:bool}
    impl Harness{
        fn new(en:bool)->Self{let ctx=egui::Context::default();ctx.style_mut(|s|s.animation_time=0.0);let mut d=Draft::default();d.open(true);Self{ctx,d,en,allowed:true}}
        fn measured(en:bool)->Self{let mut h=Self::new(en);for(depth,delta)in[(1550,0),(1800,10),(2000,5),(2250,12),(2400,8),(2650,7),(2800,10),(3150,10)]{h.d.entry=row(depth,delta);h.d.confirmed=true;assert!(h.d.add(true));}h.d.calculate(true);assert!(h.d.result().unwrap().is_ok());h}
        fn frame(&mut self,events:Vec<egui::Event>)->egui::FullOutput{self.ctx.run(egui::RawInput{focused:true,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(320.,1200.))),events,..Default::default()},|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,self.en,&mut self.d,self.allowed));})}
        fn shown(out:&egui::FullOutput,label:&str)->bool{out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label))}
        fn position(&mut self,label:&str,n:usize)->egui::Pos2{let out=self.frame(vec![]);out.shapes.iter().filter_map(|s|match &s.shape{
            egui::Shape::Text(t) if t.galley.text()==label&&s.clip_rect.contains_rect(t.visual_bounding_rect())=>Some(t.visual_bounding_rect().center()),_=>None,
        }).nth(n).unwrap_or_else(||panic!("actual sole calibration control visible: {label} #{n}; editing={:?}, entry={:?}",self.d.editing(),self.d.entry))}
        fn click(&mut self,label:&str,n:usize){let p=self.position(label,n);let evt=|pressed|egui::Event::PointerButton{pos:p,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};let _=self.frame(vec![egui::Event::PointerMoved(p),evt(true)]);let _=self.frame(vec![evt(false)]);}
        fn button(&mut self,label:Text){self.click(label.get(self.en),0);}
        fn edit_row(&mut self,i:usize){
            let label=format!("{} {}",Text::SoleFitEditRow.get(self.en),i+1);
            let mut out=self.frame(vec![]);
            // Actual list interaction: if a prior Calculate/focus moved the
            // viewport, scroll the measured-row list to the first point.
            let in_view=|o:&egui::FullOutput|o.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label&&s.clip_rect.contains_rect(t.visual_bounding_rect())));
            if !in_view(&out)&&i==0 {
                let prefix=format!("{} ",Text::SoleFitEditRow.get(self.en));
                let p=out.shapes.iter().find_map(|s|match &s.shape{
                    egui::Shape::Text(t) if t.galley.text().starts_with(&prefix)&&s.clip_rect.contains_rect(t.visual_bounding_rect())=>Some(t.visual_bounding_rect().center()),_=>None,
                }).expect("at least one measured-row control visible");
                let _=self.frame(vec![egui::Event::PointerMoved(p)]);
                for _ in 0..3{let _=self.frame(vec![egui::Event::MouseWheel{unit:egui::MouseWheelUnit::Point,delta:egui::vec2(0.,900.),modifiers:egui::Modifiers::NONE}]);}
                for _ in 0..8{out=self.frame(vec![]);if in_view(&out){break;}}
            }
            self.click(&label,0);assert_eq!(self.d.editing(),Some(i));
        }
        fn edit_number(&mut self,label:&str,value:&str){self.click(label,0);let key=|key,modifiers|egui::Event::Key{key,physical_key:Some(key),pressed:true,repeat:false,modifiers};let select=egui::Modifiers{ctrl:true,command:true,..egui::Modifiers::NONE};let _=self.frame(vec![key(egui::Key::A,select),egui::Event::Text(value.into())]);let _=self.frame(vec![key(egui::Key::Enter,egui::Modifiers::NONE)]);}
    }
    #[test]fn actual_narrow_bilingual_coverage_plot_and_only_accepted_curve(){
        for en in [false,true] {
            let mut h=Harness::new(en);let out=h.frame(vec![]);let next=|lo,hi|format!("{} {lo}–{hi} mm",Text::SoleFitNextBand.get(en));
            assert!(Harness::shown(&out,&next(1500,1924)));assert_eq!(h.d.entry,Row::default());assert!(!h.d.confirmed);
            for depth in [1550,1800]{h.d.entry=row(depth,10);h.d.confirmed=true;assert!(h.d.add(true));}
            let out=h.frame(vec![]);assert!(Harness::shown(&out,&next(1926,2349)));assert_eq!(h.d.entry,Row::default());
            for (lo,hi) in DEPTH_BANDS{assert!(Harness::shown(&out,&format!("{lo}–{hi} mm: {} / 2",if lo==1500{2}else{0})));}
            assert!(Harness::shown(&out,Text::SoleFitPlotMeasuredOnly.get(en)));
            let mut h=Harness::measured(en);let out=h.frame(vec![]);
            assert!(Harness::shown(&out,Text::SoleFitCoverageReady.get(en)));assert!(Harness::shown(&out,Text::SoleFitPlotAccepted.get(en)));
            assert!(out.shapes.iter().filter(|s|matches!(&s.shape,egui::Shape::Circle(c) if c.radius==3.)).count()>=8);
            assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Path(p) if p.points.len()==6)));
            for shape in &out.shapes{if let egui::Shape::Text(t)=&shape.shape{assert!(t.visual_bounding_rect().right()<=321.,"sole guide overflow {:?}",t.galley.text());}}
            assert!(h.d.begin_edit(true,7));h.d.entry=row(3150,200);h.d.confirmed=true;assert!(h.d.replace(true));h.d.calculate(true);
            assert_eq!(h.d.result(),Some(Err(Rejection::Residual)));let out=h.frame(vec![]);
            assert!(Harness::shown(&out,Text::SoleFitPlotMeasuredOnly.get(en)));assert!(!Harness::shown(&out,Text::SoleFitPlotAccepted.get(en)));
            assert!(!out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Path(p) if p.points.len()==6)));
        }
    }
    #[test]fn actual_keyboard_correction_keeps_original_until_confirm_and_cancel_preserves_fit(){
        for en in [false,true] {
            let mut h=Harness::measured(en);let original=h.d.rows().to_vec();let original_fit=h.d.result();
            h.edit_row(0);assert_eq!(h.d.editing(),Some(0));assert_eq!(h.d.rows(),original);assert!(h.d.result().is_none());
            h.edit_number("1550 mm","1800");assert_eq!(h.d.entry.depth_mm,1800);assert!(!h.d.confirmed);
            h.button(Text::SoleFitManualConfirmed);assert!(h.d.confirmed&&!h.d.can_replace());h.button(Text::SoleFitConfirmCorrection);assert_eq!(h.d.rows(),original);
            h.edit_number("1800 mm","1600");assert_eq!(h.d.entry.depth_mm,1600);assert!(!h.d.confirmed);
            h.button(Text::SoleFitManualConfirmed);assert!(h.d.can_replace());h.button(Text::SoleFitConfirmCorrection);
            assert!(h.d.editing().is_none()&&h.d.result().is_none());assert_eq!(h.d.rows()[0],row(1600,0));assert_eq!(&h.d.rows()[1..],&original[1..]);
            h.button(Text::SoleFitManualCalculate);let fit=h.d.result();assert!(fit.unwrap().is_ok());assert_ne!(fit,original_fit);
            let corrected=h.d.rows().to_vec();h.edit_row(0);h.edit_number("1600 mm","1650");assert_eq!(h.d.entry.depth_mm,1650);
            h.button(Text::SoleFitCancelCorrection);assert_eq!(h.d.rows(),corrected);assert_eq!(h.d.result(),fit);
            h.edit_row(0);h.edit_number("1600 mm","1660");let revision=h.d.entry_revision();
            h.allowed=false;let _=h.frame(vec![]);assert!(!h.d.enabled()&&h.d.rows().is_empty()&&h.d.editing().is_none());assert_ne!(h.d.entry_revision(),revision);
            h.allowed=true;h.button(Text::SoleFitManualOpen);assert_eq!(h.d.entry,Row::default());assert!(!h.d.confirmed);assert!(h.d.result().is_none());
        }
    }
    #[test]fn actual_card_clears_on_disable(){let ctx=egui::Context::default();let mut d=Draft::default();d.open(true);d.entry.foot_y_mm=10;d.confirmed=true;assert!(d.add(true));
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,true,&mut d,true));});assert_eq!(d.rows().len(),1);
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|draw(ui,false,&mut d,false));});assert!(!d.enabled()&&d.rows().is_empty());}
}
