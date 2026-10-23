//! Загрузка подписок и списков iplist.opencck.org.

use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::profile::decode_base64;
use crate::singbox::IplistFile;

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

/// Заранее скачивает списки iplist.opencck.org в `dir`, чтобы sing-box стартовал
/// с ними (`initial_path`), даже если сам скачать не сможет. Свежие (моложе
/// суток) не перекачиваются; при сбое загрузки годится и старая копия.
pub async fn prefetch_iplist(files: &[IplistFile], dir: &Path) -> Result<(), String> {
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
                "Не удалось скачать списки заблокированных ресурсов с iplist.opencck.org: {e}\n\n\
                     Проверьте интернет или отключите группы на вкладке «Маршруты»."
            ))
            }
        }
    }
    Ok(())
}

async fn download_list(client: &reqwest::Client, f: &IplistFile) -> Result<Vec<u8>, String> {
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
