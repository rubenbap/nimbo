//! As abas da última vez, para voltar a abri-las: um ficheiro de texto com a
//! aba escolhida na primeira linha e uma pasta em cada uma das outras.

pub fn write(paths: &[String], now: usize) -> String {
    let mut s = now.to_string();
    for p in paths {
        s.push('\n');
        s.push_str(p);
    }
    s
}

/// As pastas e a aba escolhida; ficam de fora as que `gone` disser.
pub fn read(text: &str, gone: impl Fn(&str) -> bool) -> Option<(Vec<String>, usize)> {
    let mut lines = text.split('\n');
    let now: usize = lines.next()?.trim().parse().ok()?;
    let mut paths = vec![];
    let mut at = 0;
    for (i, p) in lines.take(30).enumerate() {
        if gone(p) {
            continue;
        }
        if i <= now {
            at = paths.len();
        }
        paths.push(p.to_owned());
    }
    (!paths.is_empty()).then_some((paths, at))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guarda_e_repoe() {
        let v = vec!["C:\\A".to_string(), String::new(), "C:\\É ç".into()];
        assert_eq!(read(&write(&v, 1), |_| false), Some((v.clone(), 1)));
        // Apagaram a segunda: a escolhida passa a ser a anterior.
        assert_eq!(read(&write(&v, 1), |p| p.is_empty()), Some((vec![v[0].clone(), v[2].clone()], 0)));
        assert_eq!(read(&write(&v, 2), |p| p == v[0]), Some((v[1..].to_vec(), 1)));
    }

    #[test]
    fn ficheiro_estragado_nao_conta() {
        assert_eq!(read("", |_| false), None);
        assert_eq!(read("olá\nC:\\", |_| false), None);
        assert_eq!(read("0\nC:\\", |_| true), None);
    }
}
