//! O tempo que faz, do Open-Meteo (https://open-meteo.com, dados CC BY 4.0).
//! Com `weather = ""` na configuração, não há tempo nem internet. Só sai do computador o
//! nome dessa terra e, depois, as coordenadas dela.

#[derive(Clone, Debug, PartialEq)]
pub struct Weather {
    pub degrees: i32,
    pub symbol: &'static str,
    pub words: &'static str,
}

/// Os códigos são os da Organização Meteorológica Mundial.
pub fn describe(code: u32, day: bool) -> (&'static str, &'static str) {
    match code {
        0 if day => ("☀️", "Céu limpo"),
        0 => ("🌙", "Céu limpo"),
        1 | 2 if day => ("🌤️", "Poucas nuvens"),
        1 | 2 => ("☁️", "Poucas nuvens"),
        3 => ("☁️", "Nublado"),
        45 | 48 => ("🌫️", "Nevoeiro"),
        51..=57 => ("🌦️", "Chuvisco"),
        61..=67 | 80..=82 => ("🌧️", "Chuva"),
        71..=77 | 85 | 86 => ("❄️", "Neve"),
        95..=99 => ("⛈️", "Trovoada"),
        _ => ("🌡️", "Tempo"),
    }
}

pub fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[cfg(windows)]
mod net {
    use super::*;
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    use windows::core::{h, Result, HSTRING};
    use windows::Data::Json::JsonObject;
    use windows::Foundation::Uri;
    use windows::Web::Http::HttpClient;

    fn get(url: &str) -> Result<JsonObject> {
        let text = HttpClient::new()?.GetStringAsync(&Uri::CreateUri(&HSTRING::from(url))?)?.join()?;
        JsonObject::Parse(&text)
    }
    fn find(city: &str) -> Result<(f64, f64)> {
        let o = get(&format!("https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&language=pt&format=json", encode(city)))?;
        let place = o.GetNamedArray(h!("results"))?.GetObjectAt(0)?;
        Ok((place.GetNamedNumber(h!("latitude"))?, place.GetNamedNumber(h!("longitude"))?))
    }
    fn now((lat, lon): (f64, f64)) -> Result<Weather> {
        let o = get(&format!("https://api.open-meteo.com/v1/forecast?latitude={lat:.2}&longitude={lon:.2}&current=temperature_2m,weather_code,is_day"))?;
        let c = o.GetNamedObject(h!("current"))?;
        let (symbol, words) = describe(c.GetNamedNumber(h!("weather_code"))? as u32, c.GetNamedNumber(h!("is_day"))? > 0.5);
        Ok(Weather { degrees: c.GetNamedNumber(h!("temperature_2m"))?.round() as i32, symbol, words })
    }

    /// De meia em meia hora; se falhar, volta a tentar passados dois minutos.
    pub fn run(city: String, mut tell: impl FnMut(Weather) -> bool) {
        let _com = crate::platform::init_com_free();
        let mut place = None;
        loop {
            let mut wait = 120;
            if !crate::platform::AWAY.load(Ordering::Relaxed) {
                place = place.or_else(|| find(&city).ok());
                if let Some(w) = place.and_then(|p| now(p).ok()) {
                    if !tell(w) {
                        return;
                    }
                    wait = 1800;
                }
            }
            std::thread::sleep(Duration::from_secs(wait));
        }
    }
}
#[cfg(windows)]
pub use net::run;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codigos_e_enderecos() {
        assert_eq!(describe(0, true).1, "Céu limpo");
        assert_ne!(describe(0, true).0, describe(0, false).0);
        assert_eq!(describe(81, true).1, "Chuva");
        assert_eq!(describe(1234, true).1, "Tempo");
        assert_eq!(encode("Viana do Castelo"), "Viana%20do%20Castelo");
        assert_eq!(encode("Évora"), "%C3%89vora");
    }
}
