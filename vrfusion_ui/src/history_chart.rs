//! Display-only projection of already consented, owner-scoped PC history.
//! No polling, recording, interpolation, or change to the export contract.
use crate::{telemetry::{FrameDeliveryPath,PcObservation},text::Text};
use eframe::egui;
use std::time::{Duration,Instant};

const WINDOW:Duration=Duration::from_secs(60);
#[derive(Clone,Copy,Debug,PartialEq)]
struct Point { age_ms:u64, rate:u32, path:FrameDeliveryPath }
#[derive(Default,Debug)]
struct Chart { points:Vec<Point>, omitted:usize, max_rate:u32 }
impl Chart {
    fn build<'a>(now:Instant,rows:impl IntoIterator<Item=&'a PcObservation>)->Self {
        let mut chart=Self::default();
        for row in rows {
            let Some(age)=now.checked_duration_since(row.received).filter(|age|*age<WINDOW)else{continue;};
            match (row.path,row.publication_rate_millifps) {
                (Some(path),Some(rate)) if rate<=240_000=>{
                    chart.points.push(Point{age_ms:age.as_millis() as u64,rate,path});
                    chart.max_rate=chart.max_rate.max(rate);
                },_=>chart.omitted+=1,
            }
        }
        chart
    }
    fn ceiling(&self)->u32 {if self.max_rate<=60_000{60_000}else if self.max_rate<=120_000{120_000}else{240_000}}
    fn summary(&self,en:bool)->String {
        let Some(min)=self.points.iter().map(|p|p.rate).min()else{return Text::DiagnosticHistoryChartEmpty.get(en).into();};
        let (lo,hi)=(min as f64/1000.,self.max_rate as f64/1000.);
        if en{format!("{} points · {:.1}–{:.1} FPS · {} missing",self.points.len(),lo,hi,self.omitted)}
        else{format!("{} точек · {:.1}–{:.1} FPS · {} без значения",self.points.len(),lo,hi,self.omitted)}
    }
    fn position(&self,point:Point,plot:egui::Rect)->egui::Pos2 {
        egui::pos2(plot.right()-plot.width()*(point.age_ms as f32/60_000.),plot.bottom()-plot.height()*(point.rate as f32/self.ceiling() as f32))
    }
}
const NATIVE:egui::Color32=egui::Color32::from_rgb(89,209,211);
const FFMPEG:egui::Color32=egui::Color32::from_rgb(241,183,83);
pub(super) fn show<'a>(ui:&mut egui::Ui,en:bool,now:Instant,rows:impl IntoIterator<Item=&'a PcObservation>){
    let chart=Chart::build(now,rows);
    ui.label(egui::RichText::new(Text::DiagnosticHistoryChartTitle.get(en)).small().strong());
    ui.label(egui::RichText::new(chart.summary(en)).small());
    if chart.points.is_empty(){return;}
    let width=ui.available_width().min(360.);
    if width<80.{return;}
    let (area,response)=ui.allocate_exact_size(egui::vec2(width,91.),egui::Sense::hover());
    let plot=egui::Rect::from_min_max(area.min+egui::vec2(30.,6.),area.max-egui::vec2(4.,15.));
    let painter=ui.painter_at(area);
    let grid=egui::Stroke::new(1.,ui.visuals().widgets.noninteractive.bg_stroke.color);
    for (fraction,label) in [(0.,"0".into()),(0.5,(chart.ceiling()/2000).to_string()),(1.,(chart.ceiling()/1000).to_string())]{
        let y=plot.bottom()-plot.height()*fraction;
        painter.line_segment([egui::pos2(plot.left(),y),egui::pos2(plot.right(),y)],grid);
        painter.text(egui::pos2(plot.left()-4.,y),egui::Align2::RIGHT_CENTER,label,egui::FontId::proportional(10.),ui.visuals().text_color());
    }
    painter.text(egui::pos2(plot.left(),area.bottom()-1.),egui::Align2::LEFT_BOTTOM,"−60s",egui::FontId::proportional(10.),ui.visuals().text_color());
    painter.text(egui::pos2(plot.right(),area.bottom()-1.),egui::Align2::RIGHT_BOTTOM,if en{"now"}else{"сейчас"},egui::FontId::proportional(10.),ui.visuals().text_color());
    for &point in &chart.points {
        let pos=chart.position(point,plot);
        match point.path {
            FrameDeliveryPath::NativeGpu=>{painter.circle_filled(pos,2.4,NATIVE);},
            FrameDeliveryPath::FFmpeg=>{painter.rect_filled(egui::Rect::from_center_size(pos,egui::vec2(4.5,4.5)),0.,FFMPEG);},
        }
    }
    response.on_hover_text(Text::DiagnosticHistoryChartHint.get(en));
    ui.horizontal_wrapped(|ui|{
        ui.colored_label(NATIVE,"● Native GPU");ui.colored_label(FFMPEG,"■ FFmpeg");
    });
    ui.ctx().request_repaint_after(Duration::from_secs(1));
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(at:Instant,path:Option<FrameDeliveryPath>,rate:Option<u32>)->PcObservation{PcObservation{received:at,path,publication_rate_millifps:rate}}
    #[test]fn actual_receipt_positions_missing_future_and_expiry(){
        let base=Instant::now();let now=base+Duration::from_secs(60);let native=Some(FrameDeliveryPath::NativeGpu);let ff=Some(FrameDeliveryPath::FFmpeg);
        let rows=[row(base,native,Some(60_000)),row(now+Duration::from_secs(1),ff,Some(60_000)),row(base+Duration::from_millis(1),native,Some(60_000)),row(now-Duration::from_secs(12),ff,Some(118_500)),row(now,native,None),row(now,None,Some(120_000)),row(now,native,Some(240_001)),row(now,native,Some(0))];
        let c=Chart::build(now,&rows);assert_eq!(c.points.len(),3);assert_eq!(c.omitted,3);assert_eq!(c.ceiling(),120_000);
        let rect=egui::Rect::from_min_size(egui::pos2(10.,20.),egui::vec2(300.,100.));
        assert!(c.position(c.points[0],rect).x<10.01);assert_eq!(c.position(c.points[1],rect).x,250.);assert_eq!(c.position(c.points[2],rect),rect.right_bottom());
        assert!(c.summary(true).contains("0.0–118.5 FPS"));assert!(c.summary(false).contains("3 без значения"));
        assert!(Chart::build(now,[&rows[0],&rows[1],&rows[4]]).points.is_empty());
    }
    #[test]fn scale_is_bounded_and_zero_is_a_real_value(){
        let at=Instant::now();for (rate,ceil) in [(0,60_000),(60_000,60_000),(60_001,120_000),(120_000,120_000),(120_001,240_000),(240_000,240_000)]{
            let r=row(at,Some(FrameDeliveryPath::NativeGpu),Some(rate));let c=Chart::build(at,[&r]);assert_eq!(c.points.len(),1);assert_eq!(c.ceiling(),ceil);
        }
    }
    #[test]fn headless_narrow_width_renders_discrete_actual_markers(){
        let now=Instant::now();let rows=[row(now,Some(FrameDeliveryPath::NativeGpu),Some(59_000)),row(now-Duration::from_secs(20),Some(FrameDeliveryPath::FFmpeg),Some(30_000))];
        let ctx=egui::Context::default();let output=ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(150.,300.))),..Default::default()},|ctx|{egui::CentralPanel::default().show(ctx,|ui|show(ui,true,now,&rows));});
        assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Circle(c) if c.fill==NATIVE)));
        assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.fill==FFMPEG)));
        assert!(!output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::LineSegment{stroke,..} if stroke.color==eframe::epaint::ColorMode::Solid(NATIVE)||stroke.color==eframe::epaint::ColorMode::Solid(FFMPEG))));
    }
}
