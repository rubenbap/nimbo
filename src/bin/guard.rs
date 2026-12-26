//! Guarda da Nimbo: arranca a dock, reinicia-a se crashar e garante que a
//! taskbar do Windows volta sempre, aconteça o que acontecer à dock.
//!
//!   nimbo-guard.exe            arranca a Nimbo
//!   nimbo-guard.exe --restore  só repõe a taskbar do Windows
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
#[path = "../taskbar.rs"]
mod taskbar;

#[cfg(not(windows))]
fn main() {
    eprintln!("nimbo-guard: só funciona no Windows.");
}

#[cfg(windows)]
fn main() {
    use std::process::Command;
    use std::time::{Duration, Instant};
    use windows::core::w;
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;

    const MAX_FALHAS: u32 = 5;

    if std::env::args().any(|a| a == "--restore") {
        taskbar::restore();
        return;
    }
    // Uma só Nimbo de cada vez.
    let _mutex = unsafe { CreateMutexW(None, true, w!("Local\\NimboGuard")) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return;
    }
    // De uma sessão que tenha acabado mal.
    taskbar::restore();

    let dock = std::env::current_exe()
        .ok()
        .and_then(|p| Some(p.parent()?.join("nimbo.exe")))
        .unwrap_or_else(|| "nimbo.exe".into());
    let mut falhas = 0;
    loop {
        let arranque = Instant::now();
        let estado = Command::new(&dock)
            .args(["--guarded", &std::process::id().to_string()])
            .status();
        taskbar::restore();
        if matches!(&estado, Ok(s) if s.success()) {
            return; // fechada de propósito
        }
        // 3: pediu para recomeçar (outra resolução, ou "Reiniciar" no menu).
        if matches!(&estado, Ok(s) if s.code() == Some(3)) {
            continue;
        }
        // Uma que aguentou um minuto não conta como falha seguida.
        falhas = if arranque.elapsed() < Duration::from_secs(60) { falhas + 1 } else { 1 };
        if falhas >= MAX_FALHAS {
            return;
        }
        std::thread::sleep(Duration::from_millis(800));
    }
}
