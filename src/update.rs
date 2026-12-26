//! Atualizações: lê a última versão publicada no GitHub, confirma que o que
//! descarregou é exatamente o que lá está, e entrega ao guarda para instalar.
//! Nada se descarrega sem se carregar em "Atualizar".

/// Onde se publicam os programas. Tem de ser público: a Nimbo não leva senhas.
pub const REPO: &str = "rubenbap/nimbo-releases";
pub const FILES: [&str; 3] = ["nimbo.exe", "nimbo-guard.exe", "nimbo-files.exe"];

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub sha256: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub assets: Vec<Asset>,
}

fn parts(v: &str) -> Option<[u32; 3]> {
    let mut n = v.trim().trim_start_matches('v').split('.').map(|p| p.parse().ok());
    let out = [n.next()??, n.next()??, n.next()??];
    n.next().is_none().then_some(out)
}
pub fn newer(there: &str, here: &str) -> bool {
    matches!((parts(there), parts(here)), (Some(a), Some(b)) if a > b)
}
/// Só do nosso repositório, e só com a impressão digital publicada.
pub fn valid(a: &Asset) -> bool {
    a.url.starts_with(&format!("https://github.com/{REPO}/releases/download/")) && a.sha256.len() == 64 && a.sha256.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn sha256(data: &[u8]) -> String {
    // As constantes são as partes decimais das raízes dos primeiros números primos.
    let primes: Vec<u64> = (2u64..).filter(|n| (2..*n).take_while(|d| d * d <= *n).all(|d| n % d != 0)).take(64).collect();
    // Raiz inteira de `n` elevada a `p`, por tentativas de bits: exata, sem vírgulas flutuantes.
    let root = |n: u128, p: u32| (0..42).rev().fold(0u128, |r, b| if (r | 1 << b).pow(p) <= n { r | 1 << b } else { r });
    let k: Vec<u32> = primes.iter().map(|p| root((*p as u128) << 96, 3) as u32).collect();
    let mut h: Vec<u32> = primes[..8].iter().map(|p| root((*p as u128) << 64, 2) as u32).collect();
    let mut tail = data[data.len() / 64 * 64..].to_vec();
    tail.push(0x80);
    while tail.len() % 64 != 56 {
        tail.push(0);
    }
    tail.extend((data.len() as u64 * 8).to_be_bytes());
    for block in data.chunks_exact(64).chain(tail.chunks_exact(64)) {
        let mut w = [0u32; 64];
        for (i, b) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..64 {
            let (a, b) = (w[i - 15], w[i - 2]);
            let s0 = a.rotate_right(7) ^ a.rotate_right(18) ^ (a >> 3);
            let s1 = b.rotate_right(17) ^ b.rotate_right(19) ^ (b >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v: Vec<u32> = h.clone();
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(k[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let t2 = s0.wrapping_add((v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]));
            v.rotate_right(1);
            v[4] = v[4].wrapping_add(t1);
            v[0] = t1.wrapping_add(t2);
        }
        h.iter_mut().zip(&v).for_each(|(h, v)| *h = h.wrapping_add(*v));
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

#[cfg(windows)]
mod net {
    use super::*;
    use windows::core::{h, Result, HSTRING};
    use windows::Data::Json::JsonObject;
    use windows::Foundation::Uri;
    use windows::Storage::Streams::DataReader;
    use windows::Web::Http::HttpClient;

    fn client() -> Result<HttpClient> {
        let c = HttpClient::new()?;
        // O GitHub recusa pedidos de quem não diz quem é.
        c.DefaultRequestHeaders()?.UserAgent()?.TryParseAdd(h!("Nimbo"))?;
        Ok(c)
    }
    /// A última versão, se for mais nova do que esta.
    pub fn check() -> Result<Option<Release>> {
        let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
        let text = client()?.GetStringAsync(&Uri::CreateUri(&HSTRING::from(url))?)?.join()?;
        let o = JsonObject::Parse(&text)?;
        let version = o.GetNamedString(h!("tag_name"))?.to_string().trim_start_matches('v').to_owned();
        if !newer(&version, env!("CARGO_PKG_VERSION")) {
            return Ok(None);
        }
        let list = o.GetNamedArray(h!("assets"))?;
        let mut assets = vec![];
        for i in 0..list.Size()? {
            let a = list.GetObjectAt(i)?;
            let get = |n: &HSTRING| a.GetNamedString(n).map(|s| s.to_string()).unwrap_or_default();
            assets.push(Asset {
                name: get(h!("name")),
                url: get(h!("browser_download_url")),
                sha256: get(h!("digest")).trim_start_matches("sha256:").to_lowercase(),
            });
        }
        assets.retain(|a| FILES.contains(&a.name.as_str()) && valid(a));
        Ok((assets.len() == FILES.len()).then_some(Release { version, assets }))
    }
    /// Descarrega, confirma e chama o guarda novo, que fecha esta e instala.
    pub fn install(r: &Release) -> std::result::Result<(), String> {
        let dir = dirs::data_local_dir().ok_or("sem pasta")?.join("nimbo").join("atualizar");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let get = |a: &Asset| -> Result<Vec<u8>> {
            let b = client()?.GetBufferAsync(&Uri::CreateUri(&HSTRING::from(&a.url))?)?.join()?;
            let mut v = vec![0u8; b.Length()? as usize];
            DataReader::FromBuffer(&b)?.ReadBytes(&mut v)?;
            Ok(v)
        };
        // Só se escreve o que já se confirmou.
        for a in &r.assets {
            let data = get(a).map_err(|e| e.message())?;
            if sha256(&data) != a.sha256 {
                return Err(format!("{} chegou diferente do publicado", a.name));
            }
            std::fs::write(dir.join(&a.name), data).map_err(|e| e.to_string())?;
        }
        std::process::Command::new(dir.join("nimbo-guard.exe")).arg("--install").spawn().map(|_| ()).map_err(|e| e.to_string())
    }
}
#[cfg(windows)]
pub use net::{check, install};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versoes() {
        assert!(newer("v0.5.0", "0.4.9") && newer("0.10.0", "0.9.0"));
        assert!(!newer("0.5.0", "0.5.0") && !newer("0.4.0", "0.5.0"));
        assert!(!newer("0.6", "0.5.0") && !newer("1.0.0-beta", "0.5.0") && !newer("", "0.5.0"));
    }

    #[test]
    fn impressao_digital() {
        assert_eq!(sha256(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(sha256(&[b'a'; 1_000_000]), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
    }

    #[test]
    fn so_do_nosso_repositorio() {
        let a = |url: String, sha: &str| Asset { name: "nimbo.exe".into(), url, sha256: sha.into() };
        let good = format!("https://github.com/{REPO}/releases/download/v1/nimbo.exe");
        assert!(valid(&a(good.clone(), &"a".repeat(64))));
        assert!(!valid(&a(good, "")));
        assert!(!valid(&a("https://exemplo.pt/nimbo.exe".into(), &"a".repeat(64))));
    }
}
