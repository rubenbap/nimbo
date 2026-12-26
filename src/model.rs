//! Que botões há na barra: junta as apps fixas às janelas abertas.
//! Sem nada de Windows, para se poder testar em qualquer lado.

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Win {
    pub hwnd: isize,
    pub title: String,
    /// Nome da app, se o Windows o souber.
    pub name: String,
    /// Caminho completo do executável.
    pub exe: String,
    /// Identificador, no caso das apps da Store.
    pub app_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Pin {
    pub name: String,
    pub target: String,
    pub icon: Option<String>,
    /// Nomes dos executáveis (minúsculas) cujas janelas são desta app.
    pub exes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub key: String,
    pub name: String,
    pub target: String,
    pub icon: Option<String>,
    pub wins: Vec<isize>,
    /// Fica na dock mesmo fechada.
    pub pinned: bool,
}

/// "C:\X\Firefox.exe" -> "firefox.exe"
pub fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_lowercase()
}

/// O Explorador da Nimbo, na config e na dock.
pub const FILES: &str = "nimbo:ficheiros";
/// A reciclagem, na dock.
pub const TRASH: &str = "shell:RecycleBinFolder";
/// "Este PC", como argumento do nosso explorador.
pub const THIS_PC: &str = "nimbo:pc";
/// O nosso explorador foi aberto no lugar do do Windows.
pub const REPLACING: &str = "nimbo:troca";

/// Executáveis que respondem por um destino.
pub fn exes_of(target: &str, args: &str) -> Vec<String> {
    let t = target.to_lowercase();
    if t.starts_with("ms-settings:") {
        return vec!["systemsettings.exe".into()];
    }
    if t == FILES {
        return vec!["nimbo-files.exe".into()];
    }
    let mut name = file_name(&t);
    if name.is_empty() || t.starts_with("shell:") {
        return vec![];
    }
    if !name.contains('.') {
        name.push_str(".exe");
    }
    let mut v = match name.as_str() {
        "wt.exe" => vec!["windowsterminal.exe".into()],
        _ => vec![name],
    };
    // Lançadores: "Update.exe --processStart Discord.exe" abre o Discord.
    for a in args.split([' ', '"']).filter(|a| a.to_lowercase().ends_with(".exe")) {
        v = vec![file_name(a)];
    }
    v
}

/// Esquema de um URI. "C:\…" não conta: uma letra só é uma drive.
pub fn uri_scheme(target: &str) -> Option<&str> {
    let (scheme, _) = target.split_once(':')?;
    let valid = scheme.len() > 1
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    valid.then_some(scheme)
}

fn owns(pin: &Pin, w: &Win) -> bool {
    let id = w.app_id.as_deref().unwrap_or("");
    let by_id = !id.is_empty() && pin.target.eq_ignore_ascii_case(&format!("shell:AppsFolder\\{id}"));
    by_id || pin.exes.contains(&file_name(&w.exe))
}

/// A cor (0xRRGGBB) de uma tira de píxeis BGRA, se pelo menos três quartos
/// forem praticamente iguais.
pub fn plain(px: &[u8]) -> Option<u32> {
    let all: Vec<[i32; 3]> = px.chunks_exact(4).map(|p| [p[2] as i32, p[1] as i32, p[0] as i32]).collect();
    let near = |a: &[i32; 3], b: &[i32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 4);
    let count = |c: &[i32; 3]| all.iter().filter(|o| near(c, o)).count();
    // Entre tons quase iguais, ganha o que aparece mais vezes.
    let best = all.iter().max_by_key(|c| (count(c), all.iter().filter(|o| o == c).count()))?;
    (count(best) * 4 >= all.len() * 3).then(|| (best[0] << 16 | best[1] << 8 | best[2]) as u32)
}

/// Junta fixas repetidas (config e taskbar do Windows).
pub fn unique(pins: Vec<Pin>) -> Vec<Pin> {
    let mut out: Vec<Pin> = vec![];
    for p in pins {
        let same = |o: &Pin| {
            o.target.eq_ignore_ascii_case(&p.target) || p.exes.iter().any(|e| o.exes.contains(e))
        };
        if !out.iter().any(same) {
            out.push(p);
        }
    }
    out
}

pub fn trash() -> Item {
    Item { key: TRASH.into(), name: "Reciclagem".into(), target: TRASH.into(), icon: None, wins: vec![], pinned: true }
}

pub fn items(pins: &[Pin], wins: &[Win]) -> Vec<Item> {
    let mut out: Vec<Item> = pins
        .iter()
        .map(|p| Item {
            key: p.target.to_lowercase(),
            name: p.name.clone(),
            target: p.target.clone(),
            icon: p.icon.clone(),
            wins: vec![],
            pinned: true,
        })
        .collect();
    for w in wins {
        if let Some(i) = pins.iter().position(|p| owns(p, w)) {
            out[i].wins.push(w.hwnd);
            continue;
        }
        let target = match &w.app_id {
            Some(id) => format!("shell:AppsFolder\\{id}"),
            None if !w.exe.is_empty() => w.exe.clone(),
            None => continue,
        };
        let key = target.to_lowercase();
        if let Some(o) = out.iter_mut().find(|o| o.key == key) {
            o.wins.push(w.hwnd);
            continue;
        }
        let stem = w.exe.rsplit(['\\', '/']).next().unwrap_or("");
        let stem = stem.strip_suffix(".exe").unwrap_or(stem);
        // Sem nome conhecido: nas apps da Store o do executável engana, serve o título.
        let name = if !w.name.is_empty() {
            w.name.clone()
        } else if w.app_id.is_some() || stem.is_empty() {
            w.title.clone()
        } else {
            capital(stem)
        };
        out.push(Item { key, name, target, icon: None, wins: vec![w.hwnd], pinned: false });
    }
    out
}

/// As fixas depois de pôr a app `key` na posição `to`, ou de a tirar (`None`).
/// Arrastar uma que só está aberta passa a fixá-la.
pub fn rearrange(pins: &[Pin], items: &[Item], key: &str, to: Option<usize>) -> Vec<Pin> {
    let mut out = pins.to_vec();
    let old = out.iter().position(|p| p.target.to_lowercase() == key).map(|i| out.remove(i));
    let new = || {
        let i = items.iter().find(|i| i.key == key && i.key != TRASH)?;
        Some(Pin { name: i.name.clone(), target: i.target.clone(), icon: i.icon.clone(), exes: exes_of(&i.target, "") })
    };
    if let (Some(to), Some(p)) = (to, old.or_else(new)) {
        out.insert(to.min(out.len()), p);
    }
    out
}

/// Uma app com ícone na área de notificação, segundo o registo do Windows.
#[derive(Debug, Clone, PartialEq)]
pub struct Tray {
    pub key: String,
    pub name: String,
    pub target: String,
}
/// Das que alguma vez lá puseram um ícone, as que estão a correr agora. Só se
/// comparam os nomes: não é preciso tocar nos programas.
pub fn in_tray(paths: Vec<String>, running: &std::collections::HashSet<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    paths.into_iter().filter(|p| running.contains(&file_name(p)) && seen.insert(file_name(p))).collect()
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(target: &str, args: &str) -> Pin {
        Pin { name: "x".into(), target: target.into(), icon: None, exes: exes_of(target, args) }
    }
    fn win(hwnd: isize, exe: &str, id: Option<&str>) -> Win {
        Win { hwnd, title: "Título".into(), name: String::new(), exe: exe.into(), app_id: id.map(Into::into) }
    }

    #[test]
    fn janelas_ficam_na_app_fixa() {
        let pins = [pin("explorer.exe", ""), pin("wt.exe", ""), pin("ms-settings:", "")];
        let wins = [
            win(1, r"C:\Windows\explorer.exe", None),
            win(2, r"C:\Program Files\WindowsApps\T\WindowsTerminal.exe", Some("T!App")),
            win(3, r"C:\Windows\ImmersiveControlPanel\SystemSettings.exe", None),
            win(4, r"C:\Windows\Explorer.EXE", None),
        ];
        let i = items(&pins, &wins);
        assert_eq!(i.len(), 3);
        assert_eq!((&i[0].wins[..], &i[1].wins[..], &i[2].wins[..]), (&[1, 4][..], &[2][..], &[3][..]));
    }

    #[test]
    fn abertas_sem_fixar_aparecem_uma_vez() {
        let wins = [
            win(1, r"C:\S\steamwebhelper.exe", None),
            win(2, r"C:\S\steamwebhelper.exe", None),
            win(3, r"C:\W\app.exe", Some("WhatsApp!App")),
        ];
        let i = items(&[], &wins);
        assert_eq!(i.len(), 2);
        assert_eq!((i[0].name.as_str(), i[0].wins.len()), ("Steamwebhelper", 2));
        assert_eq!(i[1].target, "shell:AppsFolder\\WhatsApp!App");
        assert_eq!(i[1].name, "Título");
    }

    #[test]
    fn o_nome_da_app_ganha_ao_titulo() {
        let w = Win { name: "Claude".into(), ..win(1, r"C:\C\claude.exe", Some("Claude!App")) };
        assert_eq!(items(&[], &[w])[0].name, "Claude");
    }

    #[test]
    fn so_aceita_uma_barra_de_cor_lisa() {
        let strip = |v: &[(u8, usize)]| v.iter().flat_map(|(c, n)| [*c, *c, *c, 255].repeat(*n)).collect::<Vec<u8>>();
        assert_eq!(plain(&strip(&[(0x20, 28), (0x22, 2), (0xff, 2)])), Some(0x202020));
        assert_eq!(plain(&strip(&[(0x20, 16), (0x90, 16)])), None);
        assert_eq!(plain(&[]), None);
    }

    #[test]
    fn lancadores_apontam_para_a_app() {
        assert_eq!(exes_of(r"C:\D\Update.exe", "--processStart Discord.exe"), ["discord.exe"]);
        assert_eq!(exes_of("notepad", ""), ["notepad.exe"]);
        assert_eq!(exes_of(FILES, ""), ["nimbo-files.exe"]);
    }

    #[test]
    fn distingue_uris_de_caminhos() {
        assert_eq!(uri_scheme("ms-settings:"), Some("ms-settings"));
        assert_eq!(uri_scheme("https://exemplo.pt"), Some("https"));
        assert_eq!(uri_scheme(r"c:\windows\notepad.exe"), None);
        assert_eq!(uri_scheme("explorer.exe"), None);
    }

    #[test]
    fn arrumar_a_dock() {
        let pins = [pin("a.exe", ""), pin("b.exe", ""), pin("c.exe", "")];
        let all = items(&pins, &[win(9, r"C:\N\Novo.exe", None)]);
        let go = |k: &str, to| rearrange(&pins, &all, k, to).iter().map(|p| p.target.clone()).collect::<Vec<_>>();
        assert_eq!(go("a.exe", Some(2)), ["b.exe", "c.exe", "a.exe"]);
        assert_eq!(go("c.exe", Some(0)), ["c.exe", "a.exe", "b.exe"]);
        assert_eq!(go("b.exe", None), ["a.exe", "c.exe"]);
        assert_eq!(go(r"c:\n\novo.exe", Some(1)), ["a.exe", r"C:\N\Novo.exe", "b.exe", "c.exe"]);
        assert_eq!(go(r"c:\n\novo.exe", Some(99)).last().unwrap(), r"C:\N\Novo.exe");
        assert_eq!(go("não há", Some(1)).len(), 3);
        // Depois de fixada, a janela continua a ser dela.
        let fixed = rearrange(&pins, &all, r"c:\n\novo.exe", Some(0));
        assert_eq!(items(&fixed, &[win(9, r"C:\N\Novo.exe", None)])[0].wins, [9]);
    }

    #[test]
    fn segundo_plano_so_com_o_que_corre() {
        let run = ["discord.exe", "steam.exe"].map(String::from).into();
        let v = [r"C:\D\1.0\Discord.exe", r"C:\X\velho.exe", r"C:\D\1.1\Discord.exe", r"C:\S\steam.exe"].map(String::from).to_vec();
        assert_eq!(in_tray(v, &run), [r"C:\D\1.0\Discord.exe", r"C:\S\steam.exe"]);
    }

    #[test]
    fn fixas_repetidas_contam_uma_vez() {
        let v = unique(vec![pin("explorer.exe", ""), pin(r"C:\Windows\explorer.exe", ""), pin("wt.exe", "")]);
        assert_eq!(v.len(), 2);
    }
}
