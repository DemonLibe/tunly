# Tunly

Удобный десктопный VPN-клиент (Windows / macOS / Linux) для **VLESS + Reality** и **WireGuard**.
Интерфейс на Tauri 2 + React, туннелем занимается [sing-box](https://github.com/SagerNet/sing-box).

## Возможности

- **Импорт откуда угодно**: ссылки `vless://` и `wireguard://`, несколько ссылок сразу,
  подписки (`https://…`, в том числе base64 и с заголовком `profile-title`), `.conf`-файлы WireGuard,
  QR-коды со скриншота (Ctrl+V), из файла или перетаскиванием.
- **Подключение в один клик**. Режим «Авто» объединяет все серверы в группу `urltest`:
  sing-box сам выбирает самый быстрый и каждые 3 минуты проверяет выбор.
  Пинг до VLESS-серверов показывается в списке.
- **Раздельное туннелирование**:
  - «Всё через VPN, кроме…» или «Только выбранное»;
  - по сайтам (с поддоменами), IP/подсетям и приложениям (имя процесса);
  - пресет «Российские сайты напрямую»: `.ru/.su/.рф` и geosite/geoip `ru`.
  - **списки заблокированных ресурсов [iplist.opencck.org](https://iplist.opencck.org/ru)**: YouTube, Discord,
    мессенджеры, соцсети, ИИ-сервисы и другие группы всегда идут через VPN, и DNS для них тоже через VPN
    (против подмены ответов провайдером). В один клик: «VPN только для заблокированного».
- Режим **системного прокси вместо TUN**: работает без прав администратора. На Windows и macOS
  прокси `127.0.0.1:2080` выставляется в системе автоматически, на Linux его нужно указать в программах.

## Релизы: macOS (Apple Silicon) и Windows

Собираются в GitHub Actions (`.github/workflows/release.yml`) на настоящих macOS- и Windows-машинах:

```bash
git push origin main:release   # сборка Mac + Windows и релиз v<версия из tauri.conf.json>
```

Или вручную: **Actions → Release → Run workflow**; установщики появятся в артефактах запуска.

**Windows.** Приложение запрашивает права администратора (UAC) при запуске: без них не создать TUN-адаптер.
Установщик не подписан, поэтому SmartScreen покажет предупреждение: «Подробнее → Выполнить в любом случае».

**macOS.** Сборка подписана ad-hoc, без Apple Developer ID. При первом запуске:
правый клик по приложению → «Открыть», или «Системные настройки → Конфиденциальность и безопасность → Всё равно открыть».
Если macOS пишет, что приложение «повреждено»: `xattr -dr com.apple.quarantine /Applications/Tunly.app`.
TUN на macOS требует root, поэтому по умолчанию включён режим **системного прокси**:
sing-box сам выставляет прокси в настройках сети, и браузеры с большинством программ идут через VPN.

## Сборка

Нужны Rust, Node.js 18+, pnpm и [системные зависимости Tauri](https://tauri.app/start/prerequisites/).

```bash
pnpm install
pnpm fetch-core        # скачивает sing-box в src-tauri/binaries/
pnpm tauri dev         # запуск в режиме разработки
pnpm tauri build       # установщик для текущей ОС
```

`fetch-core` берёт sing-box **1.14.3** (`SING_BOX_VERSION=… pnpm fetch-core` — другая версия).
Без sidecar'а можно указать путь к готовому бинарнику: `TUNLY_SINGBOX=/path/to/sing-box`.

### Права для TUN

TUN-режим перехватывает весь трафик системы, и для этого нужны права:

- **Windows** — запуск от имени администратора;
- **Linux** — один раз выдать бинарнику capabilities:
  `sudo setcap cap_net_admin,cap_net_raw,cap_net_bind_service+ep <путь к sing-box>`;
- **macOS** — запуск от root.

Если прав нет, клиент покажет подсказку. Можно включить «Системный прокси вместо TUN» на вкладке «Маршруты».

## Тесты

```bash
cd src-tauri
cargo test
# с проверкой сгенерированных конфигов настоящим sing-box:
TUNLY_SINGBOX=$PWD/binaries/sing-box-<triple> cargo test
```

## Устройство

```
src-tauri/src/
  profile.rs   разбор ссылок, подписок и .conf
  routing.rs   настройки раздельного туннелирования и нормализация ввода
  singbox.rs   генерация конфига sing-box (TUN, DNS, правила, urltest)
  engine.rs    запуск/остановка sing-box, журнал, корректное завершение
  net.rs       загрузка подписок и TCP-пинг
  store.rs     состояние в app_data_dir/state.json
  lib.rs       команды Tauri
src/           интерфейс на React
```

## Что дальше

- Иконка в трее, автозапуск, автоподключение, kill switch.
- Статистика трафика и показ сервера, выбранного в «Авто» (через Clash API sing-box).
- Привилегированный helper для macOS, чтобы TUN работал без запуска от root.
- Подпись: Apple Developer ID + нотаризация, сертификат для Windows.
- Другие протоколы: Hysteria2, Trojan, Shadowsocks, VMess, xhttp.
- На Windows — Job Object, чтобы sing-box гарантированно завершался вместе с приложением
  (на Linux это уже сделано через `PR_SET_PDEATHSIG`).
