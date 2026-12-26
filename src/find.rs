//! A pesquisa, sem nada de Windows: o que se mostra para o que se escreveu.

use crate::field::Field;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub enum Go {
    /// App, pasta, ficheiro ou endereço.
    Open(String),
    Copy(String),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub name: String,
    pub note: String,
    pub glyph: char,
    /// Chave da imagem e de onde a tirar; vazias: só o símbolo.
    pub icon: (String, String),
    pub go: Go,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Known {
    pub name: String,
    pub target: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub name: String,
    pub path: String,
    pub dir: bool,
}

/// Quantos resultados cabem.
pub const MOST: usize = 8;

#[derive(Default)]
pub struct Find {
    pub on: bool,
    pub field: Field,
    pub apps: Vec<Known>,
    pub files: Vec<File>,
    pub hits: Vec<Hit>,
    pub pick: usize,
}
impl Find {
    pub fn update(&mut self) {
        let was = self.hits.get(self.pick).map(|h| h.go.clone());
        self.hits = hits(&self.field.text(), &self.apps, &self.files);
        // Chegam ficheiros enquanto se escolhe: a escolha não pode fugir.
        self.pick = if self.pick == 0 { 0 } else { self.hits.iter().position(|h| Some(&h.go) == was.as_ref()).unwrap_or(0) };
    }
    pub fn step(&mut self, by: isize) {
        let n = self.hits.len() as isize;
        if n > 0 {
            self.pick = (self.pick as isize + by).rem_euclid(n) as usize;
        }
    }
}

/// Minúsculas e sem acentos.
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}
/// Quanto menor, melhor; `None` se não tiver nada a ver. `wanted` já vem dobrado.
fn score(name: &str, wanted: &str) -> Option<usize> {
    let n = fold(name);
    if n.starts_with(wanted) {
        return Some(n.len());
    }
    let words = || n.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    if words().any(|w| w.starts_with(wanted)) {
        return Some(1000 + n.len());
    }
    if wanted.len() > 1 && words().filter_map(|w| w.chars().next()).collect::<String>().starts_with(wanted) {
        return Some(2000 + n.len());
    }
    // Várias palavras, por qualquer ordem.
    let mut each = wanted.split_whitespace().peekable();
    (wanted.len() > 1 && each.peek().is_some() && each.all(|w| n.contains(w))).then_some(3000 + n.len())
}

const SETTINGS: [(&str, &str, &str); 18] = [
    ("Bluetooth e dispositivos", "", "ms-settings:bluetooth"),
    ("Wi-Fi", "internet rede sem fios", "ms-settings:network-wifi"),
    ("Rede e internet", "ethernet ligacao", "ms-settings:network"),
    ("Ecrã", "monitor resolucao escala brilho", "ms-settings:display"),
    ("Som", "volume microfone colunas audio", "ms-settings:sound"),
    ("Notificações", "avisos", "ms-settings:notifications"),
    ("Energia e bateria", "suspender", "ms-settings:powersleep"),
    ("Armazenamento", "disco espaco", "ms-settings:storagesense"),
    ("Aplicações instaladas", "desinstalar programas", "ms-settings:appsfeatures"),
    ("Aplicações predefinidas", "browser navegador", "ms-settings:defaultapps"),
    ("Aplicações de arranque", "iniciar arrancar", "ms-settings:startupapps"),
    ("Fundo do ambiente de trabalho", "papel de parede wallpaper", "ms-settings:personalization-background"),
    ("Cores", "tema escuro claro", "ms-settings:colors"),
    ("Impressoras e scanners", "imprimir", "ms-settings:printers"),
    ("Rato", "ponteiro", "ms-settings:mousetouchpad"),
    ("Data e hora", "relogio fuso", "ms-settings:dateandtime"),
    ("Idioma e teclado", "lingua", "ms-settings:regionlanguage"),
    ("Windows Update", "atualizar atualizacoes", "ms-settings:windowsupdate"),
];

fn hits(text: &str, apps: &[Known], files: &[File]) -> Vec<Hit> {
    let text = text.trim();
    let wanted = fold(text);
    if wanted.is_empty() {
        return vec![];
    }
    let mut out = vec![];
    if let Some(v) = sum(text) {
        let v = number(v);
        out.push(Hit { name: v.clone(), note: "Enter copia o resultado".into(), glyph: '\u{E8EF}', icon: Default::default(), go: Go::Copy(v) });
    }
    let mut best: Vec<(usize, Hit)> = apps
        .iter()
        .filter_map(|a| {
            let icon = (format!("s:{}", a.target.to_lowercase()), a.target.clone());
            Some((score(&a.name, &wanted)?, Hit { name: a.name.clone(), note: "Aplicação".into(), glyph: '\u{E71D}', icon, go: Go::Open(a.target.clone()) }))
        })
        .collect();
    best.extend(SETTINGS.iter().filter_map(|(name, more, target)| {
        // Pelo nome, ou por outra palavra com que se costume procurar.
        let s = score(name, &wanted).or_else(|| (wanted.len() > 2).then(|| score(more, &wanted)).flatten().map(|s| s + 2500))?;
        Some((s + 500, Hit { name: (*name).into(), note: "Definições".into(), glyph: '\u{E713}', icon: Default::default(), go: Go::Open((*target).into()) }))
    }));
    best.sort_by_key(|b| b.0);
    let mut found: Vec<(usize, Hit)> = files
        .iter()
        .filter_map(|f| {
            let ext = f.name.rsplit_once('.').map(|e| e.1.to_lowercase()).unwrap_or_default();
            // Só estes têm um ícone por ficheiro; os outros partilham o do tipo.
            let key = match ext.as_str() {
                _ if f.dir => "s:pasta".into(),
                "exe" | "lnk" | "ico" | "url" => format!("s:{}", f.path.to_lowercase()),
                e => format!("s:.{e}"),
            };
            let up = f.path.rsplit_once(['\\', '/']).map_or("", |p| p.0);
            Some((score(&f.name, &wanted)?, Hit { name: f.name.clone(), note: up.into(), glyph: if f.dir { '\u{E8B7}' } else { '\u{E8A5}' }, icon: (key, f.path.clone()), go: Go::Open(f.path.clone()) }))
        })
        .collect();
    found.sort_by_key(|b| b.0);
    // As apps vêm primeiro, mas deixam sempre lugar para três ficheiros.
    let room = MOST - 1 - out.len();
    best.truncate(room - found.len().min(3));
    found.truncate(room - best.len());
    out.extend(best.into_iter().chain(found).map(|b| b.1));
    let web = format!("https://www.google.com/search?q={}", crate::weather::encode(text));
    out.push(Hit { name: format!("Procurar “{text}” na internet"), note: "Google".into(), glyph: '\u{E774}', icon: Default::default(), go: Go::Open(web) });
    out
}

/// Procura pelos nomes, a começar pelas pastas de cima. `more` recebe o que
/// aparece e diz se vale a pena continuar.
pub fn walk(roots: &[PathBuf], text: &str, most: Duration, mut more: impl FnMut(Vec<File>) -> bool) {
    let wanted = fold(text.trim());
    let end = Instant::now() + most;
    let mut todo: VecDeque<PathBuf> = roots.iter().cloned().collect();
    let mut left = 60usize;
    while let Some(dir) = todo.pop_front() {
        let mut found = vec![];
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            if name.starts_with(['.', '~', '$']) || name == "node_modules" || name == "desktop.ini" {
                continue;
            }
            // As junções contam como atalhos: assim nunca se anda em círculos.
            let is_dir = f.file_type().is_ok_and(|t| t.is_dir());
            if is_dir && !roots.contains(&f.path()) {
                todo.push_back(f.path());
            }
            if score(&name, &wanted).is_some() {
                found.push(File { name, path: f.path().to_string_lossy().into_owned(), dir: is_dir });
            }
        }
        found.truncate(left);
        left -= found.len();
        if !more(found) || left == 0 || Instant::now() > end {
            return;
        }
    }
}
/// Pastas dentro de outras que também lá estão só atrasavam.
pub fn roots(mut v: Vec<PathBuf>) -> Vec<PathBuf> {
    v.sort();
    v.dedup();
    let all = v.clone();
    v.retain(|p| !all.iter().any(|o| o != p && p.starts_with(o as &Path)));
    v
}

/// Uma conta: + − × ÷ ^ %, parênteses e vírgula ou ponto nas décimas.
pub fn sum(text: &str) -> Option<f64> {
    let t: Vec<char> = text
        .to_lowercase()
        .replace(" de ", "*")
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            ',' => '.',
            'x' | '×' | '·' => '*',
            '÷' | ':' => '/',
            '−' | '–' => '-',
            c => c,
        })
        .collect();
    // Sem uma operação entre números, não é uma conta.
    if t.len() > 200 || !t.iter().skip(1).any(|c| "+-*/^%".contains(*c)) || !t.iter().any(char::is_ascii_digit) {
        return None;
    }
    let mut p = Sum { t: &t, i: 0, deep: 0 };
    let v = p.add()?;
    (p.i == t.len() && v.is_finite()).then_some(v)
}
struct Sum<'a> {
    t: &'a [char],
    i: usize,
    deep: u32,
}
impl Sum<'_> {
    fn eat(&mut self, any: &str) -> Option<char> {
        let c = *self.t.get(self.i)?;
        any.contains(c).then(|| {
            self.i += 1;
            c
        })
    }
    fn add(&mut self) -> Option<f64> {
        let mut v = self.times()?;
        while let Some(c) = self.eat("+-") {
            let o = self.times()?;
            v = if c == '+' { v + o } else { v - o };
        }
        Some(v)
    }
    fn times(&mut self) -> Option<f64> {
        let mut v = self.sign()?;
        while let Some(c) = self.eat("*/") {
            let o = self.sign()?;
            v = if c == '*' { v * o } else { v / o };
        }
        Some(v)
    }
    fn sign(&mut self) -> Option<f64> {
        match self.eat("+-") {
            Some('-') => self.sign().map(|v| -v),
            Some(_) => self.sign(),
            None => self.power(),
        }
    }
    fn power(&mut self) -> Option<f64> {
        let mut v = self.one()?;
        while self.eat("%").is_some() {
            v /= 100.0;
        }
        match self.eat("^") {
            Some(_) => Some(v.powf(self.sign()?)),
            None => Some(v),
        }
    }
    fn one(&mut self) -> Option<f64> {
        if self.eat("(").is_some() {
            self.deep += 1;
            if self.deep > 40 {
                return None;
            }
            let v = self.add()?;
            return self.eat(")").map(|_| v);
        }
        let from = self.i;
        while self.eat("0123456789.").is_some() {}
        self.t[from..self.i].iter().collect::<String>().parse().ok()
    }
}
/// Como se escreve cá: vírgula, e sem zeros a mais.
fn number(v: f64) -> String {
    let s = format!("{v:.8}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.replace('.', ",") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(n: &str) -> Known {
        Known { name: n.into(), target: format!("shell:AppsFolder\\{n}") }
    }
    fn names(t: &str, apps: &[Known], files: &[File]) -> Vec<String> {
        hits(t, apps, files).into_iter().map(|h| h.name).collect()
    }

    #[test]
    fn contas() {
        let s = |t: &str| sum(t).map(number);
        assert_eq!(s("15*23").as_deref(), Some("345"));
        assert_eq!(s("2 + 3 x 4").as_deref(), Some("14"));
        assert_eq!(s("(2+3)*4").as_deref(), Some("20"));
        assert_eq!(s("0,1+0,2").as_deref(), Some("0,3"));
        assert_eq!(s("23% de 200").as_deref(), Some("46"));
        assert_eq!(s("-3^2").as_deref(), Some("-9"));
        assert_eq!(s("10/4").as_deref(), Some("2,5"));
        for t in ["2026", "-5", "1/0", "2+", "word-2", "(1+2", "firefox", "", "a+b", "1..2+3"] {
            assert_eq!(s(t), None, "{t}");
        }
        assert_eq!(sum(&"(".repeat(150)), None);
    }

    #[test]
    fn a_melhor_app_fica_em_cima() {
        let apps = [app("Microsoft Edge"), app("Discord"), app("Visual Studio Code"), app("Gestão de Discos")];
        assert_eq!(names("disc", &apps, &[])[..2], ["Discord", "Gestão de Discos"]);
        assert_eq!(names("vsc", &apps, &[])[0], "Visual Studio Code");
        assert_eq!(names("gestao", &apps, &[])[0], "Gestão de Discos");
        assert_eq!(names("ecra", &[], &[])[0], "Ecrã");
        assert_eq!(names("papel de parede", &[], &[])[0], "Fundo do ambiente de trabalho");
        // Sem nada encontrado fica a internet; sem texto, nada.
        assert_eq!(names("qqqq", &apps, &[]).len(), 1);
        assert!(names("  ", &apps, &[]).is_empty());
    }

    #[test]
    fn ha_sempre_lugar_para_ficheiros() {
        let apps: Vec<Known> = (0..20).map(|i| app(&format!("Rel {i}"))).collect();
        let files: Vec<File> = (0..20).map(|i| File { name: format!("Relatório {i}.pdf"), path: format!("C:\\D\\Relatório {i}.pdf"), dir: false }).collect();
        let h = hits("rel", &apps, &files);
        assert_eq!(h.len(), MOST);
        assert_eq!(h.iter().filter(|h| h.note == "C:\\D").count(), 3);
        assert_eq!(hits("rel", &[], &files).len(), MOST);
        assert_eq!(hits("rel", &apps, &files)[4].icon.0, "s:.pdf");
    }

    #[test]
    fn a_escolha_nao_foge() {
        let mut f = Find { apps: vec![app("Relógio"), app("Relva")], ..Default::default() };
        f.field.insert("rel");
        f.update();
        f.step(-1);
        assert_eq!(f.pick, f.hits.len() - 1);
        f.files = vec![File { name: "relatorio.pdf".into(), path: "C:\\relatorio.pdf".into(), dir: false }];
        f.update();
        assert!(f.hits[f.pick].name.contains("internet"));
        f.step(1);
        assert_eq!(f.pick, 0);
    }

    #[test]
    fn percorre_as_pastas() {
        let d = std::env::temp_dir().join(format!("nimbo-find-{}", std::process::id()));
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        std::fs::create_dir_all(d.join("node_modules")).unwrap();
        for f in ["a/b/Relatório.pdf", "outro.txt", "node_modules/relatorio.js"] {
            std::fs::write(d.join(f), "").unwrap();
        }
        let mut v = vec![];
        walk(&roots(vec![d.clone(), d.join("a")]), "relatorio", Duration::from_secs(5), |f| {
            v.extend(f);
            true
        });
        assert_eq!(v.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Relatório.pdf"]);
        std::fs::remove_dir_all(d).unwrap();
    }
}
