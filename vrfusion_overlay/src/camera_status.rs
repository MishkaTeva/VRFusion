//! A camera overlay card describes absence of a *presented* current image,
//! not a diagnosis of the sensor or the age of physical capture.
use super::{Canvas,CAM_W,CAM_H,radar::CAMERA_MAX_AGE};
use std::time::Instant;

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(super) enum MissingImage { FirstFrame, FreshFrame, ExpiredReceipt }

impl MissingImage {
    pub(super) fn observe(enabled:Instant,receipt:Option<Instant>,now:Instant)->Option<Self>{
        // An explicitly enabled camera gets one receipt-TTL startup grace.
        if now.checked_duration_since(enabled)?<CAMERA_MAX_AGE{return None;}
        match receipt{
            None=>Some(Self::FirstFrame),
            Some(received) if received>=enabled=>{
                Some(if now.checked_duration_since(received)?<CAMERA_MAX_AGE{
                    Self::FreshFrame
                }else{Self::ExpiredReceipt})
            }
            _=>None,
        }
    }

    fn reason(self)->(&'static str,&'static str){
        match self{
            Self::FirstFrame=>("WAITING FOR FIRST FRAME","ЖДЁМ ПЕРВЫЙ КАДР"),
            Self::FreshFrame=>("WAITING FOR FRESH FRAME","ЖДЁМ НОВЫЙ КАДР"),
            Self::ExpiredReceipt=>("LAST RECEIPT EXPIRED","КАДР УСТАРЕЛ"),
        }
    }
}

const HEADER:&str="VRFUSION KINECT";
const TITLE_EN:&str="CAMERA NOT LIVE";
const TITLE_RU:&str="НЕТ ВИДЕО С КАМЕРЫ";
const HINT_EN:&str="CHECK KINECT SETUP";
const HINT_RU:&str="ПРОВЕРЬ KINECT";
const BG:[u8;3]=[16,22,32];
const TITLE:[u8;3]=[255,195,90];
const REASON:[u8;3]=[236,244,252];
const HINT:[u8;3]=[150,185,215];

// Only the few Cyrillic glyphs used by this card; use the existing ASCII
// font for identical shapes. Rows are five bits, most significant at left.
fn russian_glyph(ch:char)->Option<[u8;7]>{
    Some(match ch{
        'Д'=>[0b01110,0b01010,0b01010,0b01010,0b10010,0b11111,0b10001],
        'Ё'=>[0b01010,0b00000,0b11111,0b10000,0b11110,0b10000,0b11111],
        'Ж'=>[0b10101,0b10101,0b01110,0b00100,0b01110,0b10101,0b10101],
        'И'=>[0b10001,0b10001,0b10011,0b10101,0b11001,0b10001,0b10001],
        'Й'=>[0b01010,0b00100,0b10001,0b10011,0b10101,0b11001,0b10001],
        'Л'=>[0b00111,0b00101,0b00101,0b00101,0b00101,0b01001,0b10001],
        'П'=>[0b11111,0b10001,0b10001,0b10001,0b10001,0b10001,0b10001],
        'У'=>[0b10001,0b10001,0b10001,0b01111,0b00001,0b10001,0b01110],
        'Ь'=>[0b10000,0b10000,0b10000,0b11110,0b10001,0b10001,0b11110],
        'Ы'=>[0b10001,0b10001,0b10001,0b11101,0b10101,0b10101,0b11101],
        _=>return None,
    })
}

fn ascii_shape(ch:char)->char{
    match ch{'А'=>'A','В'=>'B','Е'=>'E','К'=>'K','М'=>'M','Н'=>'H',
        'О'=>'O','Р'=>'P','С'=>'C','Т'=>'T',_=>ch}
}

fn line(c:&mut Canvas,y:isize,text:&str,scale:isize,rgb:[u8;3]){
    let width=text.chars().count() as isize*6*scale-scale;
    let mut x=(c.w as isize-width)/2;
    for ch in text.chars(){
        if let Some(rows)=russian_glyph(ch){
            for (row,bits) in rows.iter().enumerate(){
                for col in 0..5{
                    if bits&(0b10000>>col)!=0{
                        c.fill_rect(x+col*scale,y+row as isize*scale,scale,scale,rgb[0],rgb[1],rgb[2],255);
                    }
                }
            }
        }else{c.draw_char(x,y,ascii_shape(ch),scale,rgb[0],rgb[1],rgb[2],255);}
        x+=6*scale;
    }
}

pub(super) fn render(status:MissingImage)->Canvas{
    // Match the exact live camera dimensions so switching doesn't recreate a
    // GPU texture at a different size. Only synthetic pixels are generated.
    let mut c=Canvas::new(CAM_W,CAM_H);
    c.clear(BG[0],BG[1],BG[2],255);
    c.fill_rect(0,0,CAM_W as isize,8,90,133,173,255);
    line(&mut c,40,HEADER,4,HINT);
    line(&mut c,104,TITLE_EN,6,TITLE);
    line(&mut c,162,TITLE_RU,4,TITLE);
    c.fill_rect(40,219,560,2,68,88,111,255);
    let (en,ru)=status.reason();
    line(&mut c,246,en,4,REASON);
    line(&mut c,296,ru,4,REASON);
    line(&mut c,381,HINT_EN,4,HINT);
    line(&mut c,426,HINT_RU,4,HINT);
    c
}

#[cfg(test)]
mod tests{
    use super::*;
    use std::time::Duration;

    #[test]
    fn exact_grace_and_receipt_age_no_future_or_old_epoch(){
        use MissingImage::*;
        let t=Instant::now();
        let at=|ms|t+Duration::from_millis(ms);
        assert_eq!(MissingImage::observe(t,None,at(499)),None);
        assert_eq!(MissingImage::observe(t,None,at(500)),Some(FirstFrame));
        assert_eq!(MissingImage::observe(t,Some(at(1)),at(500)),Some(FreshFrame));
        assert_eq!(MissingImage::observe(t,Some(at(1)),at(501)),Some(ExpiredReceipt));
        assert_eq!(MissingImage::observe(t,Some(at(501)),at(500)),None);
        assert_eq!(MissingImage::observe(at(1),Some(t),at(501)),None);
        assert_eq!(MissingImage::observe(at(1),None,t),None);
    }

    #[test]
    fn both_languages_fit_and_every_glyph_renders(){
        for (text,scale) in [(HEADER,4),(TITLE_EN,6),(TITLE_RU,4),(HINT_EN,4),(HINT_RU,4)]
            .into_iter().chain([MissingImage::FirstFrame,MissingImage::FreshFrame,MissingImage::ExpiredReceipt]
                .into_iter().flat_map(|status|{let(en,ru)=status.reason();[(en,4),(ru,4)]})){
            let width=text.chars().count()*6*scale-scale;
            assert!(width<=CAM_W-16,"clipped {text}");
            for ch in text.chars().filter(|ch|*ch!=' '){
                let mut c=Canvas::new(8,8);
                line(&mut c,0,&ch.to_string(),1,[255,255,255]);
                assert!(c.buf.chunks_exact(4).any(|p|p[3]!=0),"missing {ch}");
            }
        }
    }

    #[test]
    fn card_is_opaque_and_reason_rows_differ_without_old_pixels(){
        use MissingImage::*;
        let a=render(FirstFrame);let b=render(FreshFrame);let d=render(ExpiredReceipt);
        for c in [&a,&b,&d]{
            assert_eq!((c.w,c.h,c.buf.len()),(CAM_W,CAM_H,CAM_W*CAM_H*4));
            assert!(c.buf.chunks_exact(4).all(|p|p[3]==255));
            for (y,rgb) in [(40,HINT),(104,TITLE),(162,TITLE),(246,REASON),(296,REASON),(381,HINT),(426,HINT)]{
                assert!(c.buf[y*CAM_W*4..(y+28)*CAM_W*4].chunks_exact(4).any(|p|p[..3]==rgb));
            }
        }
        let start=246*CAM_W*4;let end=324*CAM_W*4;
        assert_ne!(a.buf[start..end],b.buf[start..end]);
        assert_ne!(a.buf[start..end],d.buf[start..end]);
        assert_ne!(b.buf[start..end],d.buf[start..end]);
        assert_eq!(a.buf[..start],b.buf[..start]);assert_eq!(a.buf[end..],d.buf[end..]);
    }
}
