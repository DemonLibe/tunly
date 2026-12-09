//! Профили серверов и разбор ссылок импорта: `vless://`, `trojan://`,
//! `vmess://`, `ss://`, `hysteria2://` / `hy2://`, `tuic://`,
//! `wireguard://` / `wg://`, конфиги WireGuard (`[Interface]`) и base64-подписки.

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
    /// Ссылка, из которой сервер импортирован, — чтобы им можно было
    /// поделиться или перенести на телефон по QR-коду.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    pub server: Server,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "protocol", rename_all = "lowercase")]
pub enum Server {
    Vless(Vless),
    Wireguard(WireGuard),
    Trojan(Trojan),
    Vmess(Vmess),
    Shadowsocks(Shadowsocks),
    Hysteria2(Hysteria2),
    Tuic(Tuic),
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

impl Server {
    pub fn address(&self) -> (&str, u16) {
        match self {
            Server::Vless(v) => (&v.host, v.port),
            Server::Wireguard(w) => (&w.host, w.port),
            Server::Trojan(t) => (&t.host, t.port),
            Server::Vmess(v) => (&v.host, v.port),
            Server::Shadowsocks(s) => (&s.host, s.port),
            Server::Hysteria2(h) => (&h.host, h.port),
            Server::Tuic(t) => (&t.host, t.port),
        }
    }

    /// Сервер-заглушка: панели подписок передают так сообщения пользователю
    /// («Неизвестное устройство», «Подписка истекла») — запись с несуществующим
    /// адресом вроде `0.0.0.0:1`, у которой смысл несёт только название.
    pub fn is_stub(&self) -> bool {
        let (host, port) = self.address();
        port == 0 || matches!(host, "0.0.0.0" | "::" | "127.0.0.1" | "::1" | "localhost")
    }
}

impl Vless {
    /// Поля TLS у VLESS хранятся плоско (так сохранены профили с первых версий).
    pub fn tls(&self) -> Tls {
        Tls {
            security: self.security,
            sni: self.sni.clone(),
            fingerprint: self.fingerprint.clone(),
            alpn: self.alpn.clone(),
            insecure: self.insecure,
            public_key: self.public_key.clone(),
            short_id: self.short_id.clone(),
        }
    }
}

/// TLS / Reality поверх TCP-протоколов (VLESS, Trojan, VMess).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Tls {
    pub security: Security,
    #[serde(default)]
    pub sni: Option<String>,
    #[serde(default)]
    pub fingerprint: Option<String>,
    #[serde(default)]
    pub alpn: Vec<String>,
    #[serde(default)]
    pub insecure: bool,
    #[serde(default)]
    pub public_key: Option<String>,
    #[serde(default)]
    pub short_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Trojan {
    pub host: String,
    pub port: u16,
    pub password: String,
    pub tls: Tls,
    pub transport: Transport,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Vmess {
    pub host: String,
    pub port: u16,
    pub uuid: String,
    #[serde(default)]
    pub alter_id: u32,
    /// Шифр VMess (`auto`, `aes-128-gcm`, `chacha20-poly1305`, `none`…).
    pub cipher: String,
    pub tls: Tls,
    pub transport: Transport,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Shadowsocks {
    pub host: String,
    pub port: u16,
    pub method: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Hysteria2 {
    pub host: String,
    pub port: u16,
    /// Диапазоны для port hopping в формате sing-box: `20000:30000`.
    #[serde(default)]
    pub ports: Vec<String>,
    pub password: String,
    #[serde(default)]
    pub sni: Option<String>,
    #[serde(default)]
    pub insecure: bool,
    /// Пароль обфускации salamander.
    #[serde(default)]
    pub obfs_password: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Tuic {
    pub host: String,
    pub port: u16,
    pub uuid: String,
    pub password: String,
    #[serde(default)]
    pub sni: Option<String>,
    #[serde(default)]
    pub insecure: bool,
    #[serde(default)]
    pub alpn: Vec<String>,
    #[serde(default)]
    pub congestion_control: Option<String>,
    #[serde(default)]
    pub udp_relay_mode: Option<String>,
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
    Ws {
        path: String,
        host: Option<String>,
    },
    Grpc {
        service_name: String,
    },
    Httpupgrade {
        path: String,
        host: Option<String>,
    },
    /// HTTP/2 (`type=http` / `h2` / `net=h2`).
    Http {
        path: String,
        host: Option<String>,
    },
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
    let mut profile = parse_link_inner(link)?;
    profile.link = Some(link.trim().to_string());
    Ok(profile)
}

fn parse_link_inner(link: &str) -> Result<Profile, String> {
    let scheme = link
        .split_once("://")
        .map(|(s, _)| s.to_ascii_lowercase())
        .ok_or("это не ссылка")?;
    match scheme.as_str() {
        "vless" => parse_vless(link),
        "trojan" => parse_trojan(link),
        "vmess" => parse_vmess(link),
        "ss" => parse_shadowsocks(link),
        "hysteria2" | "hy2" => parse_hysteria2(link),
        "tuic" => parse_tuic(link),
        "wireguard" | "wg" => parse_wg_link(link),
        "hysteria" => Err("Hysteria v1 устарел и не поддерживается — используйте Hysteria2".into()),
        other => Err(format!("протокол {other}:// пока не поддерживается")),
    }
}

/// Разобранная ссылка вида `scheme://user[:pass]@host:port?query#name`.
struct LinkParts {
    user: String,
    pass: Option<String>,
    host: String,
    port: u16,
    query: HashMap<String, String>,
    name: Option<String>,
}

impl LinkParts {
    fn parse(link: &str) -> Result<Self, String> {
        let url = Url::parse(link).map_err(|e| format!("некорректная ссылка: {e}"))?;
        let host = url
            .host_str()
            .map(|h| h.trim_start_matches('[').trim_end_matches(']').to_string())
            .filter(|h| !h.is_empty())
            .ok_or("нет адреса сервера")?;
        let port = url.port().ok_or("нет порта")?;
        Ok(Self {
            user: decode(url.username()),
            pass: url.password().map(decode),
            host,
            port,
            query: url.query_pairs().into_owned().collect(),
            name: url.fragment().map(decode).filter(|n| !n.trim().is_empty()),
        })
    }

    fn get(&self, key: &str) -> Option<String> {
        self.query
            .get(key)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    }

    fn any(&self, keys: &[&str]) -> Option<String> {
        keys.iter().find_map(|k| self.get(k))
    }

    fn flag(&self, keys: &[&str]) -> bool {
        matches!(self.any(keys).as_deref(), Some("1" | "true"))
    }

    fn name_or_address(&self) -> String {
        self.name
            .clone()
            .unwrap_or_else(|| format!("{}:{}", self.host, self.port))
            .trim()
            .to_string()
    }

    fn tls(&self, default: Security) -> Result<Tls, String> {
        let security = match self.get("security").as_deref() {
            None => default,
            Some("none") => Security::None,
            Some("tls" | "xtls") => Security::Tls,
            Some("reality") => Security::Reality,
            Some(other) => return Err(format!("security={other} не поддерживается")),
        };
        let public_key = self.get("pbk");
        if security == Security::Reality && public_key.is_none() {
            return Err("для Reality нужен публичный ключ (pbk)".into());
        }
        Ok(Tls {
            security,
            sni: self.any(&["sni", "peer"]),
            fingerprint: self.get("fp"),
            alpn: self.get("alpn").map(|a| split_list(&a)).unwrap_or_default(),
            insecure: self.flag(&["allowInsecure", "insecure", "allow_insecure"]),
            public_key,
            short_id: self.get("sid"),
        })
    }

    fn transport(&self) -> Result<Transport, String> {
        transport_of(
            self.any(&["type", "net"]).as_deref().unwrap_or("tcp"),
            self.get("headerType").as_deref(),
            self.get("path"),
            self.get("host"),
            self.get("serviceName"),
        )
    }
}

fn transport_of(
    kind: &str,
    header_type: Option<&str>,
    path: Option<String>,
    host: Option<String>,
    service_name: Option<String>,
) -> Result<Transport, String> {
    let path_or_root = || path.clone().unwrap_or_else(|| "/".into());
    Ok(match kind {
        "tcp" | "raw" if header_type == Some("http") => {
            return Err(
                "TCP с HTTP-маскировкой (headerType=http) не поддерживается ядром sing-box".into(),
            )
        }
        "tcp" | "raw" => Transport::Tcp,
        "ws" => Transport::Ws {
            path: path_or_root(),
            host,
        },
        "grpc" => Transport::Grpc {
            service_name: service_name.or(path).unwrap_or_default(),
        },
        "httpupgrade" => Transport::Httpupgrade {
            path: path_or_root(),
            host,
        },
        "http" | "h2" => Transport::Http {
            path: path_or_root(),
            host,
        },
        "xhttp" | "splithttp" => {
            return Err("транспорт xhttp не поддерживается ядром sing-box — \
                 в панели переключите подключение на TCP (Reality), WS или gRPC"
                .into())
        }
        other => return Err(format!("транспорт {other} не поддерживается")),
    })
}

fn profile(name: String, server: Server) -> Profile {
    Profile {
        id: new_id(),
        name,
        subscription_id: None,
        link: None,
        server,
    }
}

fn parse_vless(link: &str) -> Result<Profile, String> {
    let l = LinkParts::parse(link)?;
    if l.user.is_empty() {
        return Err("нет UUID".into());
    }
    let tls = l.tls(Security::None)?;
    Ok(profile(
        l.name_or_address(),
        Server::Vless(Vless {
            host: l.host.clone(),
            port: l.port,
            uuid: l.user.clone(),
            flow: l.get("flow"),
            security: tls.security,
            sni: tls.sni,
            fingerprint: tls.fingerprint,
            alpn: tls.alpn,
            insecure: tls.insecure,
            public_key: tls.public_key,
            short_id: tls.short_id,
            transport: l.transport()?,
        }),
    ))
}

/// `trojan://password@host:port?security=tls&sni=...&type=ws#name`
fn parse_trojan(link: &str) -> Result<Profile, String> {
    let l = LinkParts::parse(link)?;
    if l.user.is_empty() {
        return Err("нет пароля".into());
    }
    Ok(profile(
        l.name_or_address(),
        Server::Trojan(Trojan {
            host: l.host.clone(),
            port: l.port,
            password: l.user.clone(),
            // Trojan без TLS почти не встречается, поэтому TLS по умолчанию.
            tls: l.tls(Security::Tls)?,
            transport: l.transport()?,
        }),
    ))
}

/// `vmess://base64(JSON)` (формат v2rayN) или `vmess://uuid@host:port?...`.
fn parse_vmess(link: &str) -> Result<Profile, String> {
    let body = link.split_once("://").map(|(_, r)| r).unwrap_or("");
    let json = decode_base64(body.split('#').next().unwrap_or(""))
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    let Some(j) = json else {
        // Стандартная ссылка Xray — как у VLESS.
        let l = LinkParts::parse(link)?;
        if l.user.is_empty() {
            return Err("нет UUID".into());
        }
        return Ok(profile(
            l.name_or_address(),
            Server::Vmess(Vmess {
                host: l.host.clone(),
                port: l.port,
                uuid: l.user.clone(),
                alter_id: l.get("aid").and_then(|a| a.parse().ok()).unwrap_or(0),
                cipher: l
                    .any(&["encryption", "scy"])
                    .unwrap_or_else(|| "auto".into()),
                tls: l.tls(Security::None)?,
                transport: l.transport()?,
            }),
        ));
    };

    // Значения в JSON бывают и строками, и числами.
    let field = |k: &str| -> Option<String> {
        match j.get(k)? {
            serde_json::Value::String(s) => Some(s.trim().to_string()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
        .filter(|s| !s.is_empty())
    };
    let host = field("add").ok_or("нет адреса сервера")?;
    let port: u16 = field("port")
        .and_then(|p| p.parse().ok())
        .ok_or("некорректный порт")?;
    let uuid = field("id").ok_or("нет UUID")?;
    let security = match field("tls").as_deref() {
        Some("tls") => Security::Tls,
        None | Some("none") => Security::None,
        Some(other) => return Err(format!("tls={other} не поддерживается")),
    };
    let net = field("net").unwrap_or_else(|| "tcp".into());
    let header = field("type");
    let transport = transport_of(
        &net,
        header.as_deref(),
        field("path"),
        field("host"),
        field("path"),
    )?;
    let name = field("ps").unwrap_or_else(|| format!("{host}:{port}"));
    Ok(profile(
        name,
        Server::Vmess(Vmess {
            host: host.clone(),
            port,
            uuid,
            alter_id: field("aid").and_then(|a| a.parse().ok()).unwrap_or(0),
            cipher: field("scy").unwrap_or_else(|| "auto".into()),
            tls: Tls {
                security,
                sni: field("sni"),
                fingerprint: field("fp"),
                alpn: field("alpn").map(|a| split_list(&a)).unwrap_or_default(),
                insecure: matches!(field("allowInsecure").as_deref(), Some("1" | "true")),
                public_key: None,
                short_id: None,
            },
            transport,
        }),
    ))
}

/// `ss://base64(method:password)@host:port#name` (SIP002), вариант с
/// `method:password` без base64 (Shadowsocks 2022) и старый
/// `ss://base64(method:password@host:port)#name`.
fn parse_shadowsocks(link: &str) -> Result<Profile, String> {
    let rest = link.split_once("://").map(|(_, r)| r).unwrap_or("");
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (main, query) = rest.split_once('?').unwrap_or((rest, ""));
    let main = main.trim_end_matches('/');
    let query: HashMap<String, String> = url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();
    if query.get("plugin").is_some_and(|p| !p.is_empty()) {
        return Err("плагины Shadowsocks (obfs, v2ray-plugin) не поддерживаются".into());
    }

    let (user_info, host_port) = match main.rsplit_once('@') {
        Some((user, hp)) => {
            let plain = decode(user);
            let info = match decode_base64(user) {
                Some(d) if d.contains(':') => d,
                _ => plain,
            };
            (info, hp.to_string())
        }
        None => {
            let decoded = decode_base64(main).ok_or("не удалось разобрать ссылку ss://")?;
            let (user, hp) = decoded.rsplit_once('@').ok_or("нет адреса сервера")?;
            (user.to_string(), hp.to_string())
        }
    };
    let (method, password) = user_info
        .split_once(':')
        .ok_or("нет метода шифрования или пароля")?;
    let (host, port) = parse_host_port(&host_port)?;
    let name = Some(decode(fragment))
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| format!("{host}:{port}"));
    Ok(profile(
        name.trim().to_string(),
        Server::Shadowsocks(Shadowsocks {
            host,
            port,
            method: method.to_lowercase(),
            password: password.to_string(),
        }),
    ))
}

/// `hysteria2://auth@host:port/?sni=...&obfs=salamander&obfs-password=...#name`.
/// Порт может быть списком и диапазонами (port hopping): `443,20000-30000`.
fn parse_hysteria2(link: &str) -> Result<Profile, String> {
    let rest = link.split_once("://").map(|(_, r)| r).unwrap_or("");
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (main, query) = rest.split_once('?').unwrap_or((rest, ""));
    let main = main.trim_end_matches('/');
    let query: HashMap<String, String> = url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();
    let get = |k: &str| {
        query
            .get(k)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };

    let (auth, host_ports) = main.rsplit_once('@').ok_or("нет пароля")?;
    let (host, ports_spec) = if let Some(rest) = host_ports.strip_prefix('[') {
        rest.split_once("]:").ok_or("некорректный адрес IPv6")?
    } else {
        host_ports.rsplit_once(':').ok_or("нет порта")?
    };
    let mut ports_spec = ports_spec.to_string();
    if let Some(mport) = get("mport") {
        ports_spec = format!("{ports_spec},{mport}");
    }
    let (port, ports) = parse_port_hopping(&ports_spec)?;
    if let Some(obfs) = get("obfs") {
        if obfs != "salamander" {
            return Err(format!("обфускация {obfs} не поддерживается"));
        }
    }
    let name = Some(decode(fragment))
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| format!("{host}:{port}"));
    Ok(profile(
        name.trim().to_string(),
        Server::Hysteria2(Hysteria2 {
            host: host.to_string(),
            port,
            ports,
            password: decode(auth),
            sni: get("sni").or_else(|| get("peer")),
            insecure: matches!(get("insecure").as_deref(), Some("1" | "true")),
            obfs_password: get("obfs-password"),
        }),
    ))
}

/// `443` → (443, []); `443,20000-30000` → (443, ["443:443", "20000:30000"]).
fn parse_port_hopping(spec: &str) -> Result<(u16, Vec<String>), String> {
    let bad = || format!("некорректный порт «{spec}»");
    let mut first = None;
    let mut ranges = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let a: u16 = a.trim().parse().map_err(|_| bad())?;
        let b: u16 = b.trim().parse().map_err(|_| bad())?;
        if a > b {
            return Err(bad());
        }
        first.get_or_insert(a);
        ranges.push(format!("{a}:{b}"));
    }
    let port = first.ok_or_else(bad)?;
    if ranges.len() == 1 && !spec.contains('-') {
        ranges.clear();
    }
    Ok((port, ranges))
}

/// `tuic://uuid:password@host:port?congestion_control=bbr&alpn=h3&sni=...#name`
fn parse_tuic(link: &str) -> Result<Profile, String> {
    let l = LinkParts::parse(link)?;
    let password = l
        .pass
        .clone()
        .filter(|p| !p.is_empty())
        .ok_or("нет пароля")?;
    if l.user.is_empty() {
        return Err("нет UUID".into());
    }
    Ok(profile(
        l.name_or_address(),
        Server::Tuic(Tuic {
            host: l.host.clone(),
            port: l.port,
            uuid: l.user.clone(),
            password,
            sni: l.any(&["sni", "peer"]),
            insecure: l.flag(&["allow_insecure", "allowInsecure", "insecure"]),
            alpn: l.get("alpn").map(|a| split_list(&a)).unwrap_or_default(),
            congestion_control: l.any(&["congestion_control", "congestion"]),
            udp_relay_mode: l.get("udp_relay_mode"),
        }),
    ))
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
        link: None,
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
        link: None,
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
        let plain = format!("{REALITY}\nsocks://abc\n\nvless://id@h.example:443#%F0%9F%87%B2%F0%9F%87%BD%20Second\n");
        let encoded = base64::engine::general_purpose::STANDARD.encode(plain);
        let (profiles, errors) = parse_import(&encoded);
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[1].name, "🇲🇽 Second");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("socks"), "{errors:?}");
    }

    #[test]
    fn old_saved_vless_profile_still_loads() {
        // Формат state.json версий 0.1.x.
        let json = r#"{"id":"a","name":"x","server":{"protocol":"vless","host":"h","port":443,
            "uuid":"u","flow":null,"security":"reality","sni":"s","fingerprint":null,"alpn":[],
            "insecure":false,"publicKey":"pk","shortId":"sid","transport":{"type":"tcp"}}}"#;
        let p: Profile = serde_json::from_str(json).unwrap();
        assert_eq!(vless(&p).tls().public_key.as_deref(), Some("pk"));
    }

    #[test]
    fn trojan_ws() {
        let p = parse_link("trojan://p%40ss@t.example:443?sni=cdn.example&type=ws&path=%2Fws&host=cdn.example#Trojan").unwrap();
        let Server::Trojan(t) = &p.server else {
            panic!()
        };
        assert_eq!(t.password, "p@ss");
        assert_eq!(t.tls.security, Security::Tls);
        assert_eq!(t.tls.sni.as_deref(), Some("cdn.example"));
        assert!(matches!(t.transport, Transport::Ws { .. }));
    }

    #[test]
    fn vmess_base64_json() {
        let json = r#"{"v":"2","ps":"VMess NL","add":"v.example","port":"8443","id":"3f6c1a4e-6f1e-4b35-9a9e-1c2d3e4f5a6b","aid":0,"scy":"auto","net":"grpc","path":"svc","tls":"tls","sni":"v.example"}"#;
        let link = format!(
            "vmess://{}",
            base64::engine::general_purpose::STANDARD.encode(json)
        );
        let p = parse_link(&link).unwrap();
        assert_eq!(p.name, "VMess NL");
        let Server::Vmess(v) = &p.server else {
            panic!()
        };
        assert_eq!(v.port, 8443);
        assert_eq!(v.tls.security, Security::Tls);
        assert_eq!(
            v.transport,
            Transport::Grpc {
                service_name: "svc".into()
            }
        );
    }

    #[test]
    fn shadowsocks_variants() {
        let sip002 = format!(
            "ss://{}@s.example:8388#SS",
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode("chacha20-ietf-poly1305:secret")
        );
        let ss2022 =
            "ss://2022-blake3-aes-128-gcm:YWJjZGVmZ2hpamtsbW5vcA%3D%3D@s.example:8388#SS2022";
        let legacy = format!(
            "ss://{}#Old",
            base64::engine::general_purpose::STANDARD.encode("aes-256-gcm:pw@1.2.3.4:443")
        );
        for (link, method, password) in [
            (sip002.as_str(), "chacha20-ietf-poly1305", "secret"),
            (
                ss2022,
                "2022-blake3-aes-128-gcm",
                "YWJjZGVmZ2hpamtsbW5vcA==",
            ),
            (legacy.as_str(), "aes-256-gcm", "pw"),
        ] {
            let p = parse_link(link).unwrap();
            let Server::Shadowsocks(s) = &p.server else {
                panic!()
            };
            assert_eq!(
                (s.method.as_str(), s.password.as_str()),
                (method, password),
                "{link}"
            );
        }
        assert!(parse_link("ss://YWVzLTI1Ni1nY206cHc@h:1?plugin=obfs-local")
            .unwrap_err()
            .contains("плагин"));
    }

    #[test]
    fn hysteria2_with_port_hopping() {
        let p = parse_link("hy2://pa%2Bss@h.example:443,20000-30000/?sni=h.example&obfs=salamander&obfs-password=ob&insecure=1#HY2").unwrap();
        let Server::Hysteria2(h) = &p.server else {
            panic!()
        };
        assert_eq!(h.password, "pa+ss");
        assert_eq!(h.port, 443);
        assert_eq!(h.ports, vec!["443:443", "20000:30000"]);
        assert_eq!(h.obfs_password.as_deref(), Some("ob"));
        assert!(h.insecure);
        let simple = parse_link("hysteria2://pw@h.example:8443#s").unwrap();
        let Server::Hysteria2(h) = &simple.server else {
            panic!()
        };
        assert!(h.ports.is_empty());
    }

    #[test]
    fn tuic_link() {
        let p = parse_link("tuic://3f6c1a4e-6f1e-4b35-9a9e-1c2d3e4f5a6b:pw@t.example:443?congestion_control=bbr&alpn=h3&sni=t.example&allow_insecure=1#TUIC").unwrap();
        let Server::Tuic(t) = &p.server else { panic!() };
        assert_eq!(t.password, "pw");
        assert_eq!(t.congestion_control.as_deref(), Some("bbr"));
        assert!(t.insecure);
    }

    #[test]
    fn provider_stub_is_recognized() {
        // Так StealthSurf отвечает незнакомому приложению.
        let p = parse_link("vless://id@0.0.0.0:1?security=&type=tcp&headerType=&path=&host=#%E2%9D%8C%20%D0%9D%D0%B5%D0%B8%D0%B7%D0%B2%D0%B5%D1%81%D1%82%D0%BD%D0%BE%D0%B5%20%D1%83%D1%81%D1%82%D1%80%D0%BE%D0%B9%D1%81%D1%82%D0%B2%D0%BE").unwrap();
        assert!(p.server.is_stub());
        assert_eq!(p.name, "❌ Неизвестное устройство");
        assert!(!parse_link(REALITY).unwrap().server.is_stub());
    }

    #[test]
    fn garbage_is_rejected() {
        let (profiles, errors) = parse_import("просто текст");
        assert!(profiles.is_empty());
        assert_eq!(errors.len(), 1);
    }
}
