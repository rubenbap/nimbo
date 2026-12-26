//! O que se pede ao Windows sobre ficheiros. Copiar, colar, apagar e o menu do
//! botão direito são os do próprio Windows, com todas as opções das apps
//! instaladas, a reciclagem e o "anular".

use super::list::{self, Entry};
use crate::platform::wide_str;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windows::core::{implement, w, Interface, Ref, Result, HSTRING, PCSTR, PCWSTR, PSTR};
use windows::Win32::Foundation::{HGLOBAL, HWND, LPARAM, LRESULT, POINT, POINTL, WPARAM};
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
use windows::Win32::System::Com::{CoCreateInstance, IDataObject, CLSCTX_ALL};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, RegisterDragDrop, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct Place {
    pub name: String,
    pub path: String,
    pub glyph: char,
}

pub fn favourites() -> Vec<Place> {
    let mut v: Vec<Place> = [
        ("Pasta pessoal", dirs::home_dir(), '\u{E80F}'),
        ("Ambiente de trabalho", dirs::desktop_dir(), '\u{E8FC}'),
        ("Transferências", dirs::download_dir(), '\u{E896}'),
        ("Documentos", dirs::document_dir(), '\u{E8A5}'),
        ("Imagens", dirs::picture_dir(), '\u{E8B9}'),
        ("Música", dirs::audio_dir(), '\u{E8D6}'),
        ("Vídeos", dirs::video_dir(), '\u{E714}'),
    ]
    .into_iter()
    .filter_map(|(n, p, glyph)| Some(Place { name: n.into(), path: p?.to_string_lossy().into_owned(), glyph }))
    .collect();
    let mut seen = vec![];
    for var in ["OneDriveConsumer", "OneDriveCommercial", "OneDrive"] {
        if let Some(p) = std::env::var(var).ok().filter(|p| !p.is_empty() && !seen.contains(p)) {
            v.push(Place { name: list::leaf(&p), path: p.clone(), glyph: '\u{E753}' });
            seen.push(p);
        }
    }
    v
}

/// Discos, com o nome e o espaço livre. Pode demorar com discos de rede.
pub fn drives() -> Vec<Entry> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask >> i & 1 == 1)
        .filter_map(|i| {
            let letter = (b'A' + i) as char;
            let root = format!("{letter}:\\");
            let r = HSTRING::from(&root);
            // 5: leitor de CD, que só interessa com disco lá dentro.
            let kind = unsafe { GetDriveTypeW(&r) };
            let mut buf = [0u16; 128];
            let ready = unsafe { GetVolumeInformationW(&r, Some(&mut buf), None, None, None, None) }.is_ok();
            if !ready && kind == 5 {
                return None;
            }
            let label = wide_str(&buf).unwrap_or_else(|| if kind == 4 { "Disco de rede".into() } else { "Disco local".into() });
            let (mut free, mut total) = (0, 0);
            let _ = unsafe { GetDiskFreeSpaceExW(&r, None, Some(&mut total), Some(&mut free)) };
            let note = if total > 0 { format!("{} livres de {}", list::size_text(free), list::size_text(total)) } else { String::new() };
            Some(Entry { name: format!("{label} ({letter}:)"), path: root, dir: true, size: total, note, used: if total > 0 { 1.0 - free as f32 / total as f32 } else { 0.0 }, ..Default::default() })
        })
        .collect()
}

fn entry(f: &std::fs::DirEntry, hidden: bool) -> Option<Entry> {
    use std::os::windows::fs::MetadataExt;
    let m = f.metadata().ok()?;
    let attr = m.file_attributes();
    // 2: escondido; 4: de sistema.
    if attr & 4 != 0 || (attr & 2 != 0 && !hidden) {
        return None;
    }
    let path = f.path().to_string_lossy().into_owned();
    let name = f.file_name().to_string_lossy().into_owned();
    // Um atalho para uma pasta (junção) também se abre como pasta.
    let dir = m.is_dir() || (m.file_type().is_symlink() && f.path().is_dir());
    Some(Entry { name, path, dir, size: if dir { 0 } else { m.len() }, time: m.last_write_time(), ..Default::default() })
}

pub fn read(path: &str, hidden: bool) -> std::result::Result<Vec<Entry>, String> {
    if path.is_empty() {
        return Ok(drives());
    }
    match std::fs::read_dir(path) {
        Ok(d) => Ok(d.flatten().filter_map(|f| entry(&f, hidden)).collect()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Err("Não tens permissão para ver esta pasta.".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err("Esta pasta já não existe.".into()),
        Err(e) => Err(format!("Não foi possível abrir esta pasta. {e}")),
    }
}

/// Procura nas subpastas. `more` recebe os resultados aos poucos e diz se é
/// para continuar.
pub fn search(root: &str, wanted: &str, mut more: impl FnMut(Vec<Entry>) -> bool) {
    let mut todo = std::collections::VecDeque::from([root.to_owned()]);
    let mut first = true;
    let mut left = 1000usize;
    while let Some(dir) = todo.pop_front() {
        let mut found = vec![];
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Some(mut e) = entry(&f, false) else { continue };
            // Não segue junções, para nunca andar em círculos.
            if f.file_type().is_ok_and(|t| t.is_dir()) {
                todo.push_back(e.path.clone());
            }
            if !first && list::matches(&e.name, wanted) {
                e.note = dir.clone();
                found.push(e);
            }
        }
        first = false;
        found.truncate(left);
        left -= found.len();
        if !more(found) || left == 0 {
            return;
        }
    }
}

pub fn date_text(t: u64) -> String {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::Globalization::{GetDateFormatEx, ENUM_DATE_FORMATS_FLAGS};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    if t == 0 {
        return String::new();
    }
    let f = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
    let (mut utc, mut here, mut buf) = (SYSTEMTIME::default(), SYSTEMTIME::default(), [0u16; 64]);
    unsafe {
        if FileTimeToSystemTime(&f, &mut utc).is_err() || SystemTimeToTzSpecificLocalTime(None, &utc, &mut here).is_err() {
            return String::new();
        }
        GetDateFormatEx(PCWSTR::null(), ENUM_DATE_FORMATS_FLAGS(0), Some(&here), w!("d MMM yyyy"), Some(&mut buf), PCWSTR::null());
    }
    format!("{} {:02}:{:02}", wide_str(&buf).unwrap_or_default(), here.wHour, here.wMinute)
}

/// "Documento de texto", "Imagem PNG"... como o Windows lhes chama.
pub fn kind_text(name: &str, dir: bool) -> String {
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
    let mut info = SHFILEINFOW::default();
    let attr = if dir { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
    unsafe {
        SHGetFileInfoW(&HSTRING::from(name), attr, Some(&mut info), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
    }
    wide_str(&info.szTypeName).unwrap_or_default()
}

/// Abre um ficheiro com a app dele, com a pasta certa como pasta de trabalho.
pub fn open(path: &str) {
    let dir = list::parent(path).unwrap_or_default();
    let (path, dir) = (HSTRING::from(path), HSTRING::from(dir));
    unsafe {
        ShellExecuteW(None, w!("open"), &path, PCWSTR::null(), &dir, SW_SHOWNORMAL);
    }
}

// ---- Itens do shell ----

fn item(path: &str) -> Result<IShellItem> {
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None) }
}
/// Vários ficheiros de uma vez, para o menu, a área de transferência ou arrastar.
fn group<T: Interface>(paths: &[String], what: &windows::core::GUID) -> Result<T> {
    let ids: Vec<*const ITEMIDLIST> = paths.iter().filter_map(|p| unsafe { SHGetIDListFromObject(&item(p).ok()?).ok() }).map(|p| p as *const _).collect();
    let out = unsafe { SHCreateShellItemArrayFromIDLists(&ids).and_then(|a| a.BindToHandler(None, what)) };
    for i in ids {
        unsafe { windows::Win32::System::Com::CoTaskMemFree(Some(i.cast())) };
    }
    out
}
fn folder<T: Interface>(h: HWND, path: &str) -> Result<T> {
    unsafe {
        let f: IShellFolder = item(path)?.BindToHandler(None, &BHID_SFObject)?;
        f.CreateViewObject(h)
    }
}

// ---- Menu do botão direito ----

thread_local! {
    /// O menu aberto: os submenus ("Enviar para", "Abrir com") são desenhados por ele.
    static MENU: RefCell<Option<IContextMenu>> = const { RefCell::new(None) };
}
/// Mensagens que o menu aberto precisa de receber.
pub fn menu_message(msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if !matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
        return None;
    }
    let m = MENU.with_borrow(|m| m.clone())?;
    unsafe {
        if let Ok(m) = m.cast::<IContextMenu3>() {
            let mut r = LRESULT(0);
            m.HandleMenuMsg2(msg, wp, lp, Some(&mut r)).ok()?;
            return Some(r);
        }
        m.cast::<IContextMenu2>().ok()?.HandleMenuMsg(msg, wp, lp).ok()?;
    }
    Some(LRESULT(0))
}

#[derive(Debug, PartialEq)]
pub enum Chosen {
    Nothing,
    /// O próprio Windows tratou do assunto.
    Done,
    Open,
    Rename,
}

/// Mostra o menu do Windows para estes ficheiros ou, sem nenhum, para a pasta.
pub fn menu(h: HWND, dir: &str, paths: &[String], at: (i32, i32), extended: bool) -> Result<Chosen> {
    let m: IContextMenu = if paths.is_empty() { folder(h, dir)? } else { group(paths, &BHID_SFUIObject)? };
    unsafe {
        let popup = CreatePopupMenu()?;
        let mut flags = CMF_EXPLORE | CMF_CANRENAME;
        if extended {
            flags |= CMF_EXTENDEDVERBS;
        }
        m.QueryContextMenu(popup, 0, 1, 0x7fff, flags).ok()?;
        MENU.set(Some(m.clone()));
        let id = TrackPopupMenu(popup, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.0, at.1, None, h, None).0;
        MENU.set(None);
        let mut out = Chosen::Nothing;
        if id > 0 {
            let id = id as usize - 1;
            let mut buf = [0u16; 64];
            let _ = m.GetCommandString(id, GCS_VERBW, None, PSTR(buf.as_mut_ptr().cast()), buf.len() as u32);
            out = match wide_str(&buf).unwrap_or_default().to_lowercase().as_str() {
                "rename" => Chosen::Rename,
                "open" if paths.len() == 1 => Chosen::Open,
                _ => {
                    invoke(h, &m, PCSTR(id as *const u8))?;
                    Chosen::Done
                }
            };
        }
        let _ = DestroyMenu(popup);
        Ok(out)
    }
}
fn invoke(h: HWND, m: &IContextMenu, verb: PCSTR) -> Result<()> {
    let info = CMINVOKECOMMANDINFO { cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32, hwnd: h, lpVerb: verb, nShow: SW_SHOWNORMAL.0, ..Default::default() };
    unsafe { m.InvokeCommand(&info) }
}
/// Um comando do Windows pelo nome: "copy", "cut", "delete", "properties", ou
/// "paste" sobre a pasta.
pub fn verb(h: HWND, dir: &str, paths: &[String], name: &str) -> Result<()> {
    let m: IContextMenu = if paths.is_empty() { folder(h, dir)? } else { group(paths, &BHID_SFUIObject)? };
    let name = std::ffi::CString::new(name).unwrap_or_default();
    unsafe {
        let popup = CreatePopupMenu()?;
        let r = m.QueryContextMenu(popup, 0, 1, 0x7fff, CMF_NORMAL).ok().and_then(|()| invoke(h, &m, PCSTR(name.as_ptr().cast())));
        let _ = DestroyMenu(popup);
        r
    }
}

pub fn rename(h: HWND, path: &str, name: &str) -> Result<()> {
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        op.SetOwnerWindow(h)?;
        op.SetOperationFlags(FOF_ALLOWUNDO)?;
        op.RenameItem(&item(path)?, &HSTRING::from(name), None)?;
        op.PerformOperations()
    }
}
/// Cria uma pasta com um nome livre e devolve o caminho.
pub fn new_folder(dir: &str) -> std::io::Result<String> {
    let base = std::path::Path::new(dir);
    for n in 1.. {
        let p = base.join(if n == 1 { "Nova pasta".into() } else { format!("Nova pasta ({n})") });
        match std::fs::create_dir(&p) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            r => return r.map(|()| p.to_string_lossy().into_owned()),
        }
    }
    unreachable!()
}

// ---- Arrastar e largar ----

pub fn drag(h: HWND, paths: &[String]) -> Result<()> {
    let data: IDataObject = group(paths, &BHID_DataObject)?;
    unsafe { SHDoDragDrop(Some(h), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK).map(|_| ()) }
}

/// Recebe o que se larga na janela e entrega-o à pasta aberta, que decide se
/// copia ou move, como no Explorador.
#[implement(IDropTarget)]
struct Landing {
    h: isize,
    dir: Rc<RefCell<String>>,
    inner: RefCell<Option<IDropTarget>>,
    data: RefCell<Option<IDataObject>>,
    effect: Cell<DROPEFFECT>,
}
impl IDropTarget_Impl for Landing_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, at: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let dir = self.dir.borrow().clone();
        // Em "Este PC" não se pode largar nada.
        let inner = (!dir.is_empty()).then(|| folder::<IDropTarget>(HWND(self.h as _), &dir).ok()).flatten();
        unsafe {
            match &inner {
                Some(t) => t.DragEnter(data.as_ref(), keys, *at, effect)?,
                None => *effect = DROPEFFECT_NONE,
            }
            self.effect.set(*effect);
        }
        self.inner.replace(inner);
        self.data.replace(data.cloned());
        Ok(())
    }
    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, at: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        match &*self.inner.borrow() {
            Some(t) => unsafe { t.DragOver(keys, *at, effect) },
            None => unsafe {
                *effect = DROPEFFECT_NONE;
                Ok(())
            },
        }
    }
    fn DragLeave(&self) -> Result<()> {
        self.data.take();
        self.inner.take().map_or(Ok(()), |t| unsafe { t.DragLeave() })
    }
    fn Drop(&self, data: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, at: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.data.take();
        self.inner.take().map_or(Ok(()), |t| unsafe { t.Drop(data.as_ref(), keys, *at, effect) })
    }
}
pub fn accept_drops(h: HWND, dir: Rc<RefCell<String>>) -> Result<()> {
    let t: IDropTarget = Landing { h: h.0 as isize, dir, inner: Default::default(), data: Default::default(), effect: Cell::new(DROPEFFECT_NONE) }.into();
    unsafe { RegisterDragDrop(h, &t) }
}

// ---- Avisos de alterações ----

/// Pede ao Windows que avise com `msg` quando a pasta mudar.
pub struct Watch(u32);
impl Watch {
    pub fn new(h: HWND, path: &str, msg: u32) -> Option<Watch> {
        unsafe {
            let id = SHGetIDListFromObject(&item(path).ok()?).ok()?;
            let e = SHChangeNotifyEntry { pidl: id, fRecursive: false.into() };
            let n = SHChangeNotifyRegister(h, SHCNRF_ShellLevel | SHCNRF_InterruptLevel, SHCNE_DISKEVENTS.0 as i32, msg, 1, &e);
            windows::Win32::System::Com::CoTaskMemFree(Some(id as *const _));
            (n != 0).then_some(Watch(n))
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            let _ = SHChangeNotifyDeregister(self.0);
        }
    }
}

// ---- Texto na área de transferência ----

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

pub fn cursor() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}
