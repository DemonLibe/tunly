//! Профили серверов и разбор ссылок импорта:
//! `vless://`, `wireguard://` / `wg://`, конфиги WireGuard (`[Interface]`)
//! и base64-подписки.

use std::collections::HashMap;

use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use base64::Engine;
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_id: Option<String>,
    pub server: Server,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "protocol", rename_all = "lowercase")]
pub enum Server {
    Vless(Vless),
    Wireguard(WireGuard),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Vless {
    pub host: String,
    pub port: u16,
    pub uuid: String,
    #[serde(default)]
    pub flow: Option<String>,
    pub security: Security,
    #[serde(default)]
    pub sni: Option<String>,
    #[serde(default)]
    pub fingerprint: Option<String>,
    #[serde(default)]
    pub alpn: Vec<String>,
    #[serde(default)]
    pub insecure: bool,
    /// Reality: публичный ключ сервера (`pbk`).
    #[serde(default)]
    pub public_key: Option<String>,
    /// Reality: short id (`sid`).
    #[serde(default)]
    pub short_id: Option<String>,
    pub transport: Transport,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    None,
    Tls,
    Reality,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(
    tag = "type",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum Transport {
    Tcp,
    Ws { path: String, host: Option<String> },
    Grpc { service_name: String },
    Httpupgrade { path: String, host: Option<String> },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WireGuard {
    pub host: String,
    pub port: u16,
    pub private_key: String,
    pub peer_public_key: String,
    #[serde(default)]
    pub pre_shared_key: Option<String>,
    /// Адреса интерфейса в CIDR-нотации.
    pub address: Vec<String>,
    pub allowed_ips: Vec<String>,
    #[serde(default)]
    pub mtu: Option<u32>,
    /// Поле `reserved` (используется, например, Cloudflare WARP).
    #[serde(default)]
    pub reserved: Option<Vec<u8>>,
    #[serde(default)]
    pub keepalive: Option<u16>,
}

/// Разбирает произвольный импортируемый текст: одну или несколько ссылок,
/// base64-подписку или конфиг WireGuard. Возвращает распознанные профили
/// и ошибки по строкам, которые распознать не удалось.
pub fn parse_import(text: &str) -> (Vec<Profile>, Vec<String>) {
    let text = text.trim().trim_start_matches('\u{feff}');
    if text.is_empty() {
        return (vec![], vec!["Пустой ввод".into()]);
    }
    if text.contains("[Interface]") {
        return match parse_wg_conf(text) {
            Ok(p) => (vec![p], vec![]),
            Err(e) => (vec![], vec![e]),
        };
    }
    if !text.contains("://") {
        if let Some(decoded) = decode_base64(text) {
            if decoded.contains("://") || decoded.contains("[Interface]") {
                return parse_import(&decoded);
            }
        }
        return (vec![], vec!["Не удалось распознать формат".into()]);
    }

    let mut profiles = Vec::new();
    let mut errors = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        match parse_link(line) {
            Ok(p) => profiles.push(p),
            Err(e) => errors.push(format!("{}: {e}", shorten(line))),
        }
    }
    (profiles, errors)
}

pub fn parse_link(link: &str) -> Result<Profile, String> {
    let scheme = link
        .split_once("://")
        .map(|(s, _)| s.to_ascii_lowercase())
        .ok_or("это не ссылка")?;
    match scheme.as_str() {
        "vless" => parse_vless(link),
        "wireguard" | "wg" => parse_wg_link(link),
        other => Err(format!("протокол {other}:// пока не поддерживается")),
    }
}

fn parse_vless(link: &str) -> Result<Profile, String> {
    let url = Url::parse(link).map_err(|e| format!("некорректная ссылка: {e}"))?;
    let uuid = decode(url.username());
    if uuid.is_empty() {
        return Err("нет UUID".into());
    }
    let host = url
        .host_str()
        .map(|h| h.trim_start_matches('[').trim_end_matches(']').to_string())
        .filter(|h| !h.is_empty())
        .ok_or("нет адреса сервера")?;
    let port = url.port().ok_or("нет порта")?;

    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let get = |key: &str| {
        query
            .get(key)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };

    let security = match get("security").as_deref() {
        None | Some("none") => Security::None,
        Some("tls") => Security::Tls,
        Some("reality") => Security::Reality,
        Some(other) => return Err(format!("security={other} не поддерживается")),
    };
    let public_key = get("pbk");
    if security == Security::Reality && public_key.is_none() {
        return Err("для Reality нужен публичный ключ (pbk)".into());
    }

    let transport = match get("type").as_deref().unwrap_or("tcp") {
        "tcp" | "raw" => Transport::Tcp,
        "ws" => Transport::Ws {
            path: get("path").unwrap_or_else(|| "/".into()),
            host: get("host"),
        },
        "grpc" => Transport::Grpc {
            service_name: get("serviceName").unwrap_or_default(),
        },
        "httpupgrade" => Transport::Httpupgrade {
            path: get("path").unwrap_or_else(|| "/".into()),
            host: get("host"),
        },
        "xhttp" | "splithttp" => {
            return Err("транспорт xhttp не поддерживается ядром sing-box — \
                 в панели переключите подключение на TCP (Reality), WS или gRPC"
                .into())
        }
        other => return Err(format!("транспорт {other} не поддерживается")),
    };

    let name = url
        .fragment()
        .map(decode)
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| format!("{host}:{port}"));

    Ok(Profile {
        id: new_id(),
        name: name.trim().to_string(),
        subscription_id: None,
        server: Server::Vless(Vless {
            host,
            port,
            uuid,
            flow: get("flow"),
            security,
            sni: get("sni").or_else(|| get("peer")),
            fingerprint: get("fp"),
            alpn: get("alpn")
                .map(|a| a.split(',').map(|s| s.trim().to_string()).collect())
                .unwrap_or_default(),
            insecure: matches!(get("allowInsecure").as_deref(), Some("1" | "true")),
            public_key,
            short_id: get("sid"),
            transport,
        }),
    })
}

/// `wireguard://<private key>@host:port?publickey=...&address=...#name`
/// (формат v2rayN / Hiddify / sing-box). Разбираем вручную: ключи в base64
/// содержат `/` и `+`, и в реальных ссылках их часто не экранируют.
fn parse_wg_link(link: &str) -> Result<Profile, String> {
    let rest = link.split_once("://").map(|(_, r)| r).unwrap_or(link);
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (main, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (user, host_port) = main.rsplit_once('@').ok_or("нет приватного ключа")?;
    let (host, port) = parse_host_port(host_port.trim_end_matches('/'))?;

    let query: HashMap<String, String> = url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();
    let get = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| query.get(*k))
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    // form_urlencoded превращает неэкранированный «+» в пробел — для ключей возвращаем обратно.
    let key = |keys: &[&str]| get(keys).map(|v| v.replace(' ', "+"));

    let private_key = decode(user);
    if private_key.is_empty() {
        return Err("нет приватного ключа".into());
    }
    let peer_public_key =
        key(&["publickey", "publicKey", "public_key", "peer"]).ok_or("нет publickey пира")?;
    let address = get(&["address", "ip", "localAddress", "local_address"])
        .map(|a| split_list(&a).into_iter().map(normalize_cidr).collect())
        .unwrap_or_else(|| vec!["172.16.0.2/32".to_string()]);
    let allowed_ips = get(&["allowedips", "allowedIPs", "allowed_ips"])
        .map(|a| split_list(&a))
        .unwrap_or_else(default_allowed_ips);
    let reserved = get(&["reserved"]).map(|r| parse_reserved(&r)).transpose()?;

    let name = Some(decode(fragment))
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| format!("WG {host}"));

    Ok(Profile {
        id: new_id(),
        name: name.trim().to_string(),
        subscription_id: None,
        server: Server::Wireguard(WireGuard {
            host,
            port,
            private_key,
            peer_public_key,
            pre_shared_key: key(&["presharedkey", "preSharedKey", "pre_shared_key", "psk"]),
            address,
            allowed_ips,
            mtu: get(&["mtu"]).and_then(|m| m.parse().ok()),
            reserved,
            keepalive: get(&["keepalive", "persistentKeepalive"]).and_then(|k| k.parse().ok()),
        }),
    })
}

/// Стандартный конфиг WireGuard (`wg-quick`). Берётся первый `[Peer]`.
pub fn parse_wg_conf(text: &str) -> Result<Profile, String> {
    let mut section = String::new();
    let mut iface: HashMap<String, String> = HashMap::new();
    let mut peer: HashMap<String, String> = HashMap::new();
    let mut peers_seen = 0;

    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            if section == "peer" {
                peers_seen += 1;
            }
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim().to_string());
        match section.as_str() {
            "interface" => {
                iface.insert(k, v);
            }
            "peer" if peers_seen == 1 => {
                peer.insert(k, v);
            }
            _ => {}
        }
    }

    let private_key = iface
        .remove("privatekey")
        .ok_or("нет PrivateKey в [Interface]")?;
    let address: Vec<String> = iface
        .remove("address")
        .map(|a| split_list(&a).into_iter().map(normalize_cidr).collect())
        .ok_or("нет Address в [Interface]")?;
    let peer_public_key = peer.remove("publickey").ok_or("нет PublicKey в [Peer]")?;
    let endpoint = peer.remove("endpoint").ok_or("нет Endpoint в [Peer]")?;
    let (host, port) = parse_host_port(&endpoint)?;

    Ok(Profile {
        id: new_id(),
        name: format!("WG {host}"),
        subscription_id: None,
        server: Server::Wireguard(WireGuard {
            host,
            port,
            private_key,
            peer_public_key,
            pre_shared_key: peer.remove("presharedkey"),
            address,
            allowed_ips: peer
                .remove("allowedips")
                .map(|a| split_list(&a))
                .unwrap_or_else(default_allowed_ips),
            mtu: iface.get("mtu").and_then(|m| m.parse().ok()),
            reserved: None,
            keepalive: peer.get("persistentkeepalive").and_then(|k| k.parse().ok()),
        }),
    })
}

pub fn decode_base64(text: &str) -> Option<String> {
    let cleaned: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '=')
        .collect();
    let bytes = STANDARD_NO_PAD
        .decode(&cleaned)
        .or_else(|_| URL_SAFE_NO_PAD.decode(&cleaned))
        .ok()?;
    String::from_utf8(bytes).ok()
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn parse_host_port(s: &str) -> Result<(String, u16), String> {
    let s = s.trim();
    let (host, port) = if let Some(rest) = s.strip_prefix('[') {
        let (h, p) = rest.split_once("]:").ok_or("некорректный адрес IPv6")?;
        (h, p)
    } else {
        s.rsplit_once(':').ok_or("нет порта")?
    };
    if host.is_empty() {
        return Err("нет адреса сервера".into());
    }
    let port = port
        .parse()
        .map_err(|_| format!("некорректный порт «{port}»"))?;
    Ok((host.to_string(), port))
}

fn parse_reserved(s: &str) -> Result<Vec<u8>, String> {
    let parts: Result<Vec<u8>, _> = split_list(s).iter().map(|p| p.parse::<u8>()).collect();
    match parts {
        Ok(v) if v.len() == 3 => Ok(v),
        _ => Err(format!(
            "reserved должен быть из трёх чисел 0–255, получено «{s}»"
        )),
    }
}

fn normalize_cidr(addr: String) -> String {
    if addr.contains('/') {
        addr
    } else if addr.contains(':') {
        format!("{addr}/128")
    } else {
        format!("{addr}/32")
    }
}

fn split_list(s: &str) -> Vec<String> {
    s.split(',')
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

fn default_allowed_ips() -> Vec<String> {
    vec!["0.0.0.0/0".into(), "::/0".into()]
}

fn decode(s: &str) -> String {
    percent_decode_str(s).decode_utf8_lossy().into_owned()
}

fn shorten(s: &str) -> String {
    if s.chars().count() > 40 {
        format!("{}…", s.chars().take(40).collect::<String>())
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REALITY: &str = "vless://3f6c1a4e-6f1e-4b35-9a9e-1c2d3e4f5a6b@203.0.113.7:443?encryption=none&flow=xtls-rprx-vision&security=reality&sni=www.microsoft.com&fp=chrome&pbk=Z84J2IelR9ch3k8VtlVhhs5ycBUlXA7wHBWcBrjqnAw&sid=6ba85179e30d4fc2&type=tcp#%D0%93%D0%B5%D1%80%D0%BC%D0%B0%D0%BD%D0%B8%D1%8F%201";

    fn vless(p: &Profile) -> &Vless {
        match &p.server {
            Server::Vless(v) => v,
            _ => panic!("ожидался VLESS"),
        }
    }

    fn wg(p: &Profile) -> &WireGuard {
        match &p.server {
            Server::Wireguard(w) => w,
            _ => panic!("ожидался WireGuard"),
        }
    }

    #[test]
    fn vless_reality() {
        let p = parse_link(REALITY).unwrap();
        assert_eq!(p.name, "Германия 1");
        let v = vless(&p);
        assert_eq!(v.host, "203.0.113.7");
        assert_eq!(v.port, 443);
        assert_eq!(v.uuid, "3f6c1a4e-6f1e-4b35-9a9e-1c2d3e4f5a6b");
        assert_eq!(v.security, Security::Reality);
        assert_eq!(v.flow.as_deref(), Some("xtls-rprx-vision"));
        assert_eq!(v.sni.as_deref(), Some("www.microsoft.com"));
        assert_eq!(v.short_id.as_deref(), Some("6ba85179e30d4fc2"));
        assert_eq!(v.transport, Transport::Tcp);
    }

    #[test]
    fn vless_ws_tls_ipv6() {
        let p = parse_link(
            "vless://id@[2001:db8::1]:8443?security=tls&type=ws&path=%2Fws%3Fed%3D2048&host=cdn.example.com&alpn=h2,http/1.1&allowInsecure=1",
        )
        .unwrap();
        let v = vless(&p);
        assert_eq!(v.host, "2001:db8::1");
        assert_eq!(p.name, "2001:db8::1:8443");
        assert!(v.insecure);
        assert_eq!(v.alpn, vec!["h2", "http/1.1"]);
        assert_eq!(
            v.transport,
            Transport::Ws {
                path: "/ws?ed=2048".into(),
                host: Some("cdn.example.com".into())
            }
        );
    }

    #[test]
    fn vless_reality_without_pbk_fails() {
        let err = parse_link("vless://id@host:443?security=reality&sni=a.com").unwrap_err();
        assert!(err.contains("pbk"), "{err}");
    }

    #[test]
    fn wireguard_link_with_unescaped_key() {
        let p = parse_link(
            "wireguard://yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=@162.159.192.1:2408?publickey=bmXOC+F1FxEMF9dyiK2H5/1SUtzH0JuVo51h2wPfgyo=&address=172.16.0.2,2606:4700:110:8a36::1&reserved=1,2,3&mtu=1280#WARP",
        )
        .unwrap();
        assert_eq!(p.name, "WARP");
        let w = wg(&p);
        assert_eq!(
            w.private_key,
            "yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk="
        );
        assert_eq!(
            w.peer_public_key,
            "bmXOC+F1FxEMF9dyiK2H5/1SUtzH0JuVo51h2wPfgyo="
        );
        assert_eq!(
            w.address,
            vec!["172.16.0.2/32", "2606:4700:110:8a36::1/128"]
        );
        assert_eq!(w.reserved, Some(vec![1, 2, 3]));
        assert_eq!(w.mtu, Some(1280));
        assert_eq!(w.port, 2408);
    }

    #[test]
    fn wireguard_conf() {
        let conf = "\
[Interface]
PrivateKey = yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=
Address = 10.8.0.2/24, fd00::2/64
DNS = 1.1.1.1
MTU = 1420

[Peer]
PublicKey = bmXOC+F1FxEMF9dyiK2H5/1SUtzH0JuVo51h2wPfgyo=
PresharedKey = FpCyhws9cxwWoV4xELtfJvjJN+zQVRPISllRWgeopVE=
AllowedIPs = 0.0.0.0/0, ::/0
Endpoint = vpn.example.com:51820
PersistentKeepalive = 25
";
        let (profiles, errors) = parse_import(conf);
        assert!(errors.is_empty(), "{errors:?}");
        let w = wg(&profiles[0]);
        assert_eq!(w.host, "vpn.example.com");
        assert_eq!(w.address, vec!["10.8.0.2/24", "fd00::2/64"]);
        assert_eq!(w.mtu, Some(1420));
        assert_eq!(w.keepalive, Some(25));
        assert!(w.pre_shared_key.is_some());
    }

    #[test]
    fn base64_subscription_with_errors() {
        let plain = format!("{REALITY}\nvmess://abc\n\nvless://id@h.example:443#Second\n");
        let encoded = base64::engine::general_purpose::STANDARD.encode(plain);
        let (profiles, errors) = parse_import(&encoded);
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[1].name, "Second");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("vmess"), "{errors:?}");
    }

    #[test]
    fn garbage_is_rejected() {
        let (profiles, errors) = parse_import("просто текст");
        assert!(profiles.is_empty());
        assert_eq!(errors.len(), 1);
    }
}
