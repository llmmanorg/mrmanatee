//! The checks that keep an arbitrary web page, or another machine, from
//! driving the local API. They follow llmman's conventions: loopback by
//! default, an access key for anything else, and Origin validation. They are
//! plain functions of the request headers so that they can be tested
//! directly.

use std::net::IpAddr;

use mrmanatee_core::ServerConfig;

/// True for `localhost`, `127.0.0.1`, `[::1]` and any other loopback address.
pub fn is_loopback_host(host: &str) -> bool {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Splits an authority (`host`, `host:port`, `[::1]:port`) into the host and
/// the optional port text.
fn split_authority(authority: &str) -> (&str, Option<&str>) {
    let a = authority.trim();
    if let Some(rest) = a.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let host = &a[..end + 2];
            let tail = &rest[end + 1..];
            return (host, tail.strip_prefix(':'));
        }
        return (a, None);
    }
    match a.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => (h, Some(p)),
        _ => (a, None),
    }
}

/// `*` matches any substring; everything else is literal and case blind.
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p = pattern.to_ascii_lowercase();
    let t = text.to_ascii_lowercase();
    let parts: Vec<&str> = p.split('*').collect();
    if parts.len() == 1 {
        return p == t;
    }
    let mut pos = 0usize;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if i == 0 {
            if !t.starts_with(part) {
                return false;
            }
            pos = part.len();
        } else if i == parts.len() - 1 {
            return t.len() >= pos + part.len() && t[pos..].ends_with(part);
        } else {
            match t[pos..].find(part) {
                Some(at) => pos += at + part.len(),
                None => return false,
            }
        }
    }
    true
}

/// Why a request was refused before it reached a handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Host header missing or not one this server answers to: a DNS
    /// rebinding attempt looks like this.
    BadHost,
    /// The request comes from a page on another origin.
    CrossSite,
    /// An access key is required and was not presented, or was wrong.
    NoKey,
    /// A state changing request that is not JSON.
    NotJson,
}

impl Refusal {
    pub fn status(self) -> u16 {
        match self {
            Refusal::BadHost | Refusal::CrossSite => 403,
            Refusal::NoKey => 401,
            Refusal::NotJson => 415,
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Refusal::BadHost => {
                "this Host name is not allowed; open the page by localhost, an IP address, \
                 or a name listed in server.allowed_hosts"
            }
            Refusal::CrossSite => "requests from other sites are not allowed",
            Refusal::NoKey => "an access key is required",
            Refusal::NotJson => "send a JSON body with Content-Type: application/json",
        }
    }
}

/// Host header validation against DNS rebinding. A request whose Host is an
/// IP address or a loopback name is accepted, since a page cannot make a
/// browser send an IP-literal Host for a name it controls. Any other name
/// must be listed in `server.allowed_hosts`.
pub fn check_host(host: Option<&str>, cfg: &ServerConfig) -> Result<(), Refusal> {
    let Some(host) = host else {
        return Err(Refusal::BadHost);
    };
    let (name, _port) = split_authority(host);
    if name.is_empty() {
        return Err(Refusal::BadHost);
    }
    if is_loopback_host(name) || name.trim_matches(['[', ']']).parse::<IpAddr>().is_ok() {
        return Ok(());
    }
    if cfg
        .allowed_hosts
        .iter()
        .any(|p| wildcard_match(p.trim(), name))
    {
        return Ok(());
    }
    Err(Refusal::BadHost)
}

/// Origin and Fetch Metadata validation against cross-site use. A browser
/// sends `Origin` on every cross-origin request and on same-origin writes;
/// it must name the same authority as the Host header, or be listed in
/// `server.allowed_origins`.
pub fn check_origin(
    origin: Option<&str>,
    sec_fetch_site: Option<&str>,
    host: Option<&str>,
    cfg: &ServerConfig,
) -> Result<(), Refusal> {
    if let Some(origin) = origin {
        let allowed = cfg
            .allowed_origins
            .iter()
            .any(|p| wildcard_match(p.trim(), origin));
        if !allowed {
            let authority = origin
                .split_once("://")
                .map(|(_, rest)| rest.trim_end_matches('/'));
            match (authority, host) {
                (Some(a), Some(h)) if a.eq_ignore_ascii_case(h.trim()) => {}
                _ => return Err(Refusal::CrossSite),
            }
        }
        return Ok(());
    }
    match sec_fetch_site {
        None | Some("same-origin") | Some("none") => Ok(()),
        Some(_) => Err(Refusal::CrossSite),
    }
}

/// Compares in time independent of where the strings differ.
pub fn keys_equal(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = (a.len() ^ b.len()) as u8;
    for i in 0..a.len().max(b.len()) {
        diff |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0);
    }
    diff == 0
}

/// The access key from `Authorization: Bearer <key>` or `x-api-key`.
pub fn presented_key<'a>(
    authorization: Option<&'a str>,
    x_api_key: Option<&'a str>,
) -> Option<&'a str> {
    if let Some(a) = authorization {
        let a = a.trim();
        if a.len() > 7 && a[..7].eq_ignore_ascii_case("bearer ") {
            return Some(a[7..].trim());
        }
    }
    x_api_key.map(str::trim)
}

pub fn check_key(
    required: Option<&str>,
    authorization: Option<&str>,
    x_api_key: Option<&str>,
) -> Result<(), Refusal> {
    let Some(required) = required else {
        return Ok(());
    };
    match presented_key(authorization, x_api_key) {
        Some(k) if keys_equal(k, required) => Ok(()),
        _ => Err(Refusal::NoKey),
    }
}

/// What a server may be started with: an address that is not loopback needs
/// an access key.
pub fn check_bind(bind: &str, access_key: Option<&str>) -> Result<(), String> {
    let host = bind.trim().trim_start_matches('[').trim_end_matches(']');
    let ip: IpAddr = if host.eq_ignore_ascii_case("localhost") {
        IpAddr::from([127, 0, 0, 1])
    } else {
        host.parse()
            .map_err(|_| format!("{bind:?} is not an IP address or localhost"))?
    };
    if !ip.is_loopback() && access_key.is_none_or(|k| k.is_empty()) {
        return Err(format!(
            "refusing to listen on {bind}: an address that is not loopback needs an access key \
             (set server.access_key, MRMANATEE_ACCESS_KEY or --access-key; `mrmanatee gen-key` makes one)"
        ));
    }
    Ok(())
}

/// A random access key: 32 hex digits from the operating system.
pub fn generate_key() -> Result<String, String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| e.to_string())?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> ServerConfig {
        ServerConfig::default()
    }

    #[test]
    fn loopback_names() {
        for h in [
            "localhost",
            "127.0.0.1",
            "127.9.9.9",
            "[::1]",
            "::1",
            "LOCALHOST",
        ] {
            assert!(is_loopback_host(h), "{h}");
        }
        for h in [
            "0.0.0.0",
            "192.168.1.4",
            "example.com",
            "evil.localhost.example",
        ] {
            assert!(!is_loopback_host(h), "{h}");
        }
    }

    #[test]
    fn host_accepts_loopback_and_ip_literals_only() {
        let c = cfg();
        for h in [
            "localhost:17480",
            "127.0.0.1:17480",
            "[::1]:17480",
            "192.168.1.4:8080",
            "localhost",
        ] {
            assert_eq!(check_host(Some(h), &c), Ok(()), "{h}");
        }
        for h in [
            "evil.example:17480",
            "attacker.com",
            "localhost.evil.com:17480",
            "",
        ] {
            assert_eq!(check_host(Some(h), &c), Err(Refusal::BadHost), "{h}");
        }
        assert_eq!(check_host(None, &c), Err(Refusal::BadHost));
    }

    #[test]
    fn host_allow_list_with_wildcards() {
        let c = ServerConfig {
            allowed_hosts: vec!["box.lan".into(), "*.home.arpa".into()],
            ..cfg()
        };
        assert_eq!(check_host(Some("box.lan:1"), &c), Ok(()));
        assert_eq!(check_host(Some("kitchen.home.arpa"), &c), Ok(()));
        assert_eq!(
            check_host(Some("box.lan.evil.com"), &c),
            Err(Refusal::BadHost)
        );
    }

    #[test]
    fn origin_must_match_host_or_be_listed() {
        let c = cfg();
        let host = Some("127.0.0.1:17480");
        assert_eq!(
            check_origin(Some("http://127.0.0.1:17480"), None, host, &c),
            Ok(())
        );
        assert_eq!(check_origin(None, None, host, &c), Ok(()));
        assert_eq!(check_origin(None, Some("same-origin"), host, &c), Ok(()));
        for o in [
            "http://evil.example",
            "http://localhost:17480",
            "null",
            "http://127.0.0.1:3000",
        ] {
            assert_eq!(
                check_origin(Some(o), None, host, &c),
                Err(Refusal::CrossSite),
                "{o}"
            );
        }
        assert_eq!(
            check_origin(None, Some("cross-site"), host, &c),
            Err(Refusal::CrossSite)
        );
        assert_eq!(
            check_origin(None, Some("same-site"), host, &c),
            Err(Refusal::CrossSite)
        );
        let c2 = ServerConfig {
            allowed_origins: vec!["https://*.example.org".into()],
            ..cfg()
        };
        assert_eq!(
            check_origin(Some("https://ui.example.org"), None, host, &c2),
            Ok(())
        );
    }

    #[test]
    fn keys() {
        assert_eq!(check_key(None, None, None), Ok(()));
        assert_eq!(check_key(Some("k"), None, None), Err(Refusal::NoKey));
        assert_eq!(check_key(Some("k"), Some("Bearer k"), None), Ok(()));
        assert_eq!(check_key(Some("k"), Some("bearer k"), None), Ok(()));
        assert_eq!(check_key(Some("k"), None, Some("k")), Ok(()));
        assert_eq!(
            check_key(Some("k"), Some("Bearer kk"), None),
            Err(Refusal::NoKey)
        );
        assert_eq!(
            check_key(Some("k"), Some("Basic k"), None),
            Err(Refusal::NoKey)
        );
    }

    #[test]
    fn non_loopback_bind_needs_a_key() {
        assert!(check_bind("127.0.0.1", None).is_ok());
        assert!(check_bind("localhost", None).is_ok());
        assert!(check_bind("::1", None).is_ok());
        assert!(check_bind("0.0.0.0", None).is_err());
        assert!(check_bind("192.168.1.4", Some("")).is_err());
        assert!(check_bind("0.0.0.0", Some("secret")).is_ok());
        assert!(check_bind("not an address", None).is_err());
    }

    #[test]
    fn generated_keys_differ() {
        let (a, b) = (generate_key().unwrap(), generate_key().unwrap());
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
    }
}
