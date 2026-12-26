//! Lê a bateria dos AirPods no anúncio Bluetooth que eles próprios difundem.
//! O formato não é oficial: foi descrito por projetos abertos como o OpenPods.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cell {
    pub level: f32,
    pub charging: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pods {
    pub name: String,
    pub left: Option<Cell>,
    pub right: Option<Cell>,
    /// Só se sabe a da caixa quando está aberta ou com um auricular lá dentro.
    pub case: Option<Cell>,
}

/// `data`: dados do fabricante Apple (0x004C), sem o identificador da empresa.
pub fn parse(data: &[u8]) -> Option<Pods> {
    if data.len() != 27 || data[0] != 0x07 || data[1] != 0x19 {
        return None;
    }
    let name = match data[3] {
        0x02 | 0x0f => "AirPods",
        0x13 => "AirPods 3",
        0x19 | 0x1b => "AirPods 4",
        0x0e => "AirPods Pro",
        0x14 | 0x24 => "AirPods Pro 2",
        0x27 => "AirPods Pro 3",
        0x0a | 0x1f => "AirPods Max",
        _ => "AirPods",
    };
    let cell = |n: u8, charging: bool| (n <= 10).then(|| Cell { level: n as f32 / 10.0, charging });
    let (high, low, charge) = (data[6] >> 4, data[6] & 15, data[7] >> 4);
    if name == "AirPods Max" {
        return Some(Pods { name: name.into(), left: cell(low, charge & 1 != 0), ..Default::default() });
    }
    // Quem difunde é um dos auriculares: conforme qual seja, os lados trocam.
    let flip = data[5] >> 4 & 2 == 0;
    let (left, right) = if flip { (high, low) } else { (low, high) };
    let (cl, cr) = if flip { (2, 1) } else { (1, 2) };
    Some(Pods {
        name: name.into(),
        left: cell(left, charge & cl != 0),
        right: cell(right, charge & cr != 0),
        case: cell(data[7] & 15, charge & 4 != 0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(status: u8, pods: u8, case: u8) -> Vec<u8> {
        let mut v = vec![0x07, 0x19, 0x01, 0x0e, 0x20, status, pods, case];
        v.resize(27, 0);
        v
    }

    #[test]
    fn le_os_dois_lados_e_a_caixa() {
        // Auricular principal: esquerdo a 90%, direito a 80%, caixa a 50% a carregar.
        let p = parse(&packet(0x20, 0x89, 0x45)).unwrap();
        assert_eq!(p.name, "AirPods Pro");
        assert_eq!(p.left, Some(Cell { level: 0.9, charging: false }));
        assert_eq!(p.right, Some(Cell { level: 0.8, charging: false }));
        assert_eq!(p.case, Some(Cell { level: 0.5, charging: true }));
    }

    #[test]
    fn troca_os_lados() {
        let p = parse(&packet(0x00, 0x89, 0x1f)).unwrap();
        assert_eq!(p.left.unwrap().level, 0.8);
        assert_eq!(p.right, Some(Cell { level: 0.9, charging: true }));
        assert_eq!(p.case, None);
    }

    #[test]
    fn ignora_outros_anuncios() {
        assert_eq!(parse(&[0x10, 0x05, 1, 2, 3]), None);
        assert_eq!(parse(&[]), None);
    }
}
