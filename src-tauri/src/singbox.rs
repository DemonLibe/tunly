//! Генерация конфигурации sing-box (формат 1.12+, проверено на 1.14).

use serde_json::{json, Value};

use crate::profile::{Profile, Security, Server, Tls, Transport, WireGuard};
use crate::routing::{RoutingSettings, SplitMode};

/// Тег исходящего соединения, через которое идёт «VPN-трафик»: либо сам
/// сервер, либо группа `urltest`, выбирающая самый быстрый из нескольких.
pub const PROXY: &str = "proxy";
const DIRECT: &str = "direct";
const DNS_REMOTE: &str = "dns-remote";
const DNS_LOCAL: &str = "dns-local";

const IPLIST_URL: &str = "https://iplist.opencck.org/";
const DIRECT_HTTP: &str = "direct-http";

const RU_SUFFIXES: [&str; 3] = ["ru", "su", "xn--p1ai"];
const RU_GEOSITE: &str = "geosite-category-ru";
const RU_GEOIP: &str = "geoip-ru";

pub struct BuildOptions {
    /// Перехватывать весь трафик системы через TUN (нужны права администратора).
    pub tun: bool,
    /// Порт локального HTTP/SOCKS-прокси на 127.0.0.1 — только в режиме без TUN.
    pub mixed_port: u16,
    /// Clash API для статистики: адрес и секрет (случайные на каждое подключение).
    pub controller: Option<(String, String)>,
    /// IPv6 в TUN. В системах с отключённым IPv6 (в т. ч. Linux с
    /// `ipv6.disable=1`) такой TUN не создаётся вовсе.
    pub ipv6: bool,
}

impl Default for BuildOptions {
    fn default() -> Self {
        Self {
            tun: true,
            mixed_port: 2080,
            controller: None,
            ipv6: true,
        }
    }
}

pub fn build_config(
    profiles: &[&Profile],
    routing: &RoutingSettings,
    opts: &BuildOptions,
) -> Result<Value, String> {
    if profiles.is_empty() {
        return Err("Нет серверов для подключения — сначала импортируйте ссылку".into());
    }

    let mut outbounds = Vec::new();
    let mut endpoints = Vec::new();
    if let [single] = profiles {
        push_server(&single.server, PROXY, &mut outbounds, &mut endpoints);
    } else {
        let tags: Vec<String> = (0..profiles.len()).map(server_tag).collect();
        outbounds.push(json!({
            "type": "urltest",
            "tag": PROXY,
            "outbounds": tags,
            "url": PROBE_URL,
            "interval": "3m",
            "tolerance": 50,
        }));
        for (p, tag) in profiles.iter().zip(&tags) {
            push_server(&p.server, tag, &mut outbounds, &mut endpoints);
        }
    }
    outbounds.push(json!({ "type": "direct", "tag": DIRECT }));

    // Локальный прокси без пароля — известная утечка мобильных клиентов
    // (v2rayNG, Hiddify, Happ и др.): через него любое приложение узнаёт IP
    // сервера и сам факт VPN. В режиме TUN он не нужен, поэтому его нет.
    let inbounds = if opts.tun {
        let address: &[&str] = if opts.ipv6 {
            &["172.19.0.1/30", "fdfe:dcba:9876::1/126"]
        } else {
            &["172.19.0.1/30"]
        };
        vec![json!({
            "type": "tun",
            "tag": "tun-in",
            "address": address,
            "mtu": 9000,
            "auto_route": true,
            // strict_route добавляет правила IPv6 — без IPv6 в системе они не ставятся.
            "strict_route": opts.ipv6,
            "stack": "mixed",
        })]
    } else {
        let mut mixed = json!({
            "type": "mixed",
            "tag": "mixed-in",
            "listen": "127.0.0.1",
            "listen_port": opts.mixed_port,
        });
        // Без TUN трафик системы направляем через системный прокси. sing-box
        // умеет ставить его сам; на Linux это зависит от окружения рабочего
        // стола, и там прокси настраивается в программах вручную.
        if cfg!(any(windows, target_os = "macos")) {
            mixed["set_system_proxy"] = json!(true);
        }
        vec![mixed]
    };

    let mut config = json!({
        "log": { "level": "info", "timestamp": true },
        "dns": dns(routing),
        "inbounds": inbounds,
        "outbounds": outbounds,
        "route": route(routing),
        "http_clients": [
            { "tag": "via-proxy", "detour": PROXY },
            // Без detour — прямое соединение; `"detour": "direct"` sing-box отвергает.
            { "tag": DIRECT_HTTP },
        ],
        "experimental": { "cache_file": { "enabled": true } },
    });
    if !endpoints.is_empty() {
        config["endpoints"] = Value::Array(endpoints);
    }
    if let Some((addr, secret)) = &opts.controller {
        config["experimental"]["clash_api"] =
            json!({ "external_controller": addr, "secret": secret });
    }
    Ok(config)
}

/// Превращает рабочий конфиг в «аварийную блокировку» (kill switch): тот же
/// TUN и те же правила, но всё, что шло через VPN, отклоняется, а не уходит
/// напрямую. Трафик, который по правилам и так шёл мимо VPN (локальная сеть,
/// «российские сайты напрямую», исключения), продолжает работать.
pub fn to_killswitch(mut config: Value) -> Value {
    config["outbounds"] = json!([{ "type": "direct", "tag": DIRECT }]);
    if let Some(obj) = config.as_object_mut() {
        obj.remove("endpoints");
    }
    config["http_clients"] = json!([{ "tag": DIRECT_HTTP }]);

    let route = &mut config["route"];
    route["default_http_client"] = json!(DIRECT_HTTP);
    let blocks_by_default = route["final"] == PROXY;
    route["final"] = json!(DIRECT);
    if let Some(rules) = route["rules"].as_array_mut() {
        for rule in rules.iter_mut() {
            reject_if(rule, "outbound", PROXY);
        }
        if blocks_by_default {
            rules.push(json!({ "action": "reject" }));
        }
    }

    // DNS для заблокированного тоже не должен уходить провайдеру.
    let dns = &mut config["dns"];
    let blocks_by_default = dns["final"] == DNS_REMOTE;
    dns["servers"] = json!([{ "type": "local", "tag": DNS_LOCAL }]);
    dns["final"] = json!(DNS_LOCAL);
    if let Some(rules) = dns["rules"].as_array_mut() {
        for rule in rules.iter_mut() {
            reject_if(rule, "server", DNS_REMOTE);
        }
        if blocks_by_default {
            rules.push(json!({ "action": "reject" }));
        }
    }
    config
}

/// Правило, ведущее в `target`, заменяется на отказ.
fn reject_if(rule: &mut Value, key: &str, target: &str) {
    if rule[key] == target {
        if let Some(obj) = rule.as_object_mut() {
            obj.remove(key);
            obj.insert("action".into(), json!("reject"));
        }
    }
}

/// Адрес для замера задержки — тот же, что у `urltest` в режиме «Авто».
pub const PROBE_URL: &str = "https://www.gstatic.com/generate_204";

pub fn server_tag(i: usize) -> String {
    format!("server-{i}")
}

/// Конфиг временного экземпляра sing-box для замера «реальной задержки»:
/// каждый сервер — отдельный outbound, без TUN и входящих соединений, плюс
/// Clash API, через который запрашивается задержка. `auto_detect_interface`
/// уводит замер мимо TUN основного подключения, если VPN уже включён.
pub fn build_probe_config(profiles: &[&Profile], controller: &str, secret: &str) -> Value {
    let mut outbounds = Vec::new();
    let mut endpoints = Vec::new();
    for (i, p) in profiles.iter().enumerate() {
        push_server(&p.server, &server_tag(i), &mut outbounds, &mut endpoints);
    }
    outbounds.push(json!({ "type": "direct", "tag": DIRECT }));
    let mut config = json!({
        "log": { "level": "warn" },
        "dns": { "servers": [{ "type": "local", "tag": DNS_LOCAL }] },
        "outbounds": outbounds,
        "route": {
            "final": DIRECT,
            "auto_detect_interface": true,
            "default_domain_resolver": DNS_LOCAL,
        },
        "experimental": {
            "clash_api": { "external_controller": controller, "secret": secret },
        },
    });
    if !endpoints.is_empty() {
        config["endpoints"] = Value::Array(endpoints);
    }
    config
}

fn push_server(server: &Server, tag: &str, outbounds: &mut Vec<Value>, endpoints: &mut Vec<Value>) {
    let out = match server {
        // С 1.11 WireGuard — это endpoint, а не outbound.
        Server::Wireguard(w) => return endpoints.push(wireguard_endpoint(w, tag)),
        Server::Vless(v) => {
            let mut out = json!({
                "type": "vless",
                "uuid": v.uuid,
                "packet_encoding": "xudp",
            });
            if let Some(flow) = v.flow.as_deref().filter(|f| !f.is_empty()) {
                out["flow"] = json!(flow);
            }
            with_tls_and_transport(out, &v.host, &v.tls(), &v.transport)
        }
        Server::Trojan(t) => with_tls_and_transport(
            json!({ "type": "trojan", "password": t.password }),
            &t.host,
            &t.tls,
            &t.transport,
        ),
        Server::Vmess(v) => with_tls_and_transport(
            json!({
                "type": "vmess",
                "uuid": v.uuid,
                "security": v.cipher,
                "alter_id": v.alter_id,
                "packet_encoding": "xudp",
            }),
            &v.host,
            &v.tls,
            &v.transport,
        ),
        Server::Shadowsocks(ss) => json!({
            "type": "shadowsocks",
            "method": ss.method,
            "password": ss.password,
        }),
        Server::Hysteria2(h) => {
            let mut out = json!({
                "type": "hysteria2",
                "password": h.password,
                "tls": quic_tls(&h.host, h.sni.as_deref(), h.insecure, &[]),
            });
            if !h.ports.is_empty() {
                out["server_ports"] = json!(h.ports);
            }
            if let Some(obfs) = &h.obfs_password {
                out["obfs"] = json!({ "type": "salamander", "password": obfs });
            }
            out
        }
        Server::Tuic(t) => {
            let mut out = json!({
                "type": "tuic",
                "uuid": t.uuid,
                "password": t.password,
                "tls": quic_tls(&t.host, t.sni.as_deref(), t.insecure, &t.alpn),
            });
            if let Some(cc) = &t.congestion_control {
                out["congestion_control"] = json!(cc);
            }
            if let Some(mode) = &t.udp_relay_mode {
                out["udp_relay_mode"] = json!(mode);
            }
            out
        }
    };
    let (host, port) = server.address();
    let mut out = out;
    out["tag"] = json!(tag);
    out["server"] = json!(host);
    out["server_port"] = json!(port);
    outbounds.push(out);
}

/// TLS для QUIC-протоколов (Hysteria2, TUIC): включён всегда, ALPN по умолчанию h3.
fn quic_tls(host: &str, sni: Option<&str>, insecure: bool, alpn: &[String]) -> Value {
    let mut tls = json!({
        "enabled": true,
        "server_name": sni.unwrap_or(host),
        "alpn": if alpn.is_empty() { vec!["h3".to_string()] } else { alpn.to_vec() },
    });
    if insecure {
        tls["insecure"] = json!(true);
    }
    tls
}

/// Добавляет к outbound'у TCP-протокола блоки `tls` и `transport`.
fn with_tls_and_transport(mut out: Value, host: &str, tls: &Tls, transport: &Transport) -> Value {
    if tls.security != Security::None {
        let mut t = json!({
            "enabled": true,
            "server_name": tls.sni.as_deref().unwrap_or(host),
        });
        if tls.insecure {
            t["insecure"] = json!(true);
        }
        if !tls.alpn.is_empty() {
            t["alpn"] = json!(tls.alpn);
        }
        // Reality работает только поверх uTLS.
        let fingerprint = tls
            .fingerprint
            .clone()
            .or_else(|| (tls.security == Security::Reality).then(|| "chrome".into()));
        if let Some(fp) = fingerprint {
            t["utls"] = json!({ "enabled": true, "fingerprint": fp });
        }
        if tls.security == Security::Reality {
            t["reality"] = json!({
                "enabled": true,
                "public_key": tls.public_key,
                "short_id": tls.short_id.as_deref().unwrap_or(""),
            });
        }
        out["tls"] = t;
    }

    match transport {
        Transport::Tcp => {}
        Transport::Ws { path, host } => {
            let (path, early_data) = split_early_data(path);
            let mut t = json!({ "type": "ws", "path": path });
            if let Some(host) = host {
                t["headers"] = json!({ "Host": host });
            }
            if let Some(ed) = early_data {
                t["max_early_data"] = json!(ed);
                t["early_data_header_name"] = json!("Sec-WebSocket-Protocol");
            }
            out["transport"] = t;
        }
        Transport::Grpc { service_name } => {
            out["transport"] = json!({ "type": "grpc", "service_name": service_name });
        }
        Transport::Httpupgrade { path, host } => {
            let mut t = json!({ "type": "httpupgrade", "path": path });
            if let Some(host) = host {
                t["host"] = json!(host);
            }
            out["transport"] = t;
        }
        Transport::Http { path, host } => {
            let mut t = json!({ "type": "http", "path": path });
            if let Some(host) = host {
                t["host"] = json!([host]);
            }
            out["transport"] = t;
        }
    }
    out
}

/// Xray передаёт early data как `?ed=2048` в пути WebSocket, а sing-box —
/// отдельными полями.
fn split_early_data(path: &str) -> (String, Option<u32>) {
    let Some((base, query)) = path.split_once('?') else {
        return (path.to_string(), None);
    };
    let mut early_data = None;
    let rest: Vec<&str> = query
        .split('&')
        .filter(|kv| match kv.strip_prefix("ed=").map(str::parse::<u32>) {
            Some(Ok(n)) => {
                early_data = Some(n);
                false
            }
            _ => true,
        })
        .collect();
    let path = if rest.is_empty() {
        base.to_string()
    } else {
        format!("{base}?{}", rest.join("&"))
    };
    (path, early_data)
}

fn wireguard_endpoint(w: &WireGuard, tag: &str) -> Value {
    let mut peer = json!({
        "address": w.host,
        "port": w.port,
        "public_key": w.peer_public_key,
        "allowed_ips": w.allowed_ips,
    });
    if let Some(psk) = &w.pre_shared_key {
        peer["pre_shared_key"] = json!(psk);
    }
    if let Some(reserved) = &w.reserved {
        peer["reserved"] = json!(reserved);
    }
    if let Some(keepalive) = w.keepalive {
        peer["persistent_keepalive_interval"] = json!(keepalive);
    }
    json!({
        "type": "wireguard",
        "tag": tag,
        "mtu": w.mtu.unwrap_or(1408),
        "address": w.address,
        "private_key": w.private_key,
        "peers": [peer],
    })
}

/// Куда отправлять то, что перечислено в списках пользователя, и всё остальное.
fn targets(mode: SplitMode) -> (&'static str, &'static str) {
    match mode {
        SplitMode::Bypass => (DIRECT, PROXY),
        SplitMode::Only => (PROXY, DIRECT),
    }
}

fn route(r: &RoutingSettings) -> Value {
    let (listed, fallback) = targets(r.mode);
    let mut rules = vec![
        json!({ "action": "sniff" }),
        json!({ "protocol": "dns", "action": "hijack-dns" }),
        json!({ "ip_is_private": true, "outbound": DIRECT }),
    ];
    if !r.apps.is_empty() {
        rules.push(json!({ "process_name": r.apps, "outbound": listed }));
    }
    if !r.domains.is_empty() {
        rules.push(json!({ "domain_suffix": r.domains, "outbound": listed }));
    }
    if !r.ips.is_empty() {
        rules.push(json!({ "ip_cidr": r.ips, "outbound": listed }));
    }

    let mut rule_sets = Vec::new();
    // Заблокированные ресурсы — через VPN в любом режиме. Правило стоит до
    // «российских сайтов напрямую»: среди заблокированных есть домены в .ru.
    // Явные списки пользователя выше по приоритету.
    if let Some(iplist) = iplist_rule_sets(&r.iplist_groups) {
        rules
            .push(json!({ "rule_set": [&iplist.domains_tag, &iplist.ips_tag], "outbound": PROXY }));
        rule_sets.extend(iplist.rule_sets);
    }
    if direct_ru(r) {
        rules.push(json!({ "domain_suffix": RU_SUFFIXES, "outbound": DIRECT }));
        rules.push(json!({ "rule_set": [RU_GEOSITE, RU_GEOIP], "outbound": DIRECT }));
        rule_sets.extend(ru_files().iter().map(remote_rule_set));
    }

    let mut route = json!({
        "rules": rules,
        "final": fallback,
        "auto_detect_interface": true,
        "default_domain_resolver": DNS_LOCAL,
        "default_http_client": "via-proxy",
    });
    if !rule_sets.is_empty() {
        route["rule_set"] = Value::Array(rule_sets);
    }
    if !r.apps.is_empty() {
        route["find_process"] = json!(true);
    }
    route
}

fn dns(r: &RoutingSettings) -> Value {
    let (listed, fallback) = match r.mode {
        SplitMode::Bypass => (DNS_LOCAL, DNS_REMOTE),
        SplitMode::Only => (DNS_REMOTE, DNS_LOCAL),
    };
    let mut rules = Vec::new();
    if !r.domains.is_empty() {
        rules.push(json!({ "domain_suffix": r.domains, "server": listed }));
    }
    // Провайдеры подменяют DNS-ответы для заблокированных доменов — такие
    // домены резолвим через VPN.
    if let Some(iplist) = iplist_rule_sets(&r.iplist_groups) {
        rules.push(json!({ "rule_set": [iplist.domains_tag], "server": DNS_REMOTE }));
    }
    if direct_ru(r) {
        rules.push(json!({ "domain_suffix": RU_SUFFIXES, "server": DNS_LOCAL }));
        rules.push(json!({ "rule_set": [RU_GEOSITE], "server": DNS_LOCAL }));
    }
    json!({
        "servers": [
            { "type": "https", "tag": DNS_REMOTE, "server": "1.1.1.1", "detour": PROXY },
            { "type": "local", "tag": DNS_LOCAL },
        ],
        "rules": rules,
        "final": fallback,
        "strategy": "prefer_ipv4",
    })
}

fn direct_ru(r: &RoutingSettings) -> bool {
    r.direct_ru && r.mode == SplitMode::Bypass
}

struct IplistRuleSets {
    domains_tag: String,
    ips_tag: String,
    rule_sets: Vec<Value>,
}

/// Удалённый rule-set: откуда качать и куда приложение заранее кладёт копию
/// (относительно рабочего каталога sing-box). Если sing-box не сможет скачать
/// список при старте и копии нет, ядро не запустится вовсе — поэтому копию
/// готовит приложение, а sing-box стартует с ней (`initial_path`).
pub struct RuleSetFile {
    pub tag: String,
    pub url: String,
    pub file: String,
    pub binary: bool,
}

/// Домены и IPv4-подсети выбранных групп — одной ссылкой на каждый вид.
/// В имени — набор групп, чтобы смена групп не подхватила старый список.
pub fn iplist_files(groups: &[String]) -> Vec<RuleSetFile> {
    if groups.is_empty() {
        return vec![];
    }
    let suffix = groups.join("_");
    let query: String = groups.iter().map(|g| format!("&group={g}")).collect();
    vec![
        RuleSetFile {
            tag: format!("iplist-domains-{suffix}"),
            url: format!("{IPLIST_URL}?format=singbox&data=domains{query}"),
            file: format!("iplist-domains-{suffix}.json"),
            binary: false,
        },
        RuleSetFile {
            tag: format!("iplist-ip-{suffix}"),
            url: format!("{IPLIST_URL}?format=srs&data=cidr4{query}"),
            file: format!("iplist-ip-{suffix}.srs"),
            binary: true,
        },
    ]
}

/// Списки заблокированных ресурсов с iplist.opencck.org как remote rule-set.
/// Если sing-box не сможет скачать список при старте, подключение упадёт,
/// поэтому приложение качает их заранее (`initial_path`), а sing-box дальше
/// обновляет сам раз в сутки — напрямую: сервис российский и доступен без VPN.
fn iplist_rule_sets(groups: &[String]) -> Option<IplistRuleSets> {
    let files = iplist_files(groups);
    let [domains, ips] = files.as_slice() else {
        return None;
    };
    let rule_sets = files
        .iter()
        .map(|f| {
            json!({
                "type": "remote",
                "tag": f.tag,
                "format": if f.binary { "binary" } else { "source" },
                "url": f.url,
                "initial_path": f.file,
                "http_client": DIRECT_HTTP,
                "update_interval": "1d",
            })
        })
        .collect();
    let (domains_tag, ips_tag) = (domains.tag.clone(), ips.tag.clone());
    Some(IplistRuleSets {
        domains_tag,
        ips_tag,
        rule_sets,
    })
}

/// Списки geosite/geoip для «российских сайтов напрямую».
pub fn ru_files() -> Vec<RuleSetFile> {
    [(RU_GEOSITE, "sing-geosite"), (RU_GEOIP, "sing-geoip")]
        .into_iter()
        .map(|(tag, repo)| RuleSetFile {
            tag: tag.to_string(),
            url: format!("https://raw.githubusercontent.com/SagerNet/{repo}/rule-set/{tag}.srs"),
            file: format!("{tag}.srs"),
            binary: true,
        })
        .collect()
}

fn remote_rule_set(f: &RuleSetFile) -> Value {
    json!({
        "type": "remote",
        "tag": f.tag,
        "format": "binary",
        "url": f.url,
        "initial_path": f.file,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::parse_import;

    const LINKS: &str = "\
vless://3f6c1a4e-6f1e-4b35-9a9e-1c2d3e4f5a6b@203.0.113.7:443?flow=xtls-rprx-vision&security=reality&sni=www.microsoft.com&pbk=Z84J2IelR9ch3k8VtlVhhs5ycBUlXA7wHBWcBrjqnAw&sid=6ba85179e30d4fc2#Reality
vless://3f6c1a4e-6f1e-4b35-9a9e-1c2d3e4f5a6b@cdn.example.com:443?security=tls&type=ws&path=%2Fws%3Fed%3D2048&host=cdn.example.com&fp=firefox#WS
wireguard://yAnz5TF%2BlXXJte14tji3zlMNq%2Bhd2rYUIgJBgB3fBmk%3D@162.159.192.1:2408?publickey=bmXOC%2BF1FxEMF9dyiK2H5%2F1SUtzH0JuVo51h2wPfgyo%3D&address=172.16.0.2&reserved=1,2,3#WARP
";

    /// Остальные протоколы — для проверки настоящим sing-box.
    const MORE_LINKS: &str = "\
trojan://pw@t.example:443?sni=t.example&type=ws&path=%2Fws#Trojan
vmess://ewogICJ2IjogIjIiLCAicHMiOiAidm0iLCAiYWRkIjogInYuZXhhbXBsZSIsICJwb3J0IjogIjQ0MyIsICJpZCI6ICIzZjZjMWE0ZS02ZjFlLTRiMzUtOWE5ZS0xYzJkM2U0ZjVhNmIiLCAiYWlkIjogIjAiLCAic2N5IjogImF1dG8iLCAibmV0IjogImgyIiwgInBhdGgiOiAiL2gyIiwgImhvc3QiOiAidi5leGFtcGxlIiwgInRscyI6ICJ0bHMiCn0=
ss://Y2hhY2hhMjAtaWV0Zi1wb2x5MTMwNTpzZWNyZXQ@s.example:8388#SS
hy2://pw@h.example:443,20000-30000/?sni=h.example&obfs=salamander&obfs-password=ob#HY2
tuic://3f6c1a4e-6f1e-4b35-9a9e-1c2d3e4f5a6b:pw@u.example:443?congestion_control=bbr&udp_relay_mode=native#TUIC
";

    fn profiles() -> Vec<Profile> {
        let (p, errors) = parse_import(LINKS);
        assert!(errors.is_empty(), "{errors:?}");
        p
    }

    #[test]
    fn single_reality_server() {
        let all = profiles();
        let cfg = build_config(
            &[&all[0]],
            &RoutingSettings::default(),
            &BuildOptions::default(),
        )
        .unwrap();
        let out = &cfg["outbounds"][0];
        assert_eq!(out["tag"], PROXY);
        assert_eq!(out["type"], "vless");
        assert_eq!(out["flow"], "xtls-rprx-vision");
        assert_eq!(out["tls"]["utls"]["fingerprint"], "chrome");
        assert_eq!(out["tls"]["reality"]["short_id"], "6ba85179e30d4fc2");
        assert_eq!(cfg["inbounds"][0]["type"], "tun");
        assert_eq!(
            cfg["inbounds"].as_array().unwrap().len(),
            1,
            "в TUN нет локального прокси"
        );
        assert!(cfg["experimental"].get("clash_api").is_none());
        assert_eq!(cfg["route"]["final"], PROXY);
        assert!(cfg.get("endpoints").is_none());
    }

    #[test]
    fn auto_mode_groups_all_servers() {
        let all = profiles();
        let refs: Vec<&Profile> = all.iter().collect();
        let cfg =
            build_config(&refs, &RoutingSettings::default(), &BuildOptions::default()).unwrap();
        assert_eq!(cfg["outbounds"][0]["type"], "urltest");
        assert_eq!(
            cfg["outbounds"][0]["outbounds"],
            json!(["server-0", "server-1", "server-2"])
        );
        let ws = &cfg["outbounds"][2]["transport"];
        assert_eq!(ws["path"], "/ws");
        assert_eq!(ws["max_early_data"], 2048);
        let wg = &cfg["endpoints"][0];
        assert_eq!(wg["tag"], "server-2");
        assert_eq!(wg["peers"][0]["reserved"], json!([1, 2, 3]));
        assert_eq!(
            wg["private_key"],
            "yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk="
        );
    }

    #[test]
    fn only_mode_routes_list_through_proxy() {
        let all = profiles();
        let routing = RoutingSettings {
            mode: SplitMode::Only,
            domains: vec!["youtube.com".into()],
            apps: vec!["telegram.exe".into()],
            direct_ru: true, // в режиме Only не действует
            ..Default::default()
        };
        let cfg = build_config(&[&all[0]], &routing, &BuildOptions::default()).unwrap();
        let route = &cfg["route"];
        assert_eq!(route["final"], DIRECT);
        assert_eq!(route["find_process"], true);
        assert!(route.get("rule_set").is_none());
        let rules = route["rules"].as_array().unwrap();
        assert!(rules.contains(&json!({ "process_name": ["telegram.exe"], "outbound": PROXY })));
        assert!(rules.contains(&json!({ "domain_suffix": ["youtube.com"], "outbound": PROXY })));
        assert_eq!(cfg["dns"]["final"], DNS_LOCAL);
    }

    #[test]
    fn bypass_with_russian_sites_direct() {
        let all = profiles();
        let routing = RoutingSettings {
            direct_ru: true,
            ..Default::default()
        };
        let cfg = build_config(&[&all[0]], &routing, &BuildOptions::default()).unwrap();
        assert_eq!(cfg["route"]["rule_set"].as_array().unwrap().len(), 2);
        assert_eq!(cfg["dns"]["final"], DNS_REMOTE);
    }

    /// Прогоняет конфиги через настоящий `sing-box check`, если задан
    /// `TUNLY_SINGBOX=/путь/к/sing-box`; иначе тест пропускается.
    #[test]
    fn real_sing_box_accepts_configs() {
        let Some(bin) = std::env::var_os("TUNLY_SINGBOX") else {
            eprintln!("TUNLY_SINGBOX не задан — пропуск");
            return;
        };
        let all = profiles();
        let refs: Vec<&Profile> = all.iter().collect();
        let variants = [
            (vec![refs[0]], RoutingSettings::default()),
            (vec![refs[2]], RoutingSettings::default()),
            (
                refs.clone(),
                RoutingSettings {
                    domains: vec!["youtube.com".into()],
                    ips: vec!["10.0.0.0/8".into()],
                    apps: vec!["telegram.exe".into()],
                    direct_ru: true,
                    ..Default::default()
                },
            ),
            (
                refs.clone(),
                RoutingSettings {
                    mode: SplitMode::Only,
                    domains: vec!["youtube.com".into()],
                    iplist_groups: vec!["discord".into(), "messengers".into()],
                    ..Default::default()
                },
            ),
        ];
        let dir = std::env::temp_dir().join(format!("tunly-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (more, errors) = parse_import(MORE_LINKS);
        assert!(errors.is_empty(), "{errors:?}");
        let every: Vec<&Profile> = all.iter().chain(more.iter()).collect();
        let mut configs: Vec<Value> = variants
            .iter()
            .map(|(selection, routing)| {
                build_config(selection, routing, &BuildOptions::default()).unwrap()
            })
            .collect();
        configs.push(build_probe_config(&refs, "127.0.0.1:9090", "secret"));
        // Kill switch для всех вариантов маршрутизации.
        let blocked: Vec<Value> = configs[..4].iter().cloned().map(to_killswitch).collect();
        configs.extend(blocked);
        configs.push(
            build_config(
                &every,
                &RoutingSettings::default(),
                &BuildOptions::default(),
            )
            .unwrap(),
        );
        configs.push(build_probe_config(&every, "127.0.0.1:9090", "secret"));
        for (i, cfg) in configs.iter().enumerate() {
            let path = dir.join(format!("config-{i}.json"));
            std::fs::write(&path, serde_json::to_vec_pretty(&cfg).unwrap()).unwrap();
            let out = std::process::Command::new(&bin)
                .args(["check", "-c"])
                .arg(&path)
                .output()
                .unwrap();
            assert!(
                out.status.success() && out.stderr.is_empty(),
                "вариант {i}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    #[test]
    fn iplist_groups_always_go_through_vpn() {
        let all = profiles();
        let routing = RoutingSettings {
            mode: SplitMode::Bypass,
            direct_ru: true,
            iplist_groups: vec!["discord".into(), "youtube".into()],
            ..Default::default()
        };
        let cfg = build_config(&[&all[0]], &routing, &BuildOptions::default()).unwrap();
        let rules = cfg["route"]["rules"].as_array().unwrap();
        let iplist = rules
            .iter()
            .position(|r| r["rule_set"][0] == "iplist-domains-discord_youtube")
            .expect("правило iplist");
        let ru = rules
            .iter()
            .position(|r| r["domain_suffix"] == json!(RU_SUFFIXES))
            .unwrap();
        assert!(
            iplist < ru,
            "iplist должен быть раньше «российских напрямую»"
        );
        assert_eq!(rules[iplist]["outbound"], PROXY);
        let sets = cfg["route"]["rule_set"].as_array().unwrap();
        assert_eq!(
            sets[0]["url"],
            "https://iplist.opencck.org/?format=singbox&data=domains&group=discord&group=youtube"
        );
        assert_eq!(sets[1]["format"], "binary");
        assert_eq!(cfg["dns"]["rules"][0]["server"], DNS_REMOTE);
    }

    #[test]
    fn tun_without_ipv6_has_no_v6_pieces() {
        let all = profiles();
        let opts = BuildOptions {
            ipv6: false,
            ..Default::default()
        };
        let cfg = build_config(&[&all[0]], &RoutingSettings::default(), &opts).unwrap();
        let tun = &cfg["inbounds"][0];
        assert_eq!(tun["address"], json!(["172.19.0.1/30"]));
        assert_eq!(tun["strict_route"], false);
        // sing-box выбирает свободное системное имя, включая utunN на macOS.
        assert!(tun.get("interface_name").is_none());
    }

    #[test]
    fn killswitch_rejects_what_went_through_vpn() {
        let all = profiles();
        let routing = RoutingSettings {
            direct_ru: true,
            domains: vec!["bank.example".into()],
            iplist_groups: vec!["youtube".into()],
            ..Default::default()
        };
        let cfg =
            to_killswitch(build_config(&[&all[0]], &routing, &BuildOptions::default()).unwrap());
        // Ни одного пути через VPN-сервер не осталось.
        assert_eq!(
            cfg["outbounds"],
            json!([{ "type": "direct", "tag": DIRECT }])
        );
        assert!(!cfg.to_string().contains(PROXY));
        let rules = cfg["route"]["rules"].as_array().unwrap();
        // Исключения пользователя по-прежнему идут напрямую…
        assert!(rules.contains(&json!({ "domain_suffix": ["bank.example"], "outbound": DIRECT })));
        // …а списки заблокированных и всё остальное — отклоняются.
        assert!(rules
            .iter()
            .any(|r| r["rule_set"][0] == "iplist-domains-youtube" && r["action"] == "reject"));
        assert_eq!(rules.last().unwrap(), &json!({ "action": "reject" }));
        assert_eq!(
            cfg["dns"]["rules"].as_array().unwrap().last().unwrap(),
            &json!({ "action": "reject" })
        );

        // «Только выбранное»: остальное и так шло напрямую, блокируется только список.
        let only = RoutingSettings {
            mode: SplitMode::Only,
            domains: vec!["youtube.com".into()],
            ..Default::default()
        };
        let cfg = to_killswitch(build_config(&[&all[0]], &only, &BuildOptions::default()).unwrap());
        let rules = cfg["route"]["rules"].as_array().unwrap();
        assert!(rules.contains(&json!({ "domain_suffix": ["youtube.com"], "action": "reject" })));
        assert_ne!(rules.last().unwrap(), &json!({ "action": "reject" }));
        assert_eq!(cfg["route"]["final"], DIRECT);
    }

    #[test]
    fn probe_config_lists_every_server() {
        let all = profiles();
        let refs: Vec<&Profile> = all.iter().collect();
        let cfg = build_probe_config(&refs, "127.0.0.1:9090", "s3cret");
        assert!(cfg.get("inbounds").is_none());
        assert_eq!(cfg["outbounds"][0]["tag"], "server-0");
        assert_eq!(cfg["outbounds"][1]["tag"], "server-1");
        assert_eq!(cfg["endpoints"][0]["tag"], "server-2");
        assert_eq!(cfg["route"]["auto_detect_interface"], true);
        assert_eq!(cfg["experimental"]["clash_api"]["secret"], "s3cret");
    }

    #[test]
    fn empty_selection_is_an_error() {
        assert!(build_config(&[], &RoutingSettings::default(), &BuildOptions::default()).is_err());
    }
}
