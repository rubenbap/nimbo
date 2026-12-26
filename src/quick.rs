//! O que o Control Center mostra e muda: rede, Bluetooth, som, brilho e AirPods.
//! Vive em threads próprias, porque alguns destes pedidos demoram.

use crate::platform;
use crate::pods::{self, Pods};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{implement, Ref, Result, HSTRING};
use windows::Devices::Bluetooth::Advertisement::{
    BluetoothLEAdvertisementReceivedEventArgs, BluetoothLEAdvertisementWatcher, BluetoothLEManufacturerData,
};
use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothDevice};
use windows::Devices::Enumeration::{DeviceInformation, DeviceWatcher};
use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Foundation::TypedEventHandler;
use windows::Networking::Connectivity::NetworkInformation;
use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR, GetPhysicalMonitorsFromHMONITOR,
    SetMonitorBrightness, PHYSICAL_MONITOR,
};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl};
use windows::Win32::Media::Audio::{AUDIO_VOLUME_NOTIFICATION_DATA, eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::WinRT::IBufferByteAccess;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// `None`: o computador não tem.
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    pub network: String,
    pub volume: f32,
    pub muted: bool,
    pub brightness: Option<f32>,
    /// Saídas de som: nome e se é a que está em uso.
    pub outputs: Vec<(String, bool)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Order {
    /// O painel abriu: ler tudo.
    Look,
    Wifi,
    Bluetooth,
    Volume(f32),
    Mute,
    Brightness(f32),
    /// Passar o som para esta saída, pela ordem de `outputs`.
    Output(usize),
    /// O Windows avisou que o volume mudou.
    Heard,
}

/// A saída de som, com um pedido para ser avisado quando o volume mudar.
struct Speaker {
    volume: IAudioEndpointVolume,
    callback: IAudioEndpointVolumeCallback,
}
impl Speaker {
    fn new(tell: &Sender<Order>) -> Option<Speaker> {
        let volume = volume().ok()?;
        let callback: IAudioEndpointVolumeCallback = Ears(tell.clone()).into();
        unsafe { volume.RegisterControlChangeNotify(&callback).ok()? };
        Some(Speaker { volume, callback })
    }
}
impl Drop for Speaker {
    fn drop(&mut self) {
        unsafe {
            let _ = self.volume.UnregisterControlChangeNotify(&self.callback);
        }
    }
}
#[implement(IAudioEndpointVolumeCallback)]
struct Ears(Sender<Order>);
impl IAudioEndpointVolumeCallback_Impl for Ears_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        let _ = self.0.send(Order::Heard);
        Ok(())
    }
}

/// A interface com que o próprio painel de som do Windows troca de saída. Não
/// está documentada, mas é a que usam todas as apps que o fazem. Os primeiros
/// métodos só cá estão para a ordem bater certo.
#[windows::core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: windows::core::IUnknown {
    unsafe fn m0(&self) -> windows::core::HRESULT;
    unsafe fn m1(&self) -> windows::core::HRESULT;
    unsafe fn m2(&self) -> windows::core::HRESULT;
    unsafe fn m3(&self) -> windows::core::HRESULT;
    unsafe fn m4(&self) -> windows::core::HRESULT;
    unsafe fn m5(&self) -> windows::core::HRESULT;
    unsafe fn m6(&self) -> windows::core::HRESULT;
    unsafe fn m7(&self) -> windows::core::HRESULT;
    unsafe fn m8(&self) -> windows::core::HRESULT;
    unsafe fn m9(&self) -> windows::core::HRESULT;
    unsafe fn set_default_endpoint(&self, id: windows::core::PCWSTR, role: i32) -> windows::core::HRESULT;
}
const POLICY: windows::core::GUID = windows::core::GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

/// As saídas ligadas: identificador, nome e se é a escolhida.
fn outputs() -> Result<Vec<(HSTRING, String, bool)>> {
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Media::Audio::DEVICE_STATE_ACTIVE;
    use windows::Win32::System::Com::{CoTaskMemFree, STGM_READ};
    let id_of = |d: &windows::Win32::Media::Audio::IMMDevice| unsafe {
        let p = d.GetId()?;
        let s = p.to_hstring();
        CoTaskMemFree(Some(p.0.cast()));
        Ok::<_, windows::core::Error>(s)
    };
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let now = all.GetDefaultAudioEndpoint(eRender, eMultimedia).and_then(|d| id_of(&d)).unwrap_or_default();
        let list = all.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let mut v = vec![];
        for i in 0..list.GetCount()? {
            let d = list.Item(i)?;
            let id = id_of(&d)?;
            let name = d.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?.to_string();
            let on = id == now;
            v.push((id, name, on));
        }
        Ok(v)
    }
}
fn use_output(id: &HSTRING) -> Result<()> {
    unsafe {
        let p: IPolicyConfig = CoCreateInstance(&POLICY, None, CLSCTX_ALL)?;
        // Sistema, música e chamadas: as três de uma vez.
        (0..3).try_for_each(|role| p.set_default_endpoint(windows::core::PCWSTR(id.as_ptr()), role).ok())
    }
}

fn volume() -> Result<IAudioEndpointVolume> {
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        all.GetDefaultAudioEndpoint(eRender, eMultimedia)?.Activate(CLSCTX_ALL, None)
    }
}

/// O monitor principal, por DDC/CI. Muitos monitores de secretária aceitam.
fn with_monitor<T>(f: impl FnOnce(&PHYSICAL_MONITOR) -> Option<T>) -> Option<T> {
    unsafe {
        let m = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut n = 0;
        GetNumberOfPhysicalMonitorsFromHMONITOR(m, &mut n).ok()?;
        let mut v = vec![PHYSICAL_MONITOR::default(); n as usize];
        GetPhysicalMonitorsFromHMONITOR(m, &mut v).ok()?;
        let out = v.first().and_then(f);
        let _ = DestroyPhysicalMonitors(&v);
        out
    }
}
fn brightness() -> Option<(u32, u32, u32)> {
    with_monitor(|m| unsafe {
        let (mut lo, mut now, mut hi) = (0, 0, 0);
        // Cópia: a estrutura do Windows não garante o alinhamento do campo.
        let h = m.hPhysicalMonitor;
        (GetMonitorBrightness(h, &mut lo, &mut now, &mut hi) != 0 && hi > lo).then_some((lo, now, hi))
    })
}

fn radio(kind: RadioKind) -> Option<Radio> {
    Radio::GetRadiosAsync().ok()?.join().ok()?.into_iter().find(|r| r.Kind() == Ok(kind))
}
fn is_on(r: &Option<Radio>) -> Option<bool> {
    r.as_ref().map(|r| r.State() == Ok(RadioState::On))
}
fn flip(r: &Option<Radio>) {
    if let Some(r) = r {
        let to = if is_on(&Some(r.clone())) == Some(true) { RadioState::Off } else { RadioState::On };
        let _ = r.SetStateAsync(to).map(|a| a.join());
    }
}

fn sound(s: &mut State, speaker: &Option<Speaker>) {
    if let Some(v) = speaker.as_ref().map(|v| &v.volume) {
        unsafe {
            s.volume = v.GetMasterVolumeLevelScalar().unwrap_or(s.volume);
            s.muted = v.GetMute().is_ok_and(|m| m.as_bool());
        }
    }
}

fn list_outputs(s: &mut State, ids: &mut Vec<HSTRING>) {
    let all = outputs().unwrap_or_default();
    *ids = all.iter().map(|o| o.0.clone()).collect();
    s.outputs = all.into_iter().map(|o| (o.1, o.2)).collect();
}

/// Atende os pedidos do painel e os avisos de volume. Entre eles, dorme.
pub fn run(orders: Receiver<Order>, back: Sender<Order>, news: Sender<State>, wake: impl Fn()) {
    let _com = platform::init_com_free();
    let _ = Radio::RequestAccessAsync().map(|a| a.join());
    let (mut wifi, mut blue) = (None, None);
    let mut range = None;
    let mut speaker = Speaker::new(&back);
    let mut ids: Vec<HSTRING> = vec![];
    let mut s = State::default();
    let mut last = None;
    loop {
        let mut todo = match orders.recv_timeout(Duration::from_secs(30)) {
            Ok(o) => vec![o],
            Err(RecvTimeoutError::Timeout) => {
                // Pode ter mudado a saída de som (auscultadores, HDMI).
                speaker = None;
                speaker = speaker.or_else(|| Speaker::new(&back));
                vec![]
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        // Ao arrastar um regulador chegam muitos: do mesmo tipo só conta o último.
        while let Ok(o) = orders.try_recv() {
            if todo.last().is_some_and(|l| std::mem::discriminant(l) == std::mem::discriminant(&o)) && matches!(o, Order::Volume(_) | Order::Brightness(_) | Order::Heard) {
                todo.pop();
            }
            todo.push(o);
        }
        for o in todo {
            match o {
                Order::Heard => {}
                Order::Output(n) => {
                    if let Some(id) = ids.get(n) {
                        let _ = use_output(id);
                        speaker = None;
                        speaker = speaker.or_else(|| Speaker::new(&back));
                        list_outputs(&mut s, &mut ids);
                    }
                }
                Order::Look => {
                    speaker = None;
                    speaker = speaker.or_else(|| Speaker::new(&back));
                    (wifi, blue) = (radio(RadioKind::WiFi), radio(RadioKind::Bluetooth));
                    s.network = NetworkInformation::GetInternetConnectionProfile().and_then(|p| p.ProfileName()).map(|n| n.to_string()).unwrap_or_default();
                    list_outputs(&mut s, &mut ids);
                    range = brightness();
                    s.brightness = range.map(|(lo, now, hi)| (now.saturating_sub(lo)) as f32 / (hi - lo) as f32);
                }
                Order::Wifi => flip(&wifi),
                Order::Bluetooth => flip(&blue),
                Order::Volume(v) => {
                    if let Some(e) = speaker.as_ref().map(|s| &s.volume) {
                        unsafe {
                            let _ = e.SetMasterVolumeLevelScalar(v, std::ptr::null());
                            let _ = e.SetMute(false, std::ptr::null());
                        }
                    }
                }
                Order::Mute => {
                    if let Some(e) = speaker.as_ref().map(|s| &s.volume) {
                        unsafe {
                            let now = e.GetMute().is_ok_and(|m| m.as_bool());
                            let _ = e.SetMute(!now, std::ptr::null());
                        }
                    }
                }
                Order::Brightness(v) => {
                    if let Some((lo, _, hi)) = range {
                        let to = lo + ((hi - lo) as f32 * v).round() as u32;
                        with_monitor(|m| unsafe {
                            let h = m.hPhysicalMonitor;
                            Some(SetMonitorBrightness(h, to))
                        });
                        s.brightness = Some(v);
                    }
                }
            }
        }
        (s.wifi, s.bluetooth) = (is_on(&wifi), is_on(&blue));
        sound(&mut s, &speaker);
        if last.as_ref() != Some(&s) {
            last = Some(s.clone());
            if news.send(s.clone()).is_err() {
                return;
            }
            wake();
        }
    }
}

/// Ouve durante uns segundos os anúncios de AirPods que estejam mesmo ao lado.
fn listen(time: Duration) -> Result<Option<Pods>> {
    let best: Arc<Mutex<Option<(i16, Pods)>>> = Default::default();
    let w = BluetoothLEAdvertisementWatcher::new()?;
    let apple = BluetoothLEManufacturerData::new()?;
    apple.SetCompanyId(0x004c)?;
    w.AdvertisementFilter()?.Advertisement()?.ManufacturerData()?.Append(&apple)?;
    let found = best.clone();
    w.Received(&TypedEventHandler::new(move |_, e: Ref<BluetoothLEAdvertisementReceivedEventArgs>| {
        let e = e.ok()?;
        let near = e.RawSignalStrengthInDBm()?;
        if near < -65 {
            return Ok(()); // os de outra pessoa
        }
        for d in e.Advertisement()?.ManufacturerData()? {
            let data = d.Data()?;
            let len = data.Length()? as usize;
            let bytes = unsafe { std::slice::from_raw_parts(windows::core::Interface::cast::<IBufferByteAccess>(&data)?.Buffer()?, len) };
            if let (Some(p), Ok(mut b)) = (pods::parse(bytes), found.lock()) {
                if b.as_ref().is_none_or(|b| near >= b.0) {
                    *b = Some((near, p));
                }
            }
        }
        Ok(())
    }))?;
    w.Start()?;
    let end = Instant::now() + time;
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(250));
        // Com os dois lados lidos não é preciso esperar mais.
        if best.lock().is_ok_and(|b| b.as_ref().is_some_and(|b| b.1.left.is_some() && b.1.right.is_some())) {
            break;
        }
    }
    w.Stop()?;
    let out = best.lock().ok().and_then(|mut b| b.take()).map(|b| b.1);
    Ok(out)
}

/// Avisa quando se ligam uns AirPods. Só há procura por rádio logo a seguir a
/// um aparelho Bluetooth se ligar, nunca em contínuo.
pub fn airpods(news: Sender<Pods>, wake: impl Fn()) {
    let _com = platform::init_com_free();
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let watch = || -> Result<DeviceWatcher> {
        let aqs = BluetoothDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected)?;
        let w = DeviceInformation::CreateWatcherAqsFilter(&aqs)?;
        let ready = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let r = ready.clone();
        w.Added(&TypedEventHandler::new(move |_, d: Ref<DeviceInformation>| {
            // Os que já estavam ligados no arranque não são novidade.
            if r.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = tx.send(d.ok()?.Name()?.to_string());
            }
            Ok(())
        }))?;
        w.EnumerationCompleted(&TypedEventHandler::new(move |_, _| {
            ready.store(true, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }))?;
        // O Windows só mantém o observador atualizado se houver quem ouça tudo.
        w.Updated(&TypedEventHandler::new(|_, _| Ok(())))?;
        w.Removed(&TypedEventHandler::new(|_, _| Ok(())))?;
        w.Start()?;
        Ok(w)
    };
    let Ok(_watcher) = watch() else { return };
    for name in rx {
        let known = name.to_lowercase().contains("airpods");
        let found = listen(Duration::from_secs(8)).ok().flatten();
        let Some(mut p) = found.or_else(|| known.then(Pods::default)) else { continue };
        p.name = HSTRING::from(name).to_string();
        if news.send(p).is_err() {
            return;
        }
        wake();
    }
}
