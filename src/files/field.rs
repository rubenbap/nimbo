//! Uma caixa de texto de uma linha: texto, cursor e seleção.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Field {
    text: Vec<char>,
    pub caret: usize,
    anchor: usize,
}

impl Field {
    /// Com tudo selecionado, pronto a ser substituído.
    pub fn new(s: &str) -> Field {
        let text: Vec<char> = s.chars().collect();
        Field { caret: text.len(), anchor: 0, text }
    }
    /// Seleciona só os primeiros `n` caracteres (o nome sem a extensão).
    pub fn select(&mut self, n: usize) {
        (self.anchor, self.caret) = (0, n.min(self.text.len()));
    }
    pub fn text(&self) -> String {
        self.text.iter().collect()
    }
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
    pub fn range(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }
    pub fn part(&self, a: usize, b: usize) -> String {
        self.text[a..b].iter().collect()
    }
    pub fn all(&mut self) {
        self.select(self.text.len());
    }
    pub fn insert(&mut self, s: &str) {
        let (a, b) = self.range();
        let new: Vec<char> = s.chars().filter(|c| !c.is_control()).collect();
        self.caret = a + new.len();
        self.anchor = self.caret;
        self.text.splice(a..b, new);
    }
    /// Apaga a seleção ou, sem ela, um carácter para trás ou para a frente.
    pub fn erase(&mut self, forward: bool) {
        let (mut a, mut b) = self.range();
        if a == b {
            if forward {
                b = (b + 1).min(self.text.len());
            } else {
                a = a.saturating_sub(1);
            }
        }
        self.text.drain(a..b);
        (self.caret, self.anchor) = (a, a);
    }
    pub fn go(&mut self, by: isize, keep: bool) {
        let (a, b) = self.range();
        self.caret = if a != b && !keep && by.abs() == 1 {
            // Sem shift, a seta sai pela ponta da seleção.
            if by < 0 { a } else { b }
        } else {
            (self.caret as isize).saturating_add(by).clamp(0, self.text.len() as isize) as usize
        };
        if !keep {
            self.anchor = self.caret;
        }
    }
    pub fn put(&mut self, at: usize, keep: bool) {
        self.caret = at.min(self.text.len());
        if !keep {
            self.anchor = self.caret;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escrever_substitui_a_selecao() {
        let mut f = Field::new("foto.png");
        f.select(4);
        f.insert("férias");
        assert_eq!((f.text().as_str(), f.caret), ("férias.png", 6));
        f.erase(false);
        assert_eq!(f.text(), "féria.png");
        f.erase(true);
        assert_eq!(f.text(), "fériapng");
    }

    #[test]
    fn andar_e_selecionar() {
        let mut f = Field::new("abc");
        f.go(1, false);
        assert_eq!(f.caret, 3);
        f.go(-2, true);
        assert_eq!(f.range(), (1, 3));
        f.go(-1, false);
        assert_eq!((f.caret, f.range()), (1, (1, 1)));
        f.go(isize::MIN, false);
        assert_eq!(f.caret, 0);
    }
}
