//! **Web**: what Friday finds and reads online, and which addresses she may open. A page's
//! address can carry data out, and a page can hold text written to trick the model, so the
//! rules here don't depend on what the model believes
//! (docs/decisions/0022-web-access-built-in.md).

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use anyhow::{Context, Result, bail};
use ipnet::{Ipv4Net, Ipv6Net};
use url::{Host, Url};

use crate::shared::named_enum;

/// The address of a page: http or https, without a user name or password. Two that differ
/// only in how they're written (`HTTP://Example.com` and `http://example.com/`) are equal.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WebAddress(Url);

const LONGEST_ADDRESS: usize = 2000;

impl WebAddress {
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        if text.len() > LONGEST_ADDRESS {
            bail!("the address is too long");
        }
        let url = Url::parse(text).with_context(|| format!("`{text}` is not a web address"))?;
        Self::new(url)
    }

    fn new(mut url: Url) -> Result<Self> {
        if !matches!(url.scheme(), "http" | "https") {
            bail!("only http and https addresses can be opened, not `{}:`", url.scheme());
        }
        if !url.username().is_empty() || url.password().is_some() {
            bail!("an address with a user name or password in it can't be opened");
        }
        // The part after `#` never leaves the browser, so it makes no difference here.
        url.set_fragment(None);
        Ok(Self(url))
    }

    /// Where a redirect or a link on this page leads.
    pub fn join(&self, link: &str) -> Result<Self> {
        Self::new(
            self.0
                .join(link)
                .context("it leads to something that isn't an address")?,
        )
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    pub fn url(&self) -> &Url {
        &self.0
    }

    /// The IP address, when that's what it was written with.
    pub fn ip(&self) -> Option<IpAddr> {
        match self.0.host()? {
            Host::Ipv4(ip) => Some(ip.into()),
            Host::Ipv6(ip) => Some(ip.into()),
            Host::Domain(_) => None,
        }
    }

    /// Whether it says by itself that it isn't on the public internet. One that doesn't may
    /// still lead inside, so what its name resolves to is checked with [`is_public`] as well.
    pub fn is_inside(&self) -> bool {
        const INSIDE: &[&str] = &["localhost", "local", "internal", "lan", "home", "home.arpa", "intranet"];
        match self.0.host() {
            Some(Host::Domain(name)) => {
                let name = name.trim_end_matches('.').to_ascii_lowercase();
                !name.contains('.')
                    || INSIDE
                        .iter()
                        .any(|end| name.strip_suffix(end).is_some_and(|rest| rest.ends_with('.')))
            }
            Some(_) => self.ip().is_some_and(|ip| !is_public(ip)),
            None => true,
        }
    }
}

impl fmt::Display for WebAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// IPv4 ranges that aren't the public internet (IANA's special-purpose registry, plus
/// multicast and reserved space).
const NOT_PUBLIC_V4: &[Ipv4Net] = &[
    v4(0, 0, 0, 0, 8),       // "this network"
    v4(10, 0, 0, 0, 8),      // private
    v4(100, 64, 0, 0, 10),   // carrier-grade NAT, which Tailscale uses
    v4(127, 0, 0, 0, 8),     // this computer
    v4(169, 254, 0, 0, 16),  // link-local
    v4(172, 16, 0, 0, 12),   // private
    v4(192, 0, 0, 0, 24),    // protocol assignments
    v4(192, 0, 2, 0, 24),    // documentation
    v4(192, 88, 99, 0, 24),  // old 6to4 relays
    v4(192, 168, 0, 0, 16),  // private
    v4(198, 18, 0, 0, 15),   // benchmarking
    v4(198, 51, 100, 0, 24), // documentation
    v4(203, 0, 113, 0, 24),  // documentation
    v4(224, 0, 0, 0, 4),     // multicast
    v4(240, 0, 0, 0, 4),     // reserved, and broadcast
];

/// All public IPv6 addresses are in here. Loopback, link-local, unique-local, multicast and
/// IPv4-mapped ones aren't.
const PUBLIC_V6: Ipv6Net = v6([0x2000, 0, 0, 0, 0, 0, 0, 0], 3);

/// Parts of [`PUBLIC_V6`] that aren't public after all, or that hide another address.
const NOT_PUBLIC_V6: &[Ipv6Net] = &[
    v6([0x2001, 0, 0, 0, 0, 0, 0, 0], 23),     // protocol assignments, Teredo
    v6([0x2001, 0xdb8, 0, 0, 0, 0, 0, 0], 32), // documentation
    v6([0x2002, 0, 0, 0, 0, 0, 0, 0], 16),     // 6to4: an IPv4 address inside
    v6([0x3fff, 0, 0, 0, 0, 0, 0, 0], 20),     // documentation
];

/// Networks without IPv4 reach IPv4 sites through this: the last 32 bits are the address.
const NAT64: Ipv6Net = v6([0x64, 0xff9b, 0, 0, 0, 0, 0, 0], 96);

const fn v4(a: u8, b: u8, c: u8, d: u8, prefix: u8) -> Ipv4Net {
    Ipv4Net::new_assert(Ipv4Addr::new(a, b, c, d), prefix)
}

const fn v6(s: [u16; 8], prefix: u8) -> Ipv6Net {
    let ip = Ipv6Addr::new(s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]);
    Ipv6Net::new_assert(ip, prefix)
}

/// Whether an address is on the public internet, and not this computer, the home network, a
/// VPN or something reserved.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => !NOT_PUBLIC_V4.iter().any(|range| range.contains(&ip)),
        IpAddr::V6(ip) if NAT64.contains(&ip) => {
            let [.., a, b, c, d] = ip.octets();
            is_public(Ipv4Addr::new(a, b, c, d).into())
        }
        IpAddr::V6(ip) => PUBLIC_V6.contains(&ip) && !NOT_PUBLIC_V6.iter().any(|range| range.contains(&ip)),
    }
}

/// The addresses someone wrote in a text, with or without `https://`.
pub fn addresses_in(text: &str) -> Vec<WebAddress> {
    text.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`' | '|'))
        // A Markdown link: `[news](https://example.com)`.
        .flat_map(|word| word.split("]("))
        .filter_map(address_in)
        .collect()
}

fn address_in(word: &str) -> Option<WebAddress> {
    let word = without_punctuation(word);
    if let Some(start) = word.find("https://").or_else(|| word.find("http://")) {
        return WebAddress::parse(&word[start..]).ok();
    }
    // `example.com/news`, as people write it.
    let host = word.split(['/', '?', '#']).next()?;
    let (name, end) = host.rsplit_once('.')?;
    let looks_like_a_site =
        !name.is_empty() && !host.contains('@') && end.len() >= 2 && end.chars().all(|c| c.is_ascii_alphabetic());
    looks_like_a_site
        .then(|| WebAddress::parse(&format!("https://{word}")).ok())
        .flatten()
}

/// Takes off what belongs to the sentence and not to the address.
fn without_punctuation(word: &str) -> &str {
    let mut word = word.trim_start_matches(['(', '[', '{', '\'', '“', '‘', '¿', '¡', '*', '_']);
    loop {
        let Some(last) = word.chars().last() else { return word };
        let part_of_sentence = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '”' | '’' | '*' | '…' | ']' | '}' => true,
            // Wikipedia has addresses that end in `(language)`.
            ')' => word.matches(')').count() > word.matches('(').count(),
            _ => false,
        };
        if !part_of_sentence {
            return word;
        }
        word = &word[..word.len() - last.len_utf8()];
    }
}

named_enum!(Recency {
    Day = "day",
    Week = "week",
    Month = "month",
    Year = "year",
});

/// What to search the web for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchQuery {
    text: String,
    /// Prefer news sites.
    pub news: bool,
    /// Only what was published within this time.
    pub within: Option<Recency>,
}

impl SearchQuery {
    pub fn new(text: &str, news: bool, within: Option<Recency>) -> Result<Self> {
        const LONGEST_QUERY: usize = 400;
        let text = text.trim();
        if text.is_empty() {
            bail!("there's nothing to search for");
        }
        if text.chars().count() > LONGEST_QUERY {
            bail!("the search is too long; use at most {LONGEST_QUERY} characters");
        }
        Ok(Self {
            text: text.to_string(),
            news,
            within,
        })
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

/// One page a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    pub title: String,
    pub address: WebAddress,
    /// The parts that match, in the page's words.
    pub excerpt: String,
    /// As the search service writes it.
    pub published: Option<String>,
}

/// A page as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// Where it was in the end, after any redirects.
    pub address: WebAddress,
    pub title: Option<String>,
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<String> {
        addresses_in(text).iter().map(WebAddress::to_string).collect()
    }

    #[test]
    fn only_plain_web_addresses() {
        assert_eq!(
            WebAddress::parse(" HTTP://Example.COM#top ").unwrap(),
            WebAddress::parse("http://example.com/").unwrap()
        );
        for bad in [
            "file:///etc/passwd",
            "ftp://example.com",
            "javascript:alert(1)",
            "https://me:secret@example.com",
            "example",
            "https://",
        ] {
            assert!(WebAddress::parse(bad).is_err(), "{bad}");
        }
        assert!(WebAddress::parse(&format!("https://example.com/{}", "a".repeat(3000))).is_err());
        let page = WebAddress::parse("https://example.com/a/b").unwrap();
        assert_eq!(page.join("../c?d=1").unwrap().as_str(), "https://example.com/c?d=1");
        assert!(page.join("file:///etc/passwd").is_err());
    }

    #[test]
    fn finds_what_the_user_wrote() {
        assert_eq!(found("Read https://example.com/a, please."), ["https://example.com/a"]);
        assert_eq!(found("what's on (example.com/news)?"), ["https://example.com/news"]);
        assert_eq!(
            found("[this](https://a.org/x) and <http://b.org>"),
            ["https://a.org/x", "http://b.org/"]
        );
        assert_eq!(
            found("https://en.wikipedia.org/wiki/Rust_(language)."),
            ["https://en.wikipedia.org/wiki/Rust_(language)"]
        );
        assert!(found("Meet me@example.com at 9.30, v1.2 or so... e.g. now").is_empty());
    }

    #[test]
    fn private_addresses_of_every_kind_are_not_public() {
        for ip in [
            "0.0.0.0",
            "10.1.2.3",
            "100.64.0.1",
            "100.127.255.254",
            "127.0.0.1",
            "127.9.9.9",
            "169.254.169.254",
            "172.16.0.1",
            "172.31.255.255",
            "192.0.0.1",
            "192.168.1.1",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:8.8.8.8",
            "::127.0.0.1",
            "64:ff9b::10.0.0.1",
            "64:ff9b:1::8.8.8.8",
            "fc00::1",
            "fd7a:115c:a1e0::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
            "2001::1",
            "2001:db8::1",
            "2002:7f00:1::",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "1.1.1.1",
            "100.63.255.255",
            "100.128.0.1",
            "172.32.0.1",
            "2606:4700:4700::1111",
            "64:ff9b::1.1.1.1",
        ] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn some_addresses_give_themselves_away() {
        for inside in [
            "http://localhost:8080/",
            "http://foo.localhost",
            "http://router/",
            "http://printer.local",
            "http://nas.home.arpa",
            "http://127.0.0.1",
            "http://2130706433/", // 127.0.0.1 as one number
            "http://0x7f.1/",
            "http://0177.0.0.1/",
            "http://[::1]/",
            "http://[::ffff:192.168.0.1]/",
        ] {
            assert!(WebAddress::parse(inside).unwrap().is_inside(), "{inside}");
        }
        for outside in ["https://example.com", "https://mylocal", "http://1.1.1.1"] {
            let address = WebAddress::parse(outside).unwrap();
            assert_eq!(address.is_inside(), outside == "https://mylocal", "{outside}");
        }
    }

    #[test]
    fn a_search_needs_words() {
        assert!(SearchQuery::new("  ", false, None).is_err());
        assert!(SearchQuery::new(&"a".repeat(401), false, None).is_err());
        assert_eq!(SearchQuery::new(" rust ", true, None).unwrap().text(), "rust");
    }
}
