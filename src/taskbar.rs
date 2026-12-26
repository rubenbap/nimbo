//! A taskbar do Windows: escondê-la e, sobretudo, devolvê-la sempre.
//!
//! Antes de a esconder, o estado em que estava fica escrito num ficheiro.
//! Enquanto esse ficheiro existir, há alguma coisa para repor. A dock repõe ao
//! sair; se ela crashar, repõe o guarda; se morrerem os dois, repõe o próximo
//! arranque ou `nimbo-guard --restore`.
#![cfg(windows)]

use std::path::PathBuf;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsWindowVisible, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE,
};

fn note() -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join("nimbo").join("taskbar.txt"))
}

pub fn window() -> Option<HWND> {
    unsafe { FindWindowW(w!("Shell_TrayWnd"), None).ok() }
}

fn message(what: u32, state: isize) -> usize {
    let mut data = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: window().unwrap_or_default(),
        lParam: LPARAM(state),
        ..Default::default()
    };
    unsafe { SHAppBarMessage(what, &mut data) }
}

/// Esconde a taskbar. Se não conseguir tomar nota do estado, não mexe em nada.
#[allow(dead_code)] // o guarda só repõe
pub fn hide() -> bool {
    let (Some(path), Some(bar)) = (note(), window()) else { return false };
    if !path.exists() {
        let _ = path.parent().map(std::fs::create_dir_all);
        if std::fs::write(&path, message(ABM_GETSTATE, 0).to_string()).is_err() {
            return false;
        }
    }
    message(ABM_SETSTATE, ABS_AUTOHIDE as isize);
    unsafe {
        let _ = ShowWindow(bar, SW_HIDE);
    }
    true
}

/// O Explorador volta a mostrá-la de vez em quando (menu Iniciar, reinícios).
#[allow(dead_code)]
pub fn keep_hidden() {
    if let Some(bar) = window() {
        unsafe {
            if IsWindowVisible(bar).as_bool() {
                let _ = ShowWindow(bar, SW_HIDE);
            }
        }
    }
}

/// Repõe a taskbar tal como estava. Não faz nada se ninguém a escondeu.
pub fn restore() {
    let Some(path) = note() else { return };
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let Some(bar) = window() else { return }; // sem Explorador: fica para depois
    message(ABM_SETSTATE, text.trim().parse().unwrap_or(0));
    unsafe {
        let _ = ShowWindow(bar, SW_SHOWNOACTIVATE);
    }
    let _ = std::fs::remove_file(path);
}
