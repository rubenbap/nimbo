//! O Explorador da Nimbo: uma janela de vidro com barra lateral e abas.
#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg_attr(not(windows), allow(dead_code))]

mod field;
mod list;
mod tabs;

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod shell;

// Partilhados com a barra; aqui só se usa uma parte de cada um.
#[cfg(windows)]
#[allow(dead_code)]
#[path = "../config.rs"]
mod config;
#[cfg(windows)]
#[allow(dead_code)]
#[path = "../icons.rs"]
mod icons;
#[cfg(windows)]
#[allow(dead_code)]
#[path = "../model.rs"]
mod model;
#[cfg(windows)]
#[allow(dead_code)]
#[path = "../platform.rs"]
mod platform;

#[cfg(not(windows))]
fn main() {
    eprintln!("O Explorador da Nimbo só funciona no Windows 11.");
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let first = args.first().cloned();
    if args.iter().any(|a| a == model::REPLACING) {
        platform::note(&format!("a nossa arrancou em {first:?}"));
        if !first_of_its_kind(first.as_deref().unwrap_or("")) {
            return platform::note("já havia uma igual a abrir: esta desiste");
        }
    }
    let pick = args.get(1).filter(|a| !a.is_empty() && *a != model::REPLACING).cloned();
    if let Err(e) = app::run(first, pick) {
        if let Some(d) = dirs::data_local_dir() {
            let _ = std::fs::create_dir_all(d.join("nimbo"));
            let _ = std::fs::write(d.join("nimbo").join("erro-ficheiros.txt"), format!("{e:?}"));
        }
        std::process::exit(1);
    }
}

/// Um só pedido para abrir uma pasta pode chegar cá duas vezes. Quem chega
/// primeiro guarda o lugar durante 3 segundos.
#[cfg(windows)]
fn first_of_its_kind(path: &str) -> bool {
    use std::hash::{DefaultHasher, Hash, Hasher};
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;
    let mut h = DefaultHasher::new();
    path.to_lowercase().hash(&mut h);
    let name = HSTRING::from(format!("Local\\NimboFiles{:x}", h.finish()));
    unsafe {
        let Ok(m) = CreateMutexW(None, false, &name) else { return true };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return false;
        }
        let m = m.0 as isize;
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(3));
            let _ = CloseHandle(windows::Win32::Foundation::HANDLE(m as _));
        });
    }
    true
}
