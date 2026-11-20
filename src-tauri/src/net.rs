//! Загрузка подписок и списков iplist.opencck.org.

use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::profile::decode_base64;
use crate::singbox::RuleSetFile;
use crate::store::SubscriptionUsage;

pub struct FetchedSubscription {
    pub title: Option<String>,
    pub body: String,
    pub usage: Option<SubscriptionUsage>,
    /// Почему провайдер не выдал серверы, если он сообщил это заголовками.
    pub denial: Option<String>,
}

/// Причина отказа из служебных заголовков ответа (Remnawave и совместимые).
fn denial_reason(headers: &reqwest::header::HeaderMap) -> Option<String> {
    let get = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
    };
    let yes = |name: &str| get(name).is_some_and(|v| v.eq_ignore_ascii_case("true"));
    if yes("x-hwid-max-devices-reached") {
        return Some(
            "достигнут лимит устройств подписки. Удалите лишнее устройство в личном кабинете \
             или боте провайдера и обновите подписку."
                .into(),
        );
    }
    if yes("x-hwid-not-supported") {
        return Some("провайдер не принял идентификатор устройства от этого приложения.".into());
    }
    match get("x-device-error") {
        Some("unknown_not_allowed") => Some(
            "провайдер разрешает подключение только из приложений своего списка, и Tunly в нём нет. \
             Попросите поддержку провайдера добавить Tunly или возьмите в личном кабинете \
             отдельные ссылки на серверы (vless://…) — их можно вставить напрямую."
                .into(),
        ),
        Some(code) if !code.is_empty() => Some(format!("провайдер отклонил устройство (код «{code}»).")),
        _ => None,
    }
}

/// `upload=123; download=456; total=1000; expire=1767225600`
fn parse_userinfo(header: &str) -> Option<SubscriptionUsage> {
    let mut found = false;
    let mut field = |name: &str| {
        header
            .split(';')
            .filter_map(|kv| kv.split_once('='))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case(name))
            .and_then(|(_, v)| v.trim().parse::<u64>().ok())
            .inspect(|_| found = true)
            .unwrap_or(0)
    };
    let usage = SubscriptionUsage {
        used: field("upload").saturating_add(field("download")),
        total: field("total"),
        expire: field("expire"),
    };
    found.then_some(usage)
}

/// Префикс ошибки «сертификат сервера подписки не прошёл проверку». Интерфейс
/// по нему предлагает загрузить подписку без проверки.
pub const UNTRUSTED_CERT: &str = "untrusted-certificate:";

/// `insecure` — не проверять TLS-сертификат. Панели вроде 3x-ui часто отдают
/// подписку по `https://IP:порт` с самоподписанным сертификатом или
/// сертификатом на домен; пользователь соглашается на это явно.
/// `device_id` передаётся как `x-hwid` вместе с типом системы: провайдеры с
/// лимитом устройств (Remnawave и др.) без этого не выдают серверы.
pub async fn fetch_subscription(
    url: &str,
    insecure: bool,
    device_id: &str,
) -> Result<FetchedSubscription, String> {
    let client = reqwest::Client::builder()
        .user_agent(concat!("Tunly/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(20))
        .danger_accept_invalid_certs(insecure)
        .build()
        .map_err(|e| e.to_string())?;
    let os = match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        other => other,
    };
    let mut request = client
        .get(url)
        .header("x-device-os", os)
        .header("x-device-model", "Desktop");
    if !device_id.is_empty() {
        request = request.header("x-hwid", device_id);
    }
    let resp = request.send().await.map_err(|e| {
        let detail = error_chain(&e);
        if e.is_timeout() {
            "Сервер подписки не ответил за 20 секунд".to_string()
        } else if !insecure && is_certificate_error(&detail) {
            format!("{UNTRUSTED_CERT}{detail}")
        } else {
            format!("Не удалось загрузить подписку: {detail}")
        }
    })?;
    if !resp.status().is_success() {
        return Err(format!("Сервер подписки ответил {}", resp.status()));
    }
    // Панели Marzban / 3x-ui / Remnawave передают название в `profile-title`,
    // иногда в виде `base64:...`.
    let title = resp
        .headers()
        .get("profile-title")
        .and_then(|v| v.to_str().ok())
        .map(|t| match t.strip_prefix("base64:") {
            Some(b64) => decode_base64(b64).unwrap_or_default(),
            None => t.to_string(),
        })
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    let denial = denial_reason(resp.headers());
    let usage = resp
        .headers()
        .get("subscription-userinfo")
        .and_then(|v| v.to_str().ok())
        .and_then(parse_userinfo);
    let body = resp
        .text()
        .await
        .map_err(|e| format!("Не удалось прочитать подписку: {}", error_chain(&e)))?;
    Ok(FetchedSubscription {
        title,
        body,
        usage,
        denial,
    })
}

/// reqwest печатает только верхний уровень («error sending request»),
/// а настоящая причина — в цепочке `source()`.
fn error_chain(e: &dyn std::error::Error) -> String {
    let mut parts = vec![e.to_string()];
    let mut cur = e.source();
    while let Some(s) = cur {
        let text = s.to_string();
        if !parts.iter().any(|p| p.contains(&text)) {
            parts.push(text);
        }
        cur = s.source();
    }
    parts.join(": ")
}

fn is_certificate_error(detail: &str) -> bool {
    let d = detail.to_lowercase();
    [
        "certificate",
        "unknownissuer",
        "notvalidforname",
        "self signed",
        "self-signed",
    ]
    .iter()
    .any(|k| d.contains(k))
}

/// Заранее скачивает rule-set'ы в `dir`, чтобы sing-box стартовал с ними
/// (`initial_path`), даже если сам скачать не сможет. Свежие (моложе суток)
/// не перекачиваются; при сбое загрузки годится и старая копия.
pub async fn prefetch_rule_sets(files: &[RuleSetFile], dir: &Path) -> Result<(), String> {
    const FRESH: Duration = Duration::from_secs(24 * 60 * 60);
    let client = reqwest::Client::builder()
        .user_agent(concat!("Tunly/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;

    for f in files {
        let path = dir.join(&f.file);
        let age = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok());
        if age.is_some_and(|a| a < FRESH) {
            continue;
        }
        match download_list(&client, f).await {
            Ok(bytes) => {
                let tmp = path.with_extension("tmp");
                std::fs::write(&tmp, &bytes)
                    .and_then(|_| std::fs::rename(&tmp, &path))
                    .map_err(|e| format!("Не удалось сохранить список iplist: {e}"))?;
            }
            Err(_) if age.is_some() => {} // старая копия лучше, чем никакой
            Err(e) => {
                return Err(format!(
                    "Не удалось скачать {}: {e}",
                    f.url.split('/').nth(2).unwrap_or("список")
                ))
            }
        }
    }
    Ok(())
}

async fn download_list(client: &reqwest::Client, f: &RuleSetFile) -> Result<Vec<u8>, String> {
    let resp = client
        .get(&f.url)
        .send()
        .await
        .map_err(|e| error_chain(&e))?;
    if !resp.status().is_success() {
        return Err(format!("сервер ответил {}", resp.status()));
    }
    let bytes = resp.bytes().await.map_err(|e| error_chain(&e))?.to_vec();
    // Защита от HTML-страницы ошибки вместо списка.
    let valid = if f.binary {
        bytes.starts_with(b"SRS")
    } else {
        serde_json::from_slice::<serde_json::Value>(&bytes).is_ok_and(|v| v.get("rules").is_some())
    };
    if !valid {
        return Err("сервис вернул не список rule-set".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_denial_headers() {
        let mut h = reqwest::header::HeaderMap::new();
        assert!(denial_reason(&h).is_none());
        h.insert("x-device-error", "unknown_not_allowed".parse().unwrap());
        assert!(denial_reason(&h)
            .unwrap()
            .contains("только из приложений своего списка"));
        let mut h = reqwest::header::HeaderMap::new();
        h.insert("x-hwid-max-devices-reached", "true".parse().unwrap());
        assert!(denial_reason(&h).unwrap().contains("лимит устройств"));
    }

    #[test]
    fn userinfo_header() {
        let u = parse_userinfo("upload=100; download=900;total=5000; expire=1767225600").unwrap();
        assert_eq!((u.used, u.total, u.expire), (1000, 5000, 1767225600));
        // Безлимит без срока.
        let u = parse_userinfo("upload=1; download=2; total=0").unwrap();
        assert_eq!((u.used, u.total, u.expire), (3, 0, 0));
        assert!(parse_userinfo("nothing useful").is_none());
    }
}
