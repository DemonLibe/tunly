//! Замер «реальной задержки»: HTTP-запрос через каждый сервер.
//!
//! TCP-пинг до IP сервера мало что говорит о VLESS/Reality: рукопожатие с
//! адресом проходит, даже когда сервер не работает или соединение режет DPI.
//! Поэтому запускаем временный sing-box со всеми серверами и спрашиваем у его
//! Clash API время HEAD-запроса через каждый из них (как v2rayN и Hiddify).

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use futures::stream::{self, StreamExt};
use serde_json::Value;
use tokio::io::AsyncReadExt;

use crate::engine::{core_command, spawn_error};

/// Сколько ждать ответа от одного сервера.
const TIMEOUT_MS: u32 = 5000;
/// Сколько серверов проверять одновременно.
const PARALLEL: usize = 16;

pub struct Probe {
    port: u16,
    secret: String,
}

/// Свободный локальный порт: берём у ОС и сразу отпускаем.
pub fn free_port() -> Result<u16, String> {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .map_err(|e| format!("Нет свободного локального порта: {e}"))
}

impl Probe {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            port: free_port()?,
            secret: uuid::Uuid::new_v4().to_string(),
        })
    }

    pub fn controller(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    pub fn secret(&self) -> &str {
        &self.secret
    }

    /// Запускает sing-box с `config` (из `build_probe_config`) и возвращает
    /// задержку в мс для серверов `tags`; `None` — сервер не ответил.
    pub async fn run(
        &self,
        bin: &Path,
        workdir: &Path,
        config: &Value,
        tags: &[String],
        url: &str,
    ) -> Result<Vec<Option<u32>>, String> {
        // Своё имя на каждый замер: параллельные замеры не затирают друг друга.
        let path = workdir.join(format!("probe-{}.json", self.port));
        std::fs::write(&path, serde_json::to_vec(config).unwrap())
            .map_err(|e| format!("Не удалось записать конфигурацию замера: {e}"))?;

        let mut child = core_command(bin)
            .args(["run", "-c"])
            .arg(&path)
            .current_dir(workdir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| spawn_error(bin, e))?;

        let client = reqwest::Client::builder()
            // Системный HTTP(S)_PROXY не должен перехватывать запросы к 127.0.0.1.
            .no_proxy()
            .timeout(Duration::from_millis(TIMEOUT_MS as u64 + 3000))
            .build()
            .map_err(|e| e.to_string())?;
        let base = format!("http://{}", self.controller());
        let auth = format!("Bearer {}", self.secret);

        // Ждём, пока поднимется Clash API (обычно доли секунды).
        let mut ready = false;
        for _ in 0..50 {
            if let Ok(Some(status)) = child.try_wait() {
                let mut err = String::new();
                if let Some(mut stderr) = child.stderr.take() {
                    let _ = stderr.read_to_string(&mut err).await;
                }
                return Err(format!(
                    "sing-box не запустился для замера ({status}):\n{}",
                    err.trim()
                ));
            }
            let ping = client
                .get(format!("{base}/version"))
                .header("Authorization", &auth)
                .send()
                .await;
            if ping.is_ok_and(|r| r.status().is_success()) {
                ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if !ready {
            let _ = child.kill().await;
            return Err("sing-box не ответил при замере задержки".into());
        }

        let encoded_url: String = url::form_urlencoded::byte_serialize(url.as_bytes()).collect();
        // Владеющие строки: с `&String` в стриме Tauri не выводит `Send` для команды.
        let delays = stream::iter(tags.to_vec())
            .map(|tag| {
                let req = client
                    .get(format!(
                        "{base}/proxies/{tag}/delay?timeout={TIMEOUT_MS}&url={encoded_url}"
                    ))
                    .header("Authorization", &auth);
                async move {
                    let resp = req.send().await.ok()?;
                    if !resp.status().is_success() {
                        return None;
                    }
                    let body: Value = serde_json::from_slice(&resp.bytes().await.ok()?).ok()?;
                    body["delay"].as_u64().filter(|d| *d > 0).map(|d| d as u32)
                }
            })
            .buffered(PARALLEL)
            .collect::<Vec<_>>()
            .await;

        let _ = child.kill().await;
        let _ = std::fs::remove_file(&path);
        Ok(delays)
    }
}
