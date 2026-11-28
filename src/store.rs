/// The two explicitly allowed input classes in the Store panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreInput {
    Product(String),
    Direct(MicrosoftUrl),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicrosoftUrl {
    pub host: String,
    pub path: String,
}
const DIRECT_HOSTS: &[&str] = &[
    "download.microsoft.com",
    "dl.delivery.mp.microsoft.com",
    "delivery.mp.microsoft.com",
    "download.windowsupdate.com",
    "cdn.storeedgefd.dsx.mp.microsoft.com",
    "aka.ms",
];
fn split_https(value: &str) -> Result<(&str, &str), String> {
    if value.len() > 4096
        || !value.is_ascii()
        || value.bytes().any(|b| {
            b.is_ascii_control()
                || b.is_ascii_whitespace()
                || matches!(b, b'\\' | b'"' | b'<' | b'>')
        })
    {
        return Err(
            "O endereço é inválido, muito longo ou contém caracteres não permitidos.".into(),
        );
    }
    let rest = value
        .strip_prefix("https://")
        .ok_or("Use um link HTTPS da Microsoft.")?;
    let at = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(at);
    if host.is_empty()
        || host.len() > 253
        || !host.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && part.as_bytes()[0].is_ascii_alphanumeric()
                && part.as_bytes()[part.len() - 1].is_ascii_alphanumeric()
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return Err("O endereço deve usar o domínio oficial sem porta ou credenciais.".into());
    }
    Ok((host, path))
}
fn is_product(s: &str) -> bool {
    s.len() == 12 && s.bytes().next() == Some(b'9') && s.bytes().all(|b| b.is_ascii_alphanumeric())
}
impl MicrosoftUrl {
    pub fn parse(s: &str) -> Result<Self, String> {
        let (host, path) = split_https(s)?;
        let host = host.to_ascii_lowercase();
        if !DIRECT_HOSTS.iter().any(|base| {
            host == *base
                || (*base != "aka.ms" && host.strip_suffix(base).is_some_and(|p| p.ends_with('.')))
        }) {
            return Err("Este não é um domínio aprovado de download da Microsoft.".into());
        }
        let path = path.split('#').next().unwrap_or("");
        if !path.starts_with('/') || path.starts_with("//") || path == "/" {
            return Err(
                "Cole o endereço direto do arquivo Microsoft, não a página inicial.".into(),
            );
        }
        Ok(Self {
            host,
            path: path.into(),
        })
    }
    pub fn follow(&self, location: &str) -> Result<Self, String> {
        let url = if location.starts_with("//") {
            format!("https:{location}")
        } else if location.starts_with('/') {
            format!("https://{}{location}", self.host)
        } else {
            location.to_string()
        };
        Self::parse(&url)
    }
}
pub fn parse_input(value: &str) -> Result<StoreInput, String> {
    let value = value.trim();
    if is_product(value) {
        return Ok(StoreInput::Product(value.to_ascii_uppercase()));
    }
    let (host, path) = split_https(value)?;
    let host = host.to_ascii_lowercase();
    let bare = path.split(['?', '#']).next().unwrap_or("");
    let segments: Vec<&str> = bare.trim_matches('/').split('/').collect();
    let shape = match host.as_str() {
        "apps.microsoft.com" => matches!(
            segments.as_slice(),
            ["detail", _] | ["detail", _, _] | ["store", "detail", _] | ["store", "detail", _, _]
        ),
        "www.microsoft.com" | "microsoft.com" => matches!(
            segments.as_slice(),
            ["store", "productId", _]
                | ["store", "productid", _]
                | [_, "store", "productId", _]
                | [_, "store", "productid", _]
        ),
        _ => false,
    };
    if shape {
        return segments
            .last()
            .filter(|s| is_product(s))
            .map(|s| StoreInput::Product(s.to_ascii_uppercase()))
            .ok_or("Esse link não contém um Product ID compatível de 12 caracteres.".into());
    }
    MicrosoftUrl::parse(value).map(StoreInput::Direct)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn product_links_form_official_input_without_query_tracking() {
        for source in [
            "https://apps.microsoft.com/detail/9NSWSBXN8K03?hl=pt-BR",
            "https://apps.microsoft.com/detail/slug/9NSWSBXN8K03#etc",
            "https://apps.microsoft.com/store/detail/9NSWSBXN8K03",
            "https://www.microsoft.com/store/productId/9NSWSBXN8K03",
            "9nswsbxn8k03",
        ] {
            assert_eq!(
                parse_input(source),
                Ok(StoreInput::Product("9NSWSBXN8K03".into()))
            );
        }
    }
    #[test]
    fn only_https_and_label_bounded_microsoft_hosts() {
        for value in [
            "http://download.microsoft.com/test.msix",
            "https://download.microsoft.com.org/test.msix",
            "https://download.microsoft.com@evil.org/test.msix",
            "https://download.microsoft.com:443/test.msix",
            "https://mydownload.microsoft.com/test.msix",
            "https://download.microsoft.com\\test.msix",
            "https://127.0.0.1/test.msix",
        ] {
            assert!(parse_input(value).is_err(), "{value}");
        }
        assert!(matches!(
            parse_input("https://dl.delivery.mp.microsoft.com/filestreamingservice/file/a"),
            Ok(StoreInput::Direct(_))
        ));
    }
    #[test]
    fn redirects_revalidate_destination() {
        let url = MicrosoftUrl::parse("https://aka.ms/AppPackage").unwrap();
        assert!(url
            .follow("https://download.microsoft.com/a/b.msix")
            .is_ok());
        assert!(url.follow("//download.microsoft.com/a.msix").is_ok());
        assert!(url.follow("/a.msix").is_ok());
        assert!(url.follow("//127.0.0.1/a.msix").is_err());
        assert!(url.follow("http://download.microsoft.com/a.msix").is_err());
        assert!(url
            .follow("https://download.microsoft.com.evil.org/a.msix")
            .is_err());
    }
}
