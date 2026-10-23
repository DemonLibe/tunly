//! Сетевые утилиты: загрузка подписок и замер задержки до серверов.

use std::time::{Duration, Instant};

use tokio::net::{lookup_host, TcpStream};
use tokio::time::timeout;

use crate::profile::decode_base64;

pub struct FetchedSubscription {
    pub title: Option<String>,
    pub body: String,
}

pub async fn fetch_subscription(url: &str) -> Result<FetchedSubscription, String> {
    let client = reqwest::Client::builder()
        .user_agent(concat!("Tunly/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Не удалось загрузить подписку: {e}"))?;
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
        .map_err(|e| format!("Не удалось прочитать подписку: {e}"))?;
    Ok(FetchedSubscription { title, body })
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
