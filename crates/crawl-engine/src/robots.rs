use url::Url;

/// Parsed robots.txt rules for a host, per RFC 9309.
///
/// Holds only the rules of the group that matches our user agent.
#[derive(Clone, Debug, Default)]
pub struct RobotsPolicy {
    rules: Vec<RobotsRule>,
    pub crawl_delay_secs: Option<f64>,
    pub sitemaps: Vec<String>,
}

#[derive(Clone, Debug)]
struct RobotsRule {
    allow: bool,
    pattern: RobotsPattern,
}

/// One group: one or more `User-agent` lines and the rules below them.
#[derive(Default)]
struct RobotsGroup {
    agents: Vec<String>,
    rules: Vec<RobotsRule>,
    crawl_delay_secs: Option<f64>,
}

impl RobotsPolicy {
    /// Parse robots.txt and keep the rules that apply to `user_agent`.
    ///
    /// The most specific matching group wins. The `*` group applies only when no named group
    /// matches. Groups with the same name are combined. `Sitemap` lines belong to no group.
    pub fn parse(body: &str, user_agent: &str) -> Self {
        let mut sitemaps = Vec::new();
        let mut groups: Vec<RobotsGroup> = Vec::new();
        let mut last_line_was_agent = false;

        for raw_line in body.trim_start_matches('\u{feff}').split(['\n', '\r']) {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.trim();

            match key.trim().to_ascii_lowercase().as_str() {
                "sitemap" if !value.is_empty() => sitemaps.push(value.to_owned()),
                "user-agent" => {
                    if !last_line_was_agent {
                        groups.push(RobotsGroup::default());
                        last_line_was_agent = true;
                    }
                    if let Some(group) = groups.last_mut() {
                        group.agents.push(agent_token(value));
                    }
                }
                key @ ("allow" | "disallow") => {
                    last_line_was_agent = false;
                    // An empty value sets no limit. The group itself still counts as a match.
                    if let Some(group) = groups.last_mut()
                        && !value.is_empty()
                    {
                        group.rules.push(RobotsRule {
                            allow: key == "allow",
                            pattern: RobotsPattern::new(value),
                        });
                    }
                }
                "crawl-delay" => {
                    last_line_was_agent = false;
                    if let Some(group) = groups.last_mut()
                        && let Ok(secs) = value.parse::<f64>()
                        && secs.is_finite()
                        && secs >= 0.0
                    {
                        group.crawl_delay_secs = Some(secs);
                    }
                }
                // Unknown lines must not change how the known lines are read (RFC 9309, 2.2.4).
                _ => {}
            }
        }

        let ua_lower = user_agent.to_ascii_lowercase();
        let best = groups.iter().filter_map(|g| g.specificity(&ua_lower)).max();

        let mut policy = Self {
            sitemaps,
            ..Self::default()
        };
        for group in groups {
            if best.is_none() || group.specificity(&ua_lower) != best {
                continue;
            }
            policy.rules.extend(group.rules);
            policy.crawl_delay_secs = match (policy.crawl_delay_secs, group.crawl_delay_secs) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            };
        }
        policy
    }

    /// Policy for a host whose robots.txt cannot be read right now (RFC 9309, 2.3.1.4).
    pub fn disallow_all() -> Self {
        Self {
            rules: vec![RobotsRule {
                allow: false,
                pattern: RobotsPattern::new("/"),
            }],
            ..Self::default()
        }
    }

    /// The longest matching rule wins. `Allow` wins when both have the same length.
    pub fn is_allowed(&self, url: &Url) -> bool {
        if self.rules.is_empty() {
            return true;
        }
        let mut path = canonical_octets(url.path());
        if let Some(query) = url.query() {
            path.push('?');
            path.push_str(&canonical_octets(query));
        }
        self.rules
            .iter()
            .filter(|rule| rule.pattern.matches(&path))
            .map(|rule| (rule.pattern.octets, rule.allow))
            .max()
            .is_none_or(|(_, allow)| allow)
    }
}

impl RobotsGroup {
    /// How well this group matches: the length of the longest matching name, or 0 for `*`.
    fn specificity(&self, ua_lower: &str) -> Option<usize> {
        self.agents
            .iter()
            .filter_map(|agent| {
                if agent == "*" {
                    Some(0)
                } else if agent_matches(ua_lower, agent) {
                    Some(agent.len())
                } else {
                    None
                }
            })
            .max()
    }
}

/// Reduce a `User-agent` value to its lowercase name, without a version or a trailing `*`.
fn agent_token(value: &str) -> String {
    let name = value
        .trim()
        .split(|c: char| c.is_whitespace() || c == '/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if name == "*" {
        return name;
    }
    name.trim_end_matches('*').to_owned()
}

/// Return true when `agent` is the start of a product name in the user agent string.
fn agent_matches(ua_lower: &str, agent: &str) -> bool {
    !agent.is_empty() && product_names(ua_lower).any(|name| name.starts_with(agent))
}

/// Product names of a user agent string, without versions. Only the part before the first `(` has
/// names. The comment after it holds other words, for example the parts of a contact URL.
fn product_names(user_agent: &str) -> impl Iterator<Item = &str> {
    let products = user_agent.split('(').next().unwrap_or_default();
    products
        .split_whitespace()
        .filter_map(|product| product.split('/').next())
}

/// A path pattern where `*` matches any text and a final `$` marks the end of the path.
#[derive(Clone, Debug)]
struct RobotsPattern {
    /// The literal parts between the `*` wildcards. Never empty.
    segments: Vec<String>,
    anchored: bool,
    /// Pattern length, used to find the most specific rule.
    octets: usize,
}

impl RobotsPattern {
    fn new(raw: &str) -> Self {
        let (body, anchored) = match raw.strip_suffix('$') {
            Some(body) => (body, true),
            None => (raw, false),
        };
        let segments: Vec<String> = body.split('*').map(canonical_octets).collect();
        let octets = segments.iter().map(String::len).sum::<usize>() + segments.len() - 1
            + usize::from(anchored);
        Self {
            segments,
            anchored,
            octets,
        }
    }

    /// Match in linear time. Each part is taken at its first possible position, and the search
    /// never goes back, so many `*` in one rule cannot make it slow.
    fn matches(&self, path: &str) -> bool {
        let Some((first, rest)) = self.segments.split_first() else {
            return false;
        };
        let Some(mut tail) = path.strip_prefix(first.as_str()) else {
            return false;
        };
        let Some((last, middle)) = rest.split_last() else {
            return !self.anchored || tail.is_empty();
        };
        for segment in middle {
            let Some((_, after)) = tail.split_once(segment.as_str()) else {
                return false;
            };
            tail = after;
        }
        if self.anchored {
            tail.ends_with(last.as_str())
        } else {
            tail.contains(last.as_str())
        }
    }
}

/// Bring a path or a rule to one spelling, so `/ger%c3%a4te` and `/geräte` compare as equal.
///
/// Letters, digits and `-._~` are written plain. Everything a URL can hold in raw or escaped form
/// is written as uppercase `%XX`, also a literal `*` or `$`.
fn canonical_octets(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = (bytes[i] == b'%')
            .then(|| bytes.get(i + 1..i + 3))
            .flatten()
            .and_then(|hex| Some((hex_value(hex[0])? << 4) | hex_value(hex[1])?));
        let octet = escaped.unwrap_or(bytes[i]);
        let is_unreserved = octet.is_ascii_alphanumeric() || b"-._~".contains(&octet);
        if is_unreserved || (escaped.is_none() && b"/?:@!&(),;=+".contains(&octet)) {
            out.push(char::from(octet));
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push('%');
            out.push(char::from(HEX[usize::from(octet >> 4)]));
            out.push(char::from(HEX[usize::from(octet & 0x0F)]));
        }
        i += if escaped.is_some() { 3 } else { 1 };
    }
    out
}

fn hex_value(b: u8) -> Option<u8> {
    char::from(b)
        .to_digit(16)
        .and_then(|d| u8::try_from(d).ok())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    const UA: &str = "AnchorGeniusCrawl/0.4.1 (+https://anchorgenius.com/crawl)";

    fn allowed(policy: &RobotsPolicy, path: &str) -> bool {
        policy.is_allowed(&Url::parse(&format!("https://site.test{path}")).expect("url"))
    }

    fn star(rules: &str) -> RobotsPolicy {
        RobotsPolicy::parse(&format!("User-agent: *\n{rules}"), UA)
    }

    #[test]
    fn star_matches_any_text_in_path_and_query() {
        let policy = star("Disallow: /*?sort=\nDisallow: /shop/*/print\n");
        assert!(!allowed(&policy, "/shoes?sort=price"));
        assert!(!allowed(&policy, "/a/b/c?sort="));
        assert!(allowed(&policy, "/shoes?color=red&sort=price"));
        assert!(allowed(&policy, "/shoes"));
        assert!(!allowed(&policy, "/shop/shoes/print"));
        assert!(!allowed(&policy, "/shop/a/b/print-view"));
        assert!(allowed(&policy, "/shop/print"));
    }

    #[test]
    fn dollar_marks_the_end_of_the_path() {
        let policy = star("Disallow: /*.pdf$\nDisallow: /exact$\n");
        assert!(!allowed(&policy, "/files/report.pdf"));
        assert!(!allowed(&policy, "/a.pdf/b.pdf"));
        assert!(allowed(&policy, "/files/report.pdf?download=1"));
        assert!(allowed(&policy, "/files/report.pdfx"));
        assert!(!allowed(&policy, "/exact"));
        assert!(allowed(&policy, "/exact/"));
        // A `$` in the middle is a normal character.
        let middle = star("Disallow: /a$b\n");
        assert!(!allowed(&middle, "/a$b/c"));
        assert!(allowed(&middle, "/a"));
    }

    #[test]
    fn anchored_last_part_must_not_overlap_the_part_before_it() {
        let policy = star("Disallow: /aba*ba$\n");
        assert!(allowed(&policy, "/aba"));
        assert!(!allowed(&policy, "/ababa"));
    }

    #[test]
    fn longest_rule_wins_and_allow_wins_a_tie() {
        let policy = star("Disallow: /shop\nAllow: /shop/public\n");
        assert!(!allowed(&policy, "/shop/cart"));
        assert!(allowed(&policy, "/shop/public/a"));

        let tie = star("Disallow: /page\nAllow: /page\n");
        assert!(allowed(&tie, "/page"));

        let wildcard = star("Allow: /page\nDisallow: /*.htm\n");
        assert!(!allowed(&wildcard, "/page.htm"));

        let root_only = star("Allow: /$\nDisallow: /\n");
        assert!(allowed(&root_only, "/"));
        assert!(!allowed(&root_only, "/page"));
    }

    #[test]
    fn specific_group_replaces_the_star_group() {
        let body = "User-agent: *\nDisallow: /\nCrawl-delay: 9\n\n\
                    User-agent: AnchorGeniusCrawl\nDisallow: /private\n";
        let policy = RobotsPolicy::parse(body, UA);
        assert!(allowed(&policy, "/open"));
        assert!(!allowed(&policy, "/private/a"));
        assert_eq!(policy.crawl_delay_secs, None);

        let other = RobotsPolicy::parse(body, "OtherBot/1.0");
        assert!(!allowed(&other, "/open"));
        assert_eq!(other.crawl_delay_secs, Some(9.0));
    }

    #[test]
    fn star_rules_do_not_leak_into_the_specific_group() {
        let body = "User-agent: anchorgeniuscrawl\nDisallow: /a\n\nUser-agent: *\nDisallow: /b\n";
        let policy = RobotsPolicy::parse(body, UA);
        assert!(!allowed(&policy, "/a"));
        assert!(allowed(&policy, "/b"));
    }

    #[test]
    fn empty_disallow_in_the_specific_group_allows_everything() {
        let body = "User-agent: *\nDisallow: /\n\nUser-agent: AnchorGeniusCrawl\nDisallow:\n";
        let policy = RobotsPolicy::parse(body, UA);
        assert!(allowed(&policy, "/"));
        assert!(allowed(&policy, "/any/page"));
    }

    #[test]
    fn longest_agent_name_wins_and_equal_names_are_combined() {
        let body = "User-agent: AnchorGenius\nDisallow: /short\n\n\
                    User-agent: AnchorGeniusCrawl/2.0\nDisallow: /one\n\n\
                    User-agent: Googlebot\nDisallow: /google\n\n\
                    User-agent: ANCHORGENIUSCRAWL\nDisallow: /two\n";
        let policy = RobotsPolicy::parse(body, UA);
        assert!(allowed(&policy, "/short"));
        assert!(allowed(&policy, "/google"));
        assert!(!allowed(&policy, "/one"));
        assert!(!allowed(&policy, "/two"));
    }

    #[test]
    fn agent_names_match_only_at_the_start_of_a_name() {
        let body = "User-agent: *\nDisallow: /star\n\nUser-agent: geniuscrawl\nDisallow: /part\n\n\
                    User-agent:\nDisallow: /empty\n";
        let policy = RobotsPolicy::parse(body, UA);
        assert!(!allowed(&policy, "/star"));
        assert!(allowed(&policy, "/part"));
        assert!(allowed(&policy, "/empty"));
    }

    #[test]
    fn words_in_the_comment_or_version_of_our_name_are_not_agent_names() {
        for agent in [
            "com",
            "https",
            "anchorgenius.com",
            "crawl",
            "+https",
            "0.4.1",
            "(",
        ] {
            let body =
                format!("User-agent: *\nDisallow: /star\n\nUser-agent: {agent}\nDisallow: /\n");
            let policy = RobotsPolicy::parse(&body, UA);
            assert!(allowed(&policy, "/page"), "{agent} must not match");
            assert!(!allowed(&policy, "/star"), "{agent} must not replace `*`");
        }
        // Every product before the comment counts.
        let body = "User-agent: second\nDisallow: /\n";
        let policy = RobotsPolicy::parse(body, "First/1.0 Second/2.0 (+https://site.test)");
        assert!(!allowed(&policy, "/page"));
    }

    #[test]
    fn only_a_single_star_is_the_group_for_everyone() {
        assert_eq!(agent_token(" * "), "*");
        assert_eq!(agent_token("AnchorGenius*"), "anchorgenius");
        for agent in ["*bot", "*anchorgeniuscrawl", "**"] {
            let body = format!("User-agent: {agent}\nDisallow: /\n");
            assert!(allowed(&RobotsPolicy::parse(&body, UA), "/page"), "{agent}");
        }
    }

    #[test]
    fn several_agent_lines_share_one_group_and_unknown_lines_do_not_split_it() {
        let body = "User-agent: otherbot\nHost: site.test\nUser-agent: anchorgeniuscrawl\n\
                    Disallow: /shared\n";
        assert!(!allowed(&RobotsPolicy::parse(body, UA), "/shared"));
        assert!(!allowed(
            &RobotsPolicy::parse(body, "OtherBot/1.0"),
            "/shared"
        ));
    }

    #[test]
    fn sitemaps_are_collected_from_the_whole_file() {
        let body = "\u{feff}Sitemap: https://site.test/a.xml\nUser-agent: otherbot\nDisallow: /\n\
                    Sitemap: https://site.test/b.xml\r\nUser-agent: *\rAllow: /\r\
                    sitemap: https://site.test/c.xml";
        let policy = RobotsPolicy::parse(body, UA);
        assert_eq!(
            policy.sitemaps,
            vec![
                "https://site.test/a.xml",
                "https://site.test/b.xml",
                "https://site.test/c.xml"
            ]
        );
        assert!(allowed(&policy, "/x"));
    }

    #[test]
    fn escaped_and_plain_spellings_are_equal() {
        let policy = star("Disallow: /geräte\nDisallow: /%62az\nDisallow: /file-%2A.html\n");
        assert!(!allowed(&policy, "/geräte/1"));
        assert!(!allowed(&policy, "/ger%c3%a4te"));
        assert!(!allowed(&policy, "/baz"));
        assert!(!allowed(&policy, "/file-*.html"));
        assert!(allowed(&policy, "/file-1.html"));
        // An escaped slash is not a path separator.
        assert!(allowed(&star("Disallow: /a/b\n"), "/a%2Fb"));
    }

    #[test]
    fn disallow_all_blocks_every_path() {
        let policy = RobotsPolicy::disallow_all();
        assert!(!allowed(&policy, "/"));
        assert!(!allowed(&policy, "/page?x=1"));
        assert!(allowed(&RobotsPolicy::default(), "/"));
    }

    #[test]
    fn many_wildcards_stay_fast_on_long_paths() {
        let policy = star(&format!("Disallow: /{}b$\n", "*a".repeat(2_000)));
        let path = format!("/{}", "a".repeat(100_000));
        let started = Instant::now();
        assert!(allowed(&policy, &path));
        assert!(!allowed(&policy, &format!("{path}b")));
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "wildcard matching took {:?}",
            started.elapsed()
        );
    }
}
