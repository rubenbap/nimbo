//! Tratamento dos ícones reais das apps. A extração em si é Win32 e vive em
//! `platform::load_icon`; aqui fica a parte que se testa em qualquer sistema.

/// Imagem BGRA com alfa pré-multiplicado, linhas de cima para baixo.
#[derive(Debug, Clone, PartialEq)]
pub struct IconImage {
    pub width: usize,
    pub height: usize,
    pub bgra: Vec<u8>,
}

impl IconImage {
    /// Converte os píxeis BGRA que o Windows devolve.
    pub fn from_bgra(width: usize, height: usize, mut px: Vec<u8>) -> Option<Self> {
        if width == 0 || height == 0 || px.len() != width * height * 4 {
            return None;
        }
        // Ícones antigos, sem canal alfa, chegam com alfa 0 em todo o lado.
        let no_alpha = px.chunks_exact(4).all(|p| p[3] == 0);
        if no_alpha && px.iter().all(|&b| b == 0) {
            return None; // imagem vazia
        }
        // Num pixel pré-multiplicado nenhuma cor pode ser maior que o alfa.
        let straight = !no_alpha
            && px
                .chunks_exact(4)
                .any(|p| p[0].max(p[1]).max(p[2]) > p[3]);

        for p in px.chunks_exact_mut(4) {
            if no_alpha {
                p[3] = 255;
            } else if straight {
                let a = p[3] as u16;
                for c in &mut p[..3] {
                    *c = ((*c as u16 * a + 127) / 255) as u8;
                }
            }
        }
        Some(Self { width, height, bgra: px }.crop_if_tiny())
    }

    /// Apps que só trazem ícones pequenos vêm perdidas numa tela de 256 px.
    /// Se o desenho ocupar menos de 60% da tela, recorta-a à volta dele.
    fn crop_if_tiny(self) -> Self {
        let (mut x0, mut y0, mut x1, mut y1) = (self.width, self.height, 0, 0);
        for (i, p) in self.bgra.chunks_exact(4).enumerate() {
            if p[3] > 8 {
                let (x, y) = (i % self.width, i / self.width);
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
        if x1 <= x0 || y1 <= y0 {
            return self;
        }
        let (w, h) = (x1 - x0, y1 - y0);
        let side = w.max(h);
        if side * 10 >= self.width.max(self.height) * 6 {
            return self;
        }
        // Quadrado com o desenho ao centro.
        let (ox, oy) = ((side - w) / 2, (side - h) / 2);
        let mut bgra = vec![0; side * side * 4];
        for y in 0..h {
            let src = ((y0 + y) * self.width + x0) * 4;
            let dst = ((oy + y) * side + ox) * 4;
            bgra[dst..dst + w * 4].copy_from_slice(&self.bgra[src..src + w * 4]);
        }
        Self { width: side, height: side, bgra }
    }
}

/// Recorta o logótipo do Windows do ícone do disco do sistema, onde aparece no
/// canto de cima à esquerda, a azul, sobre um disco cinzento.
pub fn windows_mark(disk: &IconImage) -> Option<IconImage> {
    let (w, h) = (disk.width, disk.height);
    let at = |x: usize, y: usize| &disk.bgra[(y * w + x) * 4..][..4];
    let blue = |p: &[u8]| p[3] > 0 && p[0] as i32 - p[2] as i32 > p[3] as i32 / 4;
    let all = || (0..h / 2).flat_map(|y| (0..w / 2).map(move |x| (x, y))).filter(|(x, y)| blue(at(*x, *y)));
    let (x0, x1) = (all().map(|p| p.0).min()?, all().map(|p| p.0).max()?);
    let (y0, y1) = (all().map(|p| p.1).min()?, all().map(|p| p.1).max()?);
    let (a, b) = (x1 - x0 + 1, y1 - y0 + 1);
    // Tem de ser um quadrado com tamanho que se veja, senão não é o logótipo.
    if a.min(b) < w / 8 || a.abs_diff(b) > 3 {
        return None;
    }
    // Uma folga à volta, para ficar do tamanho dos outros ícones.
    let gap = a.max(b) / 9;
    let side = a.max(b) + gap * 2;
    let mut bgra = vec![0; side * side * 4];
    for (x, y) in all() {
        let to = ((y - y0 + gap) * side + x - x0 + gap) * 4;
        bgra[to..to + 4].copy_from_slice(at(x, y));
    }
    Some(IconImage { width: side, height: side, bgra })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas(side: usize, x0: usize, y0: usize, w: usize, h: usize) -> Vec<u8> {
        let mut px = vec![0; side * side * 4];
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                px[(y * side + x) * 4..][..4].copy_from_slice(&[10, 20, 30, 255]);
            }
        }
        px
    }

    #[test]
    fn mantem_a_ordem_das_cores() {
        let i = IconImage::from_bgra(1, 1, vec![1, 2, 3, 255]).unwrap();
        assert_eq!(i.bgra, [1, 2, 3, 255]);
    }

    #[test]
    fn alfa_direto_e_premultiplicado() {
        let i = IconImage::from_bgra(1, 1, vec![255, 0, 0, 128]).unwrap();
        assert_eq!(i.bgra, [128, 0, 0, 128]);
    }

    #[test]
    fn alfa_ja_premultiplicado_nao_muda() {
        let i = IconImage::from_bgra(1, 1, vec![100, 50, 0, 128]).unwrap();
        assert_eq!(i.bgra, [100, 50, 0, 128]);
    }

    #[test]
    fn icone_antigo_sem_alfa_fica_opaco() {
        let i = IconImage::from_bgra(1, 1, vec![1, 2, 3, 0]).unwrap();
        assert_eq!(i.bgra, [1, 2, 3, 255]);
    }

    #[test]
    fn recusa_imagem_vazia_ou_com_tamanho_errado() {
        assert!(IconImage::from_bgra(2, 2, vec![0; 16]).is_none());
        assert!(IconImage::from_bgra(2, 2, vec![1; 15]).is_none());
        assert!(IconImage::from_bgra(0, 0, vec![]).is_none());
    }

    #[test]
    fn recorta_icone_pequeno_num_canto() {
        let i = IconImage::from_bgra(256, 256, canvas(256, 0, 0, 48, 32)).unwrap();
        assert_eq!((i.width, i.height), (48, 48));
        // 32 px de altura ao centro de 48: 8 linhas transparentes em cima.
        assert_eq!(i.bgra[(7 * 48) * 4 + 3], 0);
        assert_eq!(i.bgra[(8 * 48) * 4..][..4], [10, 20, 30, 255]);
    }

    #[test]
    fn tira_o_logotipo_do_disco() {
        // Disco cinzento com um quadrado azul no canto, e uma luz azul mais abaixo.
        let mut disk = IconImage { width: 64, height: 64, bgra: [90, 90, 90, 255].repeat(64 * 64) };
        let mut paint = |x0: usize, y0: usize, n: usize| {
            for y in y0..y0 + n {
                for x in x0..x0 + n {
                    disk.bgra[(y * 64 + x) * 4..][..4].copy_from_slice(&[230, 160, 30, 255]);
                }
            }
        };
        paint(2, 3, 18);
        paint(40, 50, 4);
        let m = windows_mark(&disk).unwrap();
        assert_eq!(m.width, 22);
        assert_eq!(m.bgra[..4], [0, 0, 0, 0]);
        assert_eq!(m.bgra[(2 * 22 + 2) * 4..][..4], [230, 160, 30, 255]);
        disk.bgra = [90, 90, 90, 255].repeat(64 * 64);
        assert!(windows_mark(&disk).is_none());
    }

    #[test]
    fn nao_recorta_icone_normal_com_margem() {
        let i = IconImage::from_bgra(256, 256, canvas(256, 20, 20, 216, 216)).unwrap();
        assert_eq!(i.width, 256);
    }
}
