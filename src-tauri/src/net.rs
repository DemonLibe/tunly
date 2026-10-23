//! Сетевые утилиты: загрузка подписок и замер задержки до серверов.

use std::time::{Duration, Instant};

use tokio::net::{lookup_host, TcpStream};
use tokio::time::timeout;

use crate::profile::decode_base64;

pub struct FetchedSubscription {
    pub title: Option<String>,
    pub body: String,
}

/// Префикс ошибки «сертификат сервера подписки не прошёл проверку». Интерфейс
/// по нему предлагает загрузить подписку без проверки.
pub const UNTRUSTED_CERT: &str = "untrusted-certificate:";

/// `insecure` — не проверять TLS-сертификат. Панели вроде 3x-ui часто отдают
/// подписку по `https://IP:порт` с самоподписанным сертификатом или
/// сертификатом на домен; пользователь соглашается на это явно.
pub async fn fetch_subscription(url: &str, insecure: bool) -> Result<FetchedSubscription, String> {
    let client = reqwest::Client::builder()
        .user_agent(concat!("Tunly/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(20))
        .danger_accept_invalid_certs(insecure)
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client.get(url).send().await.map_err(|e| {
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
    let body = resp
        .text()
        .await
        .map_err(|e| format!("Не удалось прочитать подписку: {}", error_chain(&e)))?;
    Ok(FetchedSubscription { title, body })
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

/// Время установки TCP-соединения в миллисекундах; `None` — сервер недоступен.
/// Для WireGuard (UDP) так не измерить — там выбор делает `urltest` в sing-box.
pub async fn tcp_ping(host: &str, port: u16) -> Option<u32> {
    let addr = timeout(Duration::from_secs(3), lookup_host((host, port)))
        .await
        .ok()?
        .ok()?
        .next()?;
    let start = Instant::now();
    timeout(Duration::from_secs(3), TcpStream::connect(addr))
        .await
        .ok()?
        .ok()?;
    Some(start.elapsed().as_millis().max(1) as u32)
}
