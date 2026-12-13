use url::Url;

/// Parsed robots.txt rules for a host.
#[derive(Clone, Debug, Default)]
pub struct RobotsPolicy {
    allow_rules: Vec<String>,
    disallow_rules: Vec<String>,
    pub crawl_delay_secs: Option<f64>,
    pub sitemaps: Vec<String>,
}

impl RobotsPolicy {
    pub fn parse(body: &str, user_agent: &str) -> Self {
        let mut policy = Self::default();
        let ua_lower = user_agent.to_ascii_lowercase();
        let mut group_matches = false;
        let mut seen_rule_in_group = false;

        for raw_line in body.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim();

            if key == "sitemap" {
                if !value.is_empty() {
                    policy.sitemaps.push(value.to_owned());
                }
                continue;
            }

            if key == "user-agent" {
                if seen_rule_in_group {
                    group_matches = false;
                    seen_rule_in_group = false;
                }
                let target = value.to_ascii_lowercase();
                if target == "*" || ua_lower.contains(&target) {
                    group_matches = true;
                }
                continue;
            }

            seen_rule_in_group = true;
            if !group_matches {
                continue;
            }

            match key.as_str() {
                "disallow" if !value.is_empty() => policy.disallow_rules.push(value.to_owned()),
                "allow" if !value.is_empty() => policy.allow_rules.push(value.to_owned()),
                "crawl-delay" => {
                    if let Ok(secs) = value.parse::<f64>()
                        && secs.is_finite()
                        && secs >= 0.0
                    {
                        policy.crawl_delay_secs = Some(secs);
                    }
                }
                _ => {}
            }
        }

        policy
    }

    /// Longest-prefix Allow/Disallow match per standard robots.txt precedence.
    pub fn is_allowed(&self, url: &Url) -> bool {
        let mut path = url.path().to_owned();
        if let Some(q) = url.query() {
            path.push('?');
            path.push_str(q);
        }

        let longest_allow = self
            .allow_rules
            .iter()
            .filter(|rule| path.starts_with(rule.as_str()))
            .map(|r| r.len())
            .max()
            .unwrap_or(0);

        let longest_disallow = self
            .disallow_rules
            .iter()
            .filter(|rule| path.starts_with(rule.as_str()))
            .map(|r| r.len())
            .max()
            .unwrap_or(0);

        if longest_disallow == 0 {
            return true;
        }
        longest_allow >= longest_disallow
    }
}
