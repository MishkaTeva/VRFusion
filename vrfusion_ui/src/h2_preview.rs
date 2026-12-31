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
enum Phase { Opening, Pin(String), Pairing, Paired, Connecting, Authenticated, Visible, Ended, Passed, Failed, Cancelled, Unavailable }
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gesture { Pair, Open }
impl Phase {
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

fn run(root: PathBuf, route: Route, epoch: u64, cancel: &adb_client::Cancel,
        commands: Receiver<Gesture>, events: &Sender<Phase>) -> Phase {
    let binary = root.join("tools/native_nvenc/vrfusion_gpu_consumer.exe");
    let adb = root.join("platform-tools/adb.exe");
    if cancel.canceled() { return Phase::Cancelled; }
    // This option exits before native mapping/driver/GPU initialization.
    let supported = process::run_process_with_timeout(&binary,
        &["--native-h2-preview-capabilities"], Duration::from_secs(2), false)
        .is_ok_and(|o| o.status.success() && matches!(o.stdout.as_slice(),
            b"GPU_NATIVE_H2_PREVIEW_CAPS:V1=1\r\n" | b"GPU_NATIVE_H2_PREVIEW_CAPS:V1=1\n"));
    if !supported { return Phase::Unavailable; }
    let Ok(found) = adb_client::selected_usb(&route.serial, cancel) else { return Phase::Failed; };
    let Some(line) = route_line(&found, epoch, &adb) else { return Phase::Failed; };
    if cancel.canceled() { return Phase::Cancelled; }
    let Ok(child) = Command::new(binary).args(["--h2-selected-preview-eye","720",
        "--host","127.0.0.1","--port","6004","--codec","h264","--hdr","off",
        "--bitrate","30","--fps","60","--seconds","25"])
        .creation_flags(CREATE_NO_WINDOW).stdin(Stdio::piped()).stdout(Stdio::piped())
        .stderr(Stdio::null()).spawn() else { return Phase::Failed; };
    let mut child = OwnedChild(child);
    let mut stdout = child.0.stdout.take();
    if child.0.stdin.as_mut().is_none_or(|pipe| pipe.write_all(line.as_bytes()).is_err()) { return Phase::Failed; }
    let mut partial = Vec::new();
    let mut phase = Phase::Opening;
    let deadline = Instant::now()+Duration::from_secs(88);
    loop {
        if cancel.canceled() { return Phase::Cancelled; }
        if Instant::now() >= deadline { return Phase::Failed; }
        match commands.try_recv() {
            Ok(command) => {
                let Some(bytes) = phase.gesture(command) else { return Phase::Failed; };
                if child.0.stdin.as_mut().is_none_or(|pipe| pipe.write_all(bytes).is_err()) { return Phase::Failed; }
            }
            Err(TryRecvError::Disconnected) => return Phase::Cancelled,
            Err(TryRecvError::Empty) => (),
        }
        let mut chunk = Vec::new();
        if process::drain_available(&mut stdout, &mut chunk, 16384).is_err() { return Phase::Failed; }
        for byte in chunk {
            if byte == b'\n' {
                if partial.last() == Some(&b'\r') { partial.pop(); }
                match phase.observe(&partial) {
                    Ok(true) => if events.send(phase.clone()).is_err() { return Phase::Cancelled; },
                    Ok(false) => (),
                    Err(()) => return Phase::Failed,
                }
                partial.clear();
            } else {
                if partial.len() >= 8192 { return Phase::Failed; }
                partial.push(byte);
            }
        }
        match child.0.try_wait() {
            Ok(Some(status)) => return if status.success() && phase == Phase::Visible { Phase::Passed } else { Phase::Failed },
            Err(_) => return Phase::Failed,
            Ok(None) => (),
        }
        thread::sleep(Duration::from_millis(20));
    }
}

struct Work { route: Route, cancel: Arc<adb_client::Cancel>, commands: Sender<Gesture>, events: Receiver<Phase> }
pub(crate) struct Preview { work: Option<Work>, phase: Phase, epoch: u64 }
impl Default for Preview {
    fn default() -> Self { Self { work: None, phase: Phase::Ended, epoch: 0 } }
}
impl Preview {
    pub(crate) fn busy(&self) -> bool { self.work.is_some() }
    pub(crate) fn cancel(&mut self) { if let Some(w) = &self.work { w.cancel.cancel(); self.phase = Phase::Cancelled; } }
    pub(crate) fn reconcile(&mut self, route: Option<&Route>) {
        if self.work.as_ref().is_some_and(|w| Some(&w.route) != route) { self.cancel(); }
        let Some(w) = &self.work else { return; };
        loop {
            match w.events.try_recv() {
                Ok(p) => { if !w.cancel.canceled() { self.phase = p; } }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if w.cancel.canceled() { self.phase = Phase::Cancelled; }
                    else if !matches!(self.phase, Phase::Ended | Phase::Passed | Phase::Failed | Phase::Unavailable | Phase::Cancelled) { self.phase = Phase::Failed; }
                    self.work = None; break;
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
        self.phase = Phase::Opening;
        self.work = Some(Work { route, cancel, commands: tx, events: event_rx });
        thread::spawn(move || {
            let result = run(root, worker_route, epoch, &worker_cancel, rx, &event_tx);
            let _ = event_tx.send(result);
        });
    }
    fn gesture(&mut self, gesture: Gesture) {
        if let Some(w) = &self.work {
            if !w.cancel.canceled() && self.phase.gesture(gesture).is_some() && w.commands.send(gesture).is_err() { self.cancel(); }
        }
    }
    pub(crate) fn ui(&mut self, ui: &mut egui::Ui, en: bool, root: &Path, route: Option<Route>) {
        self.reconcile(route.as_ref());
        ui.label(if en { "Protected USB video preview (experimental)" } else { "Защищённый USB-тест видео (эксперимент)" });
        ui.label(if en { "Requires an already READY native producer, one authorized USB phone and stopped phone tracking. H.264 SDR, 1440×720, 60 FPS, up to 25 s. No SteamVR startup or normal streaming fallback." }
            else { "Нужны уже готовый нативный источник READY, один авторизованный USB-телефон и остановленный трекинг. H.264 SDR, 1440×720, 60 FPS, до 25 с. SteamVR не запускается, обычный стрим не включается." });
        if ui.add_enabled(!self.busy() && route.is_some(), egui::Button::new(if en {"Start protected test"} else {"Начать защищённый тест"})).clicked() {
            if let Some(route) = route { self.start(root, route); }
        }
        match self.phase.clone() {
            Phase::Pin(pin) => {
                ui.label(if en {"Enter this public PC fingerprint on the phone and confirm local pairing."} else {"Введи этот публичный отпечаток ПК на телефоне и подтверди локальное сопряжение."});
                ui.monospace(&pin);
                if ui.button(if en {"Copy fingerprint"} else {"Скопировать отпечаток"}).clicked() { ui.ctx().copy_text(pin); }
                if ui.button(if en {"Phone pairing confirmed"} else {"Сопряжение на телефоне подтверждено"}).clicked() { self.gesture(Gesture::Pair); }
            }
            Phase::Paired => {
                ui.label(if en {"Now explicitly start protected video on the phone."} else {"Теперь явно запусти защищённое видео на телефоне."});
                if ui.button(if en {"Phone video confirmed"} else {"Видео на телефоне подтверждено"}).clicked() { self.gesture(Gesture::Open); }
            }
            Phase::Opening => { ui.label(if en {"Checking selected USB and READY producer…"} else {"Проверяю выбранный USB и готовность источника…"}); }
            Phase::Pairing | Phase::Connecting => { ui.label(if en {"Waiting for authenticated handshake…"} else {"Ожидание защищённого соединения…"}); }
            Phase::Authenticated => { ui.label(if en {"TLS connected; visible frame not yet proven."} else {"TLS подключён; видимый кадр пока не подтверждён."}); }
            Phase::Visible => { ui.label(if en {"Phone acknowledged a decoded frame submitted to its Surface."} else {"Телефон подтвердил декодированный кадр, отправленный на Surface."}); }
            Phase::Passed => {ui.label(if en {"Test ended with an authenticated Surface submission."} else {"Тест завершён с подтверждённой отправкой кадра на Surface."});}
            Phase::Failed => { ui.label(if en {"Test refused or interrupted. No fallback."} else {"Тест отклонён или прерван. Без переключения на обычный стрим."}); }
            Phase::Unavailable => { ui.label(if en {"Installed native binary has no H2 preview support."} else {"Установленный нативный бинарник не поддерживает H2-тест."}); }
            Phase::Cancelled => { ui.label(if en {"Cancelled."} else {"Отменено."}); }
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
            route: route.clone(), cancel: cancel.clone(), commands, events
        }), phase: Phase::Opening, epoch: 1 };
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
    fn private_route_canonical_and_bounded() {
        let r = SelectedUsb {serial:"USB_1".into(),usb:"usb:1-4.2".into(),transport:17};
        assert_eq!(route_line(&r,3,Path::new(r"C:\adb.exe")).unwrap(),
            "H2_ROUTE_V1 3 17 USB_1 usb:1-4.2 0043003a005c006100640062002e006500780065\n");
        assert!(route_line(&r,0,Path::new(r"C:\adb.exe")).is_none());
        assert!(route_line(&r,3,Path::new("adb.exe")).is_none());
    }
}
