//! Запуск и остановка процесса sing-box.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

const MAX_LOG_LINES: usize = 500;

pub enum CoreEvent {
    Log(String),
    /// Процесс завершился сам (ошибка, потеря прав и т. п.).
    Exited,
}

pub type EventSink = Arc<dyn Fn(CoreEvent) + Send + Sync>;

#[derive(Default)]
pub struct Core {
    child: Arc<Mutex<Option<Child>>>,
    logs: Arc<StdMutex<VecDeque<String>>>,
}

impl Core {
    /// Путь к sing-box: переменная `TUNLY_SINGBOX`, затем файл рядом с
    /// исполняемым файлом приложения (туда его кладёт Tauri как sidecar),
    /// затем просто `sing-box` из PATH.
    pub fn binary() -> PathBuf {
        if let Some(p) = std::env::var_os("TUNLY_SINGBOX") {
            return p.into();
        }
        let name = if cfg!(windows) {
            "sing-box.exe"
        } else {
            "sing-box"
        };
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
            .filter(|p| p.exists())
            .unwrap_or_else(|| name.into())
    }

    pub async fn start(
        &self,
        bin: &Path,
        config: &Path,
        workdir: &Path,
        sink: EventSink,
    ) -> Result<(), String> {
        // Конфигурацию проверяем, пока прежнее ядро ещё работает: при ошибке
        // оно остаётся нетронутым (работающий VPN или блокировка kill switch).
        let check = core_command(bin)
            .args(["check", "-c"])
            .arg(config)
            .current_dir(workdir)
            .output()
            .await
            .map_err(|e| spawn_error(bin, e))?;
        if !check.status.success() {
            return Err(format!(
                "sing-box отклонил конфигурацию:\n{}",
                String::from_utf8_lossy(&check.stderr).trim()
            ));
        }

        self.stop().await;
        self.logs.lock().unwrap().clear();

        let mut cmd = core_command(bin);
        cmd.args(["run", "-c"])
            .arg(config)
            .current_dir(workdir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| spawn_error(bin, e))?;
        if let Some(out) = child.stdout.take() {
            self.pipe_logs(out, sink.clone());
        }
        if let Some(err) = child.stderr.take() {
            self.pipe_logs(err, sink.clone());
        }

        // Ошибки старта (нет прав на TUN, занят порт) проявляются сразу.
        tokio::time::sleep(Duration::from_millis(800)).await;
        if let Ok(Some(status)) = child.try_wait() {
            let tail = self.recent_logs(8).join("\n");
            return Err(format!(
                "sing-box завершился при запуске ({status}):\n{tail}{}",
                privilege_hint(&tail)
            ));
        }

        *self.child.lock().await = Some(child);
        self.watch_exit(sink);
        Ok(())
    }

    pub async fn stop(&self) {
        let Some(mut child) = self.child.lock().await.take() else {
            return;
        };
        // Корректное завершение даёт sing-box убрать за собой маршруты и TUN.
        #[cfg(unix)]
        if let Some(pid) = child.id() {
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }
            if tokio::time::timeout(Duration::from_secs(3), child.wait())
                .await
                .is_ok()
            {
                return;
            }
        }
        let _ = child.kill().await;
    }

    pub async fn is_running(&self) -> bool {
        let mut guard = self.child.lock().await;
        match guard.as_mut().map(|c| c.try_wait()) {
            Some(Ok(None)) => true,
            Some(_) => {
                *guard = None;
                false
            }
            None => false,
        }
    }

    pub fn recent_logs(&self, n: usize) -> Vec<String> {
        let logs = self.logs.lock().unwrap();
        logs.iter()
            .skip(logs.len().saturating_sub(n))
            .cloned()
            .collect()
    }

    fn pipe_logs(&self, stream: impl AsyncRead + Unpin + Send + 'static, sink: EventSink) {
        let logs = self.logs.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stream).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let line = strip_ansi(&line);
                {
                    let mut logs = logs.lock().unwrap();
                    if logs.len() == MAX_LOG_LINES {
                        logs.pop_front();
                    }
                    logs.push_back(line.clone());
                }
                sink(CoreEvent::Log(line));
            }
        });
    }

    fn watch_exit(&self, sink: EventSink) {
        let child = self.child.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let mut guard = child.lock().await;
                match guard.as_mut().map(|c| c.try_wait()) {
                    // Остановлен через stop() — сообщать не о чем.
                    None => return,
                    Some(Ok(None)) => {}
                    Some(_) => {
                        *guard = None;
                        sink(CoreEvent::Exited);
                        return;
                    }
                }
            }
        });
    }
}

pub(crate) fn core_command(bin: &Path) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(bin);
    // sing-box — консольная программа: без этого флага на Windows при каждом
    // подключении мелькало бы окно консоли.
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
                                     // Если приложение упадёт или его убьют сигналом, RunEvent::Exit не
                                     // наступит — пусть ядро завершится само, а не держит TUN и маршруты.
                                     // (Сигнал привязан к потоку-родителю; рабочие потоки tokio живут
                                     // столько же, сколько рантайм.)
    #[cfg(target_os = "linux")]
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    cmd
}

pub(crate) fn spawn_error(bin: &Path, e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        format!(
            "Не найден sing-box ({}). Выполните `pnpm fetch-core` или укажите путь в переменной TUNLY_SINGBOX.",
            bin.display()
        )
    } else {
        format!("Не удалось запустить sing-box: {e}")
    }
}

/// Подсказка простыми словами к типичным ошибкам запуска ядра.
fn privilege_hint(log: &str) -> &'static str {
    let log = log.to_lowercase();
    if log.contains("operation not permitted")
        || log.contains("access is denied")
        || log.contains("permission denied")
    {
        if cfg!(target_os = "linux") {
            "\n\nЧто делать: для режима TUN нужны права. Выполните один раз:\nsudo setcap cap_net_admin,cap_net_raw,cap_net_bind_service+ep <путь к sing-box>\nили включите «Системный прокси вместо TUN» в настройках."
        } else if cfg!(windows) {
            "\n\nЧто делать: запустите Tunly от имени администратора или включите «Системный прокси вместо TUN» в настройках."
        } else {
            "\n\nЧто делать: на macOS для TUN нужны права root. Включите «Системный прокси вместо TUN» в настройках."
        }
    } else if log.contains("address already in use")
        || log.contains("only one usage of each socket")
    {
        "\n\nЧто делать: нужный порт занят другой программой. Закройте другие VPN-клиенты и подключитесь снова."
    } else if log.contains("wintun")
        || log.contains("file already exists")
        || log.contains("resource busy")
    {
        "\n\nЧто делать: сетевой адаптер VPN занят. Закройте другие VPN-клиенты (или перезагрузите компьютер) и подключитесь снова."
    } else {
        ""
    }
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // ESC [ ... <буква>
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::strip_ansi;

    #[test]
    fn strips_colors() {
        assert_eq!(
            strip_ansi("\u{1b}[36mINFO\u{1b}[0m started"),
            "INFO started"
        );
    }
}
