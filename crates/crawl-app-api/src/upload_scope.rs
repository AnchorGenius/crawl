//! Decides which stored pages may send their raw HTML to the cloud.
//!
//! A page inside the crawl scope can redirect to any other host. The body then belongs to that
//! other host, so the cloud gets the redirect details but not the HTML.

use std::collections::HashSet;

use url::{Host, Url};

/// Host names that belong to one crawl.
#[derive(Debug)]
pub(crate) struct UploadScope {
    hosts: HashSet<String>,
    /// Set when the crawl included subdomains of this host.
    subdomain_root: Option<String>,
}

impl UploadScope {
    /// `crawled_urls` are requested URLs (before redirects). The crawler only requests URLs inside
    /// its host scope, so these hosts are allowed.
    pub(crate) fn new<I>(start_url: &str, crawled_urls: I) -> Self
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        let start_host = scope_host(start_url);
        let mut hosts: HashSet<String> = crawled_urls
            .into_iter()
            .filter_map(|url| scope_host(url.as_ref()))
            .collect();
        // The stored run does not say if subdomains were included. A crawled subdomain proves it.
        let subdomain_root = start_host
            .clone()
            .filter(|root| hosts.iter().any(|host| is_subdomain(host, root)));
        hosts.extend(start_host);
        Self {
            hosts,
            subdomain_root,
        }
    }

    /// Return true when the page body at `final_url` belongs to the crawled site.
    pub(crate) fn contains(&self, final_url: &str) -> bool {
        scope_host(final_url).is_some_and(|host| {
            self.hosts.contains(&host)
                || self
                    .subdomain_root
                    .as_deref()
                    .is_some_and(|root| is_subdomain(&host, root))
        })
    }
}

/// Host name without `www.`, because the crawler treats both spellings as one site.
fn scope_host(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    let host = url.host_str()?;
    Some(host.strip_prefix("www.").unwrap_or(host).to_owned())
}

fn is_subdomain(host: &str, root: &str) -> bool {
    matches!(Host::parse(root), Ok(Host::Domain(_)))
        && host
            .strip_suffix(root)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_crawled_host_with_and_without_www() {
        let scope = UploadScope::new(
            "https://example.test/",
            ["https://example.test/", "https://www.example.test/a"],
        );
        for url in [
            "https://example.test/x",
            "http://www.example.test/x",
            "https://EXAMPLE.test:8443/x",
        ] {
            assert!(scope.contains(url), "{url}");
        }
        for url in [
            "https://other.test/",
            "https://notexample.test/",
            "https://example.test.evil.test/",
            "https://shop.example.test/",
            "http://127.0.0.1/",
            "http://169.254.169.254/latest/meta-data/",
            "http://[::1]/",
            "not a url",
            "",
        ] {
            assert!(!scope.contains(url), "{url}");
        }
    }

    #[test]
    fn a_crawled_subdomain_puts_all_subdomains_in_scope() {
        let scope = UploadScope::new(
            "https://www.example.test/",
            ["https://www.example.test/", "https://blog.example.test/"],
        );
        assert!(scope.contains("https://blog.example.test/post"));
        assert!(scope.contains("https://shop.example.test/"));
        assert!(!scope.contains("https://notexample.test/"));
    }

    #[test]
    fn local_crawls_stay_on_their_own_address() {
        let scope = UploadScope::new("http://192.168.1.10:3000/", ["http://192.168.1.10:3000/a"]);
        assert!(scope.contains("http://192.168.1.10:3000/b"));
        assert!(!scope.contains("http://192.168.1.11:3000/b"));
        assert!(!scope.contains("http://127.0.0.1:3000/"));
    }
}
