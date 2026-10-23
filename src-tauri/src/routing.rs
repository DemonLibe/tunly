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
    /// Мусор не отбрасывается молча: ошибка указывает на конкретную строку.
    pub fn normalized(self) -> Result<Self, String> {
        Ok(Self {
            domains: dedup(
                self.domains
                    .iter()
                    .filter_map(|d| normalize_domain(d))
                    .collect(),
            ),
            ips: dedup(
                self.ips
                    .iter()
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .map(normalize_ip)
                    .collect::<Result<_, _>>()?,
            ),
            apps: dedup(
                self.apps
                    .iter()
                    .map(|a| a.trim().to_string())
                    .filter(|a| !a.is_empty())
                    .collect(),
            ),
            iplist_groups: {
                let mut groups: Vec<String> = self
                    .iplist_groups
                    .iter()
                    .map(|g| g.trim().to_lowercase())
                    .filter(|g| !g.is_empty())
                    .collect();
                if let Some(bad) = groups.iter().find(|g| {
                    !g.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                }) {
                    return Err(format!("«{bad}» — некорректное имя группы iplist"));
                }
                // Порядок не важен, а от него зависит тег rule-set'а в кэше.
                groups.sort();
                dedup(groups)
            },
            ..self
        })
    }
}

/// `https://www.YouTube.com/watch` → `www.youtube.com`, `*.example.com` → `example.com`.
fn normalize_domain(input: &str) -> Option<String> {
    let s = input.trim().to_lowercase();
    let s = s.split_once("://").map(|(_, rest)| rest).unwrap_or(&s);
    let s = s.split(['/', '?', '#']).next().unwrap_or("");
    let s = s
        .trim_start_matches("*.")
        .trim_start_matches('.')
        .trim_end_matches('.');
    let s = s.rsplit_once(':').map(|(h, _)| h).unwrap_or(s);
    (!s.is_empty()).then(|| s.to_string())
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
        .unwrap();
        assert_eq!(
            r.domains,
            vec!["www.youtube.com", "example.com", "host.local"]
        );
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
        .unwrap();
        assert_eq!(r.iplist_groups, vec!["discord", "youtube"]);
        let bad = RoutingSettings {
            iplist_groups: vec!["you&tube".into()],
            ..Default::default()
        };
        assert!(bad.normalized().is_err());
    }

    #[test]
    fn rejects_bad_ip() {
        let r = RoutingSettings {
            ips: vec!["10.0.0.0/33".into()],
            ..Default::default()
        };
        assert!(r.normalized().unwrap_err().contains("маска"));
    }
}
