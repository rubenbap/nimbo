//! Configuração da Nimbo. Lê `nimbo.toml` ao lado do executável ou, se não
//! existir, em %APPDATA%\nimbo\nimbo.toml, que é criado no primeiro arranque.

use crate::model::Pin;
use serde::Deserialize;
use std::path::PathBuf;

const EXEMPLO: &str = include_str!("../nimbo.toml");

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    /// "esconder": a Nimbo fica no lugar da taskbar. "manter": fica por cima dela.
    pub taskbar: String,
    /// Altura da dock, em píxeis lógicos.
    pub dock_height: f32,
    /// Vidro por trás dos ícones; sem ele, ficam soltos no ecrã.
    pub dock_background: bool,
    /// Distância da dock ao fundo.
    pub bottom_margin: f32,
    /// Ampliação dos ícones sob o rato (1.0 = desligada).
    pub hover_zoom: f32,
    /// "escuro", "claro" ou "auto" (o do Windows).
    pub theme: String,
    /// Opacidade do vidro, de 0.05 (quase transparente) a 0.9.
    pub glass: f32,
    /// Juntar as apps fixadas na taskbar do Windows.
    pub import_taskbar: bool,
    /// Abrir o explorador da Nimbo sempre que o do Windows abrir uma pasta.
    pub replace_explorer: bool,
    /// Botões de janela do Mac por cima dos do Windows.
    pub mac_buttons: bool,
    /// Apps onde não os pôr, pelo executável ("discord.exe").
    pub mac_buttons_skip: Vec<String>,
    pub show_system: bool,
    pub show_music: bool,
    /// Avisar quando se ligam uns AirPods.
    pub show_airpods: bool,
    /// Reciclagem no fim da dock.
    pub show_trash: bool,
    /// Terra para mostrar o tempo; vazio: não mostrar, nem ir à internet.
    pub weather: String,
    /// Noutros ecrãs: "tudo", "barra" (sem dock) ou "nada".
    pub other_screens: String,
    /// Pesquisa com Alt+Espaço.
    pub search: bool,
    /// Apps que estão em segundo plano, na barra de menus.
    pub show_tray: bool,
    /// Ver se há uma versão nova.
    pub updates: bool,
    pub apps: Vec<AppEntry>,
}

/// A dock depois de arrumada à mão; manda mais do que a configuração.
#[derive(Default, serde::Serialize, Deserialize)]
struct Dock {
    #[serde(default)]
    apps: Vec<Pin>,
}
fn dock_file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("nimbo").join("dock.toml"))
}
pub fn saved_dock() -> Option<Vec<Pin>> {
    toml::from_str::<Dock>(&std::fs::read_to_string(dock_file()?).ok()?).ok().map(|d| d.apps)
}
pub fn save_dock(apps: &[Pin]) {
    let (Some(f), Ok(text)) = (dock_file(), toml::to_string(&Dock { apps: apps.to_vec() })) else { return };
    let _ = f.parent().map(std::fs::create_dir_all);
    let _ = std::fs::write(f, text);
}
pub fn forget_dock() {
    if let Some(f) = dock_file() {
        let _ = std::fs::remove_file(f);
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct AppEntry {
    pub name: String,
    /// O que lançar: .exe, pasta, atalho ou URI (ex.: "ms-settings:").
    pub target: String,
    /// Outro ícone (.png, .ico, .exe). Sem isto, o ícone real da app.
    #[serde(default)]
    pub icon: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            taskbar: "esconder".into(),
            dock_height: 52.0,
            dock_background: true,
            bottom_margin: 8.0,
            hover_zoom: 1.5,
            theme: "escuro".into(),
            glass: 0.3,
            import_taskbar: true,
            replace_explorer: true,
            mac_buttons: false,
            mac_buttons_skip: vec![],
            show_system: true,
            show_music: true,
            show_airpods: true,
            show_trash: true,
            weather: "Porto".into(),
            other_screens: "tudo".into(),
            search: true,
            show_tray: true,
            updates: true,
            apps: vec![],
        }
    }
}

impl Config {
    fn paths() -> Vec<PathBuf> {
        let beside = std::env::current_exe()
            .ok()
            .and_then(|e| Some(e.parent()?.join("nimbo.toml")));
        let user = dirs::config_dir().map(|d| d.join("nimbo").join("nimbo.toml"));
        beside.into_iter().chain(user).collect()
    }

    /// O ficheiro em uso: o primeiro que existir.
    pub fn file() -> Option<PathBuf> {
        Self::paths().into_iter().find(|p| p.exists())
    }

    pub fn load_or_create() -> Config {
        if let Some(text) = Self::file().and_then(|p| std::fs::read_to_string(p).ok()) {
            return Self::parse(&text).unwrap_or_default();
        }
        if let Some(p) = Self::paths().pop() {
            let _ = p.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(p, EXEMPLO);
        }
        Self::parse(EXEMPLO).unwrap_or_default()
    }

    fn parse(text: &str) -> Option<Config> {
        // O Bloco de Notas pode gravar com BOM, que o TOML não aceita.
        let mut c: Config = toml::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        c.dock_height = c.dock_height.clamp(36.0, 110.0);
        c.bottom_margin = c.bottom_margin.clamp(0.0, 60.0);
        c.hover_zoom = c.hover_zoom.clamp(1.0, 2.0);
        c.glass = c.glass.clamp(0.05, 0.9);
        Some(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o_exemplo_e_valido() {
        let c = Config::parse(EXEMPLO).unwrap();
        assert_eq!(c.taskbar, "esconder");
        assert!(!c.apps.is_empty());
    }

    #[test]
    fn a_dock_arrumada_volta_igual() {
        let p = Pin { name: "É".into(), target: r"C:\A 'b'\c.lnk".into(), icon: None, exes: vec!["c.exe".into()] };
        for apps in [vec![p.clone(), Pin { icon: Some("x.ico".into()), ..p }], vec![]] {
            let t = toml::to_string(&Dock { apps: apps.clone() }).unwrap();
            assert_eq!(toml::from_str::<Dock>(&t).unwrap().apps, apps);
        }
    }

    #[test]
    fn aceita_a_config_antiga() {
        let c = Config::parse(
            "\u{feff}height = 64.0\nhover_zoom = 1.6\n[[apps]]\nname = \"T\"\ntarget = \"wt.exe\"\nglyph = \"x\"",
        )
        .unwrap();
        assert_eq!(c.dock_height, 52.0);
        assert_eq!(c.hover_zoom, 1.6);
        assert_eq!(c.apps.len(), 1);
    }
}
