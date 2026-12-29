//! Which addresses may be opened, and which ones a text mentions.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::LazyLock;

use regex::Regex;
use url::{Host, Url};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Only servers on the public internet.
    Public,
    /// Also this computer and the network it is in.
    Anywhere,
}

pub const LOCAL_ADDRESS: &str = "This address is on your own computer or network, and those are never opened.";

/// Check an address before connecting. Names are checked again when they are looked up,
/// because only then is it known where they lead (`fetch::PublicOnly`).
pub fn check(url: &Url, reach: Reach) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Only http and https addresses can be opened.".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Addresses with a user name or password in them are not opened.".into());
    }
    let local = match url.host() {
        None => return Err("This is not a complete web address.".into()),
        Some(Host::Ipv4(ip)) => !is_public(ip.into()),
        Some(Host::Ipv6(ip)) => !is_public(ip.into()),
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_lowercase();
            // Names without a dot, and endings that only exist inside a network.
            !name.contains('.')
                || ["localhost", "local", "internal", "lan", "home", "arpa", "intranet", "corp"]
                    .contains(&name.rsplit('.').next().unwrap_or_default())
        }
    };
    if local && reach == Reach::Public {
        return Err(LOCAL_ADDRESS.into());
    }
    Ok(())
}

/// Whether an address belongs to the public internet. When in doubt it does not.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    let special = ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_documentation()
        || a == 0
        || a >= 224 // multicast and reserved
        || (a == 100 && (64..128).contains(&b)) // shared by providers, also used by VPNs such as Tailscale
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 88 && c == 99)
        || (a == 198 && (b == 18 || b == 19));
    !special
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    let v4 = |hi: u16, lo: u16| Ipv4Addr::from((u32::from(hi) << 16) | u32::from(lo));
    match s {
        // An IPv4 address in IPv6 clothes.
        [0, 0, 0, 0, 0, 0xffff, hi, lo] | [0x64, 0xff9b, 0, 0, 0, 0, hi, lo] => is_public_v4(v4(hi, lo)),
        // 6to4 carries one as well. Teredo and other special ranges start with 2001:0 or 2001:1.
        [0x2002, hi, lo, ..] => is_public_v4(v4(hi, lo)),
        [0x2001, x, ..] => x >= 0x200 && x != 0xdb8,
        [0x3fff, x, ..] => x >= 0x1000, // documentation
        // Only 2000::/3 is in use on the public internet.
        [first, ..] => first & 0xe000 == 0x2000,
    }
}

/// The links in a text that start with `http://`, `https://` or `www.`.
pub fn links(text: &str) -> Vec<Url> {
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)\b(?:https?://|www\.)[^\s<>"`\]]+"#).expect("static regex"));
    distinct(LINK.find_iter(text).filter_map(|m| parse(trim_end(m.as_str()))))
}

/// Every address a text mentions, also just "example.com". It can contain things that are
/// not addresses, such as "main.rs", so use it only to look something up in.
pub fn mentioned(text: &str) -> Vec<Url> {
    static BARE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?:[\p{L}\p{N}-]+\.)+\p{L}{2,24}(?::\d+)?(?:[/?][^\s<>"`\]]*)?"#).expect("static regex")
    });
    let bare = BARE.find_iter(text).filter(|m| !text[..m.start()].ends_with(['@', '/', '.', ':']));
    distinct(links(text).into_iter().chain(bare.filter_map(|m| parse(trim_end(m.as_str())))))
}

/// Read an address; `https://` may be missing.
pub fn parse(raw: &str) -> Option<Url> {
    let raw = raw.trim().trim_matches(['<', '>', '"', '\'', '`']);
    let has_scheme = raw.split_once("://").is_some_and(|(s, _)| s.chars().all(|c| c.is_ascii_alphanumeric()));
    let mut url = Url::parse(&if has_scheme { raw.to_string() } else { format!("https://{raw}") }).ok()?;
    url.set_fragment(None);
    url.has_host().then_some(url)
}

/// Whether two addresses mean the same page, however they were written.
pub fn same(a: &Url, b: &Url) -> bool {
    key(a) == key(b)
}

pub fn key(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default().to_lowercase();
    let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
    format!("{}{port}{}{query}", host.trim_start_matches("www."), url.path().trim_end_matches('/'))
}

fn distinct(urls: impl Iterator<Item = Url>) -> Vec<Url> {
    let mut out: Vec<Url> = Vec::new();
    for url in urls {
        if !out.iter().any(|u| same(u, &url)) {
            out.push(url);
        }
    }
    out
}

/// Cut off the punctuation of the sentence around a link. A closing bracket belongs to the
/// link if it was opened in it, as in `…/Rust_(programming_language)`.
fn trim_end(link: &str) -> &str {
    let mut link = link;
    while let Some(last) = link.chars().last() {
        let extra = match last {
            ')' => link.matches(')').count() > link.matches('(').count(),
            '}' => link.matches('}').count() > link.matches('{').count(),
            c => ".,;:!?…*'’”»".contains(c),
        };
        if !extra {
            break;
        }
        link = &link[..link.len() - last.len_utf8()];
    }
    link
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allowed(raw: &str) -> bool {
        check(&Url::parse(raw).unwrap(), Reach::Public).is_ok()
    }

    #[test]
    fn only_public_web_addresses_are_allowed() {
        for ok in ["https://example.com/a?b=c", "http://8.8.8.8/", "https://[2606:4700:4700::1111]/", "https://сайт.рф/"] {
            assert!(allowed(ok), "{ok}");
        }
        for bad in [
            "http://localhost/", "http://LOCALHOST:18080/", "http://a.localhost/", "http://router/", "http://nas.local/",
            "http://127.0.0.1:18080/", "http://127.1/", "http://2130706433/", "http://0x7f.0.0.1/", "http://0177.0.0.1/",
            "http://0.0.0.0/", "http://10.1.2.3/", "http://172.16.0.1/", "http://192.168.1.1/", "http://169.254.169.254/",
            "http://100.100.100.100/", "http://224.0.0.1/", "http://255.255.255.255/", "http://198.18.0.1/",
            "http://[::1]/", "http://[::]/", "http://[::ffff:127.0.0.1]/", "http://[::ffff:c0a8:0101]/", "http://[fe80::1]/",
            "http://[fd00::1]/", "http://[64:ff9b::7f00:1]/", "http://[2002:7f00:1::]/", "http://[2001:db8::1]/",
            "http://localhost./", "http://printer.home.arpa/", "file:///etc/passwd", "ftp://example.com/",
            "https://user:pw@example.com/", "https://example.com@127.0.0.1/",
        ] {
            assert!(!allowed(bad), "{bad}");
        }
        assert!(check(&Url::parse("http://127.0.0.1:8888/").unwrap(), Reach::Anywhere).is_ok());
        assert!(check(&Url::parse("file:///etc/passwd").unwrap(), Reach::Anywhere).is_err());
    }

    #[test]
    fn links_are_found_without_the_text_around_them() {
        for (text, want) in [
            ("see https://example.com/a.", vec!["https://example.com/a"]),
            ("(https://en.wikipedia.org/wiki/Rust_(programming_language))", vec!["https://en.wikipedia.org/wiki/Rust_(programming_language)"]),
            ("[this](https://example.com/x), ok?", vec!["https://example.com/x"]),
            ("www.example.com and HTTP://Example.com/B?q=1#top!", vec!["https://www.example.com/", "http://example.com/B?q=1"]),
            ("Ce zici de „https://ro.wikipedia.org/wiki/București”?", vec!["https://ro.wikipedia.org/wiki/Bucure%C8%99ti"]),
            ("https://a.com https://a.com/", vec!["https://a.com/"]),
            ("no link in main.rs or a@b.com", vec![]),
        ] {
            assert_eq!(links(text).iter().map(Url::as_str).collect::<Vec<_>>(), want, "{text}");
        }
    }

    #[test]
    fn addresses_without_https_are_recognised_when_asked_for() {
        let has = |text: &str, url: &str| mentioned(text).iter().any(|u| same(u, &parse(url).unwrap()));
        assert!(has("What is on example.com?", "https://www.example.com/"));
        assert!(has("read blog.example.co.uk/post/1.", "http://blog.example.co.uk/post/1/"));
        assert!(!has("mail ana@example.com", "https://example.com"));
        assert!(!has("read example.com", "https://example.com/other"));
        assert!(!has("read example.com", "https://evil-example.com"));
    }
}
