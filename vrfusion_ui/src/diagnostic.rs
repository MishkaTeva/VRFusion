//! Runtime I1 subset. Only typed outcomes map to fixed canonical catalog entries.
// Existing private launcher detail is deliberately not part of this record.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) enum Code { Unknown, AckTimeout, CommandQueueFull, InvalidInput, ResourceBusy, AdbSelectedUnavailable, AdbSelectionAmbiguous, NoNvidiaAdapter, AdapterLuidMismatch, DeviceRemoved, WindowsSleepBias, WindowsPowerClockUnknown, DirectLanUnavailable, VideoPeerReadyRejected, VideoPeerReadyTimeout }
impl Code {
    const ALL: [Self; 15] = [Self::Unknown,Self::AckTimeout,Self::CommandQueueFull,Self::InvalidInput,
        Self::ResourceBusy,Self::AdbSelectedUnavailable,Self::AdbSelectionAmbiguous,Self::WindowsSleepBias,
        Self::WindowsPowerClockUnknown,Self::DirectLanUnavailable,Self::NoNvidiaAdapter,Self::AdapterLuidMismatch,
        Self::DeviceRemoved,Self::VideoPeerReadyRejected,Self::VideoPeerReadyTimeout];
    pub fn id(self)->u16{match self{Self::Unknown=>0,Self::AckTimeout=>100,Self::CommandQueueFull=>104,Self::InvalidInput=>106,Self::ResourceBusy=>107,Self::AdbSelectedUnavailable=>110,Self::AdbSelectionAmbiguous=>111,Self::NoNvidiaAdapter=>200,Self::AdapterLuidMismatch=>201,Self::DeviceRemoved=>202,Self::WindowsSleepBias=>112,Self::WindowsPowerClockUnknown=>113,Self::DirectLanUnavailable=>114,Self::VideoPeerReadyRejected=>206,Self::VideoPeerReadyTimeout=>207}}
    pub fn symbol(self)->&'static str{match self{Self::Unknown=>"UNKNOWN",Self::AckTimeout=>"ACK_TIMEOUT",Self::CommandQueueFull=>"COMMAND_QUEUE_FULL",Self::InvalidInput=>"INVALID_INPUT",Self::ResourceBusy=>"RESOURCE_BUSY",Self::AdbSelectedUnavailable=>"ADB_SELECTED_UNAVAILABLE",Self::AdbSelectionAmbiguous=>"ADB_SELECTION_AMBIGUOUS",Self::NoNvidiaAdapter=>"NO_NVIDIA_ADAPTER",Self::AdapterLuidMismatch=>"ADAPTER_LUID_MISMATCH",Self::DeviceRemoved=>"DEVICE_REMOVED",Self::WindowsSleepBias=>"WINDOWS_SLEEP_BIAS",Self::WindowsPowerClockUnknown=>"WINDOWS_POWER_CLOCK_UNKNOWN",Self::DirectLanUnavailable=>"DIRECT_LAN_UNAVAILABLE",Self::VideoPeerReadyRejected=>"VIDEO_PEER_READY_REJECTED",Self::VideoPeerReadyTimeout=>"VIDEO_PEER_READY_TIMEOUT"}}
    /// Only these exact canonical decimal codes may originate in a Start terminal marker.
    pub(super) fn launcher_start(id:&str)->Option<Self>{match id{
        "100"=>Some(Self::AckTimeout),"107"=>Some(Self::ResourceBusy),
        "110"=>Some(Self::AdbSelectedUnavailable),"111"=>Some(Self::AdbSelectionAmbiguous),"202"=>Some(Self::DeviceRemoved),"112"=>Some(Self::WindowsSleepBias),"113"=>Some(Self::WindowsPowerClockUnknown),"114"=>Some(Self::DirectLanUnavailable),"206"=>Some(Self::VideoPeerReadyRejected),"207"=>Some(Self::VideoPeerReadyTimeout),_=>None,
    }}
    pub fn label(self,en:bool)->&'static str{match (self,en){
        (Self::Unknown,true)=>"Unknown error",(Self::Unknown,false)=>"Неизвестная ошибка",
        (Self::AckTimeout,true)=>"Control ACK timeout",(Self::AckTimeout,false)=>"Таймаут подтверждения (ACK)",
        (Self::CommandQueueFull,true)=>"Command queue full",(Self::CommandQueueFull,false)=>"Очередь команд заполнена",
        (Self::InvalidInput,true)=>"Invalid input",(Self::InvalidInput,false)=>"Некорректные входные данные",
        (Self::ResourceBusy,true)=>"Resource busy",(Self::ResourceBusy,false)=>"Ресурс занят",
        (Self::AdbSelectedUnavailable,true)=>"Selected ADB device unavailable",(Self::AdbSelectedUnavailable,false)=>"Выбранное ADB-устройство недоступно",
        (Self::AdbSelectionAmbiguous,true)=>"ADB device selection ambiguous",(Self::AdbSelectionAmbiguous,false)=>"Неоднозначный выбор ADB-устройства",
        (Self::NoNvidiaAdapter,true)=>"No NVIDIA adapter found",(Self::NoNvidiaAdapter,false)=>"Адаптер NVIDIA не найден",
        (Self::AdapterLuidMismatch,true)=>"GPU adapter LUID mismatch",(Self::AdapterLuidMismatch,false)=>"Несовпадение GPU-адаптера (LUID)",
        (Self::DeviceRemoved,true)=>"GPU device removed or reset",(Self::DeviceRemoved,false)=>"GPU-устройство сброшено или отключено",
        (Self::WindowsSleepBias,true)=>"Windows sleep-clock bias increased",(Self::WindowsSleepBias,false)=>"Увеличилось смещение часов сна Windows",
        (Self::WindowsPowerClockUnknown,true)=>"Windows power-clock evidence unavailable or regressed",(Self::WindowsPowerClockUnknown,false)=>"Часы питания Windows недоступны или нестабильны",
        (Self::DirectLanUnavailable,true)=>"LAN-only route unavailable",(Self::DirectLanUnavailable,false)=>"Маршрут только LAN недоступен",
        (Self::VideoPeerReadyRejected,true)=>"Video peer readiness check refused or invalid",(Self::VideoPeerReadyRejected,false)=>"Проверка готовности видеопотока отклонена",
        (Self::VideoPeerReadyTimeout,true)=>"Prior video peer retirement not confirmed",(Self::VideoPeerReadyTimeout,false)=>"Не подтверждено завершение прежнего видеопотока",
    }}
    pub fn hint(self,en:bool)->&'static str{match (self,en){
        (Self::Unknown,true)=>"The cause is unclassified. Re-check in isolated mode without assuming a hardware fault.",
        (Self::Unknown,false)=>"Причина не классифицирована. Повторите проверку в изолированном режиме без предположений об аппаратном сбое.",
        (Self::AckTimeout,true)=>"No timely ACK was received; this alone does not prove the session lease expired.",
        (Self::AckTimeout,false)=>"Ответ на команду не получен вовремя; это не доказывает истечение аренды сессии.",
        (Self::CommandQueueFull,true)=>"The bounded command queue is full. Retry after a short pause.",
        (Self::CommandQueueFull,false)=>"Ограниченная очередь команд перегружена. Повторите запрос после короткой паузы.",
        (Self::InvalidInput,true)=>"The packet or parameter failed validation and was rejected with no side effects.",
        (Self::InvalidInput,false)=>"Пакет или параметр не прошёл проверку границ и был отклонён без побочных эффектов.",
        (Self::ResourceBusy,true)=>"The port, pipe, or lock is currently held by another operation. Any active session is left running.",
        (Self::ResourceBusy,false)=>"Порт, канал или блокировка заняты другой операцией. Текущая активная сессия не прерывается.",
        (Self::AdbSelectedUnavailable,true)=>"The selected device is not in the reported connected and authorized device list. Check the connection and authorize the device, then select it again.",
        (Self::AdbSelectedUnavailable,false)=>"Выбранного устройства нет в полученном списке подключённых и авторизованных устройств. Проверьте подключение и разрешите ADB, затем выберите устройство снова.",
        (Self::AdbSelectionAmbiguous,true)=>"More than one eligible USB ADB entry was reported. Explicitly select the intended device before starting.",
        (Self::AdbSelectionAmbiguous,false)=>"Получено несколько подходящих записей USB ADB. Явно выберите нужное устройство перед запуском.",
        (Self::NoNvidiaAdapter,true)=>"Native NVENC is unavailable; use only a verified fallback mode.",
        (Self::NoNvidiaAdapter,false)=>"Нативный NVENC недоступен; используйте только проверенный резервный режим.",
        (Self::AdapterLuidMismatch,true)=>"Producer and encoder are on different adapters. Cross-adapter zero-copy is disabled.",
        (Self::AdapterLuidMismatch,false)=>"Продюсер и кодировщик используют разные видеоадаптеры. Кросс-адаптерный zero-copy отключён.",
        (Self::DeviceRemoved,true)=>"The GPU resource generation was retired. A clean video re-initialization is required.",
        (Self::DeviceRemoved,false)=>"Поколение GPU-ресурсов закрыто. Требуется чистая переинициализация видеопотока.",
        (Self::WindowsSleepBias,true)=>"The session was stopped because its previous resource lifetime is no longer valid. Start a fresh session manually. This does not indicate GPU failure.",(Self::WindowsSleepBias,false)=>"Сессия остановлена: прежнее время жизни ресурсов больше не подтверждено. Запустите новую сессию вручную. Это не сбой GPU.",
        (Self::WindowsPowerClockUnknown,true)=>"The session was stopped because continuity could not be verified. Check the system and start a fresh session manually; sleep or GPU failure is not established.",(Self::WindowsPowerClockUnknown,false)=>"Сессия остановлена без подтверждения её непрерывности. Проверьте систему и запустите новую сессию вручную; причина сна или сбоя GPU не доказана.",
        (Self::DirectLanUnavailable,true)=>"Start was blocked without ADB fallback because a unique local LAN source was not verified. Check the network and retry manually.",(Self::DirectLanUnavailable,false)=>"Запуск отменён без перехода на ADB: не подтверждён однозначный локальный маршрут LAN. Проверьте сеть и повторите запуск вручную.",
        (Self::VideoPeerReadyRejected,true)=>"No replacement video process was started. Check the selected device and its session, then start a fresh session manually.",(Self::VideoPeerReadyRejected,false)=>"Новый видеопроцесс не запущен. Проверьте выбранное устройство и состояние его сессии, затем запустите новую сессию вручную.",
        (Self::VideoPeerReadyTimeout,true)=>"No replacement video process was started: confirmation was not received in time. This does not prove a decoder hang. Check the phone and start a fresh session manually.",(Self::VideoPeerReadyTimeout,false)=>"Новый видеопроцесс не запущен: подтверждение не получено вовремя. Это не доказывает зависание декодера. Проверьте телефон и запустите новую сессию вручную.",
    }}
}
const MAX_CATALOG_QUERY:usize=64;

fn normalized_search(value:&str)->String{
    value.to_lowercase().replace(['_', '-'], " ")
}

/// Static runtime subset only, independent of the live session and its log details.
fn search_catalog(query:&str)->Vec<Code>{
    if query.chars().count()>MAX_CATALOG_QUERY{return Vec::new();}
    let query=query.trim();
    if query.is_empty(){return Code::ALL.to_vec();}
    if query.chars().all(|c|c.is_ascii_digit()){
        return query.parse::<u16>().ok().and_then(|id|Code::ALL.into_iter().find(|code|code.id()==id)).into_iter().collect();
    }
    let normalized=normalized_search(query);
    let words:Vec<_>=normalized.split_whitespace().collect();
    if words.is_empty(){return Vec::new();}
    Code::ALL.into_iter().filter(|code|{
        let fields=normalized_search(&format!("{} {} {} {}",code.id(),code.symbol(),code.label(false),code.label(true)));
        words.iter().all(|word|fields.contains(word))
    }).collect()
}

fn static_catalog_copy(code:Code,en:bool)->String{
    format!("{} [{}:{}]\n{}",code.label(en),code.symbol(),code.id(),code.hint(en))
}

pub(super) fn catalog_ui(ui:&mut eframe::egui::Ui,en:bool,copy_allowed:bool,last:Option<Code>){
    use eframe::egui;
    use crate::Text;
    let query_id=ui.make_persistent_id("offline-error-catalog-query");
    // Search is ephemeral UI state, not a setting, log, or diagnostic observation.
    egui::CollapsingHeader::new(Text::DiagCatalogTitle.get(en)).id_salt("offline-error-catalog").default_open(false).show(ui,|ui|{
        ui.small(Text::DiagCatalogHint.get(en));
        let mut query=ui.ctx().data_mut(|d|d.get_temp::<String>(query_id).unwrap_or_default());
        ui.add(egui::TextEdit::singleline(&mut query).id(query_id.with("input")).char_limit(MAX_CATALOG_QUERY).hint_text(Text::DiagCatalogSearch.get(en)).desired_width(140.0));
        ui.horizontal_wrapped(|ui|{
            if ui.add_enabled(!query.is_empty(),egui::Button::new(Text::DiagCatalogClear.get(en))).clicked(){query.clear();}
            if let Some(code)=last{
                if ui.button(Text::DiagCatalogLast.get(en)).clicked(){query=code.id().to_string();}
            }
        });
        let matches=search_catalog(&query);
        if matches.is_empty(){ui.small(Text::DiagCatalogEmpty.get(en));}
        else{
            egui::ScrollArea::vertical().id_salt("offline-error-catalog-list").max_height(230.0).show(ui,|ui|{
                for code in matches{
                    ui.push_id(code.id(),|ui|{
                        ui.label(egui::RichText::new(format!("{} [{}:{}]",code.label(en),code.symbol(),code.id())).strong());
                        ui.small(code.hint(en));
                        if ui.add_enabled(copy_allowed,egui::Button::new(Text::DiagCatalogCopy.get(en))).clicked(){
                            ui.output_mut(|o|o.copied_text=static_catalog_copy(code,en));
                        }
                    });
                    ui.separator();
                }
            });
        }
        ui.ctx().data_mut(|d|d.insert_temp(query_id,query));
    });
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn catalog_exact_codes_and_bilingual_words(){
        assert_eq!(search_catalog(""),Code::ALL);
        assert_eq!(search_catalog(" 100 "),vec![Code::AckTimeout]);
        assert_eq!(search_catalog("0"),vec![Code::Unknown]);
        assert!(search_catalog("99999").is_empty());
        assert_eq!(search_catalog("ADB_SELECTED_UNAVAILABLE"),vec![Code::AdbSelectedUnavailable]);
        assert_eq!(search_catalog("control ack timeout"),vec![Code::AckTimeout]);
        assert_eq!(search_catalog("ТАЙМАУТ подтверждения"),vec![Code::AckTimeout]);
        assert_eq!(search_catalog("201 LUID"),vec![Code::AdapterLuidMismatch]);
        assert!(search_catalog("-_").is_empty());
        assert!(search_catalog(&"x".repeat(65)).is_empty());
        assert_eq!(static_catalog_copy(Code::AckTimeout,true),format!("{} [ACK_TIMEOUT:100]\n{}",Code::AckTimeout.label(true),Code::AckTimeout.hint(true)));
        for (i, code) in Code::ALL.iter().enumerate(){
            assert_eq!(search_catalog(&code.id().to_string()),vec![*code]);
            assert!(!Code::ALL[..i].contains(code));
        }
    }
    #[test]fn actual_catalog_clicks_search_and_gate_copy(){
        use crate::Text;
        use eframe::egui;
        let ctx=egui::Context::default();ctx.style_mut(|s|s.animation_time=0.0);
        let frame=|copy_allowed:bool,events:Vec<egui::Event>|ctx.run(egui::RawInput{focused:true,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(640.,700.))),events,..Default::default()},|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|catalog_ui(ui,true,copy_allowed,Some(Code::VideoPeerReadyTimeout)));
        });
        let contains=|output:&egui::FullOutput,needle:&str|output.shapes.iter().any(|s|match &s.shape{
            egui::Shape::Text(t)=>t.galley.text().contains(needle),_=>false,
        });
        let click=|label:Text,copy_allowed|{
            let output=frame(copy_allowed,vec![]);
            let pos=output.shapes.iter().find_map(|s|match &s.shape{
                egui::Shape::Text(t) if t.galley.text()==label.get(true)=>Some(t.visual_bounding_rect().center()),_=>None
            }).expect("actual catalog control visible");
            let press=|pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
            assert!(frame(copy_allowed,vec![egui::Event::PointerMoved(pos),press(true)]).platform_output.copied_text.is_empty());
            frame(copy_allowed,vec![press(false)])
        };
        assert!(click(Text::DiagCatalogTitle,true).platform_output.copied_text.is_empty());
        assert!(click(Text::DiagCatalogLast,true).platform_output.copied_text.is_empty());
        let result=frame(true,vec![]);
        assert!(contains(&result,"VIDEO_PEER_READY_TIMEOUT:207"));
        assert!(!contains(&result,"ACK_TIMEOUT:100"));
        assert!(click(Text::DiagCatalogCopy,false).platform_output.copied_text.is_empty());
        assert_eq!(click(Text::DiagCatalogCopy,true).platform_output.copied_text,static_catalog_copy(Code::VideoPeerReadyTimeout,true));
        assert!(click(Text::DiagCatalogClear,true).platform_output.copied_text.is_empty());
        assert!(contains(&frame(true,vec![]),"UNKNOWN:0"));
    }
    #[test]fn runtime_subset_matches_canonical_catalog(){
        let catalog=include_str!("../../tools/diagnostics/error_catalog.json");
        for code in Code::ALL{
            let marker=format!("\"code_id\": {},",code.id());
            let entry=catalog.split_once(&marker).unwrap().1.split_once('}').unwrap().0;
            assert!(entry.contains(&format!("\"symbol\": \"{}\"",code.symbol())));
            for en in [false,true]{
                let lang=if en{"en"}else{"ru"};
                assert!(entry.contains(&format!("\"label_{lang}\": \"{}\"",code.label(en))));
                assert!(entry.contains(&format!("\"hint_{lang}\": \"{}\"",code.hint(en))));
            }
        }
    }
}
