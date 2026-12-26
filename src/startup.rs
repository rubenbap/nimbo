//! Abrir com o Windows, instalar e desinstalar. Só mexe em coisas do próprio
//! utilizador, nada que peça administrador:
//!
//!   %LOCALAPPDATA%\Programs\Nimbo    os programas
//!   menu Iniciar > Nimbo             o atalho
//!   HKCU\...\Run > Nimbo             abrir com o Windows
//!   HKCU\...\Advanced > DisabledHotkeys  só se se ligar "Win+E direto"
#![cfg(windows)]
#![allow(dead_code)] // cada programa só usa uma parte

use std::path::{Path, PathBuf};
use windows::core::{w, Interface, Result, HSTRING, PCWSTR};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const NAME: PCWSTR = w!("Nimbo");
const FILES: [&str; 3] = ["nimbo.exe", "nimbo-guard.exe", "nimbo-files.exe"];

fn guard_exe() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join("nimbo-guard.exe"))
}
fn command(guard: &Path) -> String {
    format!("\"{}\"", guard.display())
}

fn read(key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut bytes = std::mem::size_of_val(&buf) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut bytes)) };
    let end = buf.iter().position(|c| *c == 0).unwrap_or(0);
    r.is_ok().then(|| String::from_utf16_lossy(&buf[..end]))
}
fn put(key: PCWSTR, name: PCWSTR, value: &str) {
    let v: Vec<u16> = value.encode_utf16().chain([0]).collect();
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_SZ.0, Some(v.as_ptr().cast()), v.len() as u32 * 2);
    }
}

/// Atalhos com a tecla Windows que o Explorador deixa livres, uma letra cada.
/// Ele só lê isto quando a sessão começa.
const ADVANCED: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced");
const FREE: PCWSTR = w!("DisabledHotkeys");

pub fn win_e_free() -> bool {
    read(ADVANCED, FREE).is_some_and(|v| v.to_uppercase().contains('E'))
}
/// Liberta o Win+E, ou devolve-o, sem mexer nas outras letras.
pub fn free_win_e(on: bool) {
    if on == win_e_free() {
        return;
    }
    let mut v: String = read(ADVANCED, FREE).unwrap_or_default().chars().filter(|c| !c.eq_ignore_ascii_case(&'e')).collect();
    if on {
        v.push('E');
    }
    if v.is_empty() {
        unsafe {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, ADVANCED, FREE);
        }
    } else {
        put(ADVANCED, FREE, &v);
    }
}

/// Desfaz o que a versão de teste anterior escreveu, se ainda lá estiver.
pub fn forget_win_e() {
    let command = w!(r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command");
    if read(command, PCWSTR::null()).is_some_and(|c| c.to_lowercase().contains("nimbo-files.exe")) {
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, w!(r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}"));
        }
    }
}

/// Se é esta cópia da Nimbo que abre com o Windows.
pub fn enabled() -> bool {
    let now = read(RUN, NAME).unwrap_or_default();
    guard_exe().is_some_and(|g| now.eq_ignore_ascii_case(&command(&g)))
}
pub fn set(on: bool) {
    if let Some(g) = guard_exe().filter(|_| on) {
        write(&g);
    } else {
        unsafe {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME);
        }
    }
}
fn write(guard: &Path) {
    put(RUN, NAME, &command(guard));
}

pub fn home() -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join("Programs").join("Nimbo"))
}
fn shortcut_path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join(r"Microsoft\Windows\Start Menu\Programs\Nimbo.lnk"))
}

/// Pede às janelas da Nimbo para fecharem, como se alguém escolhesse "Sair".
pub fn quit_running() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, PostMessageW, WM_CLOSE};
    for class in [w!("NimboFiles"), w!("NimboBar")] {
        let mut last = None;
        while let Ok(h) = unsafe { FindWindowExW(None, last, class, None) } {
            unsafe {
                let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            last = Some(h);
        }
    }
}

/// Copia os programas para a pasta deles. A configuração que já lá estiver fica.
pub fn install() -> std::io::Result<PathBuf> {
    let missing = || std::io::Error::from(std::io::ErrorKind::NotFound);
    let from = std::env::current_exe()?.parent().map(Path::to_path_buf).ok_or_else(missing)?;
    let to = home().ok_or_else(missing)?;
    let guard = to.join("nimbo-guard.exe");
    std::fs::create_dir_all(&to)?;
    if from != to {
        for f in FILES {
            copy(&from.join(f), &to.join(f))?;
        }
        if !to.join("nimbo.toml").exists() && from.join("nimbo.toml").exists() {
            std::fs::copy(from.join("nimbo.toml"), to.join("nimbo.toml"))?;
        }
    }
    let _ = make_shortcut(&guard);
    write(&guard);
    Ok(guard)
}
/// A versão anterior pode demorar um instante a largar o ficheiro.
fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut last = Ok(());
    for _ in 0..40 {
        match std::fs::copy(from, to) {
            Ok(_) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(e),
            Err(e) => last = Err(e),
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    last
}

fn make_shortcut(guard: &Path) -> Result<()> {
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    let Some(path) = shortcut_path() else { return Ok(()) };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        l.SetPath(&HSTRING::from(guard.as_os_str()))?;
        l.SetDescription(w!("Dock e barra de menus de vidro"))?;
        if let Some(d) = guard.parent() {
            l.SetWorkingDirectory(&HSTRING::from(d.as_os_str()))?;
        }
        l.cast::<IPersistFile>()?.Save(&HSTRING::from(path.as_os_str()), true)
    }
}

/// Tira o atalho e o arranque. Os programas ficam na pasta, para apagar à mão:
/// um programa não se consegue apagar a si próprio enquanto corre.
pub fn uninstall() {
    set(false);
    free_win_e(false);
    forget_win_e();
    if let Some(p) = shortcut_path() {
        let _ = std::fs::remove_file(p);
    }
}
