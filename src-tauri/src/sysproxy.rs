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
