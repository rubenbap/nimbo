//! O Explorador da Nimbo: uma janela de vidro com barra lateral e abas.
#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg_attr(not(windows), allow(dead_code))]

mod field;
mod list;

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
    if let Err(e) = app::run(std::env::args().nth(1), std::env::args().nth(2)) {
        if let Some(d) = dirs::data_local_dir() {
            let _ = std::fs::create_dir_all(d.join("nimbo"));
            let _ = std::fs::write(d.join("nimbo").join("erro-ficheiros.txt"), format!("{e:?}"));
        }
        std::process::exit(1);
    }
}
