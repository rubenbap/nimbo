//! As janelas da barra e o ciclo de eventos.
//!
//! São duas, ambas do tamanho do ecrã: a que se vê deixa passar todos os cliques; a que
//! recebe o rato é invisível e tem a forma da dock e da barra de menus, para que tudo o
//! resto continue clicável por baixo.

use crate::bar::{Action, Bar, Do, Menu, START, TOP};
use crate::config::Config;
use crate::icons::IconImage;
use crate::model::{self, Pin};
use crate::platform::{self, Player, Song};
use crate::pods::Pods;
use crate::quick::{self, Order, State};
use crate::taskbar;
use crate::weather::{self, Weather};
use smooth_compose::Gfx;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use windows::core::{w, Interface, Result, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM, COLORREF};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, SetWindowRgn, RGN_OR};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::{SHAppBarMessage, ABE_BOTTOM, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum End {
    Quit,
    Restart,
}

/// Há resultados à espera nos canais das threads.
const WM_NEWS: u32 = WM_APP + 1;
const WM_APPBAR: u32 = WM_APP + 2;
const WM_ORPHAN: u32 = WM_APP + 3;
const WM_TRASH: u32 = WM_APP + 4;
/// HSHELL_FLASH: uma janela pede atenção.
const FLASH: u32 = 0x8006;
/// HSHELL_WINDOWCREATED.
const CREATED: u32 = 1;
/// HSHELL_REDRAW.
const REDRAW: u32 = 6;
const SECOND: usize = 1;
const DANCE: usize = 2;
const LIGHTS: usize = 3;

#[derive(Debug)]
enum Event {
    Move(f32, f32),
    Leave,
    Down(f32, f32),
    Up(f32, f32),
    Middle(f32, f32),
    Right(f32, f32),
    Wheel(f32, f32, f32),
    Timer(usize),
    /// Mudou alguma coisa na reciclagem.
    Trash,
    News,
    /// O Windows avisa que uma janela abriu, fechou, mudou ou pede atenção.
    Shell(u32, isize),
    AppBar,
    TaskbarCreated,
    WinE,
    Quit,
}

thread_local! {
    static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(vec![]) };
    /// Mensagens com número atribuído pelo Windows: SHELLHOOK e TaskbarCreated.
    static NUMBERS: RefCell<(u32, u32)> = const { RefCell::new((0, 0)) };
}

/// Só toma nota do que aconteceu; quem trata é o ciclo principal.
unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let at = || ((lp.0 as i16) as f32, ((lp.0 >> 16) as i16) as f32);
    let (shell, created) = NUMBERS.with_borrow(|n| *n);
    let event = match msg {
        WM_MOUSEMOVE => Event::Move(at().0, at().1),
        WM_MOUSELEAVE => Event::Leave,
        WM_LBUTTONDOWN => Event::Down(at().0, at().1),
        WM_LBUTTONUP => Event::Up(at().0, at().1),
        WM_MBUTTONUP => Event::Middle(at().0, at().1),
        WM_RBUTTONUP => Event::Right(at().0, at().1),
        // As janelas começam no canto do ecrã: as medidas são as mesmas.
        WM_MOUSEWHEEL => Event::Wheel(at().0, at().1, (wp.0 >> 16) as i16 as f32 / 120.0),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_TIMER => Event::Timer(wp.0),
        WM_NEWS => Event::News,
        WM_HOTKEY => Event::WinE,
        WM_APPBAR => Event::AppBar,
        WM_TRASH => Event::Trash,
        WM_CLOSE | WM_ORPHAN => Event::Quit,
        WM_ENDSESSION if wp.0 != 0 => {
            // O Windows vai terminar a sessão: não há tempo para mais nada.
            taskbar::restore();
            return LRESULT(0);
        }
        m if m != 0 && m == shell => Event::Shell(wp.0 as u32, lp.0),
        m if m != 0 && m == created => Event::TaskbarCreated,
        _ => return unsafe { DefWindowProcW(h, msg, wp, lp) },
    };
    EVENTS.with_borrow_mut(|e| e.push(event));
    // As mensagens "enviadas" não fazem GetMessage regressar; esta faz.
    if msg == created {
        let _ = unsafe { PostMessageW(Some(h), WM_NULL, WPARAM(0), LPARAM(0)) };
    }
    LRESULT(0)
}

struct IconJob {
    key: String,
    target: String,
    icon: Option<String>,
}

struct App {
    show: HWND,
    input: HWND,
    bar: Bar,
    k: f32,
    screen: (i32, i32),
    /// A taskbar do Windows está escondida.
    alone: bool,
    /// Fundo da barra no ecrã.
    bottom: i32,
    pins: Vec<Pin>,
    windows: platform::Windows,
    load: platform::Load,
    jobs: Sender<IconJob>,
    icons: Receiver<(String, IconImage)>,
    asked: HashSet<String>,
    songs: Receiver<Option<Song>>,
    player: Sender<Option<Player>>,
    states: Receiver<State>,
    orders: Sender<Order>,
    pods: Receiver<Pods>,
    weather: Receiver<Weather>,
    /// A reciclagem mudou e ainda não se foi ver.
    trash: bool,
    /// Janelas do Explorador do Windows já vistas, e quando pela última vez.
    explorers: HashMap<isize, Instant>,
    /// Até quando deixar abrir o do Windows, a pedido.
    spare: Option<Instant>,
    /// Moldura da janela da frente, há quantas voltas está parada e os botões dela.
    /// O Win+E chega-nos diretamente.
    win_e: bool,
    caption: Option<(isize, (i32, i32, i32, i32))>,
    buttons: Option<(i32, i32, i32, i32)>,
    still: u32,
    skip: Option<(isize, bool)>,
    away: bool,
    inside: bool,
    dance: u32,
    ticks: u32,
    /// Há títulos por atualizar.
    stale: bool,
    /// Segundos sem ninguém mexer na barra.
    quiet: u32,
    cfg: Config,
}

fn metrics() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

pub fn run(guard: Option<u32>) -> Result<End> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _com = platform::init_com();
        // O compositor precisa de uma fila nesta thread enquanto ela viver.
        let _queue = CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })?;
        NUMBERS.set((RegisterWindowMessageW(w!("SHELLHOOK")), RegisterWindowMessageW(w!("TaskbarCreated"))));

        let module = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: module.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("NimboBar"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let make = |ex: WINDOW_EX_STYLE| {
            let ex = ex | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED;
            CreateWindowExW(ex, w!("NimboBar"), w!("Nimbo"), WS_POPUP, 0, 0, 1, 1, None, None, Some(module.into()), None)
        };
        let show = make(WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT)?;
        let input = make(WINDOW_EX_STYLE(0))?;
        // Uma janela em camadas só se vê depois de se lhe dar uma opacidade.
        SetLayeredWindowAttributes(show, COLORREF(0), 255, LWA_ALPHA)?;
        // Praticamente invisível, mas o rato encontra-a.
        SetLayeredWindowAttributes(input, COLORREF(0), 1, LWA_ALPHA)?;
        let on = BOOL(1);
        let _ = DwmSetWindowAttribute(show, DWMWA_USE_HOSTBACKDROPBRUSH, (&on as *const BOOL).cast(), 4);

        let cfg = Config::load_or_create();
        let (k, screen) = (GetDpiForWindow(show) as f32 / 96.0, metrics());
        let gfx = Gfx::new()?;
        let target = gfx.compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(show, false)?;
        let size = (screen.0 as f32, screen.1 as f32);
        let bar = Bar::new(gfx, cfg.clone(), size, k)?;
        target.SetRoot(&bar.root)?;

        let mut pins: Vec<Pin> = cfg
            .apps
            .iter()
            // Uma app que não está instalada não ganha botão.
            .filter(|a| !a.target.contains(":\\") || std::path::Path::new(&a.target).exists())
            .map(|a| Pin { name: a.name.clone(), target: a.target.clone(), icon: a.icon.clone(), exes: model::exes_of(&a.target, "") })
            .collect();
        if cfg.import_taskbar {
            pins.extend(platform::taskbar_pins());
        }
        // Com o nosso a substituí-lo, o do Windows não precisa de botão.
        if cfg.replace_explorer && pins.iter().any(|p| p.target == model::FILES) {
            pins.retain(|p| !p.exes.iter().any(|e| e == "explorer.exe"));
        }

        let back = input.0 as isize;
        // Só o tamanho que se vai ver: um ícone de 256 px ocupa quatro vezes mais.
        let side = if bar.largest_icon() <= 128.0 { 128 } else { 256 };
        let (jobs, icons) = icon_thread(back, side);
        let (songs, player) = music_thread(back, cfg.show_music);
        let (orders, todo) = channel();
        let (tell, states) = channel();
        let again = orders.clone();
        std::thread::spawn(move || quick::run(todo, again, tell, || post(back, WM_NEWS)));
        // O estado de partida; daí em diante são os avisos do Windows.
        let _ = orders.send(Order::Look);
        let (tell, pods) = channel();
        if cfg.show_airpods {
            std::thread::spawn(move || quick::airpods(tell, || post(back, WM_NEWS)));
        }
        let (tell, forecast) = channel();
        let city = cfg.weather.trim().to_owned();
        if !city.is_empty() {
            std::thread::spawn(move || {
                weather::run(city, |w| {
                    let ok = tell.send(w).is_ok();
                    post(back, WM_NEWS);
                    ok
                })
            });
        }
        let mut app = App {
            show,
            input,
            bar,
            k,
            screen,
            alone: false,
            bottom: screen.1,
            pins: model::unique(pins),
            windows: Default::default(),
            load: Default::default(),
            jobs,
            icons,
            asked: HashSet::new(),
            songs,
            player,
            states,
            orders,
            pods,
            weather: forecast,
            trash: false,
            explorers: HashMap::new(),
            spare: None,
            win_e: false,
            caption: None,
            buttons: None,
            still: 0,
            skip: None,
            away: false,
            inside: false,
            dance: 0,
            ticks: 0,
            stale: false,
            quiet: 0,
            cfg,
        };
        app.load.read();
        // O botão Iniciar leva o logótipo do Windows; se não o encontrar, fica o N.
        let _ = app.jobs.send(IconJob { key: START.into(), target: String::new(), icon: None });
        // As que já estavam abertas ficam como estão.
        app.explorers = app.windows.list().iter().filter(|w| is_explorer(w)).map(|w| (w.hwnd, Instant::now())).collect();
        app.refresh()?;
        app.bar.layout()?;

        // Só agora, com a barra pronta, se mexe na taskbar. E só se houver quem a reponha.
        app.alone = guard.is_some() && app.cfg.taskbar != "manter" && taskbar::hide();
        app.bar.alone = app.alone;
        for w in [show, input] {
            SetWindowPos(w, Some(HWND_TOPMOST), 0, 0, screen.0, screen.1, SWP_NOACTIVATE)?;
        }
        app.bottom = -1;
        app.app_bar(ABM_NEW, false);
        app.app_bar(ABM_NEW, true);
        app.place()?;
        app.reshape();
        let _ = ShowWindow(show, SW_SHOWNOACTIVATE);
        let _ = ShowWindow(input, SW_SHOWNOACTIVATE);
        if let Some(pid) = guard {
            watch(pid, back);
        }
        // Uma versão anterior mudava o Win+E no registo, e o Windows 11 já não liga.
        crate::startup::forget_win_e();
        // Só resulta se o Windows não o tiver para si: ver "Win+E direto" no menu.
        if app.cfg.replace_explorer {
            use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, MOD_NOREPEAT, MOD_WIN, VK_E};
            app.win_e = RegisterHotKey(Some(input), 1, MOD_WIN | MOD_NOREPEAT, VK_E.0 as u32).is_ok();
            app.bar.win_e = crate::startup::win_e_free();
            platform::note(if app.win_e { "Win+E é nosso" } else { "Win+E é do Windows" });
        }
        if app.cfg.show_trash {
            platform::watch_trash(input, WM_TRASH);
        }
        let _ = RegisterShellHookWindow(input);
        SetTimer(Some(input), SECOND, 1000, None);
        if app.cfg.mac_buttons {
            SetTimer(Some(input), LIGHTS, 40, None);
        }

        let end = app.cycle();
        app.app_bar(ABM_REMOVE, false);
        app.app_bar(ABM_REMOVE, true);
        let _ = DeregisterShellHookWindow(input);
        end
    }
}

/// Se o guarda morrer, já ninguém garante a taskbar: a barra fecha e repõe-na.
fn watch(pid: u32, back: isize) {
    use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE};
    std::thread::spawn(move || unsafe {
        if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(p, INFINITE);
        }
        post(back, WM_ORPHAN);
    });
}

fn post(h: isize, msg: u32) {
    unsafe {
        let _ = PostMessageW(Some(HWND(h as _)), msg, WPARAM(0), LPARAM(0));
    }
}

fn icon_thread(back: isize, side: i32) -> (Sender<IconJob>, Receiver<(String, IconImage)>) {
    let (jobs, todo) = channel::<IconJob>();
    let (done, icons) = channel();
    std::thread::spawn(move || {
        let _com = platform::init_com();
        let mut full = None;
        for j in todo {
            let img = if j.key == START {
                platform::windows_logo()
            } else if j.key == model::TRASH {
                // Contar o que lá está pode demorar: por isso é aqui, e só se
                // desenha outra vez quando enche ou esvazia.
                let now = platform::trash_full();
                if full.replace(now) == Some(now) {
                    continue;
                }
                platform::trash_icon(now, side)
            } else { platform::load_icon(&j.target, j.icon.as_deref(), side)
            };
            if let Some(img) = img {
                if done.send((j.key, img)).is_err() {
                    return;
                }
                post(back, WM_NEWS);
            }
        }
    });
    (jobs, icons)
}

/// `None` no canal dos pedidos: a música mudou, é preciso voltar a ler.
fn music_thread(back: isize, on: bool) -> (Receiver<Option<Song>>, Sender<Option<Player>>) {
    let (news, songs) = channel();
    let (player, orders) = channel::<Option<Player>>();
    let changed = player.clone();
    std::thread::spawn(move || {
        if !on {
            return;
        }
        let _com = platform::init_com_free();
        let Some(media) = platform::media() else { return };
        let mut follow = platform::Follow::new(&media, move || {
            let _ = changed.send(None);
        });
        let mut last = None;
        loop {
            follow.update(&media);
            let now = platform::song(&media);
            if now != last {
                last = now.clone();
                if news.send(now).is_err() {
                    return;
                }
                post(back, WM_NEWS);
            }
            // Dorme até haver um aviso. O minuto é só para o caso de se perder algum.
            let mut next = match orders.recv_timeout(Duration::from_secs(60)) {
                Ok(o) => Some(o),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                Err(_) => return,
            };
            // Ao mudar de faixa chegam vários avisos seguidos: lê-se uma vez.
            if next == Some(None) {
                std::thread::sleep(Duration::from_millis(80));
            }
            while let Some(o) = next {
                if let Some(o) = o {
                    platform::control(&media, o);
                }
                next = orders.try_recv().ok();
            }
        }
    });
    (songs, player)
}

impl App {
    fn cycle(&mut self) -> Result<End> {
        let mut msg = MSG::default();
        loop {
            unsafe {
                if GetMessageW(&mut msg, None, 0, 0).0 <= 0 {
                    return Ok(End::Quit);
                }
                DispatchMessageW(&msg);
            }
            for e in EVENTS.take() {
                if let Some(end) = self.handle(e)? {
                    return Ok(end);
                }
            }
        }
    }

    fn handle(&mut self, e: Event) -> Result<Option<End>> {
        match e {
            Event::Move(x, y) => {
                self.quiet = 0;
                if !std::mem::replace(&mut self.inside, true) {
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.input, dwHoverTime: 0 };
                    unsafe { TrackMouseEvent(&mut t)? };
                }
                if self.bar.hover(x, y)? {
                    self.reshape();
                }
                self.slid();
            }
            Event::Leave => {
                self.inside = false;
                if self.bar.leave()? {
                    self.reshape();
                }
            }
            Event::Down(x, y) => {
                // Um clique fora do que está aberto só serve para o fechar.
                let at = self.bar.action_at(x, y);
                let empty = at == Some(Action::Nothing) && y < TOP * self.k;
                if self.bar.anything_open() && (empty || matches!(at, None | Some(Action::App(_) | Action::Start))) {
                    self.bar.close_all()?;
                    self.reshape();
                    return Ok(None);
                }
                // Os menus abrem ao carregar, como no Mac.
                if let Some(Action::Menu(m)) = self.bar.action_at(x, y) {
                    let at = self.bar.left_of(x, y);
                    self.bar.open_menu(m, at)?;
                    self.reshape();
                    return Ok(None);
                }
                self.bar.press(x, y)?;
                if self.bar.slid().is_some() {
                    unsafe { SetCapture(self.input) };
                    self.slid();
                }
            }
            Event::Up(x, y) => {
                unsafe {
                    let _ = ReleaseCapture();
                }
                if let Some(a) = self.bar.release(x, y) {
                    return self.act(a);
                }
            }
            Event::Middle(x, y) => {
                // Botão do meio: outra janela da mesma app.
                if let Some(a @ Action::App(n)) = self.bar.action_at(x, y) {
                    self.bar.hop(&a)?;
                    self.open(n);
                }
            }
            Event::Right(x, y) => {
                self.bar.close_all()?;
                if y > TOP * self.k {
                    let n = match self.bar.action_at(x, y) {
                        Some(Action::App(n)) => Some(n),
                        _ => None,
                    };
                    self.bar.leave()?;
                    self.bar.open_menu(Menu::Dock(n), x / self.k)?;
                }
                self.reshape();
            }
            Event::Wheel(x, y, n) => {
                self.quiet = 0;
                if let Some(o) = self.bar.wheel(x, y, n)? {
                    let _ = self.orders.send(o);
                }
            }
            // Apagar mil ficheiros avisa mil vezes: vê-se na próxima volta do relógio.
            Event::Trash => self.trash = true,
            Event::Timer(DANCE) => {
                self.dance += 1;
                self.bar.dance(self.dance)?;
                if !self.bar.dancing() || self.away {
                    unsafe {
                        let _ = KillTimer(Some(self.input), DANCE);
                    }
                }
            }
            Event::Timer(LIGHTS) => self.track()?,
            Event::Timer(_) => return self.second(),
            Event::News => {
                self.quiet = 0;
                while let Ok((key, img)) = self.icons.try_recv() {
                    self.bar.set_picture(&key, img)?;
                }
                while let Ok(s) = self.songs.try_recv() {
                    self.bar.set_song(s)?;
                    if self.bar.dancing() {
                        unsafe { SetTimer(Some(self.input), DANCE, 420, None) };
                    }
                }
                while let Ok(s) = self.states.try_recv() {
                    self.bar.set_quick(s)?;
                }
                while let Ok(w) = self.weather.try_recv() {
                    self.bar.set_weather(w)?;
                }
                while let Ok(p) = self.pods.try_recv() {
                    self.bar.show_pods(p)?;
                    self.reshape();
                }
            }
            Event::Shell(what, h) => {
                // Uma janela do Explorador acabou de nascer: esconde-se já, antes
                // de fazer a volta às outras janelas.
                if what == CREATED && self.cfg.replace_explorer && platform::is_explorer(h) {
                    self.replace(h, true);
                }
                if what == FLASH {
                    self.bar.set_wants(h)?;
                }
                // Só mudou um título ou ícone: há apps que o fazem sem parar, por
                // isso fica para a próxima volta do relógio.
                if what == REDRAW {
                    self.stale = true;
                    return Ok(None);
                }
                self.step_aside();
                self.refresh()?;
            }
            Event::AppBar => {
                self.step_aside();
                self.place()?;
            }
            Event::TaskbarCreated => {
                // O Explorador recomeçou: a taskbar é nova e a reserva de espaço perdeu-se.
                if self.alone {
                    taskbar::hide();
                }
                self.app_bar(ABM_NEW, false);
                self.app_bar(ABM_NEW, true);
                self.bottom = -1;
                self.place()?;
            }
            Event::WinE => launch(model::FILES.into()),
            Event::Quit => return Ok(Some(End::Quit)),
        }
        Ok(None)
    }

    fn second(&mut self) -> Result<Option<End>> {
        self.ticks += 1;
        self.step_aside();
        if self.away {
            return Ok(None); // em jogo não se gasta nada
        }
        // Outra resolução ou escala: recomeça com as medidas certas.
        if metrics() != self.screen || unsafe { GetDpiForWindow(self.show) } as f32 / 96.0 != self.k {
            return Ok(Some(End::Restart));
        }
        if self.alone {
            taskbar::keep_hidden();
        }
        self.bar.sweep()?;
        self.bar.set_time(platform::clock())?;
        if self.cfg.show_system && self.ticks % 2 == 0 {
            let l = self.load.read();
            self.bar.set_load(l)?;
        }
        // As janelas novas avisam sozinhas; isto apanha só o que escapar.
        if std::mem::take(&mut self.stale) || self.ticks % 5 == 0 {
            self.refresh()?;
        }
        // De cinco em cinco minutos, para o caso de se perder um aviso.
        if self.cfg.show_trash && (std::mem::take(&mut self.trash) || self.ticks % 300 == 0) {
            let _ = self.jobs.send(IconJob { key: model::TRASH.into(), target: String::new(), icon: None });
        }
        // Sossegada: devolve a memória que só serve para desenhar depressa.
        self.quiet += 1;
        if self.quiet == 5 {
            self.bar.trim();
        }
        Ok(None)
    }

    /// Lê as janelas abertas e pede os ícones que faltarem.
    fn refresh(&mut self) -> Result<()> {
        let wins = self.windows.list();
        if self.cfg.replace_explorer {
            // Ao abrir, saem e voltam à lista por instantes. Mas o Windows também
            // guarda janelas fechadas para as reutilizar: ao fim de 2 s, é outra.
            let now = Instant::now();
            self.explorers.retain(|h, seen| platform::exists(*h) && now.duration_since(*seen).as_secs() < 2);
            for w in wins.iter().filter(|w| is_explorer(w)) {
                self.replace(w.hwnd, false);
            }
        }
        let mut items = model::items(&self.pins, &wins);
        if self.cfg.show_trash {
            items.push(model::trash());
        }
        for i in &items {
            if self.asked.insert(i.key.clone()) {
                let _ = self.jobs.send(IconJob { key: i.key.clone(), target: i.target.clone(), icon: i.icon.clone() });
            }
        }
        if self.bar.set_items(items)? {
            self.reshape();
        }
        self.bar.set_active(platform::foreground())
    }

    /// Segue a janela da frente para lhe pôr os botões do Mac. Enquanto ela se
    /// mexe, ficam escondidos: assim nunca se veem a correr atrás dela.
    fn track(&mut self) -> Result<()> {
        const REST: u32 = 3;
        let h = platform::foreground();
        if self.skip.is_none_or(|s| s.0 != h) {
            let exe = platform::exe_of(h);
            self.skip = Some((h, self.cfg.mac_buttons_skip.iter().any(|s| s.eq_ignore_ascii_case(&exe))));
        }
        let wanted = !self.away && !self.bar.anything_open() && self.skip != Some((h, true));
        let now = if wanted { platform::frame_of(h).map(|r| (h, r)) } else { None };
        if now != self.caption {
            (self.caption, self.still, self.buttons) = (now, 0, None);
            if self.bar.set_lights(None)? {
                self.reshape();
            }
            return Ok(());
        }
        self.still = self.still.saturating_add(1);
        // A cor muda com o tema ou o separador: volta a vê-la de segundo a segundo.
        if self.still != REST && self.still % 25 != 0 {
            return Ok(());
        }
        let Some((h, frame)) = now else { return Ok(()) };
        if self.still == REST {
            self.buttons = platform::caption_buttons(h, frame, self.k);
        }
        // Sem botões do Windows, ou sem uma cor lisa para os tapar, ficam os da app.
        let k = self.k;
        let to = self.buttons.and_then(|(x, y, w, t)| {
            let c = platform::plain_color(x - 3, y, t)?;
            Some((h, smooth_shapes::rect(x as f32 / k, y as f32 / k, w as f32 / k, t as f32 / k), smooth_shapes::color::rgb(c)))
        });
        if self.bar.set_lights(to)? {
            self.reshape();
        }
        Ok(())
    }

    /// Troca uma janela do Explorador do Windows pela nossa, se ainda não a viu.
    fn replace(&mut self, h: isize, now: bool) {
        if self.explorers.insert(h, Instant::now()).is_some() || self.spare.take().is_some_and(|t| Instant::now() <= t) {
            return;
        }
        if now {
            platform::hide(h);
        }
        std::thread::spawn(move || {
            let _com = platform::init_com();
            platform::take_over(h);
        });
    }

    /// Sai da frente de jogos e vídeos em ecrã inteiro.
    fn step_aside(&mut self) {
        let away = platform::fullscreen();
        platform::AWAY.store(away, std::sync::atomic::Ordering::Relaxed);
        if std::mem::replace(&mut self.away, away) != away {
            let cmd = if away { SW_HIDE } else { SW_SHOWNOACTIVATE };
            unsafe {
                let _ = ShowWindow(self.show, cmd);
                let _ = ShowWindow(self.input, cmd);
                if !away && self.bar.dancing() {
                    SetTimer(Some(self.input), DANCE, 420, None);
                }
            }
        }
    }

    /// Fala com o Windows sobre o espaço reservado: em baixo para a dock, em
    /// cima para a barra de menus. Cada faixa tem de pertencer a uma janela diferente.
    fn app_bar(&self, what: u32, top: bool) -> APPBARDATA {
        let (w, h) = self.screen;
        let mut d = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: if top { self.show } else { self.input },
            uCallbackMessage: WM_APPBAR,
            uEdge: if top { ABE_TOP } else { ABE_BOTTOM },
            rc: if top {
                RECT { left: 0, top: 0, right: w, bottom: (TOP * self.k).round() as i32 }
            } else {
                RECT { left: 0, top: h - self.strip(), right: w, bottom: h }
            },
            ..Default::default()
        };
        unsafe { SHAppBarMessage(what, &mut d) };
        d
    }
    fn strip(&self) -> i32 {
        ((self.cfg.dock_height + self.cfg.bottom_margin + 6.0) * self.k).round() as i32
    }

    /// Reserva as faixas, para as janelas maximizadas não ficarem por baixo. Com
    /// a taskbar visível, o Windows devolve o espaço por cima dela.
    fn place(&mut self) -> Result<()> {
        let mut d = self.app_bar(ABM_QUERYPOS, false);
        let bottom = if self.alone { self.screen.1 } else { d.rc.bottom };
        if bottom == self.bottom {
            return Ok(());
        }
        self.bottom = bottom;
        d.rc.bottom = bottom;
        d.rc.top = bottom - self.strip();
        unsafe { SHAppBarMessage(ABM_SETPOS, &mut d) };
        self.app_bar(ABM_SETPOS, true);
        self.bar.set_floor(bottom as f32)?;
        self.reshape();
        Ok(())
    }

    /// Dá à janela do rato a forma do que se vê.
    fn reshape(&self) {
        unsafe {
            let all = CreateRectRgn(0, 0, 0, 0);
            for r in self.bar.solid() {
                let one = CreateRectRgn(r.x as i32, r.y as i32, r.right().ceil() as i32, r.bottom().ceil() as i32);
                CombineRgn(Some(all), Some(all), Some(one), RGN_OR);
                let _ = DeleteObject(one.into());
            }
            // A partir daqui a região é do Windows.
            SetWindowRgn(self.input, Some(all), false);
        }
    }

    fn panel(&mut self, on: bool) -> Result<()> {
        if on {
            let _ = self.orders.send(Order::Look);
        }
        self.bar.leave()?;
        if on { self.bar.open_panel(true)? } else { self.bar.close_all()? }
        self.reshape();
        Ok(())
    }
    fn slid(&self) {
        if let Some(o) = self.bar.slid() {
            let _ = self.orders.send(o);
        }
    }

    fn open(&mut self, n: usize) {
        if let Some(t) = self.bar.item(n).map(|i| i.target.clone()) {
            self.start(t);
        }
    }
    fn start(&mut self, target: String) {
        // A reciclagem só o Windows a sabe mostrar: a janela dele fica.
        if target == model::TRASH {
            self.spare = Some(Instant::now() + Duration::from_secs(6));
        }
        launch(target);
    }

    fn act(&mut self, a: Action) -> Result<Option<End>> {
        match a {
            Action::Start => {
                self.bar.hop(&a)?;
                unsafe { DefWindowProcW(self.input, WM_SYSCOMMAND, WPARAM(SC_TASKLIST as usize), LPARAM(0)) };
            }
            Action::App(n) => {
                let wins = self.bar.item(n).map(|i| i.wins.clone()).unwrap_or_default();
                if wins.is_empty() {
                    self.bar.hop(&a)?;
                    self.open(n);
                } else {
                    platform::activate(&wins);
                }
            }
            Action::Load => platform::launch("taskmgr.exe"),
            Action::Music(k) => {
                let _ = self.player.send(Some(k.into()));
            }
            Action::Control => self.panel(!self.bar.panel_open())?,
            Action::Order(o) => {
                let _ = self.orders.send(o);
            }
            Action::Open(what) => {
                self.panel(false)?;
                platform::launch(what);
            }
            Action::Lock => {
                self.panel(false)?;
                unsafe {
                    let _ = windows::Win32::System::Shutdown::LockWorkStation();
                }
            }
            Action::Light(n) => {
                if let Some((h, ..)) = self.bar.lights() {
                    match n {
                        0 => platform::close(&[h]),
                        1 => platform::minimize(h),
                        _ => platform::maximize(h),
                    }
                }
            }
            Action::Do(d) => {
                self.bar.close_all()?;
                self.reshape();
                return self.carry_out(d);
            }
            Action::Slide(_) | Action::Menu(_) | Action::Nothing => {}
            Action::Calendar | Action::Weather => {
                self.bar.leave()?;
                self.bar.open_month(!self.bar.month_open())?;
                self.reshape();
            }
            Action::Turn(n) => self.bar.turn(n)?,
        }
        Ok(None)
    }

    /// O que se escolheu num menu.
    fn carry_out(&mut self, d: Do) -> Result<Option<End>> {
        match d {
            Do::Launch(target) => self.start(target),
            Do::EmptyTrash => {
                std::thread::spawn(|| {
                    let _com = platform::init_com();
                    platform::empty_trash();
                });
            }
            Do::Close(w) => platform::close(&w),
            Do::Focus(w) => platform::focus(w),
            Do::Hide(w) => w.into_iter().for_each(platform::minimize),
            Do::Unhide(w) => w.into_iter().for_each(platform::unhide),
            Do::Reveal(path) => platform::reveal(&path),
            Do::Maximize(w) => platform::maximize(w),
            Do::Half(w, right) => platform::half(w, right),
            Do::Lock => unsafe {
                let _ = windows::Win32::System::Shutdown::LockWorkStation();
            },
            Do::PowerOff => {
                std::thread::spawn(|| {
                    let _com = platform::init_com();
                    platform::power_dialog();
                });
            }
            Do::Config => {
                if let Some(p) = Config::file() {
                    launch(p.to_string_lossy().into_owned());
                }
            }
            Do::WindowsExplorer => {
                self.spare = Some(Instant::now() + Duration::from_secs(6));
                launch("explorer.exe".into());
            }
            Do::Startup(on) => crate::startup::set(on),
            Do::WinE(on) => {
                crate::startup::free_win_e(on);
                self.bar.win_e = on;
                platform::say(if on {
                    "Na próxima vez que entrares no Windows, o Win+E abre logo o explorador da Nimbo.\n\nPara ser já, termina a sessão e volta a entrar. Enquanto isto estiver ligado, o Win+E só funciona com a Nimbo aberta."
                } else {
                    "O Win+E volta a ser do Windows na próxima vez que entrares."
                });
            }
            Do::Taskbar => {
                if self.alone {
                    taskbar::restore();
                    self.alone = false;
                } else {
                    self.alone = taskbar::hide();
                }
                self.bar.alone = self.alone;
                self.bottom = -1;
                self.place()?;
            }
            Do::Restart => return Ok(Some(End::Restart)),
            Do::Quit => return Ok(Some(End::Quit)),
        }
        Ok(None)
    }
}

fn is_explorer(w: &model::Win) -> bool {
    model::file_name(&w.exe) == "explorer.exe"
}

/// Fora da thread da barra: algumas apps demoram a responder.
fn launch(target: String) {
    std::thread::spawn(move || {
        let _com = platform::init_com();
        platform::launch(&target);
    });
}
