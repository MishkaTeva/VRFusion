use eframe::egui;

// Deliberately not saved stream preferences. Only clicking a separate
// experimental Start button can put its parameters into a new owned launcher
// intent. Normal Start always leaves the effects off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode { Contrast, Centre, HdrPip }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Blocker { StartUnavailable, HdrStartUnavailable, SdrCodec, H264Codec, Hdr10Codec, Fps60, Fps120, CbrRate, HdrRate, Strength }

impl Blocker {
    fn hint(self,en:bool)->&'static str {
        match (self,en) {
            (Self::StartUnavailable,true)=>"Check normal Start VR and the selected phone.",
            (Self::StartUnavailable,false)=>"Проверь обычный запуск VR и выбранный телефон.",
            (Self::HdrStartUnavailable,true)=>"Check normal Start VR and select an ADB phone, not LAN.",
            (Self::HdrStartUnavailable,false)=>"Проверь обычный запуск VR и выбери телефон через ADB, не LAN.",
            (Self::SdrCodec,true)=>"Select H.264 SDR or HEVC SDR.",
            (Self::SdrCodec,false)=>"Выбери H.264 SDR или HEVC SDR.",
            (Self::H264Codec,true)=>"Select H.264 SDR.",
            (Self::H264Codec,false)=>"Выбери H.264 SDR.",
            (Self::Hdr10Codec,true)=>"Select HEVC HDR10 (not SDR10, HLG, HDR10+ or Dolby Vision).",
            (Self::Hdr10Codec,false)=>"Выбери HEVC HDR10 (не SDR10, HLG, HDR10+ или Dolby Vision).",
            (Self::Fps60,true)=>"Choose a frame rate from 1 to 60 FPS.",
            (Self::Fps60,false)=>"Выбери частоту от 1 до 60 FPS.",
            (Self::Fps120,true)=>"Choose a frame rate from 1 to 120 FPS.",
            (Self::Fps120,false)=>"Выбери частоту от 1 до 120 FPS.",
            (Self::CbrRate,true)=>"Select CBR from 5 to 150 Mbps rather than constant-quality mode.",
            (Self::CbrRate,false)=>"Выбери CBR от 5 до 150 Мбит/с вместо режима постоянного качества.",
            (Self::HdrRate,true)=>"Choose constant-quality mode or CBR from 5 to 150 Mbps.",
            (Self::HdrRate,false)=>"Выбери режим постоянного качества или CBR от 5 до 150 Мбит/с.",
            (Self::Strength,true)=>"Set the contrast strength from 1 to 40%.",
            (Self::Strength,false)=>"Установи силу контраста от 1 до 40%.",
        }
    }
}

fn blocker(mode:Mode,can_start:bool,codec:&str,fps:f64,bitrate:i32,percent:u8)->Option<Blocker>{
    match mode {
        Mode::Contrast if !matches!(codec,"h264"|"hevc")=>return Some(Blocker::SdrCodec),
        Mode::Centre if codec!="h264"=>return Some(Blocker::H264Codec),
        Mode::HdrPip if codec!="hevc_hdr10"=>return Some(Blocker::Hdr10Codec),
        _=>{}
    }
    let hdr=mode==Mode::HdrPip;
    let max_fps=if hdr{120.0}else{60.0};
    if !fps.is_finite()||!(1.0..=max_fps).contains(&fps){
        return Some(if hdr{Blocker::Fps120}else{Blocker::Fps60});
    }
    if !(5..=150).contains(&bitrate)&&!(hdr&&bitrate==0){
        return Some(if hdr{Blocker::HdrRate}else{Blocker::CbrRate});
    }
    if mode==Mode::Contrast&&!(1..=40).contains(&percent){return Some(Blocker::Strength);}
    if !can_start{return Some(if hdr{Blocker::HdrStartUnavailable}else{Blocker::StartUnavailable});}
    None
}

fn show_blocker(ui:&mut egui::Ui,en:bool,reason:Option<Blocker>){
    if let Some(reason)=reason {ui.weak(reason.hint(en));}
}

pub(crate) fn allowed(codec:&str,fps:f64,bitrate:i32,percent:u8)->bool {
    blocker(Mode::Contrast,true,codec,fps,bitrate,percent).is_none()
}

pub(crate) fn draw(ui:&mut egui::Ui,en:bool,can_start:bool,codec:&str,fps:f64,bitrate:i32,percent:&mut u8)->bool {
    ui.label(if en {"Experimental SDR text contrast"} else {"Эксп. контраст текста SDR"});
    ui.add_enabled(can_start,egui::Slider::new(percent,1..=40).suffix("%"));
    ui.small(if en {"Native SDR H.264/HEVC, ≤60 FPS, CBR only. Off in normal Start VR. No fallback; live quality/cost unverified."}
        else {"Только нативный SDR H.264/HEVC, до 60 FPS, CBR. Обычный запуск без эффекта. Без fallback; качество и нагрузка ещё не проверены."});
    let clicked=ui.add_enabled(can_start&&allowed(codec,fps,bitrate,*percent),egui::Button::new(if en {"Start with SDR contrast"}else{"Запустить с контрастом SDR"})).clicked();
    show_blocker(ui,en,blocker(Mode::Contrast,can_start,codec,fps,bitrate,*percent));
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_sdr_cbr_fps_and_strength_only() {
        assert!(allowed("h264",60.,30,20));
        assert!(allowed("hevc",59.94,5,40));
        for mode in ["hevc10","hevc_hdr10","hevc_hlg","hevc_hdr10plus","hevc_dovi_p81","H264",""] {assert!(!allowed(mode,60.,30,20));}
        for fps in [0.,60.01,120.,f64::NAN,f64::INFINITY] {assert!(!allowed("h264",fps,30,20));}
        for bitrate in [0,4,151] {assert!(!allowed("h264",60.,bitrate,20));}
        assert!(!allowed("h264",60.,30,0)&&!allowed("h264",60.,30,41));
    }

    #[test]
    fn exact_blockers_and_mode_separation(){
        use Blocker::*;
        use Mode::*;
        assert_eq!(blocker(Contrast,false,"bad",0.,0,0),Some(SdrCodec));
        assert_eq!(blocker(Contrast,false,"hevc",60.,30,20),Some(StartUnavailable));
        assert_eq!(blocker(HdrPip,false,"hevc_hdr10",120.,0,1),Some(HdrStartUnavailable));
        assert_eq!(blocker(Contrast,true,"bad",0.,0,0),Some(SdrCodec));
        assert_eq!(blocker(Contrast,true,"hevc",f64::NAN,0,0),Some(Fps60));
        assert_eq!(blocker(Contrast,true,"hevc",60.,0,0),Some(CbrRate));
        assert_eq!(blocker(Contrast,true,"hevc",60.,150,0),Some(Strength));
        assert_eq!(blocker(Contrast,true,"hevc",1.,5,1),None);
        assert_eq!(blocker(Contrast,true,"h264",60.,150,40),None);
        assert_eq!(blocker(Centre,true,"hevc",60.,30,1),Some(H264Codec));
        assert_eq!(blocker(Centre,true,"h264",60.01,30,1),Some(Fps60));
        assert_eq!(blocker(Centre,true,"h264",60.,0,1),Some(CbrRate));
        assert_eq!(blocker(Centre,true,"h264",60.,30,0),None);
        assert_eq!(blocker(HdrPip,true,"hevc10",60.,30,1),Some(Hdr10Codec));
        assert_eq!(blocker(HdrPip,true,"hevc_hdr10",120.01,30,1),Some(Fps120));
        assert_eq!(blocker(HdrPip,true,"hevc_hdr10",120.,4,1),Some(HdrRate));
        assert_eq!(blocker(HdrPip,true,"hevc_hdr10",120.,0,0),None);
        assert_eq!(blocker(HdrPip,true,"hevc_hdr10",1.,150,0),None);
        for reason in [StartUnavailable,HdrStartUnavailable,SdrCodec,H264Codec,Hdr10Codec,Fps60,Fps120,CbrRate,HdrRate,Strength]{
            assert!(!reason.hint(true).is_empty()&&!reason.hint(false).is_empty());
            assert_ne!(reason.hint(true),reason.hint(false));
        }
    }

    #[test]
    fn blocker_matches_existing_gates_exhaustively_at_boundaries(){
        for codec in ["h264","hevc","hevc10","hevc_hdr10","hevc_hlg","hevc_hdr10plus","hevc_dovi_p81","H264",""]{
            for fps in [f64::NAN,f64::INFINITY,0.99,1.,59.94,60.,60.01,120.,120.01]{
                for bitrate in [-1,0,4,5,150,151]{
                    for strength in [0,1,40,41]{
                        let sdr=matches!(codec,"h264"|"hevc")&&fps.is_finite()&&(1.0..=60.0).contains(&fps)&&(5..=150).contains(&bitrate);
                        let hdr=codec=="hevc_hdr10"&&fps.is_finite()&&(1.0..=120.0).contains(&fps)&&(bitrate==0||(5..=150).contains(&bitrate));
                        assert_eq!(allowed(codec,fps,bitrate,strength),sdr&&(1..=40).contains(&strength));
                        assert_eq!(blocker(Mode::Centre,true,codec,fps,bitrate,strength).is_none(),sdr&&codec=="h264");
                        assert_eq!(hdr_pip_allowed(codec,fps,bitrate),hdr);
                    }
                }
            }
        }
    }
}

pub(crate) fn draw_center_qp(ui:&mut egui::Ui,en:bool,can_start:bool,codec:&str,fps:f64,bitrate:i32)->bool{
    ui.small(if en{"Experimental central quality weighting: virtual projection centre, not eye tracking. H.264 SDR CBR ≤60 FPS only; no fallback."}
        else{"Эксп. приоритет качества центра виртуальной проекции, не трекинг глаз. Только H.264 SDR CBR до 60 FPS; без отката."});
    let reason=blocker(Mode::Centre,can_start,codec,fps,bitrate,1);
    let clicked=ui.add_enabled(reason.is_none(),egui::Button::new(if en{"Start with central quality"}else{"Запустить с приоритетом центра"})).clicked();
    show_blocker(ui,en,reason);
    clicked
}

pub(crate) fn hdr_pip_allowed(codec:&str,fps:f64,bitrate:i32)->bool{
    blocker(Mode::HdrPip,true,codec,fps,bitrate,1).is_none()
}

pub(crate) fn draw_hdr_pip(ui:&mut egui::Ui,en:bool,can_start:bool,codec:&str,fps:f64,bitrate:i32)->bool{
    ui.small(if en{"Experimental native HDR10 picture-in-picture. Select PiP manually on the selected ADB phone within 20 seconds of the launcher prompt. No automatic camera activation or fallback."}
        else{"Эксп. HDR10 с PiP на GPU. После запуска вручную выбери PiP на подключённом по ADB телефоне в течение 20 секунд. Без автовключения камеры и отката."});
    let clicked=ui.add_enabled(can_start&&hdr_pip_allowed(codec,fps,bitrate),egui::Button::new(if en{"Start with HDR10 PiP"}else{"Запустить HDR10 PiP"})).clicked();
    show_blocker(ui,en,blocker(Mode::HdrPip,can_start,codec,fps,bitrate,1));
    clicked
}

#[cfg(test)]
#[test]
fn explicit_hdr_pip_mode_only(){
    assert!(hdr_pip_allowed("hevc_hdr10",120.,30));
    assert!(hdr_pip_allowed("hevc_hdr10",59.94,0));
    for mode in ["h264","hevc","hevc10","hevc_hlg","hevc_hdr10plus","hevc_dovi_p81"]{assert!(!hdr_pip_allowed(mode,60.,30));}
    for fps in [0.,120.1,f64::NAN,f64::INFINITY]{assert!(!hdr_pip_allowed("hevc_hdr10",fps,30));}
    for bitrate in [1,4,151]{assert!(!hdr_pip_allowed("hevc_hdr10",60.,bitrate));}
}
