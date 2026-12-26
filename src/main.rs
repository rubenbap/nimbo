// Sem consola preta.
#![cfg_attr(windows, windows_subsystem = "windows")]
// Fora do Windows só se compila a lógica, para os testes.
#![cfg_attr(not(windows), allow(dead_code))]

mod config;
mod dates;
#[path = "files/field.rs"]
#[allow(dead_code)]
mod field;
mod find;
mod icons;
mod model;
mod pods;
mod update;
mod weather;

#[cfg(windows)]
mod bar;
#[cfg(windows)]
mod platform;
#[cfg(windows)]
mod quick;
#[cfg(windows)]
mod startup;
#[cfg(windows)]
mod taskbar;
#[cfg(windows)]
mod window;

#[cfg(not(windows))]
fn main() {
    eprintln!("A Nimbo só funciona no Windows 11.");
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let guard = args.iter().position(|a| a == "--guarded").and_then(|i| args.get(i + 1)?.parse::<u32>().ok());
    if guard.is_none() {
        // Aberta diretamente: quem arranca é o guarda, que sabe repor a taskbar.
        let path = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join("nimbo-guard.exe")));
        if path.is_some_and(|p| p.exists() && std::process::Command::new(p).spawn().is_ok()) {
            return;
        }
    }
    let result = window::run(guard);
    taskbar::restore();
    match result {
        Ok(window::End::Quit) => {}
        // Um código diferente de zero faz o guarda voltar a arrancá-la.
        Ok(window::End::Restart) => std::process::exit(3),
        Err(e) => {
            if let Some(d) = dirs::data_local_dir() {
                let _ = std::fs::write(d.join("nimbo").join("erro.txt"), format!("{e:?}"));
            }
            std::process::exit(1);
        }
    }
}
