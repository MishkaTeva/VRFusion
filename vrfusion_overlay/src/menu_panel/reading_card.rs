//! Large-print presentation for the already explicit T5 reading option.
//! Same panel, dimensions, opacity and pointer mapping as the standard menu;
//! no pose/zoom/input/authority or hardware decisions are made here.
use super::{Activity,Canvas,PointerHint,W,H};

const LEFT:isize=24;
const RIGHT:isize=456;
const HEADER_Y:isize=16;
const SEPARATOR_Y:isize=38;
const FOOTER_Y:isize=152;
const WHITE:[u8;3]=[245,249,255];
const CYAN:[u8;3]=[156,217,255];
const MUTED:[u8;3]=[160,185,208];

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct Line{
    x:isize,y:isize,scale:isize,text:&'static str,rgb:[u8;3],
}
impl Line{
    fn width(self)->isize{
        // Five bitmap columns and one advance spacing, no trailing column.
        (self.text.chars().count() as isize*6-1)*self.scale
    }
    #[cfg(test)]
    fn height(self)->isize{7*self.scale}
    fn draw(self,c:&mut Canvas){
        let [r,g,b]=self.rgb;
        c.draw_text(self.x,self.y,self.text,self.scale,r,g,b,255);
    }
}

fn reading_status(activity:Activity)->(&'static str,[u8;3]){
    match activity{
        Activity::Acquiring=>("READ LOCK: WARMUP",[255,219,92]),
        Activity::Following=>("READ LOCK: FOLLOW",CYAN),
        Activity::Ready=>("READ LOCK: READY",WHITE),
        // Explicit reading layout is still available if the existing
        // stabilizer has permanently retired. Never imply lock is active.
        Activity::Retired=>("READ LOCK: UNAVAILABLE",[255,195,90]),
    }
}

fn compact_hint(hint:PointerHint)->Option<&'static str>{
    match hint{
        PointerHint::Off=>None,
        PointerHint::Waiting=>Some("PHONE: WAIT FOR LINK"),
        PointerHint::WaitingFrame=>Some("PHONE: WAIT FOR FRAME"),
        PointerHint::Release=>Some("PHONE: RELEASE TOUCH"),
        PointerHint::Ready=>Some("PHONE: READY - TOUCH PAD"),
        PointerHint::Active=>Some("PHONE: ACTIVE"),
        PointerHint::Offline=>Some("PHONE: OFFLINE - RESTART"),
    }
}

fn layout(activity:Activity,hint:PointerHint)->[Option<Line>;6]{
    let (text,rgb)=reading_status(activity);
    let status=Line{x:0,y:HEADER_Y,scale:2,text,rgb};
    [
        Some(Line{x:LEFT,y:HEADER_Y,scale:2,text:"VRFUSION",rgb:CYAN}),
        Some(Line{x:RIGHT-status.width(),..status}),
        Some(Line{x:LEFT,y:48,scale:3,text:"VIEW ONLY / INPUT PAUSED",rgb:WHITE}),
        Some(Line{x:LEFT,y:79,scale:3,text:"RELEASE BACK + START",rgb:MUTED}),
        Some(Line{x:LEFT,y:110,scale:3,text:"HOLD BOTH TO CLOSE",rgb:MUTED}),
        compact_hint(hint).map(|text|Line{x:LEFT,y:FOOTER_Y,scale:3,text,rgb:hint.color()}),
    ]
}

pub(super) fn render(activity:Activity,hint:PointerHint)->Canvas{
    let mut c=Canvas::new(W,H);
    c.clear(0,0,0,0);
    // Exact original panel silhouette, opacity and accent. Only text layout
    // changes for the already-selected reading mode.
    c.fill_rect(4,4,472,184,15,23,36,246);
    c.fill_rect(4,4,472,4,72,187,255,255);
    c.fill_rect(LEFT,SEPARATOR_Y,432,2,70,91,117,255);
    for line in layout(activity,hint).into_iter().flatten(){line.draw(&mut c);}
    c
}

#[cfg(test)]
mod tests{
    use super::*;
    const ACTIVITIES:[Activity;4]=[Activity::Acquiring,Activity::Following,Activity::Ready,Activity::Retired];
    const HINTS:[PointerHint;7]=[PointerHint::Off,PointerHint::Waiting,PointerHint::WaitingFrame,
        PointerHint::Release,PointerHint::Ready,PointerHint::Active,PointerHint::Offline];

    #[test]
    fn all_large_print_states_fit_actual_pixels_without_overlap(){
        for activity in ACTIVITIES{
            for hint in HINTS{
                let lines:Vec<_>=layout(activity,hint).into_iter().flatten().collect();
                let c=render(activity,hint);
                assert_eq!((c.w,c.h,c.buf.len()),(W,H,W*H*4));
                assert_eq!(lines.len(),if hint==PointerHint::Off{5}else{6});
                for (i,line) in lines.iter().enumerate(){
                    assert!(line.x>=LEFT&&line.x+line.width()<=RIGHT,"clipped {line:?}");
                    assert!(line.y>=8&&line.y+line.height()<=H as isize-4);
                    if i>=2{assert_eq!(line.scale,3);}
                    assert!(line.y+line.height()<=SEPARATOR_Y||line.y>=SEPARATOR_Y+2);
                    for other in &lines[..i]{
                        assert!(line.x+line.width()<=other.x||other.x+other.width()<=line.x||
                            line.y+line.height()<=other.y||other.y+other.height()<=line.y,
                            "overlap {line:?} {other:?}");
                    }
                    // Compare every glyph's actual RGB/alpha with the base
                    // bitmap font drawn independently into a transparent cell.
                    for (n,ch) in line.text.chars().enumerate(){
                        let scale=line.scale as usize;
                        let mut glyph=Canvas::new(6*scale,7*scale);
                        let [r,g,b]=line.rgb;glyph.draw_char(0,0,ch,line.scale,r,g,b,255);
                        if ch!=' '{assert!(glyph.buf.chunks_exact(4).any(|p|p[3]!=0),"missing {ch}");}
                        for y in 0..7*scale{for x in 0..6*scale{
                            let j=(y*6*scale+x)*4;
                            if glyph.buf[j+3]==0{continue;}
                            let k=((line.y as usize+y)*W+line.x as usize+n*6*scale+x)*4;
                            assert_eq!(&c.buf[k..k+4],&glyph.buf[j..j+4]);
                        }}
                    }
                }
                // Outside the old panel was and remains fully transparent.
                for y in 0..H{for x in 0..W{
                    if x<4||x>=W-4||y<4||y>=H-4{
                        let i=(y*W+x)*4;assert_eq!(&c.buf[i..i+4],&[0,0,0,0]);
                    }
                }}
            }
        }
        assert_eq!(reading_status(Activity::Retired).0,"READ LOCK: UNAVAILABLE");
        assert_ne!(compact_hint(PointerHint::WaitingFrame),compact_hint(PointerHint::Release));
        assert_eq!(compact_hint(PointerHint::Ready),Some("PHONE: READY - TOUCH PAD"));
    }

    #[test]
    fn activity_only_changes_header_and_pointer_hint_only_changes_footer(){
        let plain=render(Activity::Acquiring,PointerHint::Off);
        let begin=HEADER_Y as usize*W*4;
        let end=(HEADER_Y as usize+14)*W*4;
        for activity in ACTIVITIES.into_iter().skip(1){
            let next=render(activity,PointerHint::Off);
            assert_eq!(plain.buf[..begin],next.buf[..begin]);
            assert_eq!(plain.buf[end..],next.buf[end..]);
            assert_ne!(plain.buf[begin..end],next.buf[begin..end]);
        }
        let bottom=FOOTER_Y as usize*W*4;
        let after=(FOOTER_Y as usize+21)*W*4;
        for hint in HINTS.into_iter().skip(1){
            let next=render(Activity::Acquiring,hint);
            assert_eq!(plain.buf[..bottom],next.buf[..bottom]);
            assert_eq!(plain.buf[after..],next.buf[after..]);
            assert_ne!(plain.buf[bottom..after],next.buf[bottom..after]);
        }
    }
}
