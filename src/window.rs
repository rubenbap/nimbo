//! As janelas da barra e o ciclo de eventos.
//!
//! São duas, ambas do tamanho do ecrã: a que se vê deixa passar todos os cliques; a que
//! recebe o rato é invisível e tem a forma da dock e da barra de menus, para que tudo o
//! resto continue clicável por baixo.

use crate::bar::{Action, Bar, Do, Menu, START, TOP};
use crate::config::{self, Config};
use crate::find::{self, Find, Go, Known};
use crate::icons::IconImage;
use crate::model::{self, Pin};
use crate::platform::{self, Monitor, Player, Song};
use crate::pods::Pods;
use crate::quick::{self, Order, State};
use crate::taskbar;
use crate::update::{self, Release};
use crate::weather::{self, Weather};
use smooth_compose::Gfx;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use windows::core::{w, Interface, Result, BOOL};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM, COLORREF};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, SetWindowRgn, RGN_OR};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::{*};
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
/// Números dos atalhos de teclado.
const KEY_FILES: usize = 1;
const KEY_FIND: i32 = 2;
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
    /// Atalho da pesquisa.
    Find,
    Key(VIRTUAL_KEY),
    Char(char),
    /// A pesquisa perdeu o teclado: clicou-se noutro lado.
    Blur,
    Quit,
}

thread_local! {
    static EVENTS: RefCell<Vec<(isize, Event)>> = const { RefCell::new(vec![]) };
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
        WM_HOTKEY if wp.0 == KEY_FILES => Event::WinE,
        WM_HOTKEY => Event::Find,
        WM_KEYDOWN => Event::Key(VIRTUAL_KEY(wp.0 as u16)),
        WM_CHAR => match char::from_u32(wp.0 as u32) {
            Some(c) => Event::Char(c),
            None => return LRESULT(0),
        },
        // Alt+F4 fecha a pesquisa, não a Nimbo; o Alt sozinho não abre menu nenhum.
        WM_SYSKEYDOWN if wp.0 as u16 == VK_F4.0 => Event::Key(VK_ESCAPE),
        WM_SYSKEYDOWN | WM_SYSKEYUP | WM_SYSCHAR => return LRESULT(0),
        WM_KILLFOCUS => Event::Blur,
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
    EVENTS.with_borrow_mut(|e| e.push((h.0 as isize, event)));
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

/// Um ecrã com a sua barra.
struct Screen {
    show: HWND,
    input: HWND,
    bar: Bar,
    at: Monitor,
    /// Fundo da dock no ecrã, em píxeis.
    bottom: i32,
    has_dock: bool,
    /// O jogo ou vídeo que o ocupa por inteiro.
    cover: Option<isize>,
    _target: DesktopWindowTarget,
}

enum Found {
    Apps(Vec<Known>),
    /// Para que texto (pelo número do pedido) e o que apareceu.
    Files(u64, Vec<find::File>),
}

struct App {
    /// O primeiro é o principal; a janela `input` dele recebe os avisos.
    screens: Vec<Screen>,
    /// Janela de um píxel que recebe o teclado enquanto se pesquisa.
    keys: HWND,
    find: Find,
    asks: Sender<(u64, String)>,
    found: Receiver<Found>,
    /// Número do último pedido, para os antigos desistirem.
    turn: Arc<AtomicU64>,
    /// A que pedido pertencem os ficheiros que se veem.
    files_of: u64,
    /// Janela que estava à frente antes de se pesquisar.
    before: isize,
    /// Quantos ecrãs havia ao arrancar.
    count: usize,
    /// O atalho em uso, e se está ligado neste momento.
    hot_key: Option<HOT_KEY_MODIFIERS>,
    hot_on: bool,
    tray: Receiver<Vec<model::Tray>>,
    releases: Receiver<Release>,
    tell_release: Sender<Release>,
    release: Option<Release>,
    /// A taskbar do Windows está escondida.
    alone: bool,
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
            let ex = ex | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED;
            CreateWindowExW(ex, w!("NimboBar"), w!("Nimbo"), WS_POPUP, 0, 0, 1, 1, None, None, Some(module.into()), None)
        };
        let cfg = Config::load_or_create();
        let gfx = Gfx::new()?;
        let mut screens = vec![];
        for at in platform::monitors() {
            let main = screens.is_empty();
            if !main && cfg.other_screens == "nada" {
                break;
            }
            let show = make(WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE)?;
            let input = make(WS_EX_NOACTIVATE)?;
            // Uma janela em camadas só se vê depois de se lhe dar uma opacidade.
            SetLayeredWindowAttributes(show, COLORREF(0), 255, LWA_ALPHA)?;
            // Praticamente invisível, mas o rato encontra-a.
            SetLayeredWindowAttributes(input, COLORREF(0), 1, LWA_ALPHA)?;
            let on = BOOL(1);
            let _ = DwmSetWindowAttribute(show, DWMWA_USE_HOSTBACKDROPBRUSH, (&on as *const BOOL).cast(), 4);
            let target = gfx.compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(show, false)?;
            let has_dock = main || cfg.other_screens != "barra";
            let bar = Bar::new(gfx.clone(), cfg.clone(), (at.w as f32, at.h as f32), at.k, has_dock)?;
            target.SetRoot(&bar.root)?;
            screens.push(Screen { show, input, bar, at, bottom: -1, has_dock, cover: None, _target: target });
        }
        let Some(input) = screens.first().map(|s| s.input) else { return Ok(End::Restart) };
        let keys = make(WINDOW_EX_STYLE(0))?;
        SetLayeredWindowAttributes(keys, COLORREF(0), 1, LWA_ALPHA)?;

        let saved = config::saved_dock();
        let arranged = saved.is_some();
        let mut pins: Vec<Pin> = cfg
            .apps
            .iter()
            // Uma app que não está instalada não ganha botão.
            .filter(|a| !a.target.contains(":\\") || std::path::Path::new(&a.target).exists())
            .map(|a| Pin { name: a.name.clone(), target: a.target.clone(), icon: a.icon.clone(), exes: model::exes_of(&a.target, "") })
            .collect();
        if cfg.import_taskbar && !arranged {
            pins.extend(platform::taskbar_pins());
        }
        // Se a arrumaste à mão, é essa que conta.
        pins = saved.unwrap_or(pins);
        // Com o nosso a substituí-lo, o do Windows não precisa de botão.
        if cfg.replace_explorer && pins.iter().any(|p| p.target == model::FILES) {
            pins.retain(|p| !p.exes.iter().any(|e| e == "explorer.exe"));
        }

        let back = input.0 as isize;
        // Só o tamanho que se vai ver: um ícone de 256 px ocupa quatro vezes mais.
        let side = if screens.iter().all(|s| s.bar.largest_icon() <= 128.0) { 128 } else { 256 };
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
        let turn = Arc::new(AtomicU64::new(0));
        let (asks, found) = find_thread(back, turn.clone());
        let (tell, tray) = channel();
        if cfg.show_tray {
            std::thread::spawn(move || tray_thread(back, tell));
        }
        let (tell_release, releases) = channel();
        if cfg.updates {
            let tell = tell_release.clone();
            std::thread::spawn(move || update_thread(back, tell));
        }
        let mut app = App {
            screens,
            keys,
            find: Find::default(),
            asks,
            found,
            turn,
            files_of: 0,
            before: 0,
            count: platform::monitors().len(),
            hot_key: None,
            hot_on: false,
            tray,
            releases,
            tell_release,
            release: None,
            alone: false,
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
        // Alt+Espaço costuma estar livre; se não, junta-se-lhe o Ctrl.
        if app.cfg.search {
            for (m, name) in [(MOD_ALT, "Alt+Espaço"), (MOD_ALT | MOD_CONTROL, "Ctrl+Alt+Espaço")] {
                if RegisterHotKey(Some(input), KEY_FIND, m | MOD_NOREPEAT, VK_SPACE.0 as u32).is_ok() {
                    (app.hot_key, app.hot_on) = (Some(m), true);
                    app.screens.iter_mut().for_each(|s| s.bar.search_hint = name);
                    break;
                }
            }
        }
        for s in &mut app.screens {
            s.bar.arranged = arranged;
            s.bar.layout()?;
        }

        // Só agora, com a barra pronta, se mexe na taskbar. E só se houver quem a reponha.
        app.alone = guard.is_some() && app.cfg.taskbar != "manter" && taskbar::hide(app.everywhere());
        for n in 0..app.screens.len() {
            let alone = app.alone;
            let s = &mut app.screens[n];
            s.bar.alone = alone;
            for w in [s.show, s.input] {
                SetWindowPos(w, Some(HWND_TOPMOST), s.at.x, s.at.y, s.at.w, s.at.h, SWP_NOACTIVATE)?;
            }
            let (show, input) = (s.show, s.input);
            app.reserve(n);
            app.place(n)?;
            let _ = ShowWindow(show, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(input, SW_SHOWNOACTIVATE);
        }
        app.reshape();
        if let Some(pid) = guard {
            watch(pid, back);
        }
        // Uma versão anterior mudava o Win+E no registo, e o Windows 11 já não liga.
        crate::startup::forget_win_e();
        // Só resulta se o Windows não o tiver para si: ver "Win+E direto" no menu.
        if app.cfg.replace_explorer {
            
            app.win_e = RegisterHotKey(Some(input), KEY_FILES as i32, MOD_WIN | MOD_NOREPEAT, VK_E.0 as u32).is_ok();
            let free = crate::startup::win_e_free();
            app.screens.iter_mut().for_each(|s| s.bar.win_e = free);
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
        for n in 0..app.screens.len() {
            app.app_bar(ABM_REMOVE, n, false);
            app.app_bar(ABM_REMOVE, n, true);
        }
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

/// Apps em segundo plano: vê de 15 em 15 segundos, e só fala se mudou.
fn tray_thread(back: isize, tell: Sender<Vec<model::Tray>>) {
    let _com = platform::init_com();
    let mut last = vec![];
    loop {
        if !platform::AWAY.load(Ordering::Relaxed) {
            let now = platform::tray();
            if now != last {
                if tell.send(platform::tray_names(&now)).is_err() {
                    return;
                }
                post(back, WM_NEWS);
                last = now;
            }
        }
        std::thread::sleep(Duration::from_secs(15));
    }
}

/// De seis em seis horas, até encontrar uma versão nova.
fn update_thread(back: isize, tell: Sender<Release>) {
    let _com = platform::init_com_free();
    std::thread::sleep(Duration::from_secs(45));
    loop {
        if !platform::AWAY.load(Ordering::Relaxed) {
            if let Ok(Some(r)) = update::check() {
                let _ = tell.send(r);
                return post(back, WM_NEWS);
            }
        }
        std::thread::sleep(Duration::from_secs(6 * 3600));
    }
}
fn install(r: Release) {
    std::thread::spawn(move || {
        let _com = platform::init_com_free();
        if let Err(e) = update::install(&r) {
            platform::say(format!("Não foi possível atualizar a Nimbo. Fica a versão que tens.\n\n{e}"));
        }
    });
}

/// Um texto vazio pede a lista das apps; os outros, os ficheiros com esse nome.
fn find_thread(back: isize, turn: Arc<AtomicU64>) -> (Sender<(u64, String)>, Receiver<Found>) {
    let (asks, todo) = channel::<(u64, String)>();
    let (tell, found) = channel();
    std::thread::spawn(move || {
        let _com = platform::init_com();
        let dirs = [dirs::desktop_dir(), dirs::document_dir(), dirs::download_dir(), dirs::picture_dir(), dirs::audio_dir(), dirs::video_dir()];
        let roots = find::roots(dirs.into_iter().flatten().collect());
        let mut seen: Option<Instant> = None;
        while let Ok((mut n, mut text)) = todo.recv() {
            if text.is_empty() {
                // O que se instalou entretanto só precisa de aparecer ao fim de um minuto.
                if seen.is_none_or(|t| t.elapsed().as_secs() > 60) {
                    seen = Some(Instant::now());
                    let v = platform::apps().into_iter().map(|p| Known { name: p.name, target: p.target }).collect();
                    let _ = tell.send(Found::Apps(v));
                    post(back, WM_NEWS);
                }
                continue;
            }
            // Espera que se acabe de escrever.
            while let Ok(next) = todo.recv_timeout(Duration::from_millis(120)) {
                if !next.1.is_empty() {
                    (n, text) = next;
                }
            }
            find::walk(&roots, &text, Duration::from_secs(4), |v| {
                let mine = turn.load(Ordering::Relaxed) == n;
                if mine && !v.is_empty() {
                    let _ = tell.send(Found::Files(n, v));
                    post(back, WM_NEWS);
                }
                mine
            });
        }
    });
    (asks, found)
}

impl App {
    fn cycle(&mut self) -> Result<End> {
        let mut msg = MSG::default();
        loop {
            unsafe {
                if GetMessageW(&mut msg, None, 0, 0).0 <= 0 {
                    return Ok(End::Quit);
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            for (h, e) in EVENTS.take() {
                let s = self.screens.iter().position(|s| s.input.0 as isize == h || s.show.0 as isize == h).unwrap_or(0);
                if let Some(end) = self.handle(s, e)? {
                    return Ok(end);
                }
                self.settle();
            }
        }
    }

    fn handle(&mut self, s: usize, e: Event) -> Result<Option<End>> {
        match e {
            Event::Move(x, y) => {
                self.quiet = 0;
                // Perdeu-se o botão pelo caminho (um aviso do Windows, por exemplo).
                if self.screens[s].bar.dragging() && unsafe { GetKeyState(VK_LBUTTON.0 as i32) } >= 0 {
                    self.screens[s].bar.drop_icon()?;
                }
                if !std::mem::replace(&mut self.inside, true) {
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.screens[s].input, dwHoverTime: 0 };
                    unsafe { TrackMouseEvent(&mut t)? };
                }
                if self.screens[s].bar.hover(x, y)? {
                    self.reshape();
                }
                self.slid(s);
                if let Some(Action::Hit(n)) = self.screens[s].bar.action_at(x, y) {
                    if n != self.find.pick {
                        self.find.pick = n;
                        self.screens[s].bar.show_search(&self.find)?;
                    }
                }
            }
            Event::Leave => {
                self.inside = false;
                if self.screens[s].bar.leave()? {
                    self.reshape();
                }
            }
            Event::Down(x, y) => {
                // Um clique fora do que está aberto só serve para o fechar.
                let at = self.screens[s].bar.action_at(x, y);
                let empty = at == Some(Action::Nothing) && y < TOP * self.screens[s].at.k;
                // Com algo aberto noutro ecrã, este clique é para o fechar.
                if self.screens.iter().enumerate().any(|(n, o)| n != s && o.bar.anything_open()) {
                    self.close_all()?;
                    return Ok(None);
                }
                if self.screens[s].bar.anything_open() && (empty || matches!(at, None | Some(Action::App(_) | Action::Start))) {
                    self.screens[s].bar.close_all()?;
                    self.reshape();
                    return Ok(None);
                }
                // Os menus abrem ao carregar, como no Mac.
                if let Some(Action::Menu(m)) = self.screens[s].bar.action_at(x, y) {
                    let at = self.screens[s].bar.left_of(x, y);
                    self.screens[s].bar.open_menu(m, at)?;
                    self.reshape();
                    return Ok(None);
                }
                self.screens[s].bar.press(x, y)?;
                if self.screens[s].bar.slid().is_some() {
                    unsafe { SetCapture(self.screens[s].input) };
                    self.slid(s);
                }
                if self.screens[s].bar.dragging() {
                    unsafe { SetCapture(self.screens[s].input) };
                }
            }
            Event::Up(x, y) => {
                unsafe {
                    let _ = ReleaseCapture();
                }
                if let Some((key, to)) = self.screens[s].bar.drop_icon()? {
                    self.arrange(&key, to)?;
                    return Ok(None);
                }
                if let Some(a) = self.screens[s].bar.release(x, y) {
                    return self.act(s, a);
                }
            }
            Event::Middle(x, y) => {
                // Botão do meio: outra janela da mesma app.
                if let Some(a @ Action::App(n)) = self.screens[s].bar.action_at(x, y) {
                    self.screens[s].bar.hop(&a)?;
                    self.open(s, n);
                }
            }
            Event::Right(x, y) => {
                self.close_all()?;
                if let (Some(Action::Tray(n)), true) = (self.screens[s].bar.action_at(x, y), y <= TOP * self.screens[s].at.k) {
                    let at = self.screens[s].bar.left_of(x, y);
                    self.screens[s].bar.leave()?;
                    self.screens[s].bar.open_menu(Menu::Tray(Some(n)), at)?;
                } else if y > TOP * self.screens[s].at.k {
                    let n = match self.screens[s].bar.action_at(x, y) {
                        Some(Action::App(n)) => Some(n),
                        _ => None,
                    };
                    self.screens[s].bar.leave()?;
                    let x = x / self.screens[s].at.k;
                    self.screens[s].bar.open_menu(Menu::Dock(n), x)?;
                }
                self.reshape();
            }
            Event::Wheel(x, y, n) => {
                self.quiet = 0;
                if let Some(o) = self.screens[s].bar.wheel(x, y, n)? {
                    let _ = self.orders.send(o);
                }
            }
            // Apagar mil ficheiros avisa mil vezes: vê-se na próxima volta do relógio.
            Event::Trash => self.trash = true,
            Event::Timer(DANCE) => {
                self.dance += 1;
                for s in &self.screens {
                    s.bar.dance(self.dance)?;
                }
                if !self.screens[0].bar.dancing() || self.away {
                    unsafe {
                        let _ = KillTimer(Some(self.screens[0].input), DANCE);
                    }
                }
            }
            Event::Timer(LIGHTS) => self.track()?,
            Event::Timer(_) => return self.second(),
            Event::News => {
                self.quiet = 0;
                let mut seek = false;
                while let Ok((key, img)) = self.icons.try_recv() {
                    let mine = key.starts_with("s:");
                    if mine && !self.find.on {
                        continue;
                    }
                    seek |= mine;
                    let b = Bar::picture(img);
                    for s in &mut self.screens {
                        s.bar.set_picture(&key, b.clone())?;
                    }
                }
                while let Ok(f) = self.found.try_recv() {
                    match f {
                        Found::Apps(v) => self.find.apps = v,
                        Found::Files(n, v) if n == self.turn.load(Ordering::Relaxed) => {
                            // Os da procura anterior ficam à vista até haver outros.
                            if std::mem::replace(&mut self.files_of, n) != n {
                                self.find.files.clear();
                            }
                            self.find.files.extend(v);
                        }
                        Found::Files(..) => continue,
                    }
                    if self.find.on {
                        self.find.update();
                        seek = true;
                    }
                }
                if seek && self.find.on {
                    self.show_find()?;
                }
                while let Ok(song) = self.songs.try_recv() {
                    for s in &mut self.screens {
                        s.bar.set_song(song.clone())?;
                    }
                    if self.screens[0].bar.dancing() {
                        unsafe { SetTimer(Some(self.screens[0].input), DANCE, 420, None) };
                    }
                }
                while let Ok(q) = self.states.try_recv() {
                    for s in &mut self.screens {
                        s.bar.set_quick(q.clone())?;
                    }
                }
                while let Ok(w) = self.weather.try_recv() {
                    for s in &mut self.screens {
                        s.bar.set_weather(w.clone())?;
                    }
                }
                while let Ok(t) = self.tray.try_recv() {
                    for t in &t {
                        if self.asked.insert(t.key.clone()) {
                            let _ = self.jobs.send(IconJob { key: t.key.clone(), target: t.target.clone(), icon: None });
                        }
                    }
                    for s in &mut self.screens {
                        s.bar.set_tray(t.clone())?;
                    }
                }
                while let Ok(r) = self.releases.try_recv() {
                    for s in &mut self.screens {
                        s.bar.set_news(r.version.clone())?;
                    }
                    self.release = Some(r);
                }
                while let Ok(p) = self.pods.try_recv() {
                    self.screens[0].bar.show_pods(p)?;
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
                    for s in &mut self.screens {
                        s.bar.set_wants(h)?;
                    }
                }
                // Só mudou um título ou ícone: há apps que o fazem sem parar, por
                // isso fica para a próxima volta do relógio.
                if what == REDRAW {
                    self.stale = true;
                    return Ok(None);
                }
                self.step_aside();
                if self.away {
                    self.stale = true;
                    return Ok(None);
                }
                self.refresh()?;
            }
            Event::AppBar => {
                self.step_aside();
                self.place(s)?;
            }
            Event::TaskbarCreated => {
                // O Explorador recomeçou: a taskbar é nova e a reserva de espaço perdeu-se.
                if self.alone {
                    taskbar::hide(self.everywhere());
                }
                // Todas as janelas recebem este aviso; cada uma trata do seu ecrã.
                self.reserve(s);
                self.place(s)?;
            }
            Event::WinE => launch(model::FILES.into()),
            Event::Find => {
                if self.find.on {
                    self.close_all()?;
                } else {
                    let (x, y) = platform::cursor();
                    let at = self.screens.iter().position(|s| x >= s.at.x && x < s.at.x + s.at.w && y >= s.at.y && y < s.at.y + s.at.h);
                    self.open_find(at.unwrap_or(0))?;
                }
            }
            Event::Key(key) if self.find.on => self.find_key(key)?,
            // O Ctrl com letras chega aqui como caracteres de controlo.
            Event::Char(c) if self.find.on && !c.is_control() => {
                self.find.field.insert(&c.to_string());
                self.find_changed()?;
            }
            Event::Key(_) | Event::Char(_) => {}
            Event::Blur => {
                self.before = 0;
                if self.find.on {
                    self.close_all()?;
                }
                self.drop_keys();
            }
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
        // Um jogo pode mudar a resolução só enquanto corre: aí, espera-se.
        if self.screens.iter().all(|s| s.cover.is_none()) {
            let now = platform::monitors();
            let same = self.screens.iter().zip(&now).all(|(s, m)| s.at == *m);
            if !now.is_empty() && (!same || now.len() != self.count) {
                return Ok(Some(End::Restart));
            }
        }
        if self.alone {
            taskbar::keep_hidden(self.everywhere());
        }
        let time = platform::clock();
        for s in &mut self.screens {
            s.bar.sweep()?;
            s.bar.set_time(time.clone())?;
        }
        if self.cfg.show_system && self.ticks % 2 == 0 {
            let l = self.load.read();
            for s in &mut self.screens {
                s.bar.set_load(l)?;
            }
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
            self.screens[0].bar.trim();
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
        let front = platform::foreground();
        let mut moved = false;
        for s in &mut self.screens {
            moved |= s.bar.set_items(items.clone())?;
            // Enquanto se pesquisa, a app da frente continua a ser a mesma.
            if front != self.keys.0 as isize {
                s.bar.set_active(front)?;
            }
        }
        if moved {
            self.reshape();
        }
        Ok(())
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
        let wanted = !platform::AWAY.load(Ordering::Relaxed) && !self.screens[0].bar.anything_open() && self.skip != Some((h, true));
        let now = if wanted { platform::frame_of(h).map(|r| (h, r)) } else { None };
        if now != self.caption {
            (self.caption, self.still, self.buttons) = (now, 0, None);
            if self.screens[0].bar.set_lights(None)? {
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
            self.buttons = platform::caption_buttons(h, frame, self.screens[0].at.k);
        }
        // Sem botões do Windows, ou sem uma cor lisa para os tapar, ficam os da app.
        let k = self.screens[0].at.k;
        let to = self.buttons.and_then(|(x, y, w, t)| {
            let c = platform::plain_color(x - 3, y, t)?;
            Some((h, smooth_shapes::rect(x as f32 / k, y as f32 / k, w as f32 / k, t as f32 / k), smooth_shapes::color::rgb(c)))
        });
        if self.screens[0].bar.set_lights(to)? {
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

    /// Sai da frente de jogos e vídeos em ecrã inteiro, no ecrã onde estiverem.
    fn step_aside(&mut self) {
        let front = platform::foreground();
        let mut back = false;
        for s in &mut self.screens {
            // Clicar noutro ecrã não a traz para cima de um vídeo; outra janela
            // neste ecrã, sim.
            let stays = |h: &isize| platform::covers(*h, &s.at) && !platform::is_on(front, &s.at);
            let now = if platform::covers(front, &s.at) { Some(front) } else { s.cover.filter(stays) };
            let was = std::mem::replace(&mut s.cover, now);
            if was.is_some() != now.is_some() {
                back |= now.is_none();
                let cmd = if now.is_some() { SW_HIDE } else { SW_SHOWNOACTIVATE };
                unsafe {
                    let _ = ShowWindow(s.show, cmd);
                    let _ = ShowWindow(s.input, cmd);
                }
            }
        }
        self.away = self.screens.iter().all(|s| s.cover.is_some());
        platform::AWAY.store(self.screens.iter().any(|s| s.cover.is_some()), Ordering::Relaxed);
        // O que abriu durante o jogo só se vê agora.
        self.stale |= back;
        if back && self.screens[0].bar.dancing() {
            unsafe { SetTimer(Some(self.screens[0].input), DANCE, 420, None) };
        }
        // Dentro de um jogo, o Alt+Espaço é do jogo.
        let on = !self.screens.iter().any(|s| s.cover == Some(front));
        if let Some(m) = self.hot_key.filter(|_| on != self.hot_on) {
            let h = Some(self.screens[0].input);
            unsafe {
                self.hot_on = if on { RegisterHotKey(h, KEY_FIND, m | MOD_NOREPEAT, VK_SPACE.0 as u32).is_ok() } else { UnregisterHotKey(h, KEY_FIND).is_err() };
            }
        }
    }

    /// Também se tomam conta dos outros ecrãs?
    fn everywhere(&self) -> bool {
        self.cfg.other_screens != "nada"
    }

    /// Fala com o Windows sobre o espaço reservado: em baixo para a dock, em
    /// cima para a barra de menus. Cada faixa tem de pertencer a uma janela diferente.
    fn app_bar(&self, what: u32, n: usize, top: bool) -> APPBARDATA {
        let s = &self.screens[n];
        let (l, t, r, b) = (s.at.x, s.at.y, s.at.x + s.at.w, s.at.y + s.at.h);
        let mut d = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: if top { s.show } else { s.input },
            uCallbackMessage: WM_APPBAR,
            uEdge: if top { ABE_TOP } else { ABE_BOTTOM },
            rc: if top {
                RECT { left: l, top: t, right: r, bottom: t + (TOP * s.at.k).round() as i32 }
            } else {
                RECT { left: l, top: b - self.strip(n), right: r, bottom: b }
            },
            ..Default::default()
        };
        unsafe { SHAppBarMessage(what, &mut d) };
        d
    }
    fn strip(&self, n: usize) -> i32 {
        ((self.cfg.dock_height + self.cfg.bottom_margin + 6.0) * self.screens[n].at.k).round() as i32
    }
    fn reserve(&mut self, n: usize) {
        if self.screens[n].has_dock {
            self.app_bar(ABM_NEW, n, false);
        }
        self.app_bar(ABM_NEW, n, true);
        self.screens[n].bottom = i32::MIN;
    }

    /// Reserva as faixas, para as janelas maximizadas não ficarem por baixo. Com
    /// a taskbar visível, o Windows devolve o espaço por cima dela.
    fn place(&mut self, n: usize) -> Result<()> {
        let at = self.screens[n].at;
        let full = at.y + at.h;
        if !self.screens[n].has_dock {
            if std::mem::replace(&mut self.screens[n].bottom, full) != full {
                self.app_bar(ABM_SETPOS, n, true);
            }
            return Ok(());
        }
        let mut d = self.app_bar(ABM_QUERYPOS, n, false);
        let bottom = if self.alone { full } else { d.rc.bottom };
        if bottom == self.screens[n].bottom {
            return Ok(());
        }
        self.screens[n].bottom = bottom;
        d.rc.bottom = bottom;
        d.rc.top = bottom - self.strip(n);
        unsafe { SHAppBarMessage(ABM_SETPOS, &mut d) };
        self.app_bar(ABM_SETPOS, n, true);
        self.screens[n].bar.set_floor((bottom - at.y) as f32)?;
        self.reshape();
        Ok(())
    }

    /// Dá às janelas do rato a forma do que se vê. Com algo aberto, apanham
    /// tudo em todos os ecrãs: um clique fora serve para o fechar.
    fn reshape(&self) {
        let open = self.screens.iter().any(|s| s.bar.anything_open());
        for s in &self.screens {
            let parts = if open { vec![smooth_shapes::rect(0.0, 0.0, s.at.w as f32, s.at.h as f32)] } else { s.bar.solid() };
            unsafe {
                let all = CreateRectRgn(0, 0, 0, 0);
                for r in parts {
                    let one = CreateRectRgn(r.x as i32, r.y as i32, r.right().ceil() as i32, r.bottom().ceil() as i32);
                    CombineRgn(Some(all), Some(all), Some(one), RGN_OR);
                    let _ = DeleteObject(one.into());
                }
                // A partir daqui a região é do Windows.
                SetWindowRgn(s.input, Some(all), false);
            }
        }
    }

    fn close_all(&mut self) -> Result<()> {
        for s in &mut self.screens {
            s.bar.close_all()?;
        }
        self.reshape();
        Ok(())
    }
    fn panel(&mut self, s: usize, on: bool) -> Result<()> {
        if on {
            let _ = self.orders.send(Order::Look);
        }
        self.screens[s].bar.leave()?;
        if on { self.screens[s].bar.open_panel(true)? } else { self.screens[s].bar.close_all()? }
        self.reshape();
        Ok(())
    }
    fn slid(&self, s: usize) {
        if let Some(o) = self.screens[s].bar.slid() {
            let _ = self.orders.send(o);
        }
    }

    // ---- Arrumar a dock ----

    fn arrange(&mut self, key: &str, to: Option<usize>) -> Result<()> {
        let items: Vec<model::Item> = (0..).map_while(|n| self.screens[0].bar.item(n).cloned()).collect();
        let pins = model::rearrange(&self.pins, &items, key, to);
        if pins == self.pins {
            return Ok(());
        }
        self.pins = pins;
        config::save_dock(&self.pins);
        self.screens.iter_mut().for_each(|s| s.bar.arranged = true);
        self.refresh()
    }

    // ---- Pesquisa ----

    fn open_find(&mut self, s: usize) -> Result<()> {
        self.close_all()?;
        self.screens[s].bar.leave()?;
        self.before = Some(platform::foreground()).filter(|h| *h != self.keys.0 as isize).unwrap_or(0);
        self.find = Find { on: true, apps: std::mem::take(&mut self.find.apps), ..Default::default() };
        let _ = self.asks.send((self.turn.fetch_add(1, Ordering::Relaxed) + 1, String::new()));
        self.screens[s].bar.show_search(&self.find)?;
        self.reshape();
        unsafe {
            let _ = ShowWindow(self.keys, SW_SHOW);
            let _ = SetForegroundWindow(self.keys);
            let _ = SetFocus(Some(self.keys));
        }
        Ok(())
    }
    /// Desenha a pesquisa no ecrã onde está e pede os ícones que faltarem.
    fn show_find(&mut self) -> Result<()> {
        for h in self.find.hits.iter().filter(|h| !h.icon.0.is_empty()) {
            if self.asked.insert(h.icon.0.clone()) {
                let _ = self.jobs.send(IconJob { key: h.icon.0.clone(), target: h.icon.1.clone(), icon: None });
            }
        }
        match self.screens.iter_mut().find(|s| s.bar.search_open()) {
            Some(s) => s.bar.show_search(&self.find),
            None => Ok(()),
        }
    }
    fn find_changed(&mut self) -> Result<()> {
        let n = self.turn.fetch_add(1, Ordering::Relaxed) + 1;
        let text = self.find.field.text();
        if text.trim().chars().count() >= 2 {
            let _ = self.asks.send((n, text));
        }
        self.find.pick = 0;
        self.find.update();
        self.show_find()
    }
    fn find_key(&mut self, key: VIRTUAL_KEY) -> Result<()> {
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        // O AltGr, para o @ e companhia, chega como Ctrl+Alt.
        let (ctrl, shift) = (down(VK_CONTROL) && !down(VK_MENU), down(VK_SHIFT));
        let h = self.keys;
        let f = &mut self.find.field;
        let was = f.text();
        let (a, b) = f.range();
        match (key, ctrl) {
            (VK_ESCAPE, _) => return self.close_all(),
            (VK_RETURN, _) => return self.take(self.find.pick),
            (VK_DOWN, _) | (VK_TAB, _) if !shift => self.find.step(1),
            (VK_UP, _) | (VK_TAB, _) => self.find.step(-1),
            (VK_LEFT, _) => f.go(-1, shift),
            (VK_RIGHT, _) => f.go(1, shift),
            (VK_HOME, _) => f.go(isize::MIN / 2, shift),
            (VK_END, _) => f.go(isize::MAX / 2, shift),
            (VK_BACK, _) => f.erase(false),
            (VK_DELETE, _) => f.erase(true),
            (VK_A, true) => f.all(),
            (VK_C, true) if a != b => platform::copy_text(h, &f.part(a, b)),
            (VK_X, true) if a != b => {
                platform::copy_text(h, &f.part(a, b));
                f.erase(false);
            }
            (VK_V, true) => f.insert(&platform::paste_text(h)),
            _ => return Ok(()),
        }
        if self.find.field.text() != was { self.find_changed() } else { self.show_find() }
    }
    /// Abre o resultado escolhido.
    fn take(&mut self, n: usize) -> Result<()> {
        let Some(hit) = self.find.hits.get(n).cloned() else { return Ok(()) };
        match hit.go {
            Go::Copy(t) => platform::copy_text(self.keys, &t),
            Go::Open(t) => {
                // Não se devolve o teclado à janela de antes: é para a que vai abrir.
                self.before = 0;
                unsafe {
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                }
                launch(t);
            }
        }
        self.close_all()
    }
    /// Depois de a pesquisa se fechar, seja por que caminho for.
    fn settle(&mut self) {
        if !self.find.on || self.screens.iter().any(|s| s.bar.search_open()) {
            return;
        }
        self.find.on = false;
        self.find.files.clear();
        self.turn.fetch_add(1, Ordering::Relaxed);
        self.asked.retain(|k| !k.starts_with("s:"));
        self.reshape();
        if self.before != 0 {
            unsafe {
                let _ = SetForegroundWindow(HWND(self.before as _));
            }
            self.drop_keys();
        }
    }
    fn drop_keys(&self) {
        unsafe {
            let _ = ShowWindow(self.keys, SW_HIDE);
        }
    }

    fn open(&mut self, s: usize, n: usize) {
        if let Some(t) = self.screens[s].bar.item(n).map(|i| i.target.clone()) {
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

    fn act(&mut self, s: usize, a: Action) -> Result<Option<End>> {
        match a {
            Action::Start => {
                self.screens[s].bar.hop(&a)?;
                unsafe { DefWindowProcW(self.screens[s].input, WM_SYSCOMMAND, WPARAM(SC_TASKLIST as usize), LPARAM(0)) };
            }
            Action::App(n) => {
                let wins = self.screens[s].bar.item(n).map(|i| i.wins.clone()).unwrap_or_default();
                if wins.is_empty() {
                    self.screens[s].bar.hop(&a)?;
                    self.open(s, n);
                } else {
                    platform::activate(&wins);
                }
            }
            Action::Load => platform::launch("taskmgr.exe"),
            Action::Music(k) => {
                let _ = self.player.send(Some(k.into()));
            }
            Action::Control => self.panel(s, !self.screens[s].bar.panel_open())?,
            Action::Order(o) => {
                let _ = self.orders.send(o);
            }
            Action::Open(what) => {
                self.panel(s, false)?;
                platform::launch(what);
            }
            Action::Lock => {
                self.panel(s, false)?;
                unsafe {
                    let _ = windows::Win32::System::Shutdown::LockWorkStation();
                }
            }
            Action::Light(n) => {
                if let Some((h, ..)) = self.screens[s].bar.lights() {
                    match n {
                        0 => platform::close(&[h]),
                        1 => platform::minimize(h),
                        _ => platform::maximize(h),
                    }
                }
            }
            Action::Do(d) => {
                self.screens[s].bar.close_all()?;
                self.reshape();
                return self.carry_out(s, d);
            }
            Action::Slide(_) | Action::Menu(_) | Action::Nothing => {}
            Action::Calendar | Action::Weather => {
                self.screens[s].bar.leave()?;
                let on = !self.screens[s].bar.month_open();
                self.screens[s].bar.open_month(on)?;
                self.reshape();
            }
            Action::Search => self.open_find(s)?,
            Action::Hit(n) => self.take(n)?,
            Action::Tray(n) => {
                if let Some(t) = self.screens[s].bar.tray(n) {
                    launch(t.target.clone());
                }
            }
            Action::Turn(n) => self.screens[s].bar.turn(n)?,
        }
        Ok(None)
    }

    /// O que se escolheu num menu.
    fn carry_out(&mut self, s: usize, d: Do) -> Result<Option<End>> {
        match d {
            Do::Launch(target) => self.start(target),
            Do::Search => self.open_find(s)?,
            Do::Pin(key, on) => self.arrange(&key, on.then_some(usize::MAX))?,
            Do::ResetDock => {
                config::forget_dock();
                return Ok(Some(End::Restart));
            }
            Do::Update => {
                if let Some(r) = self.release.clone() {
                    install(r);
                }
            }
            Do::CheckUpdate => {
                let (tell, back) = (self.tell_release.clone(), self.screens[0].input.0 as isize);
                std::thread::spawn(move || {
                    let _com = platform::init_com_free();
                    match update::check() {
                        Ok(Some(r)) => {
                            let _ = tell.send(r.clone());
                            post(back, WM_NEWS);
                            if platform::ask(&format!("Há uma versão nova da Nimbo: {}.\n\nQueres atualizar agora? Ela fecha-se e volta a abrir sozinha.", r.version)) {
                                install(r);
                            }
                        }
                        Ok(None) => platform::say(format!("Já tens a versão mais recente ({}).", env!("CARGO_PKG_VERSION"))),
                        Err(_) => platform::say("Não consegui ver se há uma versão nova. Confirma a ligação à internet e tenta mais tarde."),
                    }
                });
            }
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
                self.screens.iter_mut().for_each(|s| s.bar.win_e = on);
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
                    self.alone = taskbar::hide(self.everywhere());
                }
                for n in 0..self.screens.len() {
                    self.screens[n].bar.alone = self.alone;
                    self.screens[n].bottom = i32::MIN;
                    self.place(n)?;
                }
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
