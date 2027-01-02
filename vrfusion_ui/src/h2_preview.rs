// Explicit opt-in H2 preview. No ordinary launcher, ADB daemon startup,
// tracking launch, automatic gestures, persistent settings or fallback.
use eframe::egui;
use crate::{adb_client::{self, SelectedUsb}, process, CREATE_NO_WINDOW};
use std::{
    io::Write,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, mpsc::{self, Receiver, Sender, TryRecvError}},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Route { pub(crate) serial: String, pub(crate) revision: u64 }

#[derive(Clone, PartialEq, Eq, Debug)]
enum Phase { Opening, Pin(String), Pairing, Paired, Connecting, Authenticated, Visible, Ended, Passed, Failed, Cancelled, Unavailable, TimedOut }
const TOTAL_BUDGET:Duration=Duration::from_secs(88);
const REPAINT_INTERVAL:Duration=Duration::from_millis(250);
fn scope_fault(cancel:&adb_client::Cancel,deadline:Instant,now:Instant)->Option<Phase>{
    if cancel.canceled(){Some(Phase::Cancelled)}else if now>=deadline{Some(Phase::TimedOut)}else{None}
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gesture { Pair, Open }
impl Phase {
    fn terminal(&self)->bool{matches!(self,Self::Ended|Self::Passed|Self::Failed|Self::Unavailable|Self::Cancelled|Self::TimedOut)}
    fn step(&self,en:bool)->Option<(u8,u8,&'static str)>{
        match self {
            Self::Opening=>Some((1,7,if en{"Checking USB & READY"}else{"Проверка USB и READY"})),
            Self::Pin(_)=>Some((2,7,if en{"Confirm PIN on phone"}else{"Подтвердите отпечаток"})),
            Self::Pairing=>Some((3,7,if en{"Pairing handshake"}else{"Сопряжение"})),
            Self::Paired=>Some((4,7,if en{"Confirm video on phone"}else{"Подтвердите видео"})),
            Self::Connecting=>Some((5,7,if en{"TLS handshake"}else{"Соединение TLS"})),
            Self::Authenticated=>Some((6,7,if en{"Awaiting visible frame"}else{"Ожидание кадра"})),
            Self::Visible=>Some((7,7,if en{"Visible frame received"}else{"Кадр подтверждён"})),
            Self::Ended|Self::Passed|Self::Failed|Self::Unavailable|Self::Cancelled|Self::TimedOut=>None,
        }
    }
    fn gesture(&mut self, gesture: Gesture) -> Option<&'static [u8]> {
        match (&*self, gesture) {
            (Self::Pin(_), Gesture::Pair) => { *self = Self::Pairing; Some(b"H2_PAIR\n") }
            (Self::Paired, Gesture::Open) => { *self = Self::Connecting; Some(b"H2_OPEN\n") }
            _ => None,
        }
    }
    fn observe(&mut self, line: &[u8]) -> Result<bool, ()> {
        if let Some(pin) = line.strip_prefix(b"GPU_H2_PUBLIC_PIN ") {
            if *self != Self::Opening || pin.len() != 64 || !pin.iter().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b)) { return Err(()); }
            *self = Self::Pin(std::str::from_utf8(pin).map_err(|_| ())?.to_owned());
        } else if line == b"GPU_H2_PAIRED" && *self == Self::Pairing { *self = Self::Paired; }
        else if line == b"GPU_H2_AUTHENTICATED" && *self == Self::Connecting { *self = Self::Authenticated; }
        else if line == b"GPU_H2_VISIBLE" && *self == Self::Authenticated { *self = Self::Visible; }
        else if line.starts_with(b"GPU_H2_") { return Err(()); }
        else { return Ok(false); }
        Ok(true)
    }
}
fn route_line(route: &SelectedUsb, epoch: u64, adb: &Path) -> Option<String> {
    use std::fmt::Write as _;
    if epoch == 0 || epoch > i64::MAX as u64 || !adb.is_absolute() || adb.file_name()?.to_str()? != "adb.exe" { return None; }
    let mut hex = String::new();
    for unit in adb.as_os_str().encode_wide() {
        if unit == 0 || hex.len() >= 1600 { return None; }
        write!(&mut hex, "{unit:04x}").ok()?;
    }
    let line = format!("H2_ROUTE_V1 {epoch} {} {} {} {hex}\n", route.transport, route.serial, route.usb);
    (line.len() < 2048).then_some(line)
}

struct OwnedChild(Child);
impl Drop for OwnedChild {
    fn drop(&mut self) {
        // EOF immediately revokes the native selected owner. If ordinary
        // cleanup cannot finish, terminate only the child we created.
        drop(self.0.stdin.take());
        let until = Instant::now()+Duration::from_secs(3);
        loop {
            if matches!(self.0.try_wait(), Ok(Some(_))) { return; }
            if Instant::now() >= until { break; }
            thread::sleep(Duration::from_millis(20));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn run(root: PathBuf, route: Route, epoch: u64, cancel: &adb_client::Cancel,deadline:Instant,
        commands: Receiver<Gesture>, events: &Sender<Phase>) -> Phase {
    let fault=||scope_fault(cancel,deadline,Instant::now());
    let binary = root.join("tools/native_nvenc/vrfusion_gpu_consumer.exe");
    let adb = root.join("platform-tools/adb.exe");
    if let Some(p)=fault(){return p;}
    // This option exits before native mapping/driver/GPU initialization.
    let supported = process::run_process_with_timeout(&binary,
        &["--native-h2-preview-capabilities"], Duration::from_secs(2), false)
        .is_ok_and(|o| o.status.success() && matches!(o.stdout.as_slice(),
            b"GPU_NATIVE_H2_PREVIEW_CAPS:V1=1\r\n" | b"GPU_NATIVE_H2_PREVIEW_CAPS:V1=1\n"));
    if let Some(p)=fault(){return p;}
    if !supported { return Phase::Unavailable; }
    let Ok(found) = adb_client::selected_usb(&route.serial, cancel) else { return Phase::Failed; };
    let Some(line) = route_line(&found, epoch, &adb) else { return Phase::Failed; };
    if let Some(p)=fault(){return p;}
    let Ok(child) = Command::new(binary).args(["--h2-selected-preview-eye","720",
        "--host","127.0.0.1","--port","6004","--codec","h264","--hdr","off",
        "--bitrate","30","--fps","60","--seconds","25"])
        .creation_flags(CREATE_NO_WINDOW).stdin(Stdio::piped()).stdout(Stdio::piped())
        .stderr(Stdio::null()).spawn() else { return Phase::Failed; };
    let mut child = OwnedChild(child);
    if let Some(p)=fault(){return p;}
    let mut stdout = child.0.stdout.take();
    if child.0.stdin.as_mut().is_none_or(|pipe| pipe.write_all(line.as_bytes()).is_err()) { return Phase::Failed; }
    if let Some(p)=fault(){return p;}
    let mut partial = Vec::new();
    let mut phase = Phase::Opening;
    loop {
        if let Some(p)=fault(){return p;}
        match commands.try_recv() {
            Ok(command) => {
                if let Some(p)=fault(){return p;}
                let Some(bytes) = phase.gesture(command) else { return Phase::Failed; };
                if child.0.stdin.as_mut().is_none_or(|pipe| pipe.write_all(bytes).is_err()) { return Phase::Failed; }
                if let Some(p)=fault(){return p;}
            }
            Err(TryRecvError::Disconnected) => return Phase::Cancelled,
            Err(TryRecvError::Empty) => (),
        }
        let mut chunk = Vec::new();
        if process::drain_available(&mut stdout, &mut chunk, 16384).is_err() { return Phase::Failed; }
        if let Some(p)=fault(){return p;}
        for byte in chunk {
            if byte == b'\n' {
                if let Some(p)=fault(){return p;}
                if partial.last() == Some(&b'\r') { partial.pop(); }
                match phase.observe(&partial) {
                    Ok(true) => {if let Some(p)=fault(){return p;}if events.send(phase.clone()).is_err() { return Phase::Cancelled; }},
                    Ok(false) => (),
                    Err(()) => return Phase::Failed,
                }
                partial.clear();
            } else {
                if partial.len() >= 8192 { return Phase::Failed; }
                partial.push(byte);
            }
        }
        if let Some(p)=fault(){return p;}
        match child.0.try_wait() {
            Ok(Some(status)) => {if let Some(p)=fault(){return p;}return if status.success() && phase == Phase::Visible { Phase::Passed } else { Phase::Failed };},
            Err(_) => return Phase::Failed,
            Ok(None) => (),
        }
        thread::sleep(Duration::from_millis(20));
    }
}

struct Work { route: Route, cancel: Arc<adb_client::Cancel>, commands: Sender<Gesture>, events: Receiver<Phase>, deadline:Instant }
pub(crate) struct Preview { work: Option<Work>, phase: Phase, epoch: u64, result_route:Option<Route> }
impl Default for Preview {
    fn default() -> Self { Self { work: None, phase: Phase::Ended, epoch: 0, result_route:None } }
}
impl Preview {
    pub(crate) fn busy(&self) -> bool { self.work.is_some() }
    pub(crate) fn cancel(&mut self) {
        if let Some(w)=&self.work {w.cancel.cancel();if self.phase!=Phase::TimedOut{self.phase=Phase::Cancelled;}}
        else{self.phase=Phase::Ended;self.result_route=None;}
    }
    pub(crate) fn reconcile(&mut self, route: Option<&Route>) {self.reconcile_at(route,Instant::now());}
    fn reconcile_at(&mut self,route:Option<&Route>,now:Instant){
        if self.result_route.as_ref()!=route{self.result_route=None;if self.work.is_none(){self.phase=Phase::Ended;}}
        if self.work.as_ref().is_some_and(|w|Some(&w.route)!=route){self.cancel();}
        let Some(w)=&self.work else{return;};
        if !w.cancel.canceled()&&now>=w.deadline{w.cancel.cancel();self.phase=Phase::TimedOut;}
        loop{
            match w.events.try_recv(){
                Ok(p)=>{if !w.cancel.canceled(){self.phase=p;}},
                Err(TryRecvError::Empty)=>break,
                Err(TryRecvError::Disconnected)=>{
                    if !self.phase.terminal(){self.phase=if w.cancel.canceled(){Phase::Cancelled}else{Phase::Failed};}
                    self.work=None;break;
                }
            }
        }
    }
    fn start(&mut self, root: &Path, route: Route) {
        if self.busy() { return; }
        let Some(epoch) = self.epoch.checked_add(1).filter(|n| *n <= i64::MAX as u64) else { return; };
        self.epoch = epoch;
        let cancel = Arc::new(adb_client::Cancel::default());
        let (tx, rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let (worker_cancel, worker_route, root) = (cancel.clone(), route.clone(), root.to_owned());
        let deadline=Instant::now()+TOTAL_BUDGET;
        self.phase = Phase::Opening;
        self.result_route=Some(route.clone());
        self.work = Some(Work { route, cancel, commands: tx, events: event_rx, deadline });
        thread::spawn(move || {
            let result = run(root, worker_route, epoch, &worker_cancel,deadline, rx, &event_tx);
            let _ = event_tx.send(result);
        });
    }
    #[cfg(test)]
    fn gesture(&mut self,gesture:Gesture){self.gesture_at(gesture,Instant::now());}
    fn active_budget(&self,route:Option<&Route>,now:Instant)->Option<(Duration,f32)>{
        let w=self.work.as_ref()?;
        if Some(&w.route)!=route || w.cancel.canceled() || self.phase.terminal() || now>=w.deadline { return None; }
        let remaining=w.deadline.saturating_duration_since(now).min(TOTAL_BUDGET);
        let fraction=(remaining.as_secs_f32()/TOTAL_BUDGET.as_secs_f32()).clamp(0.0,1.0);
        Some((remaining,fraction))
    }
    fn remaining_secs_ceil(remaining:Duration,cap:u64)->u64{
        if remaining.is_zero(){0}
        else{remaining.as_secs().saturating_add(u64::from(remaining.subsec_nanos()>0)).min(cap)}
    }
    fn gesture_at(&mut self,gesture:Gesture,now:Instant){
        if let Some(w)=&self.work {
            if !w.cancel.canceled()&&now>=w.deadline{w.cancel.cancel();self.phase=Phase::TimedOut;return;}
            if !w.cancel.canceled()&&self.phase.gesture(gesture).is_some()&&w.commands.send(gesture).is_err(){self.cancel();}
        }
    }
    pub(crate) fn ui(&mut self, ui: &mut egui::Ui, en: bool, root: &Path, route: Option<Route>) {
        self.ui_at(ui,en,root,route,Instant::now());
    }
    fn ui_at(&mut self, ui: &mut egui::Ui, en: bool, root: &Path, route: Option<Route>, now: Instant) {
        let route=route.filter(|_|ui.is_enabled()&&ui.ctx().input(|i|i.focused));
        self.reconcile_at(route.as_ref(),now);
        ui.label(if en { "Protected USB video preview (experimental)" } else { "Защищённый USB-тест видео (эксперимент)" });
        ui.label(if en { "Requires an already READY native producer, one authorized USB phone and stopped phone tracking. H.264 SDR, 1440×720, 60 FPS, up to 25 s. No SteamVR startup or normal streaming fallback." }
            else { "Нужны уже готовый нативный источник READY, один авторизованный USB-телефон и остановленный трекинг. H.264 SDR, 1440×720, 60 FPS, до 25 с. SteamVR не запускается, обычный стрим не включается." });
        if ui.add_enabled(!self.busy() && route.is_some(), egui::Button::new(if en {"Start protected test"} else {"Начать защищённый тест"})).clicked() {
            if let Some(route) = route.clone() { self.start(root, route); }
        }
        if let Some((remaining,fraction))=self.active_budget(route.as_ref(),now){
            let total_secs=TOTAL_BUDGET.as_secs();
            let secs_left=Self::remaining_secs_ceil(remaining,total_secs);
            if let Some((step,total_steps,label))=self.phase.step(en){
                ui.horizontal_wrapped(|ui|{
                    ui.small(if en{format!("Step {step}/{total_steps} · {label}")}else{format!("Шаг {step}/{total_steps} · {label}")});
                    let (rect,_)=ui.allocate_exact_size(egui::vec2(118.0,8.0),egui::Sense::hover());
                    let p=ui.painter_at(rect);
                    let gap=3.0_f32;
                    let pill_w=(rect.width()-gap*(total_steps as f32-1.0))/total_steps as f32;
                    for i in 1..=total_steps {
                        let x=rect.left()+(i as f32-1.0)*(pill_w+gap);
                        let pill=egui::Rect::from_min_size(egui::pos2(x,rect.top()+1.0),egui::vec2(pill_w,6.0));
                        let fill=if i<step {
                            egui::Color32::from_rgb(56,178,108)
                        } else if i==step {
                            egui::Color32::from_rgb(86,168,240)
                        } else {
                            egui::Color32::from_rgb(48,52,60)
                        };
                        p.rect_filled(pill,2.0,fill);
                    }
                });
            }
            ui.add(egui::ProgressBar::new(fraction).text(if en{
                format!("Budget left: {secs_left}/{total_secs} s")
            }else{
                format!("Осталось: {secs_left}/{total_secs} с")
            }));
            ui.small(if en{"Total test limit · no per-step timers"}else{"Общий лимит теста · без таймеров шагов"});
            ui.ctx().request_repaint_after(REPAINT_INTERVAL.min(remaining));
        } else if self.busy() {
            ui.ctx().request_repaint_after(REPAINT_INTERVAL);
        }
        match self.phase.clone() {
            Phase::Pin(pin) => {
                ui.label(if en {"Enter this public PC fingerprint on the phone and confirm local pairing."} else {"Введи этот публичный отпечаток ПК на телефоне и подтверди локальное сопряжение."});
                ui.monospace(&pin);
                if ui.button(if en {"Copy fingerprint"} else {"Скопировать отпечаток"}).clicked() { ui.ctx().copy_text(pin); }
                if ui.button(if en {"Phone pairing confirmed"} else {"Сопряжение на телефоне подтверждено"}).clicked() { self.gesture_at(Gesture::Pair,now); }
            }
            Phase::Paired => {
                ui.label(if en {"Now explicitly start protected video on the phone."} else {"Теперь явно запусти защищённое видео на телефоне."});
                if ui.button(if en {"Phone video confirmed"} else {"Видео на телефоне подтверждено"}).clicked() { self.gesture_at(Gesture::Open,now); }
            }
            Phase::Opening => { ui.label(if en {"Checking selected USB and READY producer…"} else {"Проверяю выбранный USB и готовность источника…"}); }
            Phase::Pairing | Phase::Connecting => { ui.label(if en {"Waiting for authenticated handshake…"} else {"Ожидание защищённого соединения…"}); }
            Phase::Authenticated => { ui.label(if en {"TLS connected; visible frame not yet proven."} else {"TLS подключён; видимый кадр пока не подтверждён."}); }
            Phase::Visible => { ui.label(if en {"Phone acknowledged a decoded frame submitted to its Surface."} else {"Телефон подтвердил декодированный кадр, отправленный на Surface."}); }
            Phase::Passed => {ui.label(if en {"Test ended with an authenticated Surface submission."} else {"Тест завершён с подтверждённой отправкой кадра на Surface."});}
            Phase::Failed => { ui.label(if en {"Test refused or interrupted. No fallback."} else {"Тест отклонён или прерван. Без переключения на обычный стрим."}); }
            Phase::Unavailable => { ui.label(if en {"Installed native binary has no H2 preview support."} else {"Установленный нативный бинарник не поддерживает H2-тест."}); }
            Phase::Cancelled => { ui.label(if en {"Cancelled."} else {"Отменено."}); }
            Phase::TimedOut => {ui.label(if en {"Protected test timed out. Start a new test to try again."} else {"Время защищённого теста истекло. Для повтора начни новый тест."});}
            Phase::Ended => (),
        }
        if self.busy() && ui.button(if en {"Cancel protected test"} else {"Отменить защищённый тест"}).clicked() { self.cancel(); }
    }
}
impl Drop for Preview { fn drop(&mut self) { self.cancel(); } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_two_gestures_and_ordered_native_receipts() {
        let mut phase = Phase::Opening;
        assert!(phase.gesture(Gesture::Pair).is_none());
        assert!(phase.observe(b"GPU_H2_PAIRED").is_err());
        assert!(phase.observe(b"GPU_H2_PUBLIC_PIN abc").is_err());
        let line = format!("GPU_H2_PUBLIC_PIN {}", "a".repeat(64));
        assert_eq!(phase.observe(line.as_bytes()), Ok(true));
        assert!(phase.observe(line.as_bytes()).is_err());
        assert!(phase.gesture(Gesture::Open).is_none());
        assert_eq!(phase.gesture(Gesture::Pair), Some(b"H2_PAIR\n".as_slice()));
        assert!(phase.gesture(Gesture::Pair).is_none());
        assert!(phase.observe(b"GPU_H2_AUTHENTICATED").is_err());
        assert_eq!(phase.observe(b"GPU_H2_PAIRED"), Ok(true));
        assert_eq!(phase.gesture(Gesture::Open), Some(b"H2_OPEN\n".as_slice()));
        assert_eq!(phase.observe(b"GPU_H2_AUTHENTICATED"), Ok(true));
        assert_eq!(phase, Phase::Authenticated);
        assert_eq!(phase.observe(b"GPU_H2_VISIBLE"), Ok(true));
        assert_eq!(phase, Phase::Visible);
        assert!(phase.observe(b"GPU_H2_VISIBLE").is_err());
    }
    #[test]
    fn cancellation_fences_stale_worker_and_blocks_new_start_until_exit() {
        let route = Route { serial: "USB_1".into(), revision: 1 };
        let other = Route { serial: "USB_1".into(), revision: 2 };
        let cancel = Arc::new(adb_client::Cancel::default());
        let (commands, rx) = mpsc::channel();
        let (tx, events) = mpsc::channel();
        let mut preview = Preview { work: Some(Work {
            route: route.clone(), cancel: cancel.clone(), commands, events,deadline:Instant::now()+TOTAL_BUDGET
        }), phase: Phase::Opening, epoch: 1,result_route:Some(route.clone()) };
        preview.reconcile(Some(&route));
        assert!(!cancel.canceled());
        preview.reconcile(Some(&other));
        assert!(cancel.canceled() && preview.busy());
        tx.send(Phase::Pin("a".repeat(64))).unwrap();
        preview.reconcile(Some(&route));
        assert_eq!(preview.phase, Phase::Cancelled);
        preview.gesture(Gesture::Pair);
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));
        drop(tx);
        preview.reconcile(Some(&route));
        assert!(!preview.busy());
        assert_eq!(preview.phase, Phase::Cancelled);
    }
    #[test]
    fn deadline_cancels_queued_receipt_and_gesture_without_rearming(){
        let now=Instant::now();let until=now+Duration::from_secs(1);let route=Route{serial:"USB_1".into(),revision:1};
        let cancel=Arc::new(adb_client::Cancel::default());let(tx,events)=mpsc::channel();let(commands,rx)=mpsc::channel();
        let mut p=Preview{work:Some(Work{route:route.clone(),cancel:cancel.clone(),commands,events,deadline:until}),phase:Phase::Opening,epoch:1,result_route:Some(route.clone())};
        tx.send(Phase::Pin("a".repeat(64))).unwrap();p.reconcile_at(Some(&route),until-Duration::from_nanos(1));assert!(matches!(p.phase,Phase::Pin(_)));
        p.gesture_at(Gesture::Pair,until);assert_eq!(p.phase,Phase::TimedOut);assert!(cancel.canceled()&&rx.try_recv().is_err());
        tx.send(Phase::Visible).unwrap();tx.send(Phase::Passed).unwrap();p.reconcile_at(Some(&route),until);assert_eq!(p.phase,Phase::TimedOut);assert!(p.busy());
        drop(tx);p.reconcile_at(Some(&route),until);assert!(!p.busy()&&p.phase==Phase::TimedOut);
        p.reconcile_at(None,until);assert_eq!(p.phase,Phase::Ended);
        assert_eq!(scope_fault(&adb_client::Cancel::default(),until,until),Some(Phase::TimedOut));
        assert_eq!(scope_fault(&adb_client::Cancel::default(),until,until-Duration::from_nanos(1)),None);
    }
    #[test]
    fn completed_result_belongs_to_exact_route_and_is_retired_on_loss(){
        let now=Instant::now();let route=Route{serial:"USB_1".into(),revision:1};let other=Route{serial:route.serial.clone(),revision:2};
        let mut p=Preview{work:None,phase:Phase::Passed,epoch:1,result_route:Some(route.clone())};
        p.reconcile_at(Some(&route),now);assert_eq!(p.phase,Phase::Passed);
        p.reconcile_at(Some(&other),now);assert_eq!(p.phase,Phase::Ended);p.reconcile_at(Some(&route),now);assert_eq!(p.phase,Phase::Ended);
    }
    #[test]
    fn actual_unfocused_ui_retires_pending_pin_and_disables_old_gesture(){
        let route=Route{serial:"USB_1".into(),revision:1};let cancel=Arc::new(adb_client::Cancel::default());
        let(tx,events)=mpsc::channel();let(commands,rx)=mpsc::channel();
        let mut p=Preview{work:Some(Work{route:route.clone(),cancel:cancel.clone(),commands,events,deadline:Instant::now()+TOTAL_BUDGET}),phase:Phase::Opening,epoch:1,result_route:Some(route.clone())};
        tx.send(Phase::Pin("a".repeat(64))).unwrap();let ctx=egui::Context::default();
        let out=ctx.run(egui::RawInput{focused:false,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(850.,600.))),..Default::default()},|ctx|{egui::CentralPanel::default().show(ctx,|ui|p.ui(ui,true,Path::new("synthetic-not-used"),Some(route.clone())));});
        assert!(p.busy()&&cancel.canceled()&&p.phase==Phase::Cancelled);assert!(out.platform_output.copied_text.is_empty());p.gesture(Gesture::Pair);assert!(rx.try_recv().is_err());
    }
    #[test]
    fn private_route_canonical_and_bounded() {
        let r = SelectedUsb {serial:"USB_1".into(),usb:"usb:1-4.2".into(),transport:17};
        assert_eq!(route_line(&r,3,Path::new(r"C:\adb.exe")).unwrap(),
            "H2_ROUTE_V1 3 17 USB_1 usb:1-4.2 0043003a005c006100640062002e006500780065\n");
        assert!(route_line(&r,0,Path::new(r"C:\adb.exe")).is_none());
        assert!(route_line(&r,3,Path::new("adb.exe")).is_none());
    }
    #[test]
    fn budget_countdown_steps_boundaries_ru_en_and_revoke() {
        let pin = "a".repeat(64);
        let steps = [
            Phase::Opening,
            Phase::Pin(pin.clone()),
            Phase::Pairing,
            Phase::Paired,
            Phase::Connecting,
            Phase::Authenticated,
            Phase::Visible,
        ];
        for (idx, ph) in steps.iter().enumerate() {
            for en in [false, true] {
                let Some((s, total, label)) = ph.step(en) else { panic!("expected step for {ph:?}"); };
                assert_eq!((s, total), (idx as u8 + 1, 7));
                assert!(!label.is_empty());
            }
        }
        for terminal in [Phase::Ended, Phase::Passed, Phase::Failed, Phase::Unavailable, Phase::Cancelled, Phase::TimedOut] {
            assert!(terminal.step(true).is_none() && terminal.step(false).is_none());
        }
        assert_eq!(Preview::remaining_secs_ceil(Duration::ZERO, 88), 0);
        assert_eq!(Preview::remaining_secs_ceil(Duration::from_nanos(1), 88), 1);
        assert_eq!(Preview::remaining_secs_ceil(Duration::from_secs(88), 88), 88);
        assert_eq!(Preview::remaining_secs_ceil(Duration::from_secs(120), 88), 88);

        let start = Instant::now();
        let deadline = start + TOTAL_BUDGET;
        let route = Route { serial: "USB_1".into(), revision: 1 };
        let other = Route { serial: "USB_1".into(), revision: 2 };
        let done_fill = egui::Color32::from_rgb(56, 178, 108);
        let cur_fill = egui::Color32::from_rgb(86, 168, 240);
        let wait_fill = egui::Color32::from_rgb(48, 52, 60);
        let inspect = |out: &egui::FullOutput| {
            let mut texts = Vec::new();
            let mut pills = (0usize, 0usize, 0usize);
            for s in &out.shapes {
                match &s.shape {
                    egui::Shape::Text(t) => texts.push(t.galley.text().to_owned()),
                    egui::Shape::Rect(r) if (r.rect.height() - 6.0).abs() < 0.1 => {
                        if r.fill == done_fill { pills.0 += 1; }
                        else if r.fill == cur_fill { pills.1 += 1; }
                        else if r.fill == wait_fill { pills.2 += 1; }
                    }
                    _ => {}
                }
            }
            let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
            (texts.join("\n"), pills, delay)
        };
        let render = |ctx: &egui::Context, p: &mut Preview, en: bool, r: Option<Route>, now: Instant| {
            let input = egui::RawInput {
                focused: true,
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 620.0))),
                ..Default::default()
            };
            let _ = ctx.run(input.clone(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    p.ui_at(ui, en, Path::new("synthetic-not-used"), r.clone(), now);
                });
            });
            ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    p.ui_at(ui, en, Path::new("synthetic-not-used"), r.clone(), now);
                });
            })
        };

        let cancel = Arc::new(adb_client::Cancel::default());
        let (tx, events) = mpsc::channel();
        let (commands, _rx) = mpsc::channel();
        let mut p = Preview {
            work: Some(Work { route: route.clone(), cancel: cancel.clone(), commands, events, deadline }),
            phase: Phase::Opening,
            epoch: 1,
            result_route: Some(route.clone()),
        };
        let ctx = egui::Context::default();
        // Start boundary (88/88 s, step 1/7) in RU and EN on narrow 300px viewport.
        assert_eq!(p.active_budget(Some(&route), start), Some((TOTAL_BUDGET, 1.0)));
        for en in [false, true] {
            let out = render(&ctx, &mut p, en, Some(route.clone()), start);
            let (txt, pills, delay) = inspect(&out);
            assert_eq!(pills, (0, 1, 6), "en={en}");
            assert!(delay > Duration::ZERO && delay <= REPAINT_INTERVAL, "en={en} delay={delay:?}");
            if en {
                assert!(txt.contains("Step 1/7"), "txt={txt}");
                assert!(txt.contains("Budget left: 88/88 s"), "txt={txt}");
                assert!(txt.contains("no per-step timers"), "txt={txt}");
            } else {
                assert!(txt.contains("Шаг 1/7"), "txt={txt}");
                assert!(txt.contains("Осталось: 88/88 с"), "txt={txt}");
                assert!(txt.contains("без таймеров шагов"), "txt={txt}");
            }
        }
        // Midpoint (44/88 s, step 2/7 with live PIN).
        let mid = start + Duration::from_secs(44);
        tx.send(Phase::Pin(pin.clone())).unwrap();
        assert_eq!(p.active_budget(Some(&route), mid), Some((Duration::from_secs(44), 0.5)));
        for en in [false, true] {
            let out = render(&ctx, &mut p, en, Some(route.clone()), mid);
            let (txt, pills, delay) = inspect(&out);
            assert_eq!(pills, (1, 1, 5), "en={en}");
            assert!(txt.contains(&pin), "en={en}");
            assert!(delay > Duration::ZERO && delay <= REPAINT_INTERVAL, "en={en} delay={delay:?}");
            assert!(txt.contains(if en { "Step 2/7" } else { "Шаг 2/7" }), "txt={txt}");
            assert!(txt.contains(if en { "Budget left: 44/88 s" } else { "Осталось: 44/88 с" }), "txt={txt}");
        }
        // Exact boundary 1 ns before deadline (still active, displays 1/88 s, never 0/88 s).
        let almost = deadline - Duration::from_nanos(1);
        tx.send(Phase::Visible).unwrap();
        p.reconcile_at(Some(&route), almost);
        let (rem, frac) = p.active_budget(Some(&route), almost).expect("active at deadline-1ns");
        assert_eq!(rem, Duration::from_nanos(1));
        assert!(frac > 0.0 && frac < 0.001);
        let out = render(&ctx, &mut p, true, Some(route.clone()), almost);
        let (txt, pills, delay) = inspect(&out);
        assert_eq!(pills, (6, 1, 0));
        assert!(txt.contains("Step 7/7") && txt.contains("Budget left: 1/88 s"), "txt={txt}");
        assert!(delay <= REPAINT_INTERVAL, "delay={delay:?}");

        // Exact deadline retires phase, hides countdown, step strip and any stale PIN.
        tx.send(Phase::Pin(pin.clone())).unwrap();
        let out = render(&ctx, &mut p, true, Some(route.clone()), deadline);
        let (txt, pills, _) = inspect(&out);
        assert_eq!(p.phase, Phase::TimedOut);
        assert!(cancel.canceled());
        assert_eq!(p.active_budget(Some(&route), deadline), None);
        assert_eq!(pills, (0, 0, 0));
        assert!(!txt.contains(&pin) && !txt.contains("Step ") && !txt.contains("Budget left"), "txt={txt}");

        // After worker exits, no unnecessary repaint is requested.
        drop(tx);
        p.reconcile_at(Some(&route), deadline);
        assert!(!p.busy());
        let idle_ctx = egui::Context::default();
        let _ = render(&idle_ctx, &mut p, true, Some(route.clone()), deadline);
        let out = render(&idle_ctx, &mut p, true, Some(route.clone()), deadline);
        let (_, pills, delay) = inspect(&out);
        assert_eq!(pills, (0, 0, 0));
        assert_eq!(delay, Duration::MAX, "delay={delay:?}");

        // Route revocation retires pending PIN and hides countdown/steps immediately.
        let cancel2 = Arc::new(adb_client::Cancel::default());
        let (tx2, events2) = mpsc::channel();
        let (cmd2, _rx2) = mpsc::channel();
        let pin2 = "b".repeat(64);
        let mut p2 = Preview {
            work: Some(Work { route: route.clone(), cancel: cancel2.clone(), commands: cmd2, events: events2, deadline }),
            phase: Phase::Pin(pin2.clone()),
            epoch: 2,
            result_route: Some(route),
        };
        let out = render(&ctx, &mut p2, true, Some(other), start);
        let (txt, pills, _) = inspect(&out);
        assert!(cancel2.canceled() && p2.phase == Phase::Cancelled);
        assert_eq!(pills, (0, 0, 0));
        assert!(!txt.contains(&pin2) && !txt.contains("Step ") && !txt.contains("Budget left"), "txt={txt}");
        drop(tx2);
    }
}
