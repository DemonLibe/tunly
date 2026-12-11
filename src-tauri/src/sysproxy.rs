//! Снятие системного прокси Windows после остановки ядра.
//!
//! sing-box с `set_system_proxy` сам возвращает настройки только при штатном
//! завершении. На Windows процесс останавливается через TerminateProcess,
//! и без этого браузеры остались бы смотреть на мёртвый 127.0.0.1:<порт>.

/// Выключает системный прокси, если он указывает на наш локальный порт.
/// Чужие настройки (корпоративный прокси и т. п.) не трогаем.
#[cfg(windows)]
pub fn clear_if_ours(port: u16) {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::Networking::WinInet::{
        InternetQueryOptionW, InternetSetOptionW, INTERNET_OPTION_PER_CONNECTION_OPTION,
        INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED, INTERNET_PER_CONN_FLAGS,
        INTERNET_PER_CONN_OPTIONW, INTERNET_PER_CONN_OPTIONW_0, INTERNET_PER_CONN_OPTION_LISTW,
        INTERNET_PER_CONN_PROXY_SERVER, PROXY_TYPE_DIRECT,
    };

    unsafe {
        let mut option = INTERNET_PER_CONN_OPTIONW {
            dwOption: INTERNET_PER_CONN_PROXY_SERVER,
            Value: INTERNET_PER_CONN_OPTIONW_0 { dwValue: 0 },
        };
        let mut list = INTERNET_PER_CONN_OPTION_LISTW {
            dwSize: size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32,
            pszConnection: null_mut(),
            dwOptionCount: 1,
            dwOptionError: 0,
            pOptions: &mut option,
        };
        let mut size = list.dwSize;
        if InternetQueryOptionW(
            null(),
            INTERNET_OPTION_PER_CONNECTION_OPTION,
            &mut list as *mut _ as *mut c_void,
            &mut size,
        ) == 0
        {
            return;
        }
        let ptr = option.Value.pszValue;
        if ptr.is_null() {
            return;
        }
        let len = (0..).take_while(|&i| *ptr.add(i) != 0).count();
        let server = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
        GlobalFree(ptr as _);
        if !server.contains(&format!("127.0.0.1:{port}")) {
            return;
        }

        let mut flags = INTERNET_PER_CONN_OPTIONW {
            dwOption: INTERNET_PER_CONN_FLAGS,
            Value: INTERNET_PER_CONN_OPTIONW_0 {
                dwValue: PROXY_TYPE_DIRECT,
            },
        };
        list.pOptions = &mut flags;
        InternetSetOptionW(
            null(),
            INTERNET_OPTION_PER_CONNECTION_OPTION,
            &list as *const _ as *const c_void,
            list.dwSize,
        );
        // Сообщаем браузерам и системе, что настройки поменялись.
        InternetSetOptionW(null(), INTERNET_OPTION_SETTINGS_CHANGED, null(), 0);
        InternetSetOptionW(null(), INTERNET_OPTION_REFRESH, null(), 0);
    }
}

/// На macOS и Linux ядро останавливается сигналом SIGTERM и само
/// возвращает настройки прокси.
#[cfg(not(windows))]
pub fn clear_if_ours(_port: u16) {}

/// Убеждаемся, что macOS направляет HTTP(S) через локальный прокси Tunly.
#[cfg(target_os = "macos")]
pub async fn verify_macos_proxy(port: u16) -> Result<(), String> {
    use std::time::Duration;

    // Между запуском sing-box и обновлением Dynamic Store бывает задержка.
    for _ in 0..8 {
        let output = tokio::time::timeout(
            Duration::from_secs(1),
            tokio::process::Command::new("/usr/sbin/scutil")
                .arg("--proxy")
                .kill_on_drop(true)
                .output(),
        )
        .await;
        if let Ok(Ok(output)) = output {
            if output.status.success()
                && macos_proxy_matches(&String::from_utf8_lossy(&output.stdout), port)
            {
                return Ok(());
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    Err(format!(
        "macOS не активировала HTTP- и HTTPS-прокси Tunly (127.0.0.1:{port}). \
        Проверьте раздел «Сеть → Подробнее → Прокси» текущего подключения, \
        а также настройки другого VPN или автоматического прокси, затем повторите подключение."
    ))
}

#[cfg(any(test, target_os = "macos"))]
fn macos_proxy_matches(output: &str, port: u16) -> bool {
    let mut fields = std::collections::HashMap::new();
    let mut depth = 0usize;
    for line in output.lines().map(str::trim) {
        if line.ends_with('{') {
            depth += 1;
        } else if line == "}" {
            depth = depth.saturating_sub(1);
        } else if depth == 1 {
            if let Some((key, value)) = line.split_once(" : ") {
                fields.insert(key, value);
            }
        }
    }

    [
        ("HTTPEnable", "HTTPProxy", "HTTPPort"),
        ("HTTPSEnable", "HTTPSProxy", "HTTPSPort"),
    ]
    .into_iter()
    .all(|(enabled, host, port_key)| {
        fields.get(enabled) == Some(&"1")
            && fields.get(host) == Some(&"127.0.0.1")
            && fields
                .get(port_key)
                .and_then(|value| value.parse::<u16>().ok())
                == Some(port)
    })
}

#[cfg(test)]
mod tests {
    use super::macos_proxy_matches;

    #[test]
    fn checks_both_effective_proxies_and_ignores_scoped_values() {
        let active = r#"<dictionary> {
            HTTPEnable : 1
            HTTPProxy : 127.0.0.1
            HTTPPort : 2080
            HTTPSEnable : 1
            HTTPSProxy : 127.0.0.1
            HTTPSPort : 2080
            __SCOPED__ : <dictionary> {
                en1 : <dictionary> {
                    HTTPSEnable : 0
                    HTTPSPort : 8080
                }
            }
        }"#;
        assert!(macos_proxy_matches(active, 2080));
        assert!(!macos_proxy_matches(active, 8080));
        assert!(!macos_proxy_matches(
            &active.replacen("HTTPSEnable : 1", "HTTPSEnable : 0", 1),
            2080
        ));
        assert!(!macos_proxy_matches(
            &active.replacen("HTTPSProxy : 127.0.0.1", "HTTPSProxy : 192.0.2.1", 1),
            2080
        ));
    }
}
