//! Local navigation only: fixed card identifiers, a transient search string and
//! a single scroll request. Never changes a setting or calls a device.
use crate::{Tab,Text};
use eframe::egui;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Target {
    Devices, PhoneStatus, VideoStatus, RoomFloor, Session, AndroidReport,
    Optics, Mount, PhoneConnection, Audio, Video,
    Controller, Remap, KinectSensor, UsbTopology, Calibration, KinectTracking, Overlay,
}
const ALL:[Target;18]=[
    Target::Devices,Target::PhoneStatus,Target::VideoStatus,Target::RoomFloor,Target::Session,Target::AndroidReport,
    Target::Optics,Target::Mount,Target::PhoneConnection,Target::Audio,Target::Video,
    Target::Controller,Target::Remap,Target::KinectSensor,Target::UsbTopology,Target::Calibration,Target::KinectTracking,Target::Overlay,
];
impl Target {
    pub(super) fn tab(self)->Tab {
        match self {
            Self::Devices|Self::PhoneStatus|Self::VideoStatus|Self::RoomFloor|Self::Session|Self::AndroidReport=>Tab::Dashboard,
            Self::Optics|Self::Mount|Self::PhoneConnection|Self::Audio|Self::Video=>Tab::Optics,
            Self::Controller|Self::Remap=>Tab::Controller,
            Self::KinectSensor|Self::UsbTopology|Self::Calibration|Self::KinectTracking=>Tab::Kinect,
            Self::Overlay=>Tab::Overlay,
        }
    }
    pub(super) fn title(self)->Text {
        match self {
            Self::Devices=>Text::Devices,Self::PhoneStatus=>Text::PhoneADB,Self::VideoStatus=>Text::NavOptics,
            Self::RoomFloor=>Text::RoomFloor,Self::Session=>Text::SESSION,Self::AndroidReport=>Text::AndroidReportTitle,
            Self::Optics=>Text::PhoneOpticsDisplay,Self::Mount=>Text::MountPreviewTitle,Self::PhoneConnection=>Text::PhoneConnectionWiFiADB,
            Self::Audio=>Text::PhoneAudioCard,Self::Video=>Text::VideoStreamCodecAudio,
            Self::Controller=>Text::ControllerXInputVirtualVRControllers,Self::Remap=>Text::ButtonRemappingClickAVRButtonThen,
            Self::KinectSensor=>Text::KinectSensorSelectTitle,Self::UsbTopology=>Text::UsbTopologyTitle,
            Self::Calibration=>Text::FbtCalibrationTitle,Self::KinectTracking=>Text::Kinect360FullBodyTracking,
            Self::Overlay=>Text::RustVROverlayRoomRadarFloorGrid,
        }
    }
    fn aliases(self)->&'static str {
        match self {
            Self::Devices=>"steamvr driver devices health драйвер устройства состояние",
            Self::PhoneStatus=>"phone adb wifi wi fi usb battery connection status телефон подключение батарея состояние вайфай",
            Self::VideoStatus=>"stream telemetry fps bitrate latency decoder vram pressure video metrics телеметрия фпс битрейт задержка декодер видеопамять",
            Self::RoomFloor=>"room floor depth coverage obstacles глубина пол препятствия покрытие",
            Self::Session=>"session launch log status сессия запуск журнал лог",
            Self::AndroidReport=>"android phone report diagnostics андроид телефон отчет диагностика",
            Self::Optics=>"ipd lenses display lens scale hud offsets optics profile ипд межзрачковое линзы дисплей масштаб смещение профиль",
            Self::Mount=>"mount headset phone alignment крепление шлем выравнивание",
            Self::PhoneConnection=>"phone ip address wifi wi fi adb connect usb connection settings телефон адрес вайфай подключение настройки",
            Self::Audio=>"sound microphone mic speaker playback audio endpoints звук микрофон динамик громкость воспроизведение аудио",
            Self::Video=>"video codec stream bitrate fps hdr hevc h264 dolby preset cqp resolution render bitrate settings видео кодек поток битрейт фпс пресет разрешение рендер настройки",
            Self::Controller=>"xinput gamepad controller sticks triggers контроллер геймпад стики курки",
            Self::Remap=>"button mapping binding remap keys кнопки привязка переназначение управление",
            Self::KinectSensor=>"kinect sensor select sdk camera кинект датчик сенсор выбор камера",
            Self::UsbTopology=>"usb topology hub bandwidth power usb hub юсб концентратор пропускная питание топология",
            Self::Calibration=>"fbt calibration avatar skeleton tracking full body калибровка аватар скелет трекеры тело",
            Self::KinectTracking=>"kinect seated standing tilt motor mirror skeleton tracking full body кинект сидя стоя мотор наклон зеркало трекинг тело",
            Self::Overlay=>"vr overlay radar floor grid alert proximity camera passthrough оверлей радар сетка пол расстояние предупреждение камера",
        }
    }
}
const MAX_QUERY:usize=80;
fn normalize(value:&str)->String {
    value.chars().flat_map(char::to_lowercase).map(|c|if c=='ё'{'е'}else if c.is_alphanumeric(){c}else{' '}).collect()
}
fn results(query:&str)->Vec<Target> {
    if query.chars().count()>MAX_QUERY{return vec![];}
    let normalized=normalize(query);
    let words:Vec<_>=normalized.split_whitespace().collect();
    ALL.into_iter().filter(|target|{
        let title=target.title();
        let haystack=normalize(&format!("{} {} {}",title.get(false),title.get(true),target.aliases()));
        words.iter().all(|word|haystack.split_whitespace().any(|term|term.starts_with(word)))
    }).collect()
}
fn query_id()->egui::Id {egui::Id::new("settings-jump-query")}
fn open_id()->egui::Id {egui::Id::new("settings-jump-open")}
fn pending_id()->egui::Id {egui::Id::new("settings-jump-pending")}
fn rect_id()->egui::Id {egui::Id::new("settings-jump-anchor-rect")}
fn close(ctx:&egui::Context){ctx.data_mut(|d|{d.remove::<String>(query_id());d.remove::<bool>(open_id());});}
pub(super) fn clear(ctx:&egui::Context){close(ctx);finish_frame(ctx);}

/// The finder uses a regular, bounded inline disclosure instead of a menu
/// popup so keyboard focus and pointer geometry survive live list resizing.
pub(super) fn toggle(ui:&mut egui::Ui,en:bool){
    let open=ui.ctx().data(|d|d.get_temp::<bool>(open_id()).unwrap_or(false));
    if ui.selectable_label(open,Text::SettingsJump.get(en)).clicked(){
        if open{close(ui.ctx());}else{ui.ctx().data_mut(|d|d.insert_temp(open_id(),true));}
    }
}
/// A local navigation list, not a settings editor. Closing discards the query.
pub(super) fn contents(ui:&mut egui::Ui,en:bool)->Option<Target> {
    if !ui.ctx().data(|d|d.get_temp::<bool>(open_id()).unwrap_or(false)){return None;}
    if ui.input(|i|i.key_pressed(egui::Key::Escape)){close(ui.ctx());return None;}
    let old=ui.ctx().data(|d|d.get_temp::<String>(query_id()));
    let first=old.is_none();let mut query=old.unwrap_or_default();
    let selected=egui::Frame::group(ui.style()).show(ui,|ui|{
        let edit=ui.add(egui::TextEdit::singleline(&mut query).hint_text(Text::SettingsJumpHint.get(en))
            .char_limit(MAX_QUERY).desired_width(ui.available_width().min(300.0)));
        if first{edit.request_focus();}
        let options=results(&query);
        let mut selected=None;
        if options.is_empty(){ui.label(Text::SettingsJumpEmpty.get(en));}
        else{egui::ScrollArea::vertical().id_salt("settings-jump-list").max_height(180.0).show(ui,|ui|{
            for target in options {
                let label=format!("{} / {}",target.tab().title().get(en),target.title().get(en));
                // Stable per-target identity even when filtering changes row order.
                if ui.push_id(target as u8,|ui|ui.add(egui::Button::new(label).wrap())).inner.clicked(){selected=Some(target);}
            }
        });}
        selected
    }).inner;
    if selected.is_some(){close(ui.ctx());}else{ui.ctx().data_mut(|d|d.insert_temp(query_id(),query));}
    selected
}
/// Place the target on the next card's top edge, with no widget or spacing.
/// Only the exact identifier consumes it; the outer page scrolls once.
pub(super) fn request(ctx:&egui::Context,target:Target){
    ctx.data_mut(|d|d.insert_temp(pending_id(),target));
}
pub(super) fn anchor(ui:&egui::Ui,target:Target){
    let match_pending=ui.ctx().data_mut(|d|{
        if d.get_temp::<Target>(pending_id())==Some(target){d.remove::<Target>(pending_id());true}else{false}
    });
    if match_pending {
        let rect=egui::Rect::from_min_size(ui.cursor().min,egui::vec2(1.0,1.0));
        ui.ctx().data_mut(|d|d.insert_temp(rect_id(),rect));
    }
}
/// Apply only after every child has been laid out. A nested egui ScrollArea
/// would otherwise consume the shared scroll target before the page does.
pub(super) fn apply_to_page(ui:&egui::Ui){
    let rect=ui.ctx().data_mut(|d|{let rect=d.get_temp::<egui::Rect>(rect_id());d.remove::<egui::Rect>(rect_id());rect});
    if let Some(rect)=rect{
        ui.scroll_to_rect_animation(rect,Some(egui::Align::TOP),egui::style::ScrollAnimation::none());
        ui.ctx().request_repaint();
    }
}
pub(super) fn finish_frame(ctx:&egui::Context){ctx.data_mut(|d|{d.remove::<Target>(pending_id());d.remove::<egui::Rect>(rect_id());});}

#[cfg(test)]mod tests {
    use super::*;
    #[test]fn settings_jump_bilingual_aliases_and_multiple_terms(){
        assert_eq!(results(""),ALL);
        assert_eq!(results("КОДЕК HDR"),vec![Target::Video]);
        assert_eq!(results("битрейт"),vec![Target::VideoStatus,Target::Video]);
        assert_eq!(results("Wi-Fi IP"),vec![Target::PhoneConnection]);
        assert_eq!(results("Микрофон"),vec![Target::Audio]);
        assert_eq!(results("usb топология"),vec![Target::UsbTopology]);
        assert_eq!(results("отчёт андроид"),vec![Target::AndroidReport]);
        assert_eq!(results("переназнач"),vec![Target::Remap]);
        assert!(results("unknown-settings-xyzzz").is_empty());
        assert!(results(&"x".repeat(MAX_QUERY+1)).is_empty());
        assert!(ALL.iter().all(|t|!t.title().get(false).is_empty()&&!t.title().get(true).is_empty()));
    }
    #[test]fn settings_jump_outer_page_scroll_survives_nested_area(){
        let ctx=egui::Context::default();ctx.style_mut(|s|s.animation_time=0.0);
        let frame=|jump:bool|{
            let mut offsets=(0.,0.);
            let _=ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(400.,320.))),..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{
                    if jump{request(ctx,Target::Video);}
                    offsets.0=egui::ScrollArea::vertical().id_salt("test-outer-jump").show(ui,|ui|{
                        ui.add_space(700.);anchor(ui,Target::Video);ui.label("target");
                        offsets.1=egui::ScrollArea::vertical().id_salt("test-inner-jump").max_height(100.).show(ui,|ui|{ui.add_space(600.);}).state.offset.y;
                        ui.add_space(700.);apply_to_page(ui);
                    }).state.offset.y;
                });finish_frame(ctx);
            });offsets
        };
        assert_eq!(frame(false),(0.,0.));
        let _=frame(true);
        let (outer,inner)=frame(false);assert!(outer>=690.&&outer<=720.,"outer={outer}");assert_eq!(inner,0.);
        let (next,inner)=frame(false);assert_eq!(next,outer);assert_eq!(inner,0.);
    }
    #[test]fn settings_jump_only_exact_anchor_consumes_and_finish_retires_unmatched(){
        let ctx=egui::Context::default();
        request(&ctx,Target::Video);
        let _=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|{
            anchor(ui,Target::Audio);assert_eq!(ctx.data(|d|d.get_temp::<Target>(pending_id())),Some(Target::Video));
            anchor(ui,Target::Video);assert_eq!(ctx.data(|d|d.get_temp::<Target>(pending_id())),None);
            assert!(ctx.data(|d|d.get_temp::<egui::Rect>(rect_id())).is_some());
            apply_to_page(ui);assert!(ctx.data(|d|d.get_temp::<egui::Rect>(rect_id())).is_none());
        });});
        request(&ctx,Target::PhoneConnection);finish_frame(&ctx);
        assert_eq!(ctx.data(|d|d.get_temp::<Target>(pending_id())),None);
    }
}
