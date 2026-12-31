use eframe::egui;

// This is deliberately not a saved stream preference. Only clicking the
// separate experimental Start button can put nonzero strength into a new
// owned launcher intent. Normal Start always passes zero.
pub(crate) fn allowed(codec:&str,fps:f64,bitrate:i32,percent:u8)->bool {
    matches!(codec,"h264"|"hevc")&&fps.is_finite()&&(1.0..=60.0).contains(&fps)
        &&(5..=150).contains(&bitrate)&&(1..=40).contains(&percent)
}

pub(crate) fn draw(ui:&mut egui::Ui,en:bool,can_start:bool,codec:&str,fps:f64,bitrate:i32,percent:&mut u8)->bool {
    ui.label(if en {"Experimental SDR text contrast"} else {"Эксп. контраст текста SDR"});
    ui.add_enabled(can_start,egui::Slider::new(percent,1..=40).suffix("%"));
    ui.small(if en {"Native SDR H.264/HEVC, ≤60 FPS, CBR only. Off in normal Start VR. No fallback; live quality/cost unverified."}
        else {"Только нативный SDR H.264/HEVC, до 60 FPS, CBR. Обычный запуск без эффекта. Без fallback; качество и нагрузка ещё не проверены."});
    ui.add_enabled(can_start&&allowed(codec,fps,bitrate,*percent),egui::Button::new(if en {"Start with SDR contrast"}else{"Запустить с контрастом SDR"})).clicked()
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
}

pub(crate) fn draw_center_qp(ui:&mut egui::Ui,en:bool,can_start:bool,codec:&str,fps:f64,bitrate:i32)->bool{
    ui.small(if en{"Experimental central quality weighting: virtual projection centre, not eye tracking. H.264 SDR CBR ≤60 FPS only; no fallback."}
        else{"Эксп. приоритет качества центра виртуальной проекции, не трекинг глаз. Только H.264 SDR CBR до 60 FPS; без отката."});
    ui.add_enabled(can_start&&codec=="h264"&&allowed(codec,fps,bitrate,1),egui::Button::new(if en{"Start with central quality"}else{"Запустить с приоритетом центра"})).clicked()
}

pub(crate) fn hdr_pip_allowed(codec:&str,fps:f64,bitrate:i32)->bool{
    codec=="hevc_hdr10"&&fps.is_finite()&&(1.0..=120.0).contains(&fps)&&(bitrate==0||(5..=150).contains(&bitrate))
}

pub(crate) fn draw_hdr_pip(ui:&mut egui::Ui,en:bool,can_start:bool,codec:&str,fps:f64,bitrate:i32)->bool{
    ui.small(if en{"Experimental native HDR10 picture-in-picture. Select PiP manually on the selected ADB phone within 20 seconds of the launcher prompt. No automatic camera activation or fallback."}
        else{"Эксп. HDR10 с PiP на GPU. После запуска вручную выбери PiP на подключённом по ADB телефоне в течение 20 секунд. Без автовключения камеры и отката."});
    ui.add_enabled(can_start&&hdr_pip_allowed(codec,fps,bitrate),egui::Button::new(if en{"Start with HDR10 PiP"}else{"Запустить HDR10 PiP"})).clicked()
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
