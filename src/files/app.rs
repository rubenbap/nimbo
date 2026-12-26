//! A janela: estado, desenho e o que cada clique ou tecla faz.
//!
//! As medidas são em píxeis lógicos; só se multiplicam pela escala ao falar com
//! o compositor.

use super::field::Field;
use super::list::{self, Entry, Selection, Sort};
use super::tabs;
use super::shell::{self, Chosen, Place, Watch};
use crate::config::Config;
use crate::icons::IconImage;
use crate::platform;
use smooth_compose::glass::{Backdrop, Glass, GlassStyle, Shape};
use smooth_compose::{Align, Bitmap, Gfx, Layer, Painter, TextStyle};
use smooth_shapes::color::{accent, rgb, Color, Palette};
use smooth_shapes::{rect, Rect};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use windows::core::{w, Interface, Result, BOOL, HSTRING};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, ScreenToClient, ValidateRect, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT};
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT};
use windows::Win32::UI::WindowsAndMessaging::*;

const SIDE: f32 = 208.0;
const BAR: f32 = 52.0;
const TABS: f32 = 34.0;
const FOOT: f32 = 26.0;
const HEAD: f32 = 28.0;
/// A caixa de procura, no topo da barra lateral.
const SEARCH: Rect = rect(10.0, 11.0, SIDE - 20.0, 30.0);
const ROW: f32 = 28.0;
const CELL: (f32, f32) = (112.0, 124.0);
const PIC: f32 = 64.0;
/// Um disco em "Este PC": ícone ao lado, nome e barra de espaço.
const DISK: (f32, f32) = (262.0, 84.0);

const WM_NEWS: u32 = WM_APP + 1;
const WM_CHANGED: u32 = WM_APP + 2;
const RELOAD: usize = 1;
const GLIDE: usize = 2;

#[derive(Debug)]
enum Event {
    Size,
    Dpi,
    Move(f32, f32),
    Leave,
    Down(f32, f32),
    Double(f32, f32),
    Up(f32, f32),
    Right(f32, f32),
    Middle(f32, f32),
    /// Botões laterais do rato: recuar e avançar.
    Side(bool),
    Wheel(f32),
    Key(VIRTUAL_KEY),
    Char(char),
    News,
    Changed,
    Timer(usize),
}

#[derive(Clone, Debug, PartialEq)]
enum Spot {
    Close,
    Minimize,
    Maximize,
    Back,
    Forward,
    Place(usize),
    Go(String),
    /// O espaço vazio do caminho: clicar escreve-o à mão.
    Path,
    Icons,
    List,
    Search,
    Tab(usize),
    TabClose(usize),
    NewTab,
    Sort(Sort),
    Thumb,
}

enum News {
    Listed(u64, std::result::Result<Vec<Entry>, String>),
    Found(u64, Vec<Entry>),
    Picture(String, IconImage),
    Drives(Vec<Entry>),
    /// Procura terminada.
    Done(u64),
}

#[derive(Default)]
struct Tab {
    path: String,
    back: Vec<String>,
    forward: Vec<String>,
    all: Vec<Entry>,
    /// Resultados encontrados nas subpastas.
    deep: Vec<Entry>,
    shown: Vec<Entry>,
    error: Option<String>,
    loading: bool,
    searching: bool,
    selection: Selection,
    scroll: f32,
    goal: f32,
    search: Field,
    sort: Sort,
    down: bool,
    /// Identifica o último pedido, para ignorar respostas atrasadas.
    turn: u64,
    /// O que selecionar assim que a pasta estiver lida.
    then: Vec<String>,
    then_rename: bool,
}

/// Que caixa de texto está a receber o teclado.
#[derive(Clone, Debug, PartialEq)]
enum Focus {
    Files,
    Search,
    Path(Field),
    Rename(usize, Field),
}

/// Quanto há para voltar a pintar.
#[derive(PartialEq)]
enum Fresh {
    Nothing,
    Pictures,
    All,
}

enum Hold {
    Nothing,
    /// Carregou num ficheiro: pode vir a ser um arrasto.
    Item(usize, (f32, f32)),
    /// Retângulo de seleção, em coordenadas do conteúdo.
    Band((f32, f32), (f32, f32)),
    Thumb(f32),
    Text,
}

struct App {
    h: HWND,
    gfx: Rc<Gfx>,
    glass: Glass,
    side: Layer,
    bar: Layer,
    body: Layer,
    colors: Palette,
    k: f32,
    size: (f32, f32),
    tabs: Vec<Tab>,
    tab: usize,
    icons: bool,
    hidden: bool,
    places: Vec<Place>,
    focus: Focus,
    hold: Hold,
    hot: Option<Spot>,
    hot_item: Option<usize>,
    pressed: Option<Spot>,
    spots: Vec<(Rect, Spot)>,
    inside: bool,
    news: Receiver<News>,
    tell: Sender<News>,
    jobs: Sender<(String, String, bool)>,
    turn: Arc<AtomicU64>,
    pictures: HashMap<String, Rc<Bitmap>>,
    asked: HashSet<String>,
    kinds: RefCell<HashMap<String, String>>,
    watch: Option<Watch>,
    /// A pasta aberta, para quem larga ficheiros na janela.
    dir: Rc<RefCell<String>>,
    typed: (String, Option<std::time::Instant>),
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static QUEUE: RefCell<VecDeque<Event>> = const { RefCell::new(VecDeque::new()) };
    /// Para responder ao Windows que zona é barra de título: escala, zonas
    /// clicáveis e o botão de maximizar.
    static TITLE: RefCell<(f32, Vec<Rect>, Rect)> = const { RefCell::new((1.0, vec![], rect(0.0, 0.0, 0.0, 0.0))) };
}

fn text(size: f32, weight: u16, align: Align, color: Color) -> TextStyle {
    TextStyle { size, weight, align, color, wrap: false }
}
fn down(k: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(k.0 as i32) < 0 }
}
fn post(h: isize, msg: u32) {
    unsafe {
        let _ = PostMessageW(Some(HWND(h as _)), msg, WPARAM(0), LPARAM(0));
    }
}

// ---- Janela ----

/// Trata já do evento ou, se a janela estiver a meio de outro, deixa-o na fila.
fn dispatch(e: Event) {
    QUEUE.with_borrow_mut(|q| q.push_back(e));
    APP.with(|a| {
        let Ok(mut a) = a.try_borrow_mut() else { return };
        let Some(app) = a.as_mut() else { return };
        while let Some(e) = QUEUE.with_borrow_mut(|q| q.pop_front()) {
            // Um pedido que falhe não deita a janela abaixo.
            let _ = app.handle(e);
        }
    });
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let at = || ((lp.0 as i16) as f32, ((lp.0 >> 16) as i16) as f32);
    if let Some(r) = shell::menu_message(msg, wp, lp) {
        return r;
    }
    let event = match msg {
        // Sem moldura do Windows: a janela toda é nossa.
        WM_NCCALCSIZE if wp.0 != 0 => {
            unsafe {
                if IsZoomed(h).as_bool() {
                    let r = &mut *(lp.0 as *mut RECT);
                    let mut m = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                    if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() {
                        *r = m.rcWork;
                    }
                }
            }
            return LRESULT(0);
        }
        WM_NCHITTEST => return LRESULT(unsafe { hit(h, lp) } as isize),
        WM_GETMINMAXINFO => {
            let k = TITLE.with_borrow(|t| t.0);
            unsafe { (*(lp.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (640.0 * k) as i32, y: (380.0 * k) as i32 } };
            return LRESULT(0);
        }
        WM_NCACTIVATE => return LRESULT(1),
        // O botão de maximizar conta como moldura: os cliques chegam por aqui.
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wp.0 as u32 == HTMAXBUTTON => return LRESULT(0),
        WM_NCLBUTTONUP if wp.0 as u32 == HTMAXBUTTON => {
            unsafe {
                let _ = ShowWindow(h, if IsZoomed(h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
            }
            return LRESULT(0);
        }
        WM_NCMOUSEMOVE => {
            let mut p = POINT { x: lp.0 as i16 as i32, y: (lp.0 >> 16) as i16 as i32 };
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: h, dwHoverTime: 0 };
            unsafe {
                let _ = ScreenToClient(h, &mut p);
                let _ = TrackMouseEvent(&mut t);
            }
            dispatch(Event::Move(p.x as f32, p.y as f32));
            return unsafe { DefWindowProcW(h, msg, wp, lp) };
        }
        WM_NCMOUSELEAVE => Event::Leave,
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            unsafe {
                let _ = ValidateRect(Some(h), None);
            }
            return LRESULT(0);
        }
        WM_SIZE if wp.0 as u32 != SIZE_MINIMIZED => Event::Size,
        WM_DPICHANGED => {
            unsafe {
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            Event::Dpi
        }
        WM_MOUSEMOVE => Event::Move(at().0, at().1),
        WM_MOUSELEAVE => Event::Leave,
        WM_LBUTTONDOWN => Event::Down(at().0, at().1),
        WM_LBUTTONDBLCLK => Event::Double(at().0, at().1),
        WM_LBUTTONUP => Event::Up(at().0, at().1),
        WM_RBUTTONUP => Event::Right(at().0, at().1),
        WM_MBUTTONUP => Event::Middle(at().0, at().1),
        WM_XBUTTONUP => Event::Side((wp.0 >> 16) as u16 == 2),
        WM_MOUSEWHEEL => Event::Wheel((wp.0 >> 16) as i16 as f32 / 120.0),
        WM_KEYDOWN => Event::Key(VIRTUAL_KEY(wp.0 as u16)),
        // Alt com as setas anda no histórico; o resto (Alt+F4) é do Windows.
        WM_SYSKEYDOWN if matches!(VIRTUAL_KEY(wp.0 as u16), VK_LEFT | VK_RIGHT | VK_UP) => Event::Key(VIRTUAL_KEY(wp.0 as u16)),
        WM_CHAR => match char::from_u32(wp.0 as u32) {
            Some(c) => Event::Char(c),
            None => return LRESULT(0),
        },
        WM_NEWS => Event::News,
        WM_CHANGED => Event::Changed,
        WM_TIMER => Event::Timer(wp.0),
        // O Windows vai fechar tudo: já não se chega ao fim do programa.
        WM_ENDSESSION if wp.0 != 0 => {
            APP.with(|a| a.try_borrow().iter().for_each(|a| a.iter().for_each(App::remember)));
            return LRESULT(0);
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            return LRESULT(0);
        }
        _ => return unsafe { DefWindowProcW(h, msg, wp, lp) },
    };
    dispatch(event);
    LRESULT(0)
}

unsafe fn hit(h: HWND, lp: LPARAM) -> u32 {
    let mut p = POINT { x: lp.0 as i16 as i32, y: (lp.0 >> 16) as i16 as i32 };
    let mut r = RECT::default();
    unsafe {
        let _ = ScreenToClient(h, &mut p);
        let _ = GetClientRect(h, &mut r);
    }
    TITLE.with_borrow(|(k, busy, max)| {
        let edge = (6.0 * k) as i32;
        if !unsafe { IsZoomed(h).as_bool() } {
            let (l, t, rr, b) = (p.x < edge, p.y < edge, p.x >= r.right - edge, p.y >= r.bottom - edge);
            match (l, t, rr, b) {
                (true, true, ..) => return HTTOPLEFT,
                (_, true, true, _) => return HTTOPRIGHT,
                (true, _, _, true) => return HTBOTTOMLEFT,
                (_, _, true, true) => return HTBOTTOMRIGHT,
                (true, ..) => return HTLEFT,
                (_, true, ..) => return HTTOP,
                (_, _, true, _) => return HTRIGHT,
                (.., true) => return HTBOTTOM,
                _ => {}
            }
        }
        let (x, y) = (p.x as f32 / k, p.y as f32 / k);
        if max.contains(x, y) {
            // Com esta resposta, o Windows mostra as disposições de encaixe.
            HTMAXBUTTON
        } else if y < BAR && !busy.iter().any(|r| r.contains(x, y)) {
            HTCAPTION
        } else {
            HTCLIENT
        }
    })
}

pub fn run(start: Option<String>, pick: Option<String>) -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Arrastar e largar exige o OLE completo, não só o COM.
        OleInitialize(None)?;
        let _queue = CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })?;
        let module = GetModuleHandleW(None)?;
        RegisterClassW(&WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc),
            hInstance: module.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            // O ícone guardado no .exe, para o Alt+Tab.
            hIcon: LoadIconW(Some(module.into()), windows::core::PCWSTR(1 as _)).unwrap_or_default(),
            lpszClassName: w!("NimboFiles"),
            ..Default::default()
        });
        let h = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            w!("NimboFiles"),
            w!("Ficheiros"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            None,
            None,
            Some(module.into()),
            None,
        )?;
        let k = GetDpiForWindow(h) as f32 / 96.0;
        let on = BOOL(1);
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_HOSTBACKDROPBRUSH, (&on as *const BOOL).cast(), 4);
        let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_ROUND as *const _ as *const _, 4);
        // Um píxel de moldura chega para o Windows desenhar a sombra.
        let _ = DwmExtendFrameIntoClientArea(h, &MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 });

        let gfx = Gfx::new()?;
        let target = gfx.compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(h, false)?;
        // Com outra janela nossa aberta, esta não repete as abas dela.
        let alone = start.is_none() && !others(h);
        let app = App::new(h, gfx, k)?;
        target.SetRoot(&app.glass.root)?;
        shell::accept_drops(h, app.dir.clone())?;
        APP.set(Some(app));

        let (w, t) = ((1040.0 * k) as i32, (660.0 * k) as i32);
        let mut area = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&mut area as *mut RECT).cast()), Default::default());
        let (x, y) = ((area.left + area.right - w) / 2, (area.top + area.bottom - t) / 2);
        SetWindowPos(h, None, x, y.max(area.top), w, t, SWP_NOZORDER | SWP_FRAMECHANGED)?;
        APP.with_borrow_mut(|a| a.as_mut().map(|a| a.start(start, pick, alone)).unwrap_or(Ok(())))?;
        let _ = ShowWindow(h, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(h);
        if GetForegroundWindow() != h {
            // O Windows não nos deu a frente: ao menos, por cima das outras.
            for order in [HWND_TOPMOST, HWND_NOTOPMOST] {
                let _ = SetWindowPos(h, Some(order), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            }
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        APP.with_borrow(|a| a.iter().for_each(App::remember));
        // O observador da pasta e os vidros têm de sair antes do COM.
        APP.set(None);
        Ok(())
    }
}

/// Há outra janela dos Ficheiros aberta?
fn others(mine: HWND) -> bool {
    let mut last = None;
    for _ in 0..50 {
        match unsafe { FindWindowExW(None, last, w!("NimboFiles"), None) } {
            Ok(h) if h == mine => last = Some(h),
            Ok(_) => return true,
            Err(_) => return false,
        }
    }
    false
}
fn tabs_file() -> Option<std::path::PathBuf> {
    Some(dirs::data_local_dir()?.join("nimbo").join("abas.txt"))
}
/// Que pastas já não existem. Um disco a dormir ou de rede pode demorar a
/// responder: passado um instante, conta como se lá estivesse.
fn missing(text: &str) -> HashSet<String> {
    let (tell, news) = channel();
    let mut left = 0;
    for p in text.split('\n').skip(1).take(30).filter(|p| !p.is_empty()).map(str::to_owned) {
        left += 1;
        let tell = tell.clone();
        std::thread::spawn(move || {
            let gone = !std::path::Path::new(&p).is_dir();
            let _ = tell.send((p, gone));
        });
    }
    let end = std::time::Instant::now() + std::time::Duration::from_millis(250);
    let mut out = HashSet::new();
    while left > 0 {
        let Ok((p, gone)) = news.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) else { break };
        left -= 1;
        if gone {
            out.insert(p);
        }
    }
    out
}

/// Só estes têm uma imagem própria por ficheiro; os outros partilham a do tipo.
fn own_picture(e: &Entry) -> bool {
    const OWN: [&str; 26] = [
        "exe", "lnk", "ico", "url", "png", "jpg", "jpeg", "gif", "bmp", "webp", "heic", "tif", "tiff", "svg", "mp4", "mov", "mkv", "avi", "webm", "pdf", "mp3", "flac",
        "m4a", "psd", "appref-ms", "msi",
    ];
    e.dir || OWN.contains(&list::extension(&e.name).as_str())
}
fn picture_key(e: &Entry) -> String {
    if own_picture(e) { e.path.clone() } else { format!("*.{}", list::extension(&e.name)) }
}

fn picture_thread(jobs: Receiver<(String, String, bool)>, tell: Sender<News>, back: isize, side: i32) {
    let _com = platform::init_com();
    let mut todo: Vec<(String, String, bool)> = vec![];
    loop {
        if todo.is_empty() {
            match jobs.recv() {
                Ok(j) => todo.push(j),
                Err(_) => return,
            }
        }
        todo.extend(jobs.try_iter());
        // Primeiro os pedidos mais recentes: são os que estão à vista.
        let Some((key, path, own)) = todo.pop() else { continue };
        let flags = if own { SIIGBF_RESIZETOFIT } else { SIIGBF_ICONONLY };
        if let Some(img) = platform::shell_image_at(&path, flags, side) {
            if tell.send(News::Picture(key, img)).is_err() {
                return;
            }
            post(back, WM_NEWS);
        }
    }
}

impl App {
    fn new(h: HWND, gfx: Rc<Gfx>, k: f32) -> Result<App> {
        let cfg = Config::load_or_create();
        let dark = match cfg.theme.as_str() {
            "claro" => false,
            "auto" => platform::windows_is_dark(),
            _ => true,
        };
        let tone = platform::wallpaper()
            .and_then(|mut i| {
                i.bgra.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
                accent(&i.bgra)
            })
            .unwrap_or(rgb(0x5b9bff));
        let mut colors = Palette::new(dark, tone, 0.6);
        let s = (cfg.glass + 0.18).min(0.9);
        colors.tint = if dark { (rgb(0x24242e).alpha(s), rgb(0x15151c).alpha(s)) } else { (Color::WHITE.alpha(s), rgb(0xe9e9f2).alpha(s)) };
        colors.rim = colors.rim.alpha(0.0);
        let back = if platform::transparency() { Backdrop::Live } else { Backdrop::Solid };
        // Maior do que qualquer ecrã: assim nunca é preciso refazê-lo.
        let glass = Glass::new(&gfx, (12000.0, 8000.0))?;
        glass.style(&GlassStyle::new(&gfx, back, k, 0.0)?, &colors)?;
        glass.show()?;
        let (side, bar, body) = (gfx.layer()?, gfx.layer()?, gfx.layer()?);
        for l in [&body, &bar, &side] {
            glass.content.Children()?.InsertAtTop(&l.visual)?;
        }
        let (tell, news) = channel();
        let (jobs, todo) = channel();
        // Só o tamanho que se vai ver.
        let pixels = (PIC * k).ceil() as i32;
        let (t, back) = (tell.clone(), h.0 as isize);
        std::thread::spawn(move || picture_thread(todo, t, back, pixels));
        Ok(App {
            h,
            gfx,
            glass,
            side,
            bar,
            body,
            colors,
            k,
            size: (800.0, 500.0),
            tabs: vec![Tab::default()],
            tab: 0,
            icons: true,
            hidden: false,
            places: shell::favourites(),
            focus: Focus::Files,
            hold: Hold::Nothing,
            hot: None,
            hot_item: None,
            pressed: None,
            spots: vec![],
            inside: false,
            news,
            tell,
            jobs,
            turn: Arc::new(AtomicU64::new(0)),
            pictures: HashMap::new(),
            asked: HashSet::new(),
            kinds: Default::default(),
            watch: None,
            dir: Default::default(),
            typed: Default::default(),
        })
    }

    /// Guarda as abas para a próxima vez.
    fn remember(&self) {
        // Ficou outra janela aberta: as abas a guardar serão as dela.
        if others(self.h) {
            return;
        }
        let Some(f) = tabs_file() else { return };
        let paths: Vec<String> = self.tabs.iter().map(|t| t.path.clone()).collect();
        let _ = f.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(f, tabs::write(&paths, self.tab));
    }

    fn start(&mut self, path: Option<String>, pick: Option<String>, alone: bool) -> Result<()> {
        // Os discos aparecem na barra lateral, por baixo dos favoritos.
        // Noutra thread: um disco de rede desligado pode demorar a responder.
        let (tell, back) = (self.tell.clone(), self.h.0 as isize);
        std::thread::spawn(move || {
            let _ = tell.send(News::Drives(shell::drives()));
            post(back, WM_NEWS);
        });
        self.places.push(Place { name: "Este PC".into(), path: String::new(), glyph: '\u{E977}' });
        let old = tabs_file().filter(|_| alone).and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| {
            let gone = missing(&t);
            tabs::read(&t, |p| gone.contains(p))
        });
        if let Some((paths, now)) = old {
            self.tabs = paths.into_iter().map(|path| Tab { path, ..Default::default() }).collect();
            self.show_tab(now);
            return self.resize();
        }
        let home = dirs::home_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let path = match path {
            Some(p) if p == crate::model::THIS_PC => String::new(),
            Some(p) if std::path::Path::new(&p).is_dir() => p,
            _ => home,
        };
        self.open_dir(path, false);
        self.tm().then = pick.into_iter().collect();
        self.resize()
    }

    fn t(&self) -> &Tab {
        &self.tabs[self.tab]
    }
    fn tm(&mut self) -> &mut Tab {
        &mut self.tabs[self.tab]
    }

    // ---- Pastas ----

    /// Abre uma pasta nesta aba. `keep`: não mexer no histórico.
    fn open_dir(&mut self, path: String, keep: bool) {
        let t = self.tm();
        if !keep && t.path != path && t.turn != 0 {
            let old = std::mem::take(&mut t.path);
            t.back.push(old);
            t.forward.clear();
        }
        t.path = path;
        t.search = Field::default();
        t.deep.clear();
        t.all.clear();
        t.shown.clear();
        t.selection = Selection::default();
        (t.scroll, t.goal) = (0.0, 0.0);
        self.focus = Focus::Files;
        self.load();
    }

    /// Lê a pasta outra vez, noutra thread: uma de rede pode demorar.
    fn load(&mut self) {
        let turn = self.turn.fetch_add(1, Ordering::Relaxed) + 1;
        let hidden = self.hidden;
        let t = self.tm();
        (t.turn, t.loading) = (turn, true);
        let path = t.path.clone();
        self.watch = Watch::new(self.h, &path, WM_CHANGED).filter(|_| !path.is_empty());
        *self.dir.borrow_mut() = path.clone();
        let title = HSTRING::from(list::leaf(&path));
        unsafe {
            let _ = SetWindowTextW(self.h, &title);
        }
        let (tell, back) = (self.tell.clone(), self.h.0 as isize);
        std::thread::spawn(move || {
            let _ = tell.send(News::Listed(turn, shell::read(&path, hidden)));
            post(back, WM_NEWS);
        });
    }

    /// Filtra e ordena o que se mostra, sem perder a seleção.
    fn arrange(&mut self) {
        let t = self.tm();
        let mut keep: HashSet<String> = t.selection.set.iter().filter_map(|i| t.shown.get(*i)).map(|e| e.path.clone()).collect();
        let named = !t.then.is_empty();
        if named {
            keep = std::mem::take(&mut t.then).into_iter().collect();
        }
        let wanted = t.search.text();
        t.shown = t.all.iter().filter(|e| wanted.is_empty() || list::matches(&e.name, &wanted)).chain(&t.deep).cloned().collect();
        list::sort(&mut t.shown, t.sort, t.down);
        let old = t.selection.cursor;
        t.selection = Selection::default();
        t.selection.set = t.shown.iter().enumerate().filter(|(_, e)| keep.contains(&e.path)).map(|(i, _)| i).collect();
        t.selection.cursor = t.selection.set.first().copied().unwrap_or(old).min(t.shown.len().saturating_sub(1));
        if named {
            if let Some(i) = self.t().selection.set.first().copied() {
                self.reveal(i);
                if std::mem::take(&mut self.tm().then_rename) {
                    self.begin_rename(i);
                }
            }
        }
        self.clamp_scroll();
    }

    fn search_changed(&mut self) {
        let turn = self.turn.fetch_add(1, Ordering::Relaxed) + 1;
        let t = self.tm();
        t.turn = turn;
        t.deep.clear();
        t.selection.clear();
        (t.scroll, t.goal) = (0.0, 0.0);
        let (wanted, root) = (t.search.text(), t.path.clone());
        t.searching = wanted.chars().count() >= 2 && !root.is_empty();
        if t.searching {
            let (tell, back, now) = (self.tell.clone(), self.h.0 as isize, self.turn.clone());
            std::thread::spawn(move || {
                shell::search(&root, &wanted, |v| {
                    if !v.is_empty() && tell.send(News::Found(turn, v)).is_ok() {
                        post(back, WM_NEWS);
                    }
                    // Outra pasta ou outro texto: esta procura já não interessa.
                    now.load(Ordering::Relaxed) == turn
                });
                let _ = tell.send(News::Done(turn));
                post(back, WM_NEWS);
            });
        }
        self.arrange();
    }

    fn history(&mut self, forward: bool) {
        let t = self.tm();
        let to = if forward { t.forward.pop() } else { t.back.pop() };
        if let Some(p) = to {
            let old = std::mem::take(&mut t.path);
            t.then = vec![old.clone()];
            if forward { t.back.push(old) } else { t.forward.push(old) }
            self.open_dir(p, true);
        }
    }
    fn up(&mut self) {
        if let Some(p) = list::parent(&self.t().path) {
            let old = self.t().path.clone();
            self.open_dir(p, false);
            self.tm().then = vec![old];
        }
    }

    fn open_item(&mut self, i: usize, new_tab: bool) {
        let Some(e) = self.t().shown.get(i).cloned() else { return };
        let mut dir = e.dir.then_some(e.path.clone());
        if dir.is_none() && list::extension(&e.name) == "lnk" {
            // Um atalho para uma pasta abre aqui, não no Explorador do Windows.
            dir = platform::shortcut(&e.path).map(|s| s.0).filter(|p| std::path::Path::new(p).is_dir());
        }
        match dir {
            Some(d) if new_tab => self.add_tab(d),
            Some(d) => self.open_dir(d, false),
            None => {
                std::thread::spawn(move || {
                    let _com = platform::init_com();
                    shell::open(&e.path);
                });
            }
        }
    }
    fn open_selected(&mut self) {
        let sel: Vec<usize> = self.t().selection.set.iter().copied().collect();
        match sel[..] {
            [i] => self.open_item(i, false),
            _ => sel.into_iter().take(20).filter(|i| self.t().shown.get(*i).is_some_and(|e| !e.dir)).collect::<Vec<_>>().into_iter().for_each(|i| self.open_item(i, false)),
        }
    }

    fn add_tab(&mut self, path: String) {
        let (sort, down) = (self.t().sort, self.t().down);
        self.tabs.insert(self.tab + 1, Tab { sort, down, ..Default::default() });
        self.tab += 1;
        self.open_dir(path, true);
    }
    fn close_tab(&mut self, i: usize) {
        if self.tabs.len() == 1 {
            post(self.h.0 as isize, WM_CLOSE);
            return;
        }
        self.tabs.remove(i);
        let now = if i < self.tab { self.tab - 1 } else { self.tab.min(self.tabs.len() - 1) };
        self.show_tab(now);
    }
    fn show_tab(&mut self, i: usize) {
        self.tab = i;
        self.focus = Focus::Files;
        // Pode ter mudado enquanto não estava à vista.
        self.load();
    }

    fn paths(&self) -> Vec<String> {
        let t = self.t();
        t.selection.set.iter().filter_map(|i| t.shown.get(*i)).map(|e| e.path.clone()).collect()
    }
    fn verb(&mut self, name: &str) -> Result<()> {
        let (dir, paths) = (self.t().path.clone(), self.paths());
        if name == "paste" {
            return if dir.is_empty() { Ok(()) } else { shell::verb(self.h, &dir, &[], name) };
        }
        if paths.is_empty() { Ok(()) } else { shell::verb(self.h, &dir, &paths, name) }
    }
    fn new_folder(&mut self) {
        let dir = self.t().path.clone();
        if dir.is_empty() {
            return;
        }
        match shell::new_folder(&dir) {
            Ok(p) => {
                let t = self.tm();
                (t.then, t.then_rename) = (vec![p], true);
                self.load();
            }
            Err(e) => self.complain(&format!("Não foi possível criar a pasta.\n\n{e}")),
        }
    }
    fn complain(&self, what: &str) {
        unsafe {
            MessageBoxW(Some(self.h), &HSTRING::from(what), w!("Ficheiros"), MB_OK | MB_ICONWARNING);
        }
    }
    fn begin_rename(&mut self, i: usize) {
        let Some(e) = self.t().shown.get(i) else { return };
        // Um disco tem o nome gerido pelo Windows.
        if self.t().path.is_empty() {
            return;
        }
        let mut f = Field::new(&e.name);
        let stem = match list::extension(&e.name) {
            x if e.dir || x.is_empty() => e.name.chars().count(),
            x => e.name.chars().count() - x.chars().count() - 1,
        };
        f.select(stem);
        self.focus = Focus::Rename(i, f);
        self.reveal(i);
    }
    /// Sai da caixa de texto, aceitando ou não o que lá está.
    fn end_text(&mut self, accept: bool) -> Result<()> {
        match std::mem::replace(&mut self.focus, Focus::Files) {
            Focus::Rename(i, f) if accept => {
                let (Some(e), name) = (self.t().shown.get(i).cloned(), f.text().trim().to_owned()) else { return Ok(()) };
                if name == e.name || name.is_empty() {
                    return Ok(());
                }
                if !list::valid_name(&name) {
                    self.complain("O nome não pode acabar em ponto nem ter \\ / : * ? \" < > |");
                    return Ok(());
                }
                let done = shell::rename(self.h, &e.path, &name);
                if done.is_ok() {
                    let dir = list::parent(&e.path).unwrap_or_default();
                    self.tm().then = vec![format!("{}\\{name}", dir.trim_end_matches('\\'))];
                }
                self.load();
                done
            }
            Focus::Path(f) if accept => {
                let p = f.text().trim().trim_matches('"').to_owned();
                let path = std::path::Path::new(&p);
                if path.is_dir() {
                    let p = if p.ends_with(':') { format!("{p}\\") } else { p.replace('/', "\\") };
                    self.open_dir(p, false);
                } else if path.is_file() {
                    shell::open(&p);
                } else {
                    self.complain("Não encontrei essa pasta.");
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    // ---- Medidas ----

    fn top(&self) -> f32 {
        BAR + if self.tabs.len() > 1 { TABS } else { 0.0 }
    }
    /// A área dos ficheiros, sem cabeçalhos nem rodapé.
    fn area(&self) -> Rect {
        let y = self.top() + if self.icons { 0.0 } else { HEAD };
        rect(SIDE, y, (self.size.0 - SIDE).max(50.0), (self.size.1 - FOOT - y).max(50.0))
    }
    /// Discos, em vez de ficheiros.
    fn disks(&self) -> bool {
        self.icons && self.t().path.is_empty()
    }
    fn cell(&self) -> (f32, f32) {
        if self.disks() { DISK } else { CELL }
    }
    fn columns(&self) -> usize {
        if self.icons { (((self.area().w - 24.0) / self.cell().0) as usize).max(1) } else { 1 }
    }
    /// Onde fica o ficheiro `i`, com origem no topo do conteúdo.
    fn place(&self, i: usize) -> Rect {
        let a = self.area();
        if self.icons {
            let n = self.columns();
            let c = self.cell();
            // Os discos encostam à esquerda; os ficheiros espalham-se.
            let gap = if self.disks() { 0.0 } else { ((a.w - 24.0) / n as f32 - c.0).max(0.0) };
            rect(12.0 + (c.0 + gap) * (i % n) as f32 + gap / 2.0, 10.0 + c.1 * (i / n) as f32, c.0, c.1)
        } else {
            rect(10.0, 4.0 + ROW * i as f32, a.w - 20.0, ROW)
        }
    }
    fn total(&self) -> f32 {
        let n = self.t().shown.len();
        if n == 0 { 0.0 } else { self.place(n - 1).bottom() + 12.0 }
    }
    fn max_scroll(&self) -> f32 {
        (self.total() - self.area().h).max(0.0)
    }
    fn clamp_scroll(&mut self) {
        let m = self.max_scroll();
        let t = self.tm();
        (t.scroll, t.goal) = (t.scroll.clamp(0.0, m), t.goal.clamp(0.0, m));
    }
    fn reveal(&mut self, i: usize) {
        let (r, h) = (self.place(i), self.area().h);
        let g = self.t().goal;
        let to = if r.y < g { r.y - 8.0 } else if r.bottom() > g + h { r.bottom() - h + 8.0 } else { g };
        self.scroll_to(to);
    }
    fn scroll_to(&mut self, y: f32) {
        let y = y.clamp(0.0, self.max_scroll());
        self.tm().goal = y;
        if platform::reduced_motion() {
            self.tm().scroll = y;
        } else if (self.t().scroll - y).abs() > 0.5 {
            unsafe { SetTimer(Some(self.h), GLIDE, 10, None) };
        }
    }
    fn item_at(&self, x: f32, y: f32) -> Option<usize> {
        let a = self.area();
        if !a.contains(x, y) {
            return None;
        }
        let (x, y) = (x - a.x, y - a.y + self.t().scroll);
        let first = if self.icons { ((y - 10.0) / self.cell().1).max(0.0) as usize * self.columns() } else { ((y - 4.0) / ROW).max(0.0) as usize };
        (first..(first + self.columns()).min(self.t().shown.len())).find(|i| {
            let r = self.place(*i);
            let r = if self.icons { r.inset(4.0, 2.0) } else { r };
            r.contains(x, y)
        })
    }
    fn thumb(&self) -> Option<Rect> {
        let (a, total) = (self.area(), self.total());
        if total <= a.h + 1.0 {
            return None;
        }
        let h = (a.h * a.h / total).max(34.0);
        Some(rect(a.right() - 9.0, a.y + 3.0 + (a.h - h - 6.0) * self.t().scroll / self.max_scroll(), 6.0, h))
    }

    fn resize(&mut self) -> Result<()> {
        let mut r = RECT::default();
        unsafe { GetClientRect(self.h, &mut r)? };
        if r.right < 10 || r.bottom < 10 {
            return Ok(());
        }
        self.size = (r.right as f32 / self.k, r.bottom as f32 / self.k);
        self.glass.move_to(Shape { rect: rect(0.0, 0.0, r.right as f32, r.bottom as f32), radius: 0.5 }, None)?;
        self.clamp_scroll();
        self.paint()
    }

    // ---- Desenho ----

    fn paint(&mut self) -> Result<()> {
        self.spots.clear();
        self.paint_side()?;
        self.paint_bar()?;
        self.paint_body()?;
        let busy = self.spots.iter().filter(|s| s.0.y < BAR).map(|s| s.0).collect();
        TITLE.set((self.k, busy, self.caption(1)));
        Ok(())
    }

    /// Os botões da janela, à direita como no Windows: 0 minimiza, 1 maximiza, 2 fecha.
    fn caption(&self, i: usize) -> Rect {
        rect(self.size.0 - 46.0 * (3 - i) as f32, 0.0, 46.0, 34.0)
    }

    fn put(&self, l: &Layer, x: f32, y: f32) -> Result<()> {
        l.visual.SetOffset(windows_numerics::Vector3 { X: (x * self.k).round(), Y: (y * self.k).round(), Z: 0.0 })
    }

    fn paint_side(&mut self) -> Result<()> {
        let (p, h) = (self.colors, self.size.1);
        self.spots.push((SEARCH, Spot::Search));
        let drives = self.places.iter().position(|q| q.glyph == '\u{EDA2}' || q.path.is_empty()).unwrap_or(0);
        let mut y = BAR + 6.0;
        let mut rows = vec![];
        for (i, q) in self.places.iter().enumerate() {
            if i == 0 || i == drives {
                rows.push((y + if i > 0 { 12.0 } else { 0.0 }, Err(if i == 0 { "Favoritos" } else { "Localizações" })));
                y += if i > 0 { 34.0 } else { 22.0 };
            }
            rows.push((y, Ok(i)));
            self.spots.push((rect(8.0, y, SIDE - 16.0, 28.0), Spot::Place(i)));
            let _ = q;
            y += 29.0;
        }
        let (hot, now) = (self.hot.clone(), self.t().path.clone());
        self.side.paint(SIDE, h, self.k, |d| {
            let search = &self.tabs[self.tab].search;
            if self.focus == Focus::Search {
                field(d, search, SEARCH, 13.0, &p);
            } else {
                d.fill(SEARCH, 8.0, p.track);
                let shown = search.text();
                let (words, col) = if shown.is_empty() { ("Procurar".to_owned(), p.faint) } else { (shown, p.text) };
                d.icon('\u{E721}', rect(SEARCH.x + 4.0, SEARCH.y, 24.0, SEARCH.h), 12.0, p.dim);
                d.text(&words, rect(SEARCH.x + 30.0, SEARCH.y, SEARCH.w - 36.0, SEARCH.h), text(13.0, 400, Align::Left, col));
            }
            for (y, row) in &rows {
                match row {
                    Err(title) => d.text(title, rect(18.0, *y, SIDE - 30.0, 18.0), text(11.0, 600, Align::Left, p.faint)),
                    Ok(i) => {
                        let (q, r) = (&self.places[*i], rect(8.0, *y, SIDE - 16.0, 28.0));
                        let on = q.path == now;
                        if on || hot == Some(Spot::Place(*i)) {
                            d.fill(r, 7.0, if on { p.raised } else { p.glow });
                        }
                        d.icon(q.glyph, rect(r.x + 6.0, r.y, 24.0, r.h), 15.0, p.accent);
                        d.text(&q.name, rect(r.x + 36.0, r.y, r.w - 42.0, r.h), text(13.0, if on { 600 } else { 400 }, Align::Left, p.text));
                    }
                }
            }
        })?;
        self.put(&self.side, 0.0, 0.0)
    }

    fn paint_bar(&mut self) -> Result<()> {
        let p = self.colors;
        let (w, h) = (self.size.0 - SIDE, self.top());
        let sh = self.gfx.shared.clone();
        let wide = |t: &str, s, w| sh.measure(t, s, w, None).0.ceil();
        let x0 = SIDE;
        let mut spots: Vec<(Rect, Spot)> = vec![(rect(x0 + 10.0, 11.0, 30.0, 30.0), Spot::Back), (rect(x0 + 42.0, 11.0, 30.0, 30.0), Spot::Forward)];
        spots.extend([(rect(x0 + 84.0, 11.0, 30.0, 30.0), Spot::Icons), (rect(x0 + 115.0, 11.0, 30.0, 30.0), Spot::List)]);
        spots.extend([Spot::Minimize, Spot::Maximize, Spot::Close].into_iter().enumerate().map(|(i, s)| (self.caption(i), s)));

        // O caminho: se não couber, somem os primeiros pedaços.
        let path = self.path_box();
        let mut crumbs = list::crumbs(&self.t().path);
        let width = |c: &[(String, String)]| c.iter().map(|c| wide(&c.0, 13.0, 600) + 28.0).sum::<f32>();
        while crumbs.len() > 1 && width(&crumbs) > path.w - 24.0 {
            crumbs.remove(0);
        }
        let mut x = path.x + 6.0;
        let mut places = vec![];
        for (name, to) in &crumbs {
            let cw = (wide(name, 13.0, 600) + 12.0).min(path.right() - x);
            places.push(rect(x, 13.0, cw, 26.0));
            spots.push((rect(x, 13.0, cw, 26.0), Spot::Go(to.clone())));
            x += cw + 16.0;
        }
        // Só uma parte é caixa de texto: o resto continua a servir para arrastar a janela.
        spots.push((rect(x, 11.0, (path.right() - x).clamp(0.0, 60.0), 30.0), Spot::Path));

        let mut tabs = vec![];
        if self.tabs.len() > 1 {
            let n = self.tabs.len();
            let each = ((w - 50.0) / n as f32).min(220.0);
            for i in 0..n {
                let r = rect(x0 + 10.0 + each * i as f32, BAR + 2.0, each - 4.0, 28.0);
                spots.push((rect(r.right() - 24.0, r.y + 4.0, 20.0, 20.0), Spot::TabClose(i)));
                spots.push((r, Spot::Tab(i)));
                tabs.push(r);
            }
            spots.push((rect(x0 + 12.0 + each * n as f32, BAR + 2.0, 28.0, 28.0), Spot::NewTab));
        }

        let hot = self.hot.clone();
        let t = self.t();
        let full = unsafe { IsZoomed(self.h).as_bool() };
        let local = |r: Rect| r.offset(-x0, 0.0);
        self.bar.paint(w, h, self.k, |d| {
            // O fundo opaco da zona dos ficheiros começa logo aqui em cima.
            d.fill(d.area(), 0.0, self.sheet());
            let button = |d: &Painter, r: Rect, g: char, s: &Spot, on: bool, live: bool| {
                if on || (live && hot.as_ref() == Some(s)) {
                    d.fill(r, 7.0, if on { p.raised } else { p.track });
                }
                d.icon(g, r, 14.0, if live { p.text } else { p.faint });
            };
            for (r, s) in &spots {
                let r = local(*r);
                match s {
                    Spot::Back => button(d, r, '\u{E76B}', s, false, !t.back.is_empty()),
                    Spot::Forward => button(d, r, '\u{E76C}', s, false, !t.forward.is_empty()),
                    Spot::Icons => button(d, r, '\u{F0E2}', s, self.icons, true),
                    Spot::List => button(d, r, '\u{E8FD}', s, !self.icons, true),
                    Spot::NewTab => button(d, r, '\u{E710}', s, false, true),
                    Spot::Minimize | Spot::Maximize | Spot::Close => {
                        let lit = hot.as_ref() == Some(s);
                        let red = lit && *s == Spot::Close;
                        if lit {
                            d.fill(r, 0.0, if red { rgb(0xc42b1c) } else { p.track });
                        }
                        let g = match s {
                            Spot::Minimize => '\u{E921}',
                            Spot::Maximize if full => '\u{E923}',
                            Spot::Maximize => '\u{E922}',
                            _ => '\u{E8BB}',
                        };
                        d.icon(g, r, 10.0, if red { Color::WHITE } else { p.text });
                    }
                    _ => {}
                }
            }
            if let Focus::Path(f) = &self.focus {
                field(d, f, local(path), 13.0, &p);
            } else {
                for (i, (r, c)) in places.iter().zip(&crumbs).enumerate() {
                    let r = local(*r);
                    let last = i + 1 == crumbs.len();
                    if hot == Some(Spot::Go(c.1.clone())) && !last {
                        d.fill(r, 6.0, p.track);
                    }
                    d.text(&c.0, r, text(13.0, if last { 600 } else { 400 }, Align::Center, if last { p.text } else { p.dim }));
                    if !last {
                        d.icon('\u{E76C}', rect(r.right(), r.y, 16.0, r.h), 8.0, p.faint);
                    }
                }
            }
            for (i, r) in tabs.iter().enumerate() {
                let r = local(*r);
                let on = i == self.tab;
                d.fill(r, 7.0, if on { p.raised } else if hot == Some(Spot::Tab(i)) { p.track } else { p.well });
                d.text(&list::leaf(&self.tabs[i].path), rect(r.x + 12.0, r.y, r.w - 38.0, r.h), text(12.0, if on { 600 } else { 400 }, Align::Left, if on { p.text } else { p.dim }));
                let x = rect(r.right() - 24.0, r.y + 4.0, 20.0, 20.0);
                if hot == Some(Spot::TabClose(i)) {
                    d.fill(x, 5.0, p.track);
                }
                d.icon('\u{E711}', x, 9.0, p.dim);
            }
        })?;
        self.spots.extend(spots);
        self.put(&self.bar, x0, 0.0)
    }

    /// Só um pouco mais escuro do que a barra lateral: a janela é um vidro só.
    fn sheet(&self) -> Color {
        if self.colors.dark { rgb(0x101016).alpha(0.22) } else { Color::WHITE.alpha(0.3) }
    }

    fn kind(&self, e: &Entry) -> String {
        let key = if e.dir { "/".into() } else { list::extension(&e.name) };
        self.kinds.borrow_mut().entry(key).or_insert_with(|| shell::kind_text(&e.name, e.dir)).clone()
    }

    fn paint_body(&mut self) -> Result<()> {
        let p = self.colors;
        let (top, a) = (self.top(), self.area());
        let (w, h) = (self.size.0 - SIDE, self.size.1 - top);
        let inner = a.offset(-SIDE, -top);
        // Colunas da lista: nome, alteração, tamanho, tipo.
        let c = [inner.w - 440.0, 160.0, 100.0, 150.0];
        let c = if c[0] < 160.0 { [inner.w - 190.0, 160.0, 0.0, 0.0] } else { c };
        let starts = [20.0, 20.0 + c[0], 20.0 + c[0] + c[1], 20.0 + c[0] + c[1] + c[2]];
        let titles = [("Nome", Sort::Name), ("Alterado", Sort::Time), ("Tamanho", Sort::Size), ("Tipo", Sort::Kind)];
        if !self.icons {
            for (i, (_, s)) in titles.iter().enumerate().filter(|(i, _)| c[*i] > 0.0) {
                self.spots.push((rect(SIDE + starts[i] - 6.0, top, c[i], HEAD), Spot::Sort(*s)));
            }
        }
        let thumb = self.thumb();
        if let Some(t) = thumb {
            self.spots.insert(0, (t.inset(-4.0, 0.0), Spot::Thumb));
        }

        // Pede as imagens do que está à vista.
        let t = &self.tabs[self.tab];
        let scroll = t.scroll;
        let seen: Vec<usize> = (0..t.shown.len()).filter(|i| self.place(*i).bottom() > scroll && self.place(*i).y < scroll + a.h).collect();
        for i in &seen {
            let e = &t.shown[*i];
            let key = picture_key(e);
            if self.asked.insert(key.clone()) {
                let _ = self.jobs.send((key, e.path.clone(), own_picture(e)));
            }
        }

        let (hot, icons) = (self.hot.clone(), self.icons);
        self.body.paint(w, h, self.k, |d| {
            d.fill(d.area(), 0.0, self.sheet());
            d.clip(inner);
            for i in &seen {
                let e = &t.shown[*i];
                let r = self.place(*i).offset(inner.x, inner.y - scroll);
                let on = t.selection.set.contains(i);
                let name = match &self.focus {
                    Focus::Rename(n, f) if n == i => Some(f),
                    _ => None,
                };
                let back = if on { Some(p.accent.alpha(0.32)) } else { (self.hot_item == Some(*i)).then_some(p.glow) };
                let pic = self.pictures.get(&picture_key(e));
                let picture = |d: &Painter, r: Rect| match pic {
                    Some(b) => d.image_fit(b, r, 1.0),
                    None => d.icon(if e.dir { '\u{E8B7}' } else { '\u{E7C3}' }, r, r.w * 0.7, p.faint),
                };
                if self.disks() {
                    if let Some(c) = back {
                        d.fill(r.inset(4.0, 4.0), 12.0, c);
                    }
                    picture(d, rect(r.x + 14.0, r.cy() - 24.0, 48.0, 48.0));
                    let x = r.x + 74.0;
                    let w = r.right() - 18.0 - x;
                    d.text(&e.name, rect(x, r.y + 13.0, w, 18.0), text(13.0, 600, Align::Left, p.text));
                    if e.size > 0 {
                        let bar = rect(x, r.y + 36.0, w, 8.0);
                        d.fill(bar, 4.0, p.track);
                        // Vermelho quando está quase cheio.
                        let col = if e.used > 0.9 { p.bad } else { p.accent };
                        d.fill(rect(bar.x, bar.y, (w * e.used).max(8.0), bar.h), 4.0, col);
                    }
                    d.text(&e.note, rect(x, r.y + 50.0, w, 16.0), text(11.0, 400, Align::Left, p.dim));
                } else if icons {
                    if let Some(c) = back {
                        d.fill(r.inset(4.0, 2.0), 10.0, c);
                    }
                    picture(d, rect(r.cx() - PIC / 2.0, r.y + 10.0, PIC, PIC));
                    let label = rect(r.x + 8.0, r.y + PIC + 14.0, r.w - 16.0, 18.0);
                    match name {
                        Some(f) => field(d, f, label.inset(-6.0, -3.0), 12.0, &p),
                        None => {
                            // Duas linhas no máximo, como no Finder.
                            let (one, two) = split(d, &e.name, label.w);
                            d.text(&one, label, text(12.0, 400, Align::Center, p.text));
                            let below = label.offset(0.0, 15.0);
                            if !two.is_empty() {
                                d.text(&two, below, text(12.0, 400, Align::Center, p.text));
                            }
                        }
                    }
                } else {
                    if let Some(c) = back {
                        d.fill(r, 6.0, c);
                    } else if i % 2 == 1 {
                        d.fill(r, 6.0, p.text.alpha(0.025));
                    }
                    picture(d, rect(r.x + 8.0, r.y + 4.0, 20.0, 20.0));
                    let n = rect(r.x + 36.0, r.y, c[0] - 46.0, r.h);
                    match name {
                        Some(f) => field(d, f, n.inset(-6.0, 2.0), 13.0, &p),
                        None => d.text(&e.name, n, text(13.0, 400, Align::Left, p.text)),
                    }
                    let cell = |i: usize, s: &str| {
                        if c[i] > 0.0 {
                            d.text(s, rect(starts[i], r.y, c[i] - 10.0, r.h), text(12.0, 400, Align::Left, p.dim));
                        }
                    };
                    if t.path.is_empty() {
                        cell(1, &e.note);
                    } else {
                        cell(1, &shell::date_text(e.time));
                        cell(2, &if e.dir { "—".into() } else { list::size_text(e.size) });
                        cell(3, &if e.note.is_empty() { self.kind(e) } else { list::leaf(&e.note) });
                    }
                }
            }
            if let Hold::Band(a, b) = self.hold {
                let r = band(a, b).offset(inner.x, inner.y - scroll);
                d.fill(r, 3.0, p.accent.alpha(0.18));
                d.stroke(r, 3.0, 1.0, p.accent.alpha(0.7));
            }
            d.unclip();

            if t.shown.is_empty() {
                let words = match &t.error {
                    Some(e) => e.as_str(),
                    None if t.loading => "A abrir…",
                    None if t.searching => "A procurar…",
                    None if !t.search.is_empty() => "Nada encontrado",
                    None => "Pasta vazia",
                };
                d.text(words, inner, text(14.0, 500, Align::Center, p.faint));
            }
            if !icons {
                for (i, (title, s)) in titles.iter().enumerate().filter(|(i, _)| c[*i] > 0.0) {
                    let r = rect(starts[i], 0.0, c[i] - 10.0, HEAD);
                    let on = t.sort == *s;
                    let lit = on || hot == Some(Spot::Sort(*s));
                    d.text(title, r, text(11.5, if on { 600 } else { 500 }, Align::Left, if lit { p.text } else { p.dim }));
                    if on {
                        let x = r.x + d.measure(title, 11.5, 600) + 6.0;
                        d.icon(if t.down { '\u{E70D}' } else { '\u{E70E}' }, rect(x, 0.0, 12.0, HEAD), 8.0, p.dim);
                    }
                }
                d.fill(rect(10.0, HEAD - 1.0, w - 20.0, 1.0), 0.0, p.line);
            }
            if let Some(b) = thumb {
                let held = matches!(self.hold, Hold::Thumb(_)) || hot == Some(Spot::Thumb);
                d.fill(b.offset(-SIDE, -top), 3.0, p.text.alpha(if held { 0.45 } else { 0.22 }));
            }
            let foot = rect(14.0, h - FOOT, w - 28.0, FOOT);
            d.fill(rect(0.0, h - FOOT, w, 1.0), 0.0, p.line);
            d.text(&status(t), foot, text(11.5, 400, Align::Left, p.dim));
        })?;
        self.put(&self.body, SIDE, top)
    }

    // ---- Rato e teclado ----

    fn spot(&self, x: f32, y: f32) -> Option<(Rect, Spot)> {
        self.spots.iter().find(|s| s.0.contains(x, y)).cloned()
    }
    /// Ponto do ecrã em coordenadas do conteúdo, que desliza.
    fn inside_body(&self, x: f32, y: f32) -> (f32, f32) {
        let a = self.area();
        (x - a.x, y - a.y + self.t().scroll)
    }

    fn handle(&mut self, e: Event) -> Result<()> {
        let k = self.k;
        match e {
            Event::Size => return self.resize(),
            Event::Dpi => {
                self.k = unsafe { GetDpiForWindow(self.h) } as f32 / 96.0;
                return self.resize();
            }
            Event::Move(x, y) => return self.moved(x / k, y / k),
            Event::Leave => {
                self.inside = false;
                if self.hot.take().is_none() && self.hot_item.take().is_none() {
                    return Ok(());
                }
            }
            Event::Down(x, y) => self.pressed_at(x / k, y / k, false)?,
            Event::Double(x, y) => self.pressed_at(x / k, y / k, true)?,
            Event::Up(x, y) => self.released(x / k, y / k)?,
            Event::Right(x, y) => self.menu(x / k, y / k)?,
            Event::Middle(x, y) => {
                let (x, y) = (x / k, y / k);
                match self.spot(x, y).map(|s| s.1) {
                    Some(Spot::Tab(i) | Spot::TabClose(i)) => self.close_tab(i),
                    Some(Spot::Place(i)) => self.add_tab(self.places[i].path.clone()),
                    Some(Spot::Go(p)) => self.add_tab(p),
                    _ => {
                        if let Some(i) = self.item_at(x, y) {
                            self.open_item(i, true);
                        }
                    }
                }
            }
            Event::Side(forward) => self.history(forward),
            Event::Wheel(n) => {
                let to = self.t().goal - n * if self.icons { self.cell().1 } else { ROW * 3.0 };
                self.scroll_to(to);
            }
            Event::Key(key) => self.key(key)?,
            Event::Char(c) => self.typed(c)?,
            Event::News => {
                match self.read_news() {
                    Fresh::Nothing => return Ok(()),
                    Fresh::Pictures => return self.paint_body_only(),
                    Fresh::All => {}
                }
            }
            Event::Changed => {
                // Uma cópia grande avisa centenas de vezes: junta-as.
                unsafe { SetTimer(Some(self.h), RELOAD, 250, None) };
                return Ok(());
            }
            Event::Timer(RELOAD) => {
                unsafe { KillTimer(Some(self.h), RELOAD)? };
                // Não estragar um nome que se está a escrever.
                if !matches!(self.focus, Focus::Rename(..)) {
                    self.load();
                }
                return Ok(());
            }
            Event::Timer(_) => {
                let t = self.tm();
                t.scroll += (t.goal - t.scroll) * 0.28;
                if (t.goal - t.scroll).abs() < 0.5 {
                    t.scroll = t.goal;
                    unsafe { KillTimer(Some(self.h), GLIDE)? };
                    self.gfx.trim();
                }
            }
        }
        self.paint()
    }

    fn read_news(&mut self) -> Fresh {
        let mut seen = Fresh::Nothing;
        while let Ok(n) = self.news.try_recv() {
            let now = self.t().turn;
            match n {
                News::Picture(key, i) => {
                    // Um limite, para a memória não crescer sem fim.
                    if self.pictures.len() > 500 {
                        // Ficam as que estão perto do que se vê; as outras voltam a pedir-se.
                        let t = self.t();
                        let seen = (t.scroll / self.total().max(1.0) * t.shown.len() as f32) as usize;
                        let here: HashSet<String> = t.shown.iter().skip(seen.saturating_sub(150)).take(400).map(picture_key).collect();
                        self.pictures.retain(|k, _| here.contains(k));
                        self.asked.retain(|k| here.contains(k));
                    }
                    self.pictures.insert(key, Bitmap::new(i.width as u32, i.height as u32, i.bgra));
                    if seen == Fresh::Nothing {
                        seen = Fresh::Pictures;
                    }
                    continue;
                }
                News::Listed(turn, r) if turn == now => {
                    let t = self.tm();
                    t.loading = false;
                    match r {
                        Ok(v) => (t.all, t.error) = (v, None),
                        Err(e) => (t.all, t.error) = (vec![], Some(e)),
                    }
                    self.arrange();
                }
                News::Found(turn, v) if turn == now => {
                    self.tm().deep.extend(v);
                    self.arrange();
                }
                News::Drives(v) => {
                    let at = self.places.len() - 1;
                    self.places.splice(at..at, v.into_iter().map(|d| Place { name: d.name, path: d.path, glyph: '\u{EDA2}' }));
                }
                News::Done(turn) if turn == now => self.tm().searching = false,
                _ => continue,
            }
            seen = Fresh::All;
        }
        seen
    }

    fn moved(&mut self, x: f32, y: f32) -> Result<()> {
        if !std::mem::replace(&mut self.inside, true) {
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.h, dwHoverTime: 0 };
            unsafe { TrackMouseEvent(&mut t)? };
        }
        match self.hold {
            Hold::Item(i, (sx, sy)) => {
                if (x - sx).hypot(y - sy) < 5.0 {
                    return Ok(());
                }
                self.hold = Hold::Nothing;
                if !self.t().selection.set.contains(&i) {
                    self.tm().selection.click(i, false, false);
                }
                self.paint()?;
                unsafe {
                    let _ = ReleaseCapture();
                }
                let paths = self.paths();
                return if self.t().path.is_empty() { Ok(()) } else { shell::drag(self.h, &paths) };
            }
            Hold::Band(a, _) => {
                let area = self.area();
                // Perto das pontas, a lista acompanha o rato.
                if y < area.y + 12.0 {
                    let to = self.t().goal - 24.0;
                    self.scroll_to(to);
                } else if y > area.bottom() - 12.0 {
                    let to = self.t().goal + 24.0;
                    self.scroll_to(to);
                }
                let b = self.inside_body(x, y);
                self.hold = Hold::Band(a, b);
                let r = band(a, b);
                let hit = |q: Rect| q.x < r.right() && q.right() > r.x && q.y < r.bottom() && q.bottom() > r.y;
                let set = (0..self.t().shown.len()).filter(|i| hit(self.place(*i).inset(8.0, 6.0))).collect();
                self.tm().selection.set = set;
                return self.paint_body_only();
            }
            Hold::Thumb(grab) => {
                let (a, h) = (self.area(), self.thumb().map_or(34.0, |t| t.h));
                let to = ((y - grab - a.y - 3.0) / (a.h - h - 6.0)).clamp(0.0, 1.0) * self.max_scroll();
                let t = self.tm();
                (t.scroll, t.goal) = (to, to);
                return self.paint();
            }
            Hold::Text => {
                self.caret_to(x, y, true);
                return self.paint();
            }
            Hold::Nothing => {}
        }
        let hot = self.spot(x, y).map(|s| s.1);
        let item = if hot.is_none() { self.item_at(x, y) } else { None };
        if hot == self.hot && item == self.hot_item {
            return Ok(());
        }
        let only_body = hot == self.hot;
        (self.hot, self.hot_item) = (hot, item);
        if only_body { self.paint_body_only() } else { self.paint() }
    }
    /// Só os ficheiros mudaram: não é preciso pintar o resto.
    fn paint_body_only(&mut self) -> Result<()> {
        self.spots.retain(|s| !matches!(s.1, Spot::Sort(_) | Spot::Thumb));
        self.paint_body()
    }

    /// A caixa de texto ativa e onde está desenhada.
    fn text_box(&self) -> Option<(Rect, f32)> {
        match &self.focus {
            Focus::Files => None,
            Focus::Search => Some((SEARCH, 13.0)),
            Focus::Path(_) => Some((self.path_box(), 13.0)),
            Focus::Rename(i, _) => {
                let a = self.area();
                let r = self.place(*i).offset(a.x, a.y - self.t().scroll);
                Some(if self.icons { (rect(r.x + 2.0, r.y + PIC + 11.0, r.w - 4.0, 24.0), 12.0) } else { (rect(r.x + 30.0, r.y + 2.0, (a.w - 440.0).max(160.0) - 34.0, r.h - 4.0), 13.0) })
            }
        }
    }
    fn path_box(&self) -> Rect {
        let x = SIDE + 156.0;
        rect(x, 11.0, (self.caption(0).x - 14.0 - x).max(60.0), 30.0)
    }
    fn field(&mut self) -> Option<&mut Field> {
        match &mut self.focus {
            Focus::Files => None,
            Focus::Search => Some(&mut self.tabs[self.tab].search),
            Focus::Path(f) | Focus::Rename(_, f) => Some(f),
        }
    }
    fn caret_to(&mut self, x: f32, y: f32, keep: bool) -> bool {
        let Some((r, size)) = self.text_box() else { return false };
        if !keep && !r.contains(x, y) {
            return false;
        }
        let sh = self.gfx.shared.clone();
        if let Some(f) = self.field() {
            let skip = overflow(&sh, f, r.w - 16.0, size);
            let at = sh.char_at(&f.text(), size, 400, x - r.x - 8.0 + skip);
            f.put(at, keep);
        }
        true
    }

    fn pressed_at(&mut self, x: f32, y: f32, twice: bool) -> Result<()> {
        if self.caret_to(x, y, false) {
            if twice {
                if let Some(f) = self.field() {
                    f.all();
                }
            } else {
                self.hold = Hold::Text;
                unsafe { SetCapture(self.h) };
            }
            return Ok(());
        }
        if self.focus != Focus::Files {
            // Clicar fora aceita o nome novo, mas não um caminho a meio.
            let accept = matches!(self.focus, Focus::Rename(..));
            self.end_text(accept)?;
        }
        if let Some((r, s)) = self.spot(x, y) {
            if s == Spot::Thumb {
                self.hold = Hold::Thumb(y - r.y);
                unsafe { SetCapture(self.h) };
            } else {
                self.pressed = Some(s);
            }
            return Ok(());
        }
        if !self.area().contains(x, y) {
            return Ok(());
        }
        let (ctrl, shift) = (down(VK_CONTROL), down(VK_SHIFT));
        unsafe { SetCapture(self.h) };
        match self.item_at(x, y) {
            Some(i) if twice && !ctrl && !shift => {
                self.hold = Hold::Nothing;
                self.open_item(i, false);
            }
            Some(i) => {
                // Num grupo já selecionado, espera por ver se é para arrastar.
                if ctrl || shift || !self.t().selection.set.contains(&i) {
                    self.tm().selection.click(i, ctrl, shift);
                }
                self.hold = Hold::Item(i, (x, y));
            }
            None => {
                if !ctrl {
                    self.tm().selection.clear();
                }
                let p = self.inside_body(x, y);
                self.hold = Hold::Band(p, p);
            }
        }
        Ok(())
    }

    fn released(&mut self, x: f32, y: f32) -> Result<()> {
        unsafe {
            let _ = ReleaseCapture();
        }
        if let Hold::Item(i, _) = std::mem::replace(&mut self.hold, Hold::Nothing) {
            if !down(VK_CONTROL) && !down(VK_SHIFT) {
                self.tm().selection.click(i, false, false);
            }
        }
        let now = self.spot(x, y).map(|s| s.1);
        let Some(s) = self.pressed.take().filter(|p| Some(p) == now.as_ref()) else { return Ok(()) };
        match s {
            Spot::Close => post(self.h.0 as isize, WM_CLOSE),
            Spot::Minimize => unsafe {
                let _ = ShowWindow(self.h, SW_MINIMIZE);
            },
            Spot::Maximize => unsafe {
                let _ = ShowWindow(self.h, if IsZoomed(self.h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
            },
            Spot::Back => self.history(false),
            Spot::Forward => self.history(true),
            Spot::Place(i) => self.open_dir(self.places[i].path.clone(), false),
            Spot::Go(p) if p == self.t().path => self.edit_path(),
            Spot::Go(p) => self.open_dir(p, false),
            Spot::Path => self.edit_path(),
            Spot::Icons | Spot::List => {
                self.icons = s == Spot::Icons;
                self.clamp_scroll();
            }
            Spot::Search => self.focus = Focus::Search,
            Spot::Tab(i) => self.show_tab(i),
            Spot::TabClose(i) => self.close_tab(i),
            Spot::NewTab => self.add_tab(self.t().path.clone()),
            Spot::Sort(by) => {
                let t = self.tm();
                // Datas e tamanhos interessam do maior para o menor.
                t.down = if t.sort == by { !t.down } else { matches!(by, Sort::Time | Sort::Size) };
                t.sort = by;
                self.arrange();
            }
            Spot::Thumb => {}
        }
        Ok(())
    }
    fn edit_path(&mut self) {
        self.focus = Focus::Path(Field::new(&self.t().path));
    }

    fn menu(&mut self, x: f32, y: f32) -> Result<()> {
        self.end_text(false)?;
        if !self.area().contains(x, y) {
            return Ok(());
        }
        match self.item_at(x, y) {
            Some(i) if !self.t().selection.set.contains(&i) => self.tm().selection.click(i, false, false),
            Some(_) => {}
            None => self.tm().selection.clear(),
        }
        self.hot_item = None;
        self.paint()?;
        let (dir, paths) = (self.t().path.clone(), self.paths());
        if dir.is_empty() && paths.is_empty() {
            return Ok(());
        }
        match shell::menu(self.h, &dir, &paths, shell::cursor(), down(VK_SHIFT))? {
            Chosen::Open => self.open_selected(),
            Chosen::Rename => {
                if let Some(i) = self.t().selection.set.first().copied() {
                    self.begin_rename(i);
                }
            }
            Chosen::Done | Chosen::Nothing => {}
        }
        Ok(())
    }

    fn key(&mut self, key: VIRTUAL_KEY) -> Result<()> {
        let alt = down(VK_MENU);
        // O AltGr chega como Ctrl+Alt, e serve para escrever @ e €.
        let (ctrl, shift) = (down(VK_CONTROL) && !alt, down(VK_SHIFT));
        if alt {
            match key {
                VK_LEFT => self.history(false),
                VK_RIGHT => self.history(true),
                VK_UP => self.up(),
                _ => {}
            }
            return Ok(());
        }
        if self.focus != Focus::Files && self.text_key(key, ctrl, shift)? {
            return Ok(());
        }
        let n = self.t().shown.len();
        let c = self.columns() as isize;
        let page = ((self.area().h / if self.icons { self.cell().1 } else { ROW }) as isize).max(1) * c;
        let step = match key {
            VK_LEFT => Some(-1),
            VK_RIGHT => Some(1),
            VK_UP => Some(-c),
            VK_DOWN => Some(c),
            VK_PRIOR => Some(-page),
            VK_NEXT if !ctrl => Some(page),
            VK_HOME => Some(isize::MIN / 2),
            VK_END => Some(isize::MAX / 2),
            _ => None,
        };
        if let Some(by) = step {
            self.tm().selection.step(by, n, shift);
            if n > 0 {
                self.reveal(self.t().selection.cursor);
            }
            return Ok(());
        }
        match (key, ctrl) {
            (VK_RETURN, _) => self.open_selected(),
            (VK_BACK, _) => self.up(),
            (VK_ESCAPE, _) => self.tm().selection.clear(),
            (VK_F2, _) => {
                if let Some(i) = self.t().selection.set.first().copied() {
                    self.begin_rename(i);
                }
            }
            (VK_F5, _) | (VK_R, true) => self.load(),
            (VK_DELETE, _) => self.verb("delete")?,
            (VK_A, true) => self.tm().selection.all(n),
            (VK_C, true) if shift => shell::copy_text(self.h, &self.paths().join("\r\n")),
            (VK_C, true) => self.verb("copy")?,
            (VK_X, true) => self.verb("cut")?,
            (VK_V, true) => self.verb("paste")?,
            (VK_F, true) | (VK_E, true) => self.focus = Focus::Search,
            (VK_L, true) => self.edit_path(),
            (VK_H, true) => {
                self.hidden = !self.hidden;
                self.load();
            }
            (VK_N, true) if shift => self.new_folder(),
            (VK_N, true) => {
                if let Ok(me) = std::env::current_exe() {
                    let _ = std::process::Command::new(me).arg(&self.t().path).spawn();
                }
            }
            (VK_T, true) => self.add_tab(self.t().path.clone()),
            (VK_W, true) => self.close_tab(self.tab),
            (VK_TAB, true) => {
                let n = self.tabs.len();
                self.show_tab((self.tab + if shift { n - 1 } else { 1 }) % n);
            }
            (VK_1, true) => self.icons = true,
            (VK_2, true) => self.icons = false,
            _ => {}
        }
        self.clamp_scroll();
        Ok(())
    }

    /// Teclas dentro de uma caixa de texto. Devolve se ficou tratada.
    fn text_key(&mut self, key: VIRTUAL_KEY, ctrl: bool, shift: bool) -> Result<bool> {
        let h = self.h;
        match key {
            VK_RETURN if self.focus == Focus::Search => {
                self.focus = Focus::Files;
                if !self.t().shown.is_empty() {
                    self.tm().selection.click(0, false, false);
                }
                return Ok(true);
            }
            VK_RETURN => return self.end_text(true).map(|()| true),
            VK_ESCAPE => {
                if self.focus == Focus::Search {
                    self.tm().search = Field::default();
                    self.search_changed();
                }
                return self.end_text(false).map(|()| true);
            }
            // Da procura para os resultados.
            VK_DOWN if self.focus == Focus::Search => {
                self.focus = Focus::Files;
                return Ok(false);
            }
            _ => {}
        }
        let Some(f) = self.field() else { return Ok(false) };
        let before = f.text();
        let (a, b) = f.range();
        match (key, ctrl) {
            (VK_LEFT, _) => f.go(-1, shift),
            (VK_RIGHT, _) => f.go(1, shift),
            (VK_HOME, _) => f.go(isize::MIN / 2, shift),
            (VK_END, _) => f.go(isize::MAX / 2, shift),
            (VK_BACK, _) => f.erase(false),
            (VK_DELETE, _) => f.erase(true),
            (VK_A, true) => f.all(),
            (VK_C, true) if a != b => shell::copy_text(h, &f.part(a, b)),
            (VK_X, true) if a != b => {
                shell::copy_text(h, &f.part(a, b));
                f.erase(false);
            }
            (VK_V, true) => f.insert(&shell::paste_text(h)),
            _ => {}
        }
        if f.text() != before && self.focus == Focus::Search {
            self.search_changed();
        }
        Ok(true)
    }

    fn typed(&mut self, c: char) -> Result<()> {
        // Os comandos com Ctrl chegam aqui como caracteres de controlo.
        if c.is_control() {
            return Ok(());
        }
        if let Some(f) = self.field() {
            f.insert(&c.to_string());
            if self.focus == Focus::Search {
                self.search_changed();
            }
            return Ok(());
        }
        // Escrever salta para o ficheiro que começa assim.
        let now = std::time::Instant::now();
        if self.typed.1.is_none_or(|t| now.duration_since(t).as_millis() > 900) {
            self.typed.0.clear();
        }
        self.typed.0.extend(c.to_lowercase());
        self.typed.1 = Some(now);
        let wanted = self.typed.0.clone();
        if let Some(i) = self.t().shown.iter().position(|e| e.name.to_lowercase().starts_with(&wanted)) {
            self.tm().selection.click(i, false, false);
            self.reveal(i);
        }
        Ok(())
    }
}

fn band(a: (f32, f32), b: (f32, f32)) -> Rect {
    rect(a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs())
}

/// Parte um nome comprido em duas linhas; a segunda leva reticências se preciso.
fn split(d: &Painter, name: &str, w: f32) -> (String, String) {
    if d.measure(name, 12.0, 400) <= w {
        return (name.into(), String::new());
    }
    let chars: Vec<char> = name.chars().collect();
    let text = |n: usize| chars[..n].iter().collect::<String>();
    let mut n = d.shared().char_at(name, 12.0, 400, w).min(chars.len());
    while n > 1 && d.measure(&text(n), 12.0, 400) > w {
        n -= 1;
    }
    // De preferência num espaço, se não ficar uma linha muito curta.
    if let Some(s) = chars[..n].iter().rposition(|c| matches!(c, ' ' | '-' | '_')) {
        if s > n / 2 {
            n = s + 1;
        }
    }
    (text(n).trim_end().into(), chars[n..].iter().collect::<String>().trim_start().into())
}

/// Quanto o texto tem de andar para a esquerda para se ver o cursor.
fn overflow(sh: &smooth_compose::painter::Shared, f: &Field, w: f32, size: f32) -> f32 {
    (sh.measure(&f.part(0, f.caret), size, 400, None).0 - w + 4.0).max(0.0)
}
fn field(d: &mut Painter, f: &Field, r: Rect, size: f32, p: &Palette) {
    d.fill(r, 7.0, if p.dark { rgb(0x0e0e12) } else { Color::WHITE });
    d.stroke(r, 7.0, 1.5, p.accent);
    let inner = r.inset(8.0, 2.0);
    let sh = d.shared();
    let skip = overflow(sh, f, inner.w, size);
    let x = |n: usize| inner.x - skip + sh.measure(&f.part(0, n), size, 400, None).0;
    let (a, b) = f.range();
    let (xa, xb, xc) = (x(a), x(b), x(f.caret));
    d.clip(inner);
    if a != b {
        d.fill(rect(xa, inner.cy() - size * 0.72, xb - xa, size * 1.44), 3.0, p.accent.alpha(0.45));
    }
    d.text(&f.text(), rect(inner.x - skip, inner.y, 20000.0, inner.h), text(size, 400, Align::Left, p.text));
    d.fill(rect(xc, inner.cy() - size * 0.68, 1.5, size * 1.36), 0.0, p.accent);
    d.unclip();
}

fn status(t: &Tab) -> String {
    let count = |n: usize| if n == 1 { "1 item".to_owned() } else { format!("{n} itens") };
    let mut s = count(t.shown.len());
    let chosen: Vec<&Entry> = t.selection.set.iter().filter_map(|i| t.shown.get(*i)).collect();
    if !chosen.is_empty() {
        s = format!("{} de {} selecionados", chosen.len(), t.shown.len());
        if chosen.iter().all(|e| !e.dir) {
            s += &format!(" · {}", list::size_text(chosen.iter().map(|e| e.size).sum()));
        }
    }
    if t.searching {
        s += " · a procurar nas subpastas…";
    }
    s
}
