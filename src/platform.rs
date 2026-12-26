//! Tudo o que se pergunta ao Windows: janelas, apps, ícones, música, cores.
//! Sem hooks nem injeção: só leituras e pedidos normais ao sistema.

use crate::model::{self, Pin, Win};
use std::collections::HashMap;
use windows::core::{w, Interface, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Lança uma app ou abre um URI, atalho ou pasta.
pub fn launch(target: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    let target = match files_exe() {
        _ if target != model::FILES => target.to_owned(),
        Some(p) => p.to_string_lossy().into_owned(),
        // Sem o nosso, serve o do Windows.
        _ => "explorer.exe".into(),
    };
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(target), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

/// Executável de uma janela, em minúsculas e sem o caminho.
pub fn exe_of(h: isize) -> String {
    model::file_name(&process_of(inner_window(HWND(h as _))).0)
}

/// Há um jogo ou vídeo em ecrã inteiro: as threads em espera não fazem nada.
pub static AWAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Se há alguma coisa na reciclagem.
pub fn trash_full() -> bool {
    use windows::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};
    let mut i = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut i) }.is_ok() && i.i64NumItems > 0
}
pub fn trash_icon(full: bool, side: i32) -> Option<crate::icons::IconImage> {
    system_icon(if full { -54 } else { -55 }, side)
}
/// Pede ao Windows que avise com `msg` quando a reciclagem mudar.
pub fn watch_trash(h: HWND, msg: u32) {
    use windows::Win32::UI::Shell::{
        FOLDERID_RecycleBinFolder, SHChangeNotifyEntry, SHChangeNotifyRegister, SHGetKnownFolderIDList, SHCNE_DISKEVENTS, SHCNRF_InterruptLevel, SHCNRF_ShellLevel, KF_FLAG_DEFAULT,
    };
    unsafe {
        let Ok(id) = SHGetKnownFolderIDList(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT.0 as u32, None) else { return };
        let e = SHChangeNotifyEntry { pidl: id, fRecursive: true.into() };
        SHChangeNotifyRegister(h, SHCNRF_ShellLevel | SHCNRF_InterruptLevel, SHCNE_DISKEVENTS.0 as i32, msg, 1, &e);
        windows::Win32::System::Com::CoTaskMemFree(Some(id as *const _));
    }
}
/// Esvazia a reciclagem. É o próprio Windows que pergunta se tens a certeza.
pub fn empty_trash() {
    use windows::Win32::UI::Shell::SHEmptyRecycleBinW;
    unsafe {
        let _ = SHEmptyRecycleBinW(None, PCWSTR::null(), 0);
    }
}
/// Ano, mês e dia.
pub fn today() -> (i32, u32, u32) {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    (t.wYear as i32, t.wMonth as u32, t.wDay as u32)
}

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// Processo de uma janela: executável e, nas apps da Store, o identificador.
fn process_of(h: HWND) -> (String, Option<String>) {
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        // O mesmo acesso mínimo que o Gestor de Tarefas usa para mostrar o nome.
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return Default::default();
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let exe = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
            .map(|()| String::from_utf16_lossy(&buf[..len as usize]))
            .unwrap_or_default();
        let mut id = [0u16; 256];
        let mut n = id.len() as u32;
        let ok = GetApplicationUserModelId(p, &mut n, Some(PWSTR(id.as_mut_ptr()))).is_ok();
        let _ = CloseHandle(p);
        (exe, if ok { wide_str(&id) } else { None })
    }
}

/// Nome da app como o Windows o mostra: o do menu Iniciar nas da Store, a
/// descrição do ficheiro nas outras ("chrome.exe" -> "Google Chrome").
fn name_of(exe: &str, app_id: Option<&str>) -> String {
    use windows::core::GUID;
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{IShellItem2, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY};
    const DESCRIPTION: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x0cef7d53_fa64_11d1_a203_0000f81fedee), pid: 3 };
    let path = app_id.map_or(exe.to_owned(), |id| format!(r"shell:AppsFolder\{id}"));
    unsafe {
        let text = SHCreateItemFromParsingName::<_, _, IShellItem2>(&HSTRING::from(path), None)
            .and_then(|i| if app_id.is_some() { i.GetDisplayName(SIGDN_NORMALDISPLAY) } else { i.GetString(&DESCRIPTION) });
        let Ok(t) = text else { return String::new() };
        let name = t.to_string().unwrap_or_default();
        CoTaskMemFree(Some(t.0.cast()));
        name.trim().to_owned()
    }
}

/// As apps da Store vivem dentro de uma moldura do Windows; quem interessa é a de dentro.
fn inner_window(h: HWND) -> HWND {
    unsafe { FindWindowExW(Some(h), None, w!("Windows.UI.Core.CoreWindow"), None) }.unwrap_or(h)
}

/// Janelas que merecem um botão. Guarda o que já sabe de cada uma, para
/// perguntar ao processo uma única vez.
#[derive(Default)]
pub struct Windows {
    known: HashMap<isize, (String, Option<String>, String)>,
}

impl Windows {
    pub fn list(&mut self) -> Vec<Win> {
        unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
            let out = unsafe { &mut *(out.0 as *mut Vec<HWND>) };
            if on_bar(h) {
                out.push(h);
            }
            true.into()
        }
        let mut found: Vec<HWND> = vec![];
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut _ as isize));
        }
        self.known.retain(|k, _| found.iter().any(|h| h.0 as isize == *k));
        // Com um jogo em ecrã inteiro não se pergunta nada sobre programas novos,
        // nem sequer o nome: ficam para quando ele sair.
        if AWAY.load(std::sync::atomic::Ordering::Relaxed) {
            found.retain(|h| self.known.contains_key(&(h.0 as isize)));
        }
        let mut v: Vec<Win> = found
            .into_iter()
            .map(|h| {
                let key = h.0 as isize;
                let (exe, app_id, name) = self
                    .known
                    .entry(key)
                    .or_insert_with(|| {
                        let (exe, id) = process_of(inner_window(h));
                        let name = name_of(&exe, id.as_deref());
                        (exe, id, name)
                    })
                    .clone();
                Win { name, hwnd: key, title: title_of(key), exe, app_id }
            })
            .collect();
        // Ordem estável: a do Windows muda sempre que se troca de janela.
        v.sort_by_key(|w| w.hwnd);
        v
    }
}

pub fn title_of(h: isize) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(HWND(h as _), &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn on_bar(h: HWND) -> bool {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    unsafe {
        if !IsWindowVisible(h).as_bool() || GetWindowTextLengthW(h) == 0 {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
        let app = ex.contains(WS_EX_APPWINDOW);
        if !app && (ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_NOACTIVATE) || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid())) {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
        cloaked == 0 && !SHELL.contains(&class_of(h).as_str())
    }
}

/// Janelas do próprio Windows.
const SHELL: [&str; 6] = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Windows.UI.Core.CoreWindow", "XamlExplorerHostIslandWindow"];

pub fn foreground() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}

/// Moldura visível de uma janela que possa ter botões: (x, y, direita, fundo).
/// `None` se estiver minimizada, for das nossas ou sair do ecrã principal.
pub fn frame_of(h: isize) -> Option<(i32, i32, i32, i32)> {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    let w = HWND(h as _);
    unsafe {
        if !on_bar(w) || IsIconic(w).as_bool() || class_of(w).starts_with("Nimbo") {
            return None;
        }
        let mut r = RECT::default();
        DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, (&mut r as *mut RECT).cast(), std::mem::size_of::<RECT>() as u32).ok()?;
        let inside = r.right > 0 && r.right <= GetSystemMetrics(SM_CXSCREEN) + 1 && r.top >= 0 && r.top < GetSystemMetrics(SM_CYSCREEN);
        inside.then_some((r.left, r.top, r.right, r.bottom))
    }
}

/// Onde a janela tem os botões do Windows: (x, y, largura, altura) no ecrã.
///
/// Faz-lhe a pergunta que o próprio Windows faz sempre que o rato se mexe: "o
/// que está neste ponto?". Quem desenha botões à sua maneira (Discord) não
/// responde "fechar" nem "minimizar", e assim sabe-se que não se deve tapar nada.
/// Uma app de administrador também não responde.
pub fn caption_buttons(h: isize, (left, top, right, _): (i32, i32, i32, i32), k: f32) -> Option<(i32, i32, i32, i32)> {
    let ask = |x: i32, y: i32| -> u32 {
        let at = LPARAM(((y as u16 as u32) << 16 | x as u16 as u32) as isize);
        let mut out = 0usize;
        let ok = unsafe { SendMessageTimeoutW(HWND(h as _), WM_NCHITTEST, WPARAM(0), at, SMTO_ABORTIFHUNG | SMTO_BLOCK, 40, Some(&mut out)) };
        if ok.0 == 0 { 0 } else { out as u32 }
    };
    let px = |v: f32| (v * k).round() as i32;
    let y = top + px(14.0);
    // O fechar tem de estar encostado ao canto.
    if ask(right - px(20.0), y) != HTCLOSE {
        return None;
    }
    let (mut x, mut min, mut max) = (right - px(20.0), false, false);
    while x - 2 > left && right - x < px(220.0) {
        match ask(x - 2, y) {
            HTCLOSE => {}
            HTMAXBUTTON => max = true,
            HTMINBUTTON => min = true,
            _ => break,
        }
        x -= 2;
    }
    // Caixas de diálogo só com "fechar", ou medidas estranhas: fica como está.
    if !min || !max || right - x < px(70.0) {
        return None;
    }
    let mut bottom = y;
    while bottom - top < px(56.0) && ask(right - px(20.0), bottom + 2) == HTCLOSE {
        bottom += 2;
    }
    // Um píxel para dentro, para não tapar a moldura.
    Some((x - 1, top + 1, right - x, bottom - top + 1))
}

/// A cor da barra de título ao longo de uma coluna do ecrã (0xRRGGBB). `None`
/// se não for quase toda igual: um remendo liso ia notar-se.
pub fn plain_color(x: i32, y: i32, tall: i32) -> Option<u32> {
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject, SRCCOPY,
    };
    let column = unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, 1, tall);
        let old = SelectObject(dc, bmp.into());
        let done = BitBlt(dc, 0, 0, 1, tall, Some(screen), x, y, SRCCOPY);
        SelectObject(dc, old);
        let px = done.is_ok().then(|| raw_pixels(bmp)).flatten();
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        px?.2
    };
    model::plain(&column)
}


/// Um ecrã: onde está, em píxeis, e a escala dele.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub k: f32,
}
/// Todos os ecrãs; o primeiro é o principal.
pub fn monitors() -> Vec<Monitor> {
    use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, r: *mut RECT, out: LPARAM) -> BOOL {
        let (r, out) = unsafe { (*r, &mut *(out.0 as *mut Vec<Monitor>)) };
        let (mut dx, mut dy) = (96, 96);
        let _ = unsafe { GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
        out.push(Monitor { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top, k: dx as f32 / 96.0 });
        true.into()
    }
    let mut v: Vec<Monitor> = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v.sort_by_key(|m| ((m.x, m.y) != (0, 0), m.x, m.y));
    v
}
/// Se a janela ocupa o ecrã inteiro: um jogo ou um vídeo.
pub fn covers(h: isize, m: &Monitor) -> bool {
    let h = HWND(h as _);
    unsafe {
        let mut r = RECT::default();
        if h.is_invalid() || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || GetWindowRect(h, &mut r).is_err() {
            return false;
        }
        let class = class_of(h);
        !SHELL.contains(&class.as_str()) && !class.starts_with("Nimbo")
            && r.left <= m.x && r.top <= m.y && r.right >= m.x + m.w && r.bottom >= m.y + m.h
            // Uma janela maximizada tem moldura; um ecrã inteiro não.
            && GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_CAPTION.0 != WS_CAPTION.0
    }
}
/// Se o meio da janela está neste ecrã.
pub fn is_on(h: isize, m: &Monitor) -> bool {
    let mut r = RECT::default();
    let ok = unsafe { GetWindowRect(HWND(h as _), &mut r) }.is_ok();
    let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    ok && x >= m.x && x < m.x + m.w && y >= m.y && y < m.y + m.h
}
pub fn cursor() -> (i32, i32) {
    let mut p = windows::Win32::Foundation::POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

/// Uma pergunta de sim ou não; bloqueia a thread que a faz.
pub fn ask(text: &str) -> bool {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Nimbo"), MB_YESNO | MB_ICONQUESTION | MB_TOPMOST) == IDYES }
}

/// Todas as apps do menu Iniciar.
pub fn apps() -> Vec<crate::model::Pin> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{BHID_EnumItems, IEnumShellItems, IShellItem, SHCreateItemFromParsingName, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING};
    let text = |i: &IShellItem, how: SIGDN| unsafe {
        let p = i.GetDisplayName(how).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s
    };
    let mut out = vec![];
    unsafe {
        let Ok(all) = SHCreateItemFromParsingName::<_, _, IShellItem>(w!("shell:AppsFolder"), None).and_then(|f| f.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems)) else {
            return out;
        };
        loop {
            let mut one = [None];
            if all.Next(&mut one, None).is_err() {
                return out;
            }
            let [Some(i)] = one else { return out };
            if let (Some(name), Some(id)) = (text(&i, SIGDN_NORMALDISPLAY), text(&i, SIGDN_PARENTRELATIVEPARSING)) {
                let low = name.to_lowercase();
                // O menu Iniciar também traz desinstaladores e páginas de ajuda.
                if !["desinstalar", "uninstall"].iter().any(|w| low.contains(w)) && !id.starts_with("http") {
                    out.push(Pin { name, target: format!(r"shell:AppsFolder\{id}"), ..Default::default() });
                }
            }
        }
    }
}

/// Apps com ícone na área de notificação que estão a correr. O Windows não
/// deixa ler essa área, mas guarda no registo quem já lá pôs um ícone.
pub fn tray() -> Vec<String> {
    let paths: Vec<String> = tray_paths().into_iter().filter(|p| {
        let low = p.to_lowercase();
        // Os do próprio Windows já cá têm lugar: rede, som, bateria.
        !low.contains(r"\windows\") && !model::file_name(p).starts_with("nimbo") && std::path::Path::new(p).try_exists().unwrap_or(true)
    }).collect();
    if paths.is_empty() {
        return vec![];
    }
    model::in_tray(paths, &running())
}
/// O nome de cada uma, para mostrar.
pub fn tray_names(paths: &[String]) -> Vec<model::Tray> {
    let name = |p: &str| Some(name_of(p, None)).filter(|n| !n.is_empty()).unwrap_or_else(|| model::file_name(p).trim_end_matches(".exe").into());
    paths.iter().map(|p| model::Tray { key: format!("t:{}", p.to_lowercase()), name: name(p), target: p.clone() }).collect()
}
fn running() -> std::collections::HashSet<String> {
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    let mut out = std::collections::HashSet::new();
    unsafe {
        let Ok(all) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut p = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(all, &mut p).is_ok();
        while ok {
            out.extend(wide_str(&p.szExeFile).map(|n| n.to_lowercase()));
            ok = Process32NextW(all, &mut p).is_ok();
        }
        let _ = CloseHandle(all);
    }
    out
}
fn tray_paths() -> Vec<String> {
    use windows::Win32::System::Registry::{RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ};
    let mut out = vec![];
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, w!(r"Control Panel\NotifyIconSettings"), None, KEY_READ, &mut key).is_err() {
            return out;
        }
        for i in 0.. {
            let (mut name, mut n) = ([0u16; 256], 256u32);
            if RegEnumKeyExW(key, i, Some(PWSTR(name.as_mut_ptr())), &mut n, None, None, None, None).is_err() {
                break;
            }
            let (mut buf, mut size) = ([0u16; 1024], 2048u32);
            let ok = RegGetValueW(key, PCWSTR(name.as_ptr()), w!("ExecutablePath"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size)).is_ok();
            out.extend(ok.then(|| wide_str(&buf)).flatten().and_then(|p| full_path(&p)));
        }
        let _ = RegCloseKey(key);
    }
    out
}
/// "{6D809377-…}\Steam\steam.exe": a primeira parte é uma pasta do Windows.
fn full_path(p: &str) -> Option<String> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    let Some((id, rest)) = p.strip_prefix('{').and_then(|r| r.split_once('}')) else { return Some(p.into()) };
    let id = u128::from_str_radix(&id.replace('-', ""), 16).ok()?;
    unsafe {
        let dir = SHGetKnownFolderPath(&windows::core::GUID::from_u128(id), KF_FLAG_DEFAULT, None).ok()?;
        let s = dir.to_string().ok();
        CoTaskMemFree(Some(dir.0.cast()));
        Some(format!("{}{rest}", s?))
    }
}

/// Onde está uma janela do Explorador do Windows.
enum Folder {
    /// Ainda a abrir.
    Unknown,
    /// Reciclagem, Painel de Controlo, um ZIP: só o do Windows sabe mostrar.
    Special,
    /// Pasta (vazia: "Este PC") e o ficheiro selecionado, se houver.
    At(String, Option<String>),
}

/// Pergunta ao próprio Explorador, pela interface pública de automação dele.
fn explorer_folder(h: isize) -> Folder {
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, IServiceProvider, CLSCTX_ALL};
    use windows::Win32::UI::Shell::{
        IFolderView2, IPersistFolder2, IShellBrowser, IShellItem, IShellWindows, IWebBrowserApp, SHCreateItemFromIDList, SID_STopLevelBrowser, ShellWindows,
        SIGDN, SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_FILESYSPATH,
    };
    let name = |i: &IShellItem, how: SIGDN| unsafe {
        let p = i.GetDisplayName(how).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s
    };
    let ask = || -> windows::core::Result<Folder> {
        unsafe {
            let all: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
            for i in 0..all.Count()? {
                let Ok(w) = all.Item(&i.into()).and_then(|d| d.cast::<IWebBrowserApp>()) else { continue };
                if w.HWND()?.0 as isize != h {
                    continue;
                }
                let browser: IShellBrowser = w.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
                let view: IFolderView2 = browser.QueryActiveShellView()?.cast()?;
                let id = view.GetFolder::<IPersistFolder2>()?.GetCurFolder()?;
                let item = SHCreateItemFromIDList::<IShellItem>(id);
                CoTaskMemFree(Some(id as *const _));
                let item = item?;
                if let Some(p) = name(&item, SIGDN_FILESYSPATH) {
                    if !std::path::Path::new(&p).is_dir() {
                        return Ok(Folder::Special);
                    }
                    let picked = view.GetSelection(false).ok().and_then(|s| s.GetItemAt(0).ok()).and_then(|i| name(&i, SIGDN_FILESYSPATH));
                    return Ok(Folder::At(p, picked));
                }
                let id = name(&item, SIGDN_DESKTOPABSOLUTEPARSING).unwrap_or_default().to_lowercase();
                return Ok(if id.contains("20d04fe0-3aea-1069-a2d8-08002b30309d") {
                    Folder::At(String::new(), None)
                } else if id.contains("f874310e-b6b7-47dc-bc84-b9e6b38f5903") || id.contains("679f85cb-0220-4080-b29b-5540cc05aab6") {
                    // "Base" e "Acesso rápido": a nossa abre na pasta pessoal.
                    Folder::At(dirs::home_dir().unwrap_or_default().to_string_lossy().into_owned(), None)
                } else {
                    Folder::Special
                });
            }
            Ok(Folder::Unknown)
        }
    };
    ask().unwrap_or(Folder::Unknown)
}

/// Se é uma janela do Explorador do Windows. Rápido: serve para a esconder logo.
pub fn is_explorer(h: isize) -> bool {
    class_of(HWND(h as _)) == "CabinetWClass"
}
pub fn hide(h: isize) {
    unsafe {
        let _ = ShowWindowAsync(HWND(h as _), SW_HIDE);
    }
}

/// Troca uma janela do Explorador do Windows, acabada de abrir, pela nossa na
/// mesma pasta. Sem hooks: pergunta-lhe onde está e pede-lhe para fechar.
pub fn take_over(h: isize) {
    note(&format!("janela do Windows {h:x} apareceu"));
    use std::sync::Mutex;
    use std::time::Instant;
    /// A última pasta que se abriu, e quando.
    static LAST: Mutex<Option<(String, Instant)>> = Mutex::new(None);
    let Some(ours) = files_exe() else { return };
    // Escondida logo que aparece, para não se ver a trocar.
    let show = |on: bool| unsafe {
        let _ = ShowWindow(HWND(h as _), if on { SW_SHOW } else { SW_HIDE });
    };
    show(false);
    for _ in 0..25 {
        match explorer_folder(h) {
            Folder::Special => {
                show(true);
                focus(h);
                return note(&format!("{h:x}: pasta especial, fica a do Windows"));
            }
            Folder::At(dir, picked) => {
                // O Windows às vezes cria duas janelas para o mesmo pedido.
                let again = LAST.lock().is_ok_and(|mut l| {
                    let now = Instant::now();
                    let twice = l.as_ref().is_some_and(|(d, t)| *d == dir && now.duration_since(*t).as_millis() < 1500);
                    *l = Some((dir.clone(), now));
                    twice
                });
                note(&format!("{h:x}: pasta \"{dir}\"{}", if again { ", repetida" } else { "" }));
                if again {
                    return close_for_good(h);
                }
                let mut c = std::process::Command::new(&ours);
                c.arg(if dir.is_empty() { model::THIS_PC } else { &dir }).arg(picked.unwrap_or_default()).arg(model::REPLACING);
                // Só fecha a outra se a nossa tiver mesmo aberto.
                if c.spawn().is_ok() {
                    close_for_good(h);
                } else {
                    show(true);
                }
                return;
            }
            Folder::Unknown => std::thread::sleep(std::time::Duration::from_millis(40)),
        }
    }
    // Não respondeu a tempo: fica a do Windows.
    show(true);
    note(&format!("{h:x}: não disse onde estava"));
}
/// Enquanto ainda está a carregar, o Explorador pode ignorar o pedido.
fn close_for_good(h: isize) {
    for _ in 0..8 {
        close(&[h]);
        std::thread::sleep(std::time::Duration::from_millis(300));
        if !exists(h) {
            return note(&format!("{h:x}: fechada"));
        }
    }
    note(&format!("{h:x}: não quis fechar"));
}

/// Um pequeno diário das trocas de janela, para se perceber o que corre mal.
pub fn note(what: &str) {
    use std::io::Write;
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let Some(path) = dirs::data_local_dir().map(|d| d.join("nimbo").join("explorador.txt")) else { return };
    // Recomeça quando passa de uns 60 KB.
    let big = std::fs::metadata(&path).is_ok_and(|m| m.len() > 60_000);
    let _ = path.parent().map(std::fs::create_dir_all);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).write(true).append(!big).truncate(big).open(path) {
        let t = unsafe { GetLocalTime() };
        let _ = writeln!(f, "{:02}:{:02}:{:02}.{:03} [{}] {what}", t.wHour, t.wMinute, t.wSecond, t.wMilliseconds, std::process::id());
    }
}
pub fn exists(h: isize) -> bool {
    unsafe { IsWindow(Some(HWND(h as _))).as_bool() }
}
fn files_exe() -> Option<std::path::PathBuf> {
    std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("nimbo-files.exe"))).filter(|p| p.exists())
}

/// Uma mensagem que não prende a barra.
pub fn say(text: impl Into<String>) {
    let text: String = text.into();
    std::thread::spawn(move || unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("Nimbo"), MB_OK | MB_TOPMOST);
    });
}

/// Clique num botão com janelas: traz para a frente, passa à seguinte ou minimiza.
pub fn activate(wins: &[isize]) {
    let now = foreground();
    unsafe {
        let next = match wins.iter().position(|w| *w == now) {
            Some(_) if wins.len() == 1 => {
                let _ = ShowWindow(HWND(now as _), SW_MINIMIZE);
                return;
            }
            Some(i) => wins[(i + 1) % wins.len()],
            None => wins[0],
        };
        let h = HWND(next as _);
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
}

pub fn focus(w: isize) {
    let h = HWND(w as _);
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
}
pub fn minimize(w: isize) {
    unsafe {
        let _ = ShowWindow(HWND(w as _), SW_MINIMIZE);
    }
}
/// Volta a mostrar uma janela minimizada, sem lhe dar a frente.
pub fn unhide(w: isize) {
    let h = HWND(w as _);
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
    }
}
/// Abre a pasta de um ficheiro, com ele selecionado.
pub fn reveal(path: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    let args = HSTRING::from(format!("/select,\"{path}\""));
    unsafe {
        ShellExecuteW(None, w!("open"), w!("explorer.exe"), &args, PCWSTR::null(), SW_SHOWNORMAL);
    }
}
pub fn maximize(w: isize) {
    let h = HWND(w as _);
    unsafe {
        let _ = ShowWindow(h, if IsZoomed(h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
    }
}
/// Encosta uma janela a uma metade da área livre do ecrã principal.
pub fn half(w: isize, right: bool) {
    let h = HWND(w as _);
    let mut r = RECT::default();
    unsafe {
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&mut r as *mut RECT).cast()), Default::default()).is_err() {
            return;
        }
        if IsZoomed(h).as_bool() || IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let wide = (r.right - r.left) / 2;
        let x = if right { r.left + wide } else { r.left };
        let _ = SetWindowPos(h, None, x, r.top, wide, r.bottom - r.top, SWP_NOZORDER | SWP_ASYNCWINDOWPOS);
    }
}
/// A janela do Windows que pergunta se é para encerrar, reiniciar ou suspender.
pub fn power_dialog() {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
    use windows::Win32::UI::Shell::{IShellDispatch, Shell};
    unsafe {
        if let Ok(s) = CoCreateInstance::<_, IShellDispatch>(&Shell, None, CLSCTX_ALL) {
            let _ = s.ShutdownWindows();
        }
    }
}

pub fn close(wins: &[isize]) {
    for w in wins {
        unsafe {
            let _ = PostMessageW(Some(HWND(*w as _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

/// Apps fixadas na taskbar do Windows (as da Store não deixam lá atalho).
pub fn taskbar_pins() -> Vec<Pin> {
    let Some(dir) = dirs::config_dir() else { return vec![] };
    let dir = dir.join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
    let Ok(files) = std::fs::read_dir(dir) else { return vec![] };
    let mut v: Vec<Pin> = files
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")))
        .map(|p| {
            let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let target = p.to_string_lossy().into_owned();
            let (exe, args) = shortcut(&target).unwrap_or_default();
            // O atalho do Explorador não aponta para nenhum ficheiro.
            let explorer = exe.is_empty() && name.to_lowercase().contains("xplor");
            let exe = if explorer { "explorer.exe".into() } else { exe };
            Pin { exes: if exe.is_empty() { vec![] } else { model::exes_of(&exe, &args) }, name, target, icon: None }
        })
        .collect();
    v.sort_by_key(|p| p.name.to_lowercase());
    v
}

/// Para onde aponta um atalho: executável e argumentos.
pub fn shortcut(path: &str) -> Option<(String, String)> {
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(path), STGM_READ).ok()?;
        let (mut exe, mut args) = ([0u16; 1024], [0u16; 1024]);
        let _ = link.GetPath(&mut exe, std::ptr::null_mut(), 0);
        let _ = link.GetArguments(&mut args);
        Some((wide_str(&exe).unwrap_or_default(), wide_str(&args).unwrap_or_default()))
    }
}

fn reg_dword(key: &str, name: &str) -> Option<u32> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let (mut v, mut n) = (0u32, 4u32);
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_DWORD, None, Some((&mut v as *mut u32).cast()), Some(&mut n))
    };
    r.is_ok().then_some(v)
}
const THEME: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

pub fn windows_is_dark() -> bool {
    reg_dword(THEME, "SystemUsesLightTheme") != Some(1)
}
pub fn transparency() -> bool {
    reg_dword(THEME, "EnableTransparency") != Some(0)
}
/// "Efeitos de animação" desligados nas definições do Windows.
pub fn reduced_motion() -> bool {
    let mut on = BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&mut on as *mut BOOL).cast()), Default::default());
    }
    !on.as_bool()
}

/// O papel de parede em pequeno, para tirar dele a cor de destaque.
pub fn wallpaper() -> Option<crate::icons::IconImage> {
    let mut buf = [0u16; 1024];
    unsafe {
        SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, Some(buf.as_mut_ptr().cast()), Default::default()).ok()?;
    }
    shell_image(&wide_str(&buf)?, windows::Win32::UI::Shell::SIIGBF_THUMBNAILONLY)
}

/// Data no formato do Windows ("sáb., 26 dez.") e horas.
pub fn clock() -> (String, String) {
    use windows::Win32::Globalization::{GetDateFormatEx, ENUM_DATE_FORMATS_FLAGS};
    use windows::Win32::System::SystemInformation::GetLocalTime;
    unsafe {
        let t = GetLocalTime();
        let mut buf = [0u16; 64];
        GetDateFormatEx(PCWSTR::null(), ENUM_DATE_FORMATS_FLAGS(0), Some(&t), w!("ddd d MMM"), Some(&mut buf), PCWSTR::null());
        (wide_str(&buf).unwrap_or_default(), format!("{:02}:{:02}", t.wHour, t.wMinute))
    }
}

/// Carga do processador e memória ocupada, de 0 a 1.
#[derive(Default)]
pub struct Load {
    last: (u64, u64),
}
impl Load {
    pub fn read(&mut self) -> (f32, f32) {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        use windows::Win32::System::Threading::GetSystemTimes;
        let n = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
        let (mut idle, mut kernel, mut user) = Default::default();
        let mut mem = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        unsafe {
            let _ = GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user));
            let _ = GlobalMemoryStatusEx(&mut mem);
        }
        // O tempo do kernel já inclui o tempo parado.
        let now = (n(idle), n(kernel) + n(user));
        let (di, dt) = (now.0.wrapping_sub(self.last.0), now.1.wrapping_sub(self.last.1));
        self.last = now;
        let cpu = if dt == 0 { 0.0 } else { 1.0 - di as f32 / dt as f32 };
        (cpu.clamp(0.0, 1.0), mem.dwMemoryLoad as f32 / 100.0)
    }
}

/// Bateria de 0 a 1 e se está a carregar; `None` num computador fixo.
pub fn battery() -> Option<(f32, bool)> {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    (s.BatteryFlag & 128 == 0 && s.BatteryLifePercent <= 100).then(|| (s.BatteryLifePercent as f32 / 100.0, s.ACLineStatus == 1))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Song {
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as Media;

/// O que está a tocar, seja em que app for. Pode demorar: usar fora da thread da barra.
pub fn song(media: &Media) -> Option<Song> {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status;
    let s = media.GetCurrentSession().ok()?;
    let p = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let title = p.Title().ok()?.to_string();
    let playing = s.GetPlaybackInfo().ok()?.PlaybackStatus().ok()? == Status::Playing;
    (!title.is_empty()).then(|| Song { title, artist: p.Artist().map(|a| a.to_string()).unwrap_or_default(), playing })
}
/// A sessão que se está a seguir e as inscrições nos avisos dela.
type Followed = (windows::Media::Control::GlobalSystemMediaTransportControlsSession, i64, i64);

/// Pede ao Windows que chame `wake` quando a música mudar, em vez de lhe
/// perguntar de segundo a segundo.
pub struct Follow {
    wake: std::sync::Arc<dyn Fn() + Send + Sync>,
    now: Option<Followed>,
}
impl Follow {
    pub fn new(media: &Media, wake: impl Fn() + Send + Sync + 'static) -> Follow {
        let wake: std::sync::Arc<dyn Fn() + Send + Sync> = std::sync::Arc::new(wake);
        let w = wake.clone();
        let _ = media.CurrentSessionChanged(&windows::Foundation::TypedEventHandler::new(move |_, _| {
            w();
            Ok(())
        }));
        Follow { wake, now: None }
    }
    /// Passa a seguir a app que está a tocar agora.
    pub fn update(&mut self, media: &Media) {
        use windows::Foundation::TypedEventHandler;
        let s = media.GetCurrentSession().ok();
        if s.as_ref() == self.now.as_ref().map(|n| &n.0) {
            return;
        }
        if let Some((old, a, b)) = self.now.take() {
            let _ = old.RemoveMediaPropertiesChanged(a);
            let _ = old.RemovePlaybackInfoChanged(b);
        }
        let Some(s) = s else { return };
        let (w, v) = (self.wake.clone(), self.wake.clone());
        let a = s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
            w();
            Ok(())
        }));
        let b = s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
            v();
            Ok(())
        }));
        if let (Ok(a), Ok(b)) = (a, b) {
            self.now = Some((s, a, b));
        }
    }
}

pub fn media() -> Option<Media> {
    Media::RequestAsync().ok()?.join().ok()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Player {
    Toggle,
    Next,
    Previous,
}
pub fn control(media: &Media, what: Player) {
    if let Ok(s) = media.GetCurrentSession() {
        let _ = match what {
            Player::Toggle => s.TryTogglePlayPauseAsync(),
            Player::Next => s.TrySkipNextAsync(),
            Player::Previous => s.TrySkipPreviousAsync(),
        }
        .map(|a| a.join());
    }
}

/// Mantém o COM iniciado numa thread; ao sair de cena, fecha-o.
pub struct ComGuard(bool);

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { windows::Win32::System::Com::CoUninitialize() }
        }
    }
}

/// Prepara a thread atual para falar com o shell.
pub fn init_com() -> ComGuard {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    ComGuard(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
}

/// O mesmo, para uma thread que espera por respostas (música).
pub fn init_com_free() -> ComGuard {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    ComGuard(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
}

/// Ícone real de um destino da barra, com `side` píxeis, ou `None` se não houver.
///
/// `custom` é o campo `icon` da config: .png, .ico, .exe ou `shell:AppsFolder\…`.
/// Só lê ícones através do shell do Windows, como o Explorador faz: não abre
/// processos, não usa hooks nem injeção.
pub fn load_icon(target: &str, custom: Option<&str>, side: i32) -> Option<crate::icons::IconImage> {
    use windows::Win32::UI::Shell::{SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT};

    if let Some(path) = custom.filter(|p| !p.is_empty()) {
        // Sem ICONONLY, para um .png mostrar a imagem e não o ícone do tipo.
        let img = shell_image_at(path, SIIGBF_RESIZETOFIT, side).or_else(|| file_icon(path, 0, side));
        if img.is_some() {
            return img;
        }
    }
    icon_sources(target)
        .iter()
        .find_map(|s| shell_image_at(s, SIIGBF_ICONONLY, side).or_else(|| file_icon(s, 0, side)))
}

/// O logótipo do Windows, tirado do próprio Windows: o ícone 36 da biblioteca
/// do sistema é o disco onde ele está instalado, com o logótipo em cima.
pub fn windows_logo() -> Option<crate::icons::IconImage> {
    crate::icons::windows_mark(&system_icon(-36, 256)?)
}
/// Um ícone da biblioteca do sistema. Negativo: é o número dele, e não a
/// posição na lista.
fn system_icon(index: i32, side: i32) -> Option<crate::icons::IconImage> {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    file_icon(&format!(r"{root}\System32\imageres.dll"), index, side)
}

/// Sítios onde procurar o ícone de `target`, do mais certo para o menos.
fn icon_sources(target: &str) -> Vec<String> {
    use windows::Win32::UI::Shell::{ASSOCSTR_APPID, ASSOCSTR_EXECUTABLE};

    let mut v = Vec::new();
    let lower = target.to_ascii_lowercase();

    if lower.starts_with("shell:") {
        v.push(target.into());
    } else if let Some(scheme) = model::uri_scheme(&lower) {
        if scheme == "ms-settings" {
            v.push(r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel".into());
        }
        // Outros URIs: a app que os abre (ex.: http -> o teu browser).
        if let Some(id) = assoc(scheme, ASSOCSTR_APPID) {
            v.push(format!(r"shell:AppsFolder\{id}"));
        }
        v.extend(assoc(scheme, ASSOCSTR_EXECUTABLE));
    } else if target.contains(['\\', '/']) {
        // O shell só aceita barras do Windows.
        v.push(target.replace('/', "\\"));
    } else {
        // O wt.exe do PATH é só um atalho da Store, sem ícone próprio.
        if lower == "wt.exe" || lower == "wt" {
            v.push(r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".into());
        }
        v.extend(app_path(target));
        v.extend(search_path(target));
    }
    v
}

/// App associada a um esquema de URI.
fn assoc(scheme: &str, what: windows::Win32::UI::Shell::ASSOCSTR) -> Option<String> {

    use windows::Win32::UI::Shell::{AssocQueryStringW, ASSOCF_IS_PROTOCOL};

    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let hr = unsafe {
        AssocQueryStringW(
            ASSOCF_IS_PROTOCOL,
            what,
            &HSTRING::from(scheme),
            PCWSTR::null(),
            Some(PWSTR(buf.as_mut_ptr())),
            &mut len,
        )
    };
    if hr.is_ok() { wide_str(&buf) } else { None }
}

/// Procura um executável no PATH, como o Windows faz ao lançá-lo.
fn search_path(name: &str) -> Option<String> {

    use windows::Win32::Storage::FileSystem::SearchPathW;

    let mut buf = [0u16; 1024];
    let n = unsafe {
        SearchPathW(PCWSTR::null(), &HSTRING::from(name), w!(".exe"), Some(&mut buf), None)
    } as usize;
    if n > 0 && n < buf.len() { wide_str(&buf) } else { None }
}

/// Lê "App Paths" do registo (só leitura): é assim que "firefox.exe" ou
/// "chrome.exe" funcionam sem estarem no PATH.
fn app_path(name: &str) -> Option<String> {

    use windows::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
    };

    let exe = if name.contains('.') { name.to_owned() } else { format!("{name}.exe") };
    let key = HSTRING::from(format!(
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe}"
    ));
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|root| {
        let mut buf = [0u16; 1024];
        let mut bytes = std::mem::size_of_val(&buf) as u32;
        let r = unsafe {
            RegGetValueW(
                root,
                &key,
                PCWSTR::null(),
                RRF_RT_REG_SZ, // REG_EXPAND_SZ também passa, já expandido
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if r.is_err() {
            return None;
        }
        // Há instaladores que gravam o caminho entre aspas.
        wide_str(&buf).map(|s| s.trim_matches('"').to_owned())
    })
}

pub fn wide_str(buf: &[u16]) -> Option<String> {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    (end > 0).then(|| String::from_utf16_lossy(&buf[..end]))
}

/// Pede ao shell a imagem de um ficheiro ou app e copia os píxeis.
fn shell_image(
    path: &str,
    flags: windows::Win32::UI::Shell::SIIGBF,
) -> Option<crate::icons::IconImage> {
    shell_image_at(path, flags, 256)
}
/// O mesmo, com o tamanho pretendido em píxeis.
pub fn shell_image_at(
    path: &str,
    flags: windows::Win32::UI::Shell::SIIGBF,
    side: i32,
) -> Option<crate::icons::IconImage> {

    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::DeleteObject;
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName};

    unsafe {
        let item: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let bmp = item.GetImage(SIZE { cx: side, cy: side }, flags).ok()?;
        let img = bitmap_pixels(bmp);
        let _ = DeleteObject(bmp.into());
        img
    }
}

/// Segunda via, se o shell falhar: o ícone guardado dentro do .exe ou .ico.
fn file_icon(path: &str, index: i32, side: i32) -> Option<crate::icons::IconImage> {

    use windows::Win32::Foundation::S_OK;
    use windows::Win32::Graphics::Gdi::DeleteObject;
    use windows::Win32::UI::Shell::SHDefExtractIconW;
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

    unsafe {
        let mut icon = HICON::default();
        // S_FALSE quer dizer "ficheiro sem ícone", por isso só serve S_OK.
        let hr = SHDefExtractIconW(&HSTRING::from(path), index, 0, Some(&mut icon), None, side as u32);
        if hr != S_OK || icon.is_invalid() {
            return None;
        }
        let mut info = ICONINFO::default();
        let img = GetIconInfo(icon, &mut info).ok().and_then(|()| {
            let img = bitmap_pixels(info.hbmColor);
            let _ = DeleteObject(info.hbmColor.into());
            let _ = DeleteObject(info.hbmMask.into());
            img
        });
        let _ = DestroyIcon(icon);
        img
    }
}

fn bitmap_pixels(
    bmp: windows::Win32::Graphics::Gdi::HBITMAP,
) -> Option<crate::icons::IconImage> {
    let (w, h, px) = raw_pixels(bmp)?;
    crate::icons::IconImage::from_bgra(w, h, px)
}

/// Largura, altura e píxeis BGRA, de cima para baixo.
fn raw_pixels(bmp: windows::Win32::Graphics::Gdi::HBITMAP) -> Option<(usize, usize, Vec<u8>)> {
    use std::mem::size_of;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };

    let mut info = BITMAP::default();
    let got = unsafe {
        GetObjectW(
            bmp.into(),
            size_of::<BITMAP>() as i32,
            Some((&mut info as *mut BITMAP).cast()),
        )
    };
    let (w, h) = (info.bmWidth, info.bmHeight.abs());
    if got == 0 || w <= 0 || h <= 0 {
        return None;
    }

    let mut header = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // negativo: linhas de cima para baixo
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut px = vec![0u8; w as usize * h as usize * 4];
    let lines = unsafe {
        let dc = CreateCompatibleDC(None);
        let lines = GetDIBits(
            dc,
            bmp,
            0,
            h as u32,
            Some(px.as_mut_ptr().cast()),
            &mut header,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        lines
    };
    if lines != h {
        return None;
    }
    Some((w as usize, h as usize, px))
}


// ---- Texto na área de transferência ----

#[allow(dead_code)]
pub fn copy_text(h: HWND, s: &str) {
    let wide: Vec<u16> = s.encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(Some(h)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(m) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
            let p = GlobalLock(m) as *mut u16;
            if !p.is_null() {
                p.copy_from_nonoverlapping(wide.as_ptr(), wide.len());
                let _ = GlobalUnlock(m);
                // A partir daqui a memória é do Windows.
                let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(windows::Win32::Foundation::HANDLE(m.0)));
            }
        }
        let _ = CloseClipboard();
    }
}
#[allow(dead_code)]
pub fn paste_text(h: HWND) -> String {
    unsafe {
        if OpenClipboard(Some(h)).is_err() {
            return String::new();
        }
        let mut out = String::new();
        if let Ok(d) = GetClipboardData(CF_UNICODETEXT.0 as u32) {
            let m = HGLOBAL(d.0);
            let p = GlobalLock(m) as *const u16;
            if !p.is_null() {
                out = PCWSTR(p).to_string().unwrap_or_default();
                let _ = GlobalUnlock(m);
            }
        }
        let _ = CloseClipboard();
        out
    }
}
