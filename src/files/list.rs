//! Pastas e seleções, sem nada de Windows: o que se pode testar sozinho.

use std::cmp::Ordering;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub dir: bool,
    pub size: u64,
    /// Data de alteração, no formato do Windows (FILETIME).
    pub time: u64,
    /// Nota sob o nome: espaço livre de um disco, pasta de um resultado.
    pub note: String,
    /// Parte ocupada de um disco, de 0 a 1.
    pub used: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sort {
    #[default]
    Name,
    Time,
    Size,
    Kind,
}

pub fn extension(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((a, b)) if !a.is_empty() => b.to_lowercase(),
        _ => String::new(),
    }
}

/// Compara como uma pessoa: "foto 2" antes de "foto 10".
pub fn natural(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let number = |i: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = i.next_if(char::is_ascii_digit) {
                        s.push(c);
                    }
                    s.trim_start_matches('0').to_owned()
                };
                let (m, n) = (number(&mut x), number(&mut y));
                let o = m.len().cmp(&n.len()).then_with(|| m.cmp(&n));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                if c != d {
                    return plain(c).cmp(&plain(d)).then(c.cmp(&d));
                }
                x.next();
                y.next();
            }
        }
    }
}
/// Sem acentos, para "água" ficar ao pé de "agenda".
fn plain(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        c => c,
    }
}
pub fn matches(name: &str, wanted: &str) -> bool {
    let f = |s: &str| s.to_lowercase().chars().map(plain).collect::<String>();
    f(name).contains(&f(wanted))
}

/// As pastas vêm sempre primeiro.
pub fn sort(v: &mut [Entry], by: Sort, down: bool) {
    v.sort_by(|a, b| {
        let o = match by {
            Sort::Name => Ordering::Equal,
            Sort::Time => a.time.cmp(&b.time),
            Sort::Size => a.size.cmp(&b.size),
            Sort::Kind => extension(&a.name).cmp(&extension(&b.name)),
        }
        .then_with(|| natural(&a.name, &b.name));
        b.dir.cmp(&a.dir).then(if down { o.reverse() } else { o })
    });
}

pub fn size_text(n: u64) -> String {
    let mut v = n as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if v < 1000.0 {
            let digits = if unit == "B" || v >= 100.0 { 0 } else { 1 };
            return format!("{v:.digits$} {unit}").replace('.', ",");
        }
        v /= 1024.0;
    }
    format!("{v:.1} TB").replace('.', ",")
}

pub fn parent(path: &str) -> Option<String> {
    let p = path.trim_end_matches('\\');
    if p.starts_with("\\\\") {
        // \\servidor\partilha é a raiz
        let (up, _) = p.rsplit_once('\\')?;
        return (up.matches('\\').count() >= 3).then(|| up.to_owned());
    }
    match p.rsplit_once('\\') {
        Some((up, _)) if up.ends_with(':') => Some(format!("{up}\\")),
        Some((up, _)) => Some(up.to_owned()),
        // De um disco sobe-se para "Este PC".
        None => (!p.is_empty()).then(String::new),
    }
}
/// O caminho em pedaços clicáveis: (nome, caminho até ali).
pub fn crumbs(path: &str) -> Vec<(String, String)> {
    let mut v = vec![];
    let mut at = Some(path.to_owned());
    while let Some(p) = at {
        v.push((leaf(&p), p.clone()));
        at = parent(&p);
    }
    v.reverse();
    v
}
pub fn leaf(path: &str) -> String {
    let p = path.trim_end_matches('\\');
    if p.is_empty() {
        return "Este PC".into();
    }
    p.rsplit('\\').next().unwrap_or(p).to_owned()
}

/// O Windows não aceita estes nomes.
pub fn valid_name(s: &str) -> bool {
    !s.trim().is_empty() && !s.ends_with(['.', ' ']) && !s.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
}

#[derive(Clone, Debug, Default)]
pub struct Selection {
    pub set: BTreeSet<usize>,
    anchor: usize,
    pub cursor: usize,
}
impl Selection {
    pub fn click(&mut self, i: usize, ctrl: bool, shift: bool) {
        if shift {
            if !ctrl {
                self.set.clear();
            }
            self.set.extend(self.anchor.min(i)..=self.anchor.max(i));
        } else {
            if !ctrl {
                self.set.clear();
                self.set.insert(i);
            } else if !self.set.remove(&i) {
                self.set.insert(i);
            }
            self.anchor = i;
        }
        self.cursor = i;
    }
    pub fn clear(&mut self) {
        self.set.clear();
    }
    pub fn all(&mut self, n: usize) {
        self.set = (0..n).collect();
    }
    /// Anda com as setas. Sem nada selecionado, começa no primeiro.
    pub fn step(&mut self, by: isize, n: usize, shift: bool) {
        if n == 0 {
            return;
        }
        let to = if self.set.is_empty() { 0 } else { (self.cursor as isize + by).clamp(0, n as isize - 1) as usize };
        self.click(to, false, shift);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, dir: bool, size: u64) -> Entry {
        Entry { name: name.into(), dir, size, ..Default::default() }
    }
    fn names(v: &[Entry]) -> Vec<&str> {
        v.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn ordena_como_uma_pessoa() {
        let mut v = vec![file("foto 10", false, 1), file("Foto 2", false, 9), file("zebra", true, 0), file("água", false, 5), file("agenda", false, 3)];
        sort(&mut v, Sort::Name, false);
        assert_eq!(names(&v), ["zebra", "agenda", "água", "Foto 2", "foto 10"]);
        sort(&mut v, Sort::Size, true);
        assert_eq!(names(&v), ["zebra", "Foto 2", "água", "agenda", "foto 10"]);
    }

    #[test]
    fn caminhos() {
        assert_eq!(parent(r"C:\Users\Ana"), Some(r"C:\Users".into()));
        assert_eq!(parent(r"C:\Users"), Some(r"C:\".into()));
        assert_eq!(parent(r"C:\"), Some(String::new()));
        assert_eq!(parent(""), None);
        assert_eq!(parent(r"\\nas\fotos\2026"), Some(r"\\nas\fotos".into()));
        assert_eq!(parent(r"\\nas\fotos"), None);
        let c: Vec<_> = crumbs(r"C:\Users\Ana").into_iter().map(|c| c.0).collect();
        assert_eq!(c, ["Este PC", "C:", "Users", "Ana"]);
    }

    #[test]
    fn selecao_com_ctrl_e_shift() {
        let mut s = Selection::default();
        s.click(2, false, false);
        s.click(5, false, true);
        assert_eq!(s.set, BTreeSet::from([2, 3, 4, 5]));
        s.click(3, true, false);
        assert_eq!(s.set, BTreeSet::from([2, 4, 5]));
        s.step(1, 5, false);
        assert_eq!(s.set, BTreeSet::from([4]));
        s.step(9, 5, false);
        assert_eq!(s.cursor, 4);
    }

    #[test]
    fn textos() {
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(1536), "1,5 KB");
        assert_eq!(size_text(250 * 1024 * 1024), "250 MB");
        assert!(matches("Relatório Final.pdf", "relatorio"));
        assert!(valid_name("a b.txt") && !valid_name("a/b") && !valid_name(" ") && !valid_name("a."));
        assert_eq!(extension(".gitignore"), "");
        assert_eq!(extension("a.TXT"), "txt");
    }
}
