//! Contas de calendário, sem nada de Windows.

pub const MONTHS: [&str; 12] =
    ["Janeiro", "Fevereiro", "Março", "Abril", "Maio", "Junho", "Julho", "Agosto", "Setembro", "Outubro", "Novembro", "Dezembro"];
/// A semana começa à segunda.
pub const DAYS: [&str; 7] = ["S", "T", "Q", "Q", "S", "S", "D"];

pub fn days_in(year: i32, month: u32) -> u32 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}
/// 0 é segunda-feira. (Fórmula de Sakamoto.)
pub fn weekday(year: i32, month: u32, day: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    let sunday = (y + y / 4 - y / 100 + y / 400 + T[month as usize - 1] + day as i32) % 7;
    ((sunday + 6) % 7) as u32
}
pub fn shift(year: i32, month: u32, by: i32) -> (i32, u32) {
    let n = year * 12 + month as i32 - 1 + by;
    (n.div_euclid(12), n.rem_euclid(12) as u32 + 1)
}
/// Seis semanas de sete dias: (dia, é deste mês).
pub fn grid(year: i32, month: u32) -> Vec<(u32, bool)> {
    let first = weekday(year, month, 1);
    let (py, pm) = shift(year, month, -1);
    let (before, n) = (days_in(py, pm), days_in(year, month));
    (0..42)
        .map(|i| match i {
            i if i < first => (before - first + 1 + i, false),
            i if i < first + n => (i - first + 1, true),
            i => (i - first - n + 1, false),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dias_e_semanas() {
        assert_eq!((days_in(2024, 2), days_in(2026, 2), days_in(2000, 2), days_in(1900, 2)), (29, 28, 29, 28));
        assert_eq!(weekday(2026, 12, 26), 5); // sábado
        assert_eq!(weekday(2027, 1, 1), 4); // sexta
        assert_eq!(weekday(2024, 2, 29), 3); // quinta
        assert_eq!(shift(2026, 12, 1), (2027, 1));
        assert_eq!(shift(2026, 1, -1), (2025, 12));
    }

    #[test]
    fn grelha_do_mes() {
        // Dezembro de 2026 começa numa terça.
        let g = grid(2026, 12);
        assert_eq!(g.len(), 42);
        assert_eq!(g[..3], [(30, false), (1, true), (2, true)]);
        assert_eq!(g[31..34], [(31, true), (1, false), (2, false)]);
    }
}
