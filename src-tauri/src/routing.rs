//! Настройки раздельного туннелирования.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SplitMode {
    /// Весь трафик идёт через VPN, кроме перечисленного.
    #[default]
    Bypass,
    /// Через VPN идёт только перечисленное.
    Only,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct RoutingSettings {
    pub mode: SplitMode,
    /// Домены (вместе с поддоменами).
    pub domains: Vec<String>,
    /// IP-адреса и подсети.
    pub ips: Vec<String>,
    /// Имена процессов приложений, например `telegram.exe` или `firefox`.
    pub apps: Vec<String>,
    /// Пускать российские сайты напрямую (действует в режиме `Bypass`).
    pub direct_ru: bool,
    /// Группы списков iplist.opencck.org (`youtube`, `discord`, `messengers`…),
    /// которые всегда идут через VPN — в любом режиме.
    pub iplist_groups: Vec<String>,
}

impl RoutingSettings {
    /// Приводит введённые пользователем списки к виду, понятному sing-box.
    /// Ошибочные строки не мешают сохранить остальное: они пропускаются и
    /// возвращаются вторым значением, чтобы показать их пользователю.
    pub fn normalized(self) -> (Self, Vec<String>) {
        let mut rejected = Vec::new();
        let mut keep = |result: Result<String, String>| match result {
            Ok(v) => Some(v),
            Err(e) => {
                rejected.push(e);
                None
            }
        };
        let domains = dedup(
            self.domains
                .iter()
                .map(|d| d.trim())
                .filter(|d| !d.is_empty())
                .filter_map(|d| keep(normalize_domain(d)))
                .collect(),
        );
        let ips = dedup(
            self.ips
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .filter_map(|s| keep(normalize_ip(s)))
                .collect(),
        );
        let mut groups: Vec<String> = self
            .iplist_groups
            .iter()
            .map(|g| g.trim().to_lowercase())
            .filter(|g| !g.is_empty())
            .filter_map(|g| {
                keep(
                    if g.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                    {
                        Ok(g)
                    } else {
                        Err(format!("«{g}» — некорректное имя группы iplist"))
                    },
                )
            })
            .collect();
        // Порядок не важен, а от него зависит тег rule-set'а в кэше.
        groups.sort();
        let apps = dedup(
            self.apps
                .iter()
                .map(|a| a.trim().to_string())
                .filter(|a| !a.is_empty())
                .collect(),
        );
        (
            Self {
                domains,
                ips,
                apps,
                iplist_groups: dedup(groups),
                ..self
            },
            rejected,
        )
    }
}

/// `https://www.YouTube.com/watch` → `youtube.com`, `*.example.com` → `example.com`,
/// `пример.рф` → `xn--e1afmkfd.xn--p1ai` (sing-box сравнивает домены в punycode).
fn normalize_domain(input: &str) -> Result<String, String> {
    let s = input.trim().to_lowercase();
    let s = s.split_once("://").map(|(_, rest)| rest).unwrap_or(&s);
    let s = s.split(['/', '?', '#']).next().unwrap_or("");
    let s = s
        .trim_start_matches("*.")
        .trim_start_matches('.')
        .trim_end_matches('.');
    let s = s.rsplit_once(':').map(|(h, _)| h).unwrap_or(s);
    // Ссылки обычно копируют с «www.», а правило для www.site.com не покрыло
    // бы сам site.com и остальные его поддомены.
    let s = s
        .strip_prefix("www.")
        .filter(|r| r.contains('.'))
        .unwrap_or(s);
    let bad = || format!("«{}» — не похоже на адрес сайта", input.trim());
    match url::Host::parse(s) {
        Ok(url::Host::Domain(d)) if !d.is_empty() && !d.contains(' ') => Ok(d),
        _ => Err(bad()),
    }
}

fn normalize_ip(input: &str) -> Result<String, String> {
    let (addr, prefix) = match input.split_once('/') {
        Some((a, p)) => (a, Some(p)),
        None => (input, None),
    };
    let ip: IpAddr = addr
        .parse()
        .map_err(|_| format!("«{input}» — не IP-адрес и не подсеть"))?;
    let max = if ip.is_ipv4() { 32 } else { 128 };
    let prefix = match prefix {
        Some(p) => p
            .parse::<u8>()
            .ok()
            .filter(|p| *p <= max)
            .ok_or_else(|| format!("«{input}» — некорректная маска подсети"))?,
        None => max,
    };
    Ok(format!("{ip}/{prefix}"))
}

fn dedup(mut v: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    v.retain(|x| seen.insert(x.clone()));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_user_input() {
        let r = RoutingSettings {
            domains: vec![
                " https://www.YouTube.com/watch?v=1 ".into(),
                "*.example.com".into(),
                "example.com".into(),
                "".into(),
                "host.local:8080".into(),
            ],
            ips: vec!["10.0.0.0/8".into(), "1.1.1.1".into(), "2001:db8::1".into()],
            apps: vec![" Telegram.exe ".into(), "".into()],
            ..Default::default()
        }
        .normalized()
        .0;
        assert_eq!(r.domains, vec!["youtube.com", "example.com", "host.local"]);
        assert_eq!(r.ips, vec!["10.0.0.0/8", "1.1.1.1/32", "2001:db8::1/128"]);
        assert_eq!(r.apps, vec!["Telegram.exe"]);
        assert!(r.iplist_groups.is_empty());
    }

    #[test]
    fn iplist_groups_are_sorted_and_checked() {
        let r = RoutingSettings {
            iplist_groups: vec!["YouTube".into(), " discord ".into(), "youtube".into()],
            ..Default::default()
        }
        .normalized()
        .0;
        assert_eq!(r.iplist_groups, vec!["discord", "youtube"]);
        let (r, rejected) = RoutingSettings {
            iplist_groups: vec!["you&tube".into(), "ai".into()],
            ..Default::default()
        }
        .normalized();
        assert_eq!(r.iplist_groups, vec!["ai"]);
        assert_eq!(rejected.len(), 1);
    }

    #[test]
    fn bad_lines_are_skipped_not_blocking() {
        let (r, rejected) = RoutingSettings {
            domains: vec![
                "instagram.com".into(),
                "не сайт вообще".into(),
                "пример.рф".into(),
            ],
            ips: vec!["10.0.0.0/33".into(), "8.8.8.8".into()],
            ..Default::default()
        }
        .normalized();
        assert_eq!(r.domains, vec!["instagram.com", "xn--e1afmkfd.xn--p1ai"]);
        assert_eq!(r.ips, vec!["8.8.8.8/32"]);
        assert_eq!(rejected.len(), 2, "{rejected:?}");
        assert!(rejected.iter().any(|e| e.contains("маска")));
    }
}
