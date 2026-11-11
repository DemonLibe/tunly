//! Запуск Tunly при входе в систему.
//!
//! На macOS и Linux — обычный автозапуск (LaunchAgent / .desktop) через
//! плагин Tauri. На Windows он не годится: приложение требует прав
//! администратора, а такие программы из автозагрузки система молча не
//! запускает. Там создаётся задача Планировщика с повышенными правами.

use tauri::AppHandle;

/// Аргумент автозапуска: окно не показывается, приложение сидит в трее.
pub const HIDDEN_ARG: &str = "--hidden";

#[cfg(not(windows))]
pub fn is_enabled(app: &AppHandle) -> bool {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[cfg(not(windows))]
pub fn set(app: &AppHandle, enabled: bool) -> Result<(), String> {
    use tauri_plugin_autostart::ManagerExt;
    let launcher = app.autolaunch();
    let result = if enabled {
        launcher.enable()
    } else if launcher.is_enabled().unwrap_or(false) {
        launcher.disable()
    } else {
        Ok(())
    };
    result.map_err(|e| format!("Не удалось изменить автозапуск: {e}"))
}

#[cfg(windows)]
const TASK_NAME: &str = "Tunly";

#[cfg(windows)]
fn schtasks(args: &[&str]) -> std::io::Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("schtasks")
        .args(args)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
}

#[cfg(windows)]
pub fn is_enabled(_app: &AppHandle) -> bool {
    schtasks(&["/Query", "/TN", TASK_NAME]).is_ok_and(|o| o.status.success())
}

#[cfg(windows)]
pub fn set(_app: &AppHandle, enabled: bool) -> Result<(), String> {
    let fail = |detail: String| format!("Не удалось изменить автозапуск: {detail}");
    if !enabled {
        if is_enabled(_app) {
            let out =
                schtasks(&["/Delete", "/TN", TASK_NAME, "/F"]).map_err(|e| fail(e.to_string()))?;
            if !out.status.success() {
                return Err(fail(
                    String::from_utf8_lossy(&out.stderr).trim().to_string(),
                ));
            }
        }
        return Ok(());
    }

    let exe = std::env::current_exe().map_err(|e| fail(e.to_string()))?;
    let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
        (Ok(domain), Ok(name)) => format!("{domain}\\{name}"),
        (_, Ok(name)) => name,
        _ => return Err(fail("не удалось определить пользователя".into())),
    };
    // Задача описывается XML: только так можно отключить условие «запускать
    // лишь при питании от сети», из-за которого на ноутбуке от батареи
    // автозапуск не срабатывал бы.
    let xml = task_xml(&exe.to_string_lossy(), &user);
    let path = std::env::temp_dir().join("tunly-autostart.xml");
    // Планировщик ждёт UTF-16 с BOM.
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
    std::fs::write(&path, bytes).map_err(|e| fail(e.to_string()))?;
    let out = schtasks(&[
        "/Create",
        "/TN",
        TASK_NAME,
        "/XML",
        &path.to_string_lossy(),
        "/F",
    ]);
    let _ = std::fs::remove_file(&path);
    let out = out.map_err(|e| fail(e.to_string()))?;
    if !out.status.success() {
        return Err(fail(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn task_xml(exe: &str, user: &str) -> String {
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>{HIDDEN_ARG}</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
        user = esc(user),
        exe = esc(exe),
    )
}

#[cfg(test)]
mod tests {
    use super::task_xml;

    #[test]
    fn task_xml_escapes_and_runs_hidden() {
        let xml = task_xml(r"C:\Program Files\R&D <x>\tunly.exe", r"PC\Иван");
        assert!(xml.contains(r"<Command>C:\Program Files\R&amp;D &lt;x&gt;\tunly.exe</Command>"));
        assert!(xml.contains("<Arguments>--hidden</Arguments>"));
        assert!(xml.contains(r"<UserId>PC\Иван</UserId>"));
        assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
    }
}
