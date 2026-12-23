//! Network scope guard: a crawl that starts on a public site must never reach a private address.
//!
//! A crawled site controls its redirects, its sitemap URLs and its DNS records. Without this guard
//! it could send the crawler to `127.0.0.1`, a home router, or a cloud metadata service.
//!
//! The guard works on two levels:
//! - [`NetworkGuard::check_url`] rejects IP literals and local names before a request is sent.
//! - The DNS resolver from [`NetworkGuard::resolver`] only returns public addresses. The HTTP
//!   client connects to exactly these addresses, so a second DNS answer cannot change the target.
//!
//! Headless Chrome does not use this resolver. In a public crawl it can only connect through
//! [`crate::chrome_proxy`], which applies the same address rules.
//!
//! A crawl that starts on a private or local host keeps full access, so local development sites
//! still work.

use std::error::Error as StdError;
use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use thiserror::Error;
use tokio::sync::OnceCell;
use url::{Host, Url};

const START_HOST_LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);
const PROXY_ENV_KEYS: &[&str] = &[
    "HTTP_PROXY",
    "http_proxy",
    "HTTPS_PROXY",
    "https_proxy",
    "ALL_PROXY",
    "all_proxy",
];

type LookupFuture = Pin<Box<dyn Future<Output = io::Result<Vec<SocketAddr>>> + Send>>;
type LookupFn = dyn Fn(String) -> LookupFuture + Send + Sync;

/// A crawl that started on a public site tried to reach a private or local address.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("blocked: {host} is a private or local address, but this crawl started on a public site")]
pub struct BlockedAddress {
    pub host: String,
}

/// Return true when `ip` is a normal public internet address.
///
/// IPv6 forms that carry an IPv4 address (mapped, NAT64, 6to4) are judged by that IPv4 address.
#[must_use]
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    let is_reserved = a == 0 // "this network", includes 0.0.0.0
        || a >= 240 // reserved and broadcast
        || (a == 100 && (64..=127).contains(&b)) // CGNAT 100.64.0.0/10
        || (a == 192 && b == 0 && c == 0) // IETF protocol assignments
        || (a == 198 && (b == 18 || b == 19)); // benchmarking 198.18.0.0/15
    !(is_reserved
        || ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_documentation())
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    let seg = ip.segments();
    let embedded_v4 = |hi: u16, lo: u16| Ipv4Addr::from((u32::from(hi) << 16) | u32::from(lo));

    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_public_ipv4(mapped);
    }
    // ::/96 holds the unspecified address, loopback, and old IPv4-compatible addresses.
    if seg[..6].iter().all(|s| *s == 0) {
        return false;
    }
    if seg[0] == 0x0064 && seg[1] == 0xff9b {
        // NAT64: 64:ff9b::/96 carries a public IPv4 address, 64:ff9b:1::/48 is for local use.
        return seg[2..6].iter().all(|s| *s == 0) && is_public_ipv4(embedded_v4(seg[6], seg[7]));
    }
    if seg[0] == 0x2002 {
        return is_public_ipv4(embedded_v4(seg[1], seg[2])); // 6to4
    }
    // Only 2000::/3 is assigned as global unicast. This rejects fc00::/7, fe80::/10 and ff00::/8.
    if seg[0] & 0xe000 != 0x2000 {
        return false;
    }
    let is_teredo = seg[0] == 0x2001 && seg[1] == 0;
    let is_documentation = seg[0] == 0x2001 && seg[1] == 0x0db8;
    !(is_teredo || is_documentation)
}

fn is_local_name(domain: &str) -> bool {
    let name = domain.trim_end_matches('.').to_ascii_lowercase();
    name == "localhost" || name.ends_with(".localhost")
}

fn env_proxy_hosts() -> Vec<String> {
    let mut hosts: Vec<String> = PROXY_ENV_KEYS
        .iter()
        .filter_map(|key| std::env::var(key).ok())
        .filter_map(|raw| {
            let raw = raw.trim();
            let with_scheme = if raw.contains("://") {
                raw.to_owned()
            } else {
                format!("http://{raw}")
            };
            let url = Url::parse(&with_scheme).ok()?;
            Some(
                url.host_str()?
                    .trim_matches(['[', ']'])
                    .to_ascii_lowercase(),
            )
        })
        .collect();
    hosts.sort();
    hosts.dedup();
    hosts
}

fn system_lookup(host: String) -> LookupFuture {
    Box::pin(async move { Ok(tokio::net::lookup_host((host, 0)).await?.collect()) })
}

struct GuardInner {
    start_host: Option<Host<String>>,
    allows_private: OnceCell<bool>,
    lookup: Box<LookupFn>,
    is_public: fn(IpAddr) -> bool,
    /// Hosts from the proxy environment variables. The HTTP client itself must reach them, also
    /// when they are private. A crawled URL must not.
    proxy_hosts: Vec<String>,
}

/// Decides which addresses one crawl may reach, based on the start URL of that crawl.
#[derive(Clone)]
pub struct NetworkGuard {
    inner: Arc<GuardInner>,
}

impl NetworkGuard {
    /// Guard for a crawl that starts at `start_url`.
    ///
    /// Private addresses are allowed only when the start host itself is private or local.
    #[must_use]
    pub fn for_start_url(start_url: &Url) -> Self {
        Self::build(
            start_url.host().map(|h| h.to_owned()),
            Box::new(system_lookup),
            is_public_ip,
            env_proxy_hosts(),
        )
    }

    /// Guard for a crawl of the site at `start_url`, as typed by a person. Text that is not a valid
    /// start URL never allows private addresses.
    #[must_use]
    pub fn for_site(start_url: &str) -> Self {
        crate::normalize_start_url(start_url)
            .ok()
            .and_then(|url| Url::parse(&url).ok())
            .map_or_else(Self::public_only, |url| Self::for_start_url(&url))
    }

    /// Guard that never allows a private address.
    #[must_use]
    pub fn public_only() -> Self {
        Self::build(
            None,
            Box::new(system_lookup),
            is_public_ip,
            env_proxy_hosts(),
        )
    }

    fn build(
        start_host: Option<Host<String>>,
        lookup: Box<LookupFn>,
        is_public: fn(IpAddr) -> bool,
        proxy_hosts: Vec<String>,
    ) -> Self {
        Self {
            inner: Arc::new(GuardInner {
                start_host,
                allows_private: OnceCell::new(),
                lookup,
                is_public,
                proxy_hosts,
            }),
        }
    }

    /// Return true when the crawl started on a private or local host.
    pub async fn allows_private(&self) -> bool {
        let inner = &self.inner;
        let domain = match &inner.start_host {
            None => return false,
            Some(Host::Ipv4(ip)) => return !(inner.is_public)(IpAddr::V4(*ip)),
            Some(Host::Ipv6(ip)) => return !(inner.is_public)(IpAddr::V6(*ip)),
            Some(Host::Domain(domain)) if is_local_name(domain) => return true,
            Some(Host::Domain(domain)) => domain,
        };
        // A failed lookup is not stored, so a later request can still find a private start host.
        inner
            .allows_private
            .get_or_try_init(|| async {
                let lookup = (inner.lookup)(domain.clone());
                match tokio::time::timeout(START_HOST_LOOKUP_TIMEOUT, lookup).await {
                    Ok(Ok(addrs)) if !addrs.is_empty() => {
                        Ok(addrs.iter().all(|a| !(inner.is_public)(a.ip())))
                    }
                    _ => Err(()),
                }
            })
            .await
            .copied()
            .unwrap_or(false)
    }

    /// Reject a URL that names a private or local host. Call this before every request and for
    /// every redirect target. Host names are checked again when the client resolves them.
    pub async fn check_url(&self, url: &Url) -> Result<(), BlockedAddress> {
        let is_blocked = match url.host() {
            Some(Host::Ipv4(ip)) => !(self.inner.is_public)(IpAddr::V4(ip)),
            Some(Host::Ipv6(ip)) => !(self.inner.is_public)(IpAddr::V6(ip)),
            Some(Host::Domain(domain)) => is_local_name(domain) || self.is_proxy_host(domain),
            None => false,
        };
        if is_blocked && !self.allows_private().await {
            return Err(BlockedAddress {
                host: url.host_str().unwrap_or_default().to_owned(),
            });
        }
        Ok(())
    }

    /// DNS resolver for `reqwest` that only returns addresses this crawl may reach.
    #[must_use]
    pub fn resolver(&self) -> Arc<GuardedResolver> {
        Arc::new(GuardedResolver {
            guard: self.clone(),
        })
    }

    /// Resolve the host of `url` for one connection that may only reach public addresses.
    ///
    /// Connect to exactly these addresses. One private address in the answer rejects the host, and
    /// so does a failed lookup. This check never depends on the start URL of the crawl.
    pub(crate) async fn resolve_public(
        &self,
        url: &Url,
    ) -> Result<Vec<SocketAddr>, BlockedAddress> {
        let blocked = || BlockedAddress {
            host: url.host_str().unwrap_or_default().to_owned(),
        };
        let port = url.port_or_known_default().ok_or_else(blocked)?;
        let ips: Vec<IpAddr> = match url.host().ok_or_else(blocked)? {
            Host::Ipv4(ip) => vec![ip.into()],
            Host::Ipv6(ip) => vec![ip.into()],
            Host::Domain(domain) if is_local_name(domain) || self.is_proxy_host(domain) => {
                return Err(blocked());
            }
            Host::Domain(domain) => (self.inner.lookup)(domain.to_owned())
                .await
                .map_err(|_| blocked())?
                .iter()
                .map(SocketAddr::ip)
                .collect(),
        };
        if ips.is_empty() || !ips.iter().all(|ip| (self.inner.is_public)(*ip)) {
            return Err(blocked());
        }
        Ok(ips
            .into_iter()
            .map(|ip| SocketAddr::new(ip, port))
            .collect())
    }

    /// Return true when the environment names a proxy for outgoing requests.
    pub(crate) fn has_env_proxy(&self) -> bool {
        !self.inner.proxy_hosts.is_empty()
    }

    fn is_proxy_host(&self, domain: &str) -> bool {
        self.inner
            .proxy_hosts
            .iter()
            .any(|host| host.eq_ignore_ascii_case(domain))
    }

    async fn resolve_allowed(
        &self,
        host: String,
    ) -> Result<Vec<SocketAddr>, Box<dyn StdError + Send + Sync>> {
        let addrs = (self.inner.lookup)(host.clone()).await?;
        if addrs.is_empty() || self.is_proxy_host(&host) || self.allows_private().await {
            return Ok(addrs);
        }
        let public: Vec<SocketAddr> = addrs
            .into_iter()
            .filter(|addr| (self.inner.is_public)(addr.ip()))
            .collect();
        if public.is_empty() {
            return Err(Box::new(BlockedAddress { host }));
        }
        Ok(public)
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        start_url: &str,
        dns: &'static [(&'static str, &'static str)],
        is_public: fn(IpAddr) -> bool,
    ) -> Self {
        let start = Url::parse(start_url).expect("test start url");
        let lookup = move |host: String| -> LookupFuture {
            Box::pin(async move {
                let addrs: Vec<SocketAddr> = dns
                    .iter()
                    .filter(|(name, _)| *name == host)
                    .map(|(_, ip)| SocketAddr::new(ip.parse().expect("test ip"), 0))
                    .collect();
                if addrs.is_empty() {
                    return Err(io::Error::new(io::ErrorKind::NotFound, "no such test host"));
                }
                Ok(addrs)
            })
        };
        Self::build(
            start.host().map(|h| h.to_owned()),
            Box::new(lookup),
            is_public,
            Vec::new(),
        )
    }
}

/// Chrome `--host-resolver-rules` value that hides private and local hosts from Chrome.
///
/// This is only a second line of defense, because the rules see names and not DNS answers. Chrome
/// also applies them to the address of its own proxy, so `proxy_ip` must be excluded.
pub(crate) fn chrome_resolver_rules(proxy_ip: IpAddr) -> String {
    let mut rules: Vec<String> = private_host_patterns()
        .into_iter()
        .map(|pattern| format!("MAP {pattern} ~NOTFOUND"))
        .collect();
    rules.push(format!("EXCLUDE {proxy_ip}"));
    rules.join(" , ")
}

/// Host patterns for the private and local ranges in Chrome `MAP` rule syntax.
fn private_host_patterns() -> Vec<String> {
    let mut patterns: Vec<String> = [
        "localhost",
        "*.localhost",
        "metadata.google.internal",
        "*.internal",
        "0.*.*.*",
        "10.*.*.*",
        "127.*.*.*",
        "169.254.*.*",
        "192.0.0.*",
        "192.0.2.*",
        "192.168.*.*",
        "198.18.*",
        "198.19.*",
        "198.51.100.*",
        "203.0.113.*",
        "::*",
        "64:ff9b:*",
        "2001::*",
        "2001:0:*",
        "2001:db8:*",
        "2002:*",
        "fc*:*",
        "fd*:*",
        "fe8*:*",
        "fe9*:*",
        "fea*:*",
        "feb*:*",
        "fec0:*",
        "ff*:*",
    ]
    .iter()
    .map(|p| (*p).to_owned())
    .collect();
    patterns.extend((16..=31).map(|b| format!("172.{b}.*.*")));
    patterns.extend((64..=127).map(|b| format!("100.{b}.*.*")));
    patterns
}

/// DNS resolver that drops private addresses for a public crawl.
pub struct GuardedResolver {
    guard: NetworkGuard,
}

impl Resolve for GuardedResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let guard = self.guard.clone();
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addrs = guard.resolve_allowed(host).await?;
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

/// Find a [`BlockedAddress`] in the source chain of an HTTP client error.
pub(crate) fn find_blocked_address(err: &(dyn StdError + 'static)) -> Option<BlockedAddress> {
    let mut current = Some(err);
    while let Some(e) = current {
        if let Some(blocked) = e.downcast_ref::<BlockedAddress>() {
            return Some(blocked.clone());
        }
        current = e.source();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(raw: &str) -> IpAddr {
        raw.parse().expect("ip")
    }

    fn url(raw: &str) -> Url {
        Url::parse(raw).expect("url")
    }

    #[test]
    fn classifies_private_and_special_ranges_as_not_public() {
        for raw in [
            "0.0.0.0",
            "10.0.0.1",
            "100.64.0.0",
            "100.127.255.254",
            "127.0.0.1",
            "127.255.0.9",
            "169.254.169.254",
            "172.16.0.1",
            "172.31.255.255",
            "192.0.0.8",
            "192.0.2.1",
            "192.168.1.1",
            "198.18.0.1",
            "198.51.100.7",
            "203.0.113.7",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::7f00:1",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
            "2001:db8::1",
            "2001::1",
        ] {
            assert!(!is_public_ip(ip(raw)), "{raw} must not be public");
        }
    }

    #[test]
    fn classifies_normal_internet_addresses_as_public() {
        for raw in [
            "1.1.1.1",
            "8.8.8.8",
            "100.63.255.255",
            "100.128.0.1",
            "172.15.0.1",
            "172.32.0.1",
            "192.169.0.1",
            "198.20.0.1",
            "2606:4700:4700::1111",
            "2a00:1450:4001:81b::200e",
        ] {
            assert!(is_public_ip(ip(raw)), "{raw} must be public");
        }
    }

    #[test]
    fn judges_ipv6_forms_with_an_embedded_ipv4_address_by_that_address() {
        for raw in [
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "::ffff:10.0.0.1",
            "::ffff:192.168.0.1",
            "::ffff:100.64.0.0",
            "64:ff9b::7f00:1",
            "64:ff9b::a9fe:a9fe",
            "64:ff9b:1::808:808",
            "2002:7f00:1::",
            "2002:a00:1::",
        ] {
            assert!(!is_public_ip(ip(raw)), "{raw} must not be public");
        }
        for raw in ["::ffff:8.8.8.8", "64:ff9b::808:808", "2002:808:808::"] {
            assert!(is_public_ip(ip(raw)), "{raw} must be public");
        }
    }

    #[tokio::test]
    async fn public_start_blocks_private_literals_and_local_names() {
        let guard = NetworkGuard::for_test(
            "https://site.test/",
            &[("site.test", "8.8.8.8")],
            is_public_ip,
        );
        assert!(!guard.allows_private().await);
        for raw in [
            "http://127.0.0.1/",
            "http://127.1/",
            "http://2130706433/",
            "http://0x7f.0.0.1/",
            "http://10.1.2.3/",
            "http://192.168.0.1/admin",
            "http://169.254.169.254/latest/meta-data/",
            "http://100.127.255.253/",
            "http://0.0.0.0/",
            "http://[::1]/",
            "http://[::ffff:169.254.169.254]/",
            "http://[fe80::1]/",
            "http://[fd00::1]/",
            "http://localhost:8080/",
            "http://LOCALHOST./",
            "http://app.localhost/",
        ] {
            assert!(
                guard.check_url(&url(raw)).await.is_err(),
                "{raw} must be blocked"
            );
        }
        for raw in [
            "https://8.8.4.4/",
            "https://site.test/page",
            "https://other.test/",
        ] {
            assert!(guard.check_url(&url(raw)).await.is_ok(), "{raw} must pass");
        }
    }

    #[tokio::test]
    async fn private_start_keeps_access_to_private_hosts() {
        for start in [
            "http://localhost:3000/",
            "http://shop.localhost/",
            "http://127.0.0.1:8080/",
            "http://192.168.1.20/",
            "http://[::1]:3000/",
            "http://[::ffff:10.0.0.5]/",
            "http://dev.test/",
        ] {
            let guard = NetworkGuard::for_test(start, &[("dev.test", "10.0.0.5")], is_public_ip);
            assert!(guard.allows_private().await, "{start} is a private start");
            assert!(
                guard
                    .check_url(&url("http://127.0.0.1:9000/"))
                    .await
                    .is_ok()
            );
            assert!(guard.check_url(&url("http://192.168.1.21/")).await.is_ok());
            assert!(guard.resolve_allowed("dev.test".into()).await.is_ok());
        }
    }

    #[tokio::test]
    async fn resolver_drops_private_answers_for_a_public_start() {
        const DNS: &[(&str, &str)] = &[
            ("site.test", "8.8.8.8"),
            ("rebind.test", "127.0.0.1"),
            ("rebind.test", "::1"),
            ("mixed.test", "10.0.0.5"),
            ("mixed.test", "9.9.9.9"),
        ];
        let guard = NetworkGuard::for_test("https://site.test/", DNS, is_public_ip);

        let err = guard
            .resolve_allowed("rebind.test".into())
            .await
            .expect_err("only private answers");
        assert_eq!(
            find_blocked_address(err.as_ref()),
            Some(BlockedAddress {
                host: "rebind.test".into()
            })
        );

        let mixed = guard
            .resolve_allowed("mixed.test".into())
            .await
            .expect("one public answer");
        assert_eq!(mixed, vec![SocketAddr::new(ip("9.9.9.9"), 0)]);
    }

    #[tokio::test]
    async fn a_start_host_with_one_public_answer_counts_as_public() {
        const DNS: &[(&str, &str)] = &[("mixed.test", "10.0.0.5"), ("mixed.test", "9.9.9.9")];
        let guard = NetworkGuard::for_test("https://mixed.test/", DNS, is_public_ip);
        assert!(!guard.allows_private().await);
        assert!(guard.check_url(&url("http://10.0.0.5/")).await.is_err());
    }

    #[tokio::test]
    async fn unresolvable_or_missing_start_host_never_allows_private_addresses() {
        let unknown = NetworkGuard::for_test("https://unknown.test/", &[], is_public_ip);
        assert!(!unknown.allows_private().await);
        assert!(!NetworkGuard::public_only().allows_private().await);
    }

    #[tokio::test]
    async fn proxy_host_stays_reachable_for_the_client_but_not_for_crawled_urls() {
        let guard = NetworkGuard::build(
            Some(Host::Ipv4(Ipv4Addr::new(8, 8, 8, 8))),
            Box::new(|_| Box::pin(async { Ok(vec![SocketAddr::from(([10, 0, 0, 9], 0))]) })),
            is_public_ip,
            vec!["proxy.corp.test".into()],
        );
        assert!(
            guard
                .resolve_allowed("proxy.corp.test".into())
                .await
                .is_ok()
        );
        assert!(
            guard
                .resolve_allowed("other.corp.test".into())
                .await
                .is_err()
        );
        assert!(
            guard
                .check_url(&url("http://proxy.corp.test/"))
                .await
                .is_err()
        );
        assert!(guard.has_env_proxy());
        assert!(
            guard
                .resolve_public(&url("http://proxy.corp.test/"))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn resolve_public_pins_public_answers_and_rejects_everything_else() {
        const DNS: &[(&str, &str)] = &[
            ("site.test", "8.8.8.8"),
            ("site.test", "2606:4700:4700::1111"),
            ("rebind.test", "169.254.169.254"),
            ("mixed.test", "9.9.9.9"),
            ("mixed.test", "10.0.0.5"),
            ("mapped.test", "::ffff:127.0.0.1"),
        ];
        // The rule is the same for a private start, so a changed DNS answer cannot turn it off.
        for start in ["https://site.test/", "http://127.0.0.1/"] {
            let guard = NetworkGuard::for_test(start, DNS, is_public_ip);
            assert_eq!(
                guard.resolve_public(&url("https://site.test/a")).await,
                Ok(vec![
                    SocketAddr::new(ip("8.8.8.8"), 443),
                    SocketAddr::new(ip("2606:4700:4700::1111"), 443),
                ])
            );
            assert_eq!(
                guard.resolve_public(&url("http://1.1.1.1:8080/")).await,
                Ok(vec![SocketAddr::new(ip("1.1.1.1"), 8080)])
            );
            for raw in [
                "http://rebind.test/",
                "http://mixed.test/",
                "http://mapped.test/",
                "http://unknown.test/",
                "http://localhost/",
                "http://app.localhost./",
                "http://2130706433/",
                "http://[::1]/",
                "http://[::ffff:10.0.0.1]/",
            ] {
                assert!(guard.resolve_public(&url(raw)).await.is_err(), "{raw}");
            }
        }
    }

    #[test]
    fn chrome_rules_cover_the_private_ranges_and_keep_the_proxy_reachable() {
        let rules = chrome_resolver_rules(ip("127.0.0.1"));
        for pattern in [
            "localhost",
            "metadata.google.internal",
            "*.internal",
            "127.*.*.*",
            "172.31.*.*",
            "100.127.*.*",
            "192.0.0.*",
            "192.0.2.*",
            "198.18.*",
            "198.19.*",
            "198.51.100.*",
            "203.0.113.*",
            "::*",
            "2001::*",
            "2001:0:*",
            "2002:*",
            "fec0:*",
            "ff*:*",
        ] {
            let rule = format!("MAP {pattern} ~NOTFOUND");
            assert!(rules.split(" , ").any(|r| r == rule), "missing: {rule}");
        }
        assert!(rules.ends_with(" , EXCLUDE 127.0.0.1"));
        assert_eq!(rules.matches("EXCLUDE").count(), 1);
    }
}
