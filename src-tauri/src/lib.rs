mod engine;
mod net;
mod probe;
mod profile;
mod routing;
mod singbox;
mod store;
mod sysproxy;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};

use crate::engine::{Core, CoreEvent};
use crate::profile::{parse_import, Profile};
use crate::routing::RoutingSettings;
use crate::singbox::BuildOptions;
use crate::store::{Selection, Store, Subscription};

struct AppCtx {
    store: Mutex<Store>,
    core: Core,
    state_file: PathBuf,
    workdir: PathBuf,
    /// Текущее подключение: как спросить у sing-box статистику.
    session: Mutex<Option<Session>>,
    /// Пользователь хочет быть подключён — при падении ядра переподключаемся.
    wanted: AtomicBool,
    reconnect_attempts: AtomicU32,
    /// Запуск и остановка ядра по одному: автопереподключение, кнопка и трей
    /// иначе могут запускать sing-box одновременно.
    start_lock: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
struct Session {
    controller: String,
    secret: String,
    /// Тег outbound'а в конфиге → id профиля.
    tags: Vec<(String, String)>,
    started: Instant,
    /// Порт локального прокси в режиме без TUN.
    proxy_port: Option<u16>,
}

impl AppCtx {
    /// Забывает текущее подключение и снимает выставленный им системный прокси.
    fn end_session(&self) {
        if let Some(port) = self
            .session
            .lock()
            .unwrap()
            .take()
            .and_then(|s| s.proxy_port)
        {
            sysproxy::clear_if_ours(port);
        }
    }
}

/// Сколько раз подряд пытаться поднять упавшее ядро.
const MAX_RECONNECTS: u32 = 3;

impl AppCtx {
    /// Изменяет состояние и сразу сохраняет его на диск.
    fn update<T>(&self, f: impl FnOnce(&mut Store) -> T) -> Result<T, String> {
        let mut store = self.store.lock().unwrap();
        let result = f(&mut store);
        store.save(&self.state_file)?;
        Ok(result)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StateView {
    profiles: Vec<Profile>,
    subscriptions: Vec<Subscription>,
    routing: RoutingSettings,
    selected: Selection,
    proxy_only: bool,
    connected: bool,
    /// Порт локального прокси текущего подключения (режим без TUN).
    proxy_port: Option<u16>,
}

#[derive(Serialize)]
struct ImportReport {
    added: usize,
    errors: Vec<String>,
}

#[tauri::command]
async fn get_state(ctx: State<'_, AppCtx>) -> Result<StateView, String> {
    let connected = ctx.core.is_running().await;
    let s = ctx.store.lock().unwrap().clone();
    Ok(StateView {
        profiles: s.profiles,
        subscriptions: s.subscriptions,
        routing: s.routing,
        selected: s.selected,
        proxy_only: s.proxy_only,
        connected,
        proxy_port: ctx
            .session
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|s| s.proxy_port),
    })
}

/// Принимает всё, что пользователь мог вставить: ссылку на подписку,
/// одну или несколько ссылок `vless://` / `wireguard://`, base64 или конфиг WireGuard.
#[tauri::command]
async fn import_text(
    ctx: State<'_, AppCtx>,
    text: String,
    insecure: Option<bool>,
) -> Result<ImportReport, String> {
    let text = text.trim();
    let is_subscription_url = (text.starts_with("https://") || text.starts_with("http://"))
        && !text.contains(char::is_whitespace);

    if is_subscription_url {
        let insecure = insecure.unwrap_or(false);
        let fetched = net::fetch_subscription(text, insecure).await?;
        let (profiles, errors) = parse_import(&fetched.body);
        if profiles.is_empty() {
            return Err(no_servers_error(&errors));
        }
        let added =
            ctx.update(|s| s.upsert_subscription(text, fetched.title, insecure, profiles))?;
        return Ok(ImportReport { added, errors });
    }

    let (profiles, errors) = parse_import(text);
    if profiles.is_empty() {
        return Err(no_servers_error(&errors));
    }
    let added = ctx.update(|s| s.add_profiles(profiles))?;
    Ok(ImportReport { added, errors })
}

#[tauri::command]
async fn refresh_subscriptions(app: AppHandle) -> Result<Vec<String>, String> {
    refresh_subs(&app, None).await
}

/// Обновляет подписки; с `older_than` — только те, что давно не обновлялись.
async fn refresh_subs(
    app: &AppHandle,
    older_than: Option<Duration>,
) -> Result<Vec<String>, String> {
    let ctx = app.state::<AppCtx>();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let subs: Vec<(String, bool)> = ctx
        .store
        .lock()
        .unwrap()
        .subscriptions
        .iter()
        .filter(|s| older_than.is_none_or(|age| now.saturating_sub(s.updated_at) >= age.as_secs()))
        .map(|s| (s.url.clone(), s.insecure))
        .collect();
    if subs.is_empty() {
        return Ok(vec![]);
    }
    let results = futures::future::join_all(
        subs.iter()
            .map(|(u, insecure)| net::fetch_subscription(u, *insecure)),
    )
    .await;

    let mut errors = Vec::new();
    ctx.update(|store| {
        for ((url, insecure), result) in subs.iter().zip(results) {
            match result.map(|f| (f.title, parse_import(&f.body).0)) {
                Ok((title, profiles)) if !profiles.is_empty() => {
                    store.upsert_subscription(url, title, *insecure, profiles);
                }
                Ok(_) => errors.push(format!("{url}: нет поддерживаемых серверов")),
                Err(e) => errors.push(format!(
                    "{url}: {}",
                    e.strip_prefix(net::UNTRUSTED_CERT).unwrap_or(&e)
                )),
            }
        }
    })?;
    let _ = app.emit("state-changed", ());
    Ok(errors)
}

/// Подписки обновляются в фоне раз в 12 часов, пока приложение запущено.
async fn auto_refresh_subscriptions(app: AppHandle) {
    const EVERY: Duration = Duration::from_secs(12 * 60 * 60);
    loop {
        if let Err(e) = refresh_subs(&app, Some(EVERY)).await {
            eprintln!("автообновление подписок: {e}");
        }
        tokio::time::sleep(Duration::from_secs(30 * 60)).await;
    }
}

#[tauri::command]
fn delete_profile(ctx: State<'_, AppCtx>, id: String) -> Result<(), String> {
    ctx.update(|s| s.remove_profile(&id))
}

#[tauri::command]
fn delete_subscription(ctx: State<'_, AppCtx>, id: String) -> Result<(), String> {
    ctx.update(|s| s.remove_subscription(&id))
}

#[tauri::command]
fn select(ctx: State<'_, AppCtx>, selection: Selection) -> Result<(), String> {
    ctx.update(|s| s.selected = selection)
}

#[tauri::command]
fn set_routing(ctx: State<'_, AppCtx>, routing: RoutingSettings) -> Result<SavedRouting, String> {
    let (routing, rejected) = routing.normalized();
    ctx.update(|s| s.routing = routing.clone())?;
    Ok(SavedRouting { routing, rejected })
}

#[derive(Serialize)]
struct SavedRouting {
    routing: RoutingSettings,
    /// Строки, которые не удалось разобрать и которые не сохранены.
    rejected: Vec<String>,
}

#[tauri::command]
fn set_proxy_only(ctx: State<'_, AppCtx>, value: bool) -> Result<(), String> {
    ctx.update(|s| s.proxy_only = value)
}

#[tauri::command]
async fn ping_all(ctx: State<'_, AppCtx>) -> Result<HashMap<String, Option<u32>>, String> {
    let profiles: Vec<Profile> = ctx.store.lock().unwrap().profiles.clone();
    if profiles.is_empty() {
        return Ok(HashMap::new());
    }
    let refs: Vec<&Profile> = profiles.iter().collect();
    let tags: Vec<String> = (0..refs.len()).map(singbox::server_tag).collect();
    let probe = probe::Probe::new()?;
    let config = singbox::build_probe_config(&refs, &probe.controller(), probe.secret());
    let delays = probe
        .run(
            &Core::binary(),
            &ctx.workdir,
            &config,
            &tags,
            singbox::PROBE_URL,
        )
        .await?;
    Ok(profiles.into_iter().map(|p| p.id).zip(delays).collect())
}

#[tauri::command]
async fn connect(app: AppHandle) -> Result<(), String> {
    vpn_on(&app).await
}

async fn vpn_on(app: &AppHandle) -> Result<(), String> {
    let ctx = app.state::<AppCtx>();
    ctx.wanted.store(true, Ordering::SeqCst);
    ctx.reconnect_attempts.store(0, Ordering::SeqCst);
    let result = start_vpn(app).await;
    if result.is_err() {
        ctx.wanted.store(false, Ordering::SeqCst);
    }
    result
}

async fn vpn_off(app: &AppHandle) {
    let ctx = app.state::<AppCtx>();
    ctx.wanted.store(false, Ordering::SeqCst);
    let _guard = ctx.start_lock.lock().await;
    ctx.core.stop().await;
    ctx.end_session();
    set_connected(app, false);
}

/// Сообщает интерфейсу и трею, подключён ли VPN.
fn set_connected(app: &AppHandle, connected: bool) {
    let _ = app.emit("core-state", connected);
    if let Some(tray) = app.try_state::<TrayItems>() {
        let _ = tray.toggle.set_text(if connected {
            "Отключить VPN"
        } else {
            "Подключить VPN"
        });
        if let Some(icon) = app.tray_by_id("main") {
            let png: &[u8] = if connected {
                include_bytes!("../icons/tray-on.png")
            } else {
                include_bytes!("../icons/tray-off.png")
            };
            if let Ok(image) = tauri::image::Image::from_bytes(png) {
                let _ = icon.set_icon(Some(image));
            }
            let _ = icon.set_tooltip(Some(if connected {
                "Tunly — защищено"
            } else {
                "Tunly — отключено"
            }));
        }
    }
}

struct TrayItems {
    toggle: MenuItem<tauri::Wry>,
}

fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    let toggle = MenuItem::with_id(app, "toggle", "Подключить VPN", true, None::<&str>)?;
    let show = MenuItem::with_id(app, "show", "Открыть Tunly", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Выход", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[&toggle, &show, &PredefinedMenuItem::separator(app)?, &quit],
    )?;
    TrayIconBuilder::with_id("main")
        .icon(tauri::image::Image::from_bytes(include_bytes!(
            "../icons/tray-off.png"
        ))?)
        .tooltip("Tunly — отключено")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "toggle" => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let running = app.state::<AppCtx>().core.is_running().await;
                    if running {
                        vpn_off(&app).await;
                    } else if let Err(e) = vpn_on(&app).await {
                        show_window(&app);
                        let _ = app.emit("notice", e);
                    }
                });
            }
            "show" => show_window(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_window(tray.app_handle());
            }
        })
        .build(app)?;
    app.manage(TrayItems { toggle });
    Ok(())
}

/// Собирает конфигурацию по текущим настройкам и (пере)запускает sing-box.
/// Future упакован явно: `start_vpn` → падение ядра → `reconnect` → `start_vpn`
/// образуют цикл, и без этого компилятор не выводит `Send`.
fn start_vpn(app: &AppHandle) -> BoxFuture<'_, Result<(), String>> {
    Box::pin(start_vpn_inner(app))
}

async fn start_vpn_inner(app: &AppHandle) -> Result<(), String> {
    let ctx = app.state::<AppCtx>();
    let _guard = ctx.start_lock.lock().await;
    // Пока ждали очереди, пользователь мог нажать «Отключить».
    if !ctx.wanted.load(Ordering::SeqCst) {
        return Err("Подключение отменено".into());
    }
    let routing = ctx.store.lock().unwrap().routing.clone();
    // Недоступный источник списков не должен оставлять пользователя совсем
    // без VPN: подключаемся без этих правил и предупреждаем.
    let mut warnings = Vec::new();
    let skip_iplist =
        net::prefetch_rule_sets(&singbox::iplist_files(&routing.iplist_groups), &ctx.workdir)
            .await
            .map_err(|e| {
                warnings.push(format!(
                    "{e}\nСписки заблокированных ресурсов временно не действуют."
                ))
            })
            .is_err();
    let wants_ru = routing.direct_ru && routing.mode == routing::SplitMode::Bypass;
    let skip_ru = wants_ru
        && net::prefetch_rule_sets(&singbox::ru_files(), &ctx.workdir)
            .await
            .map_err(|e| {
                warnings.push(format!(
                    "{e}\nПравило «Российские сайты напрямую» временно не действует — весь трафик идёт через VPN."
                ))
            })
            .is_err();
    if !warnings.is_empty() {
        let _ = app.emit("notice", warnings.join("\n\n"));
    }

    let controller = format!("127.0.0.1:{}", probe::free_port()?);
    let secret = uuid::Uuid::new_v4().to_string();
    // Свободный порт вместо фиксированного: 2080 занят у NekoRay/Throne.
    let mixed_port = probe::free_port()?;
    let (config, tags, proxy_port) = {
        let store = ctx.store.lock().unwrap();
        let targets = store.connect_targets()?;
        let opts = BuildOptions {
            tun: !store.proxy_only,
            mixed_port,
            controller: Some((controller.clone(), secret.clone())),
        };
        let proxy_port = store.proxy_only.then_some(mixed_port);
        let tags: Vec<(String, String)> = if let [single] = targets.as_slice() {
            vec![(singbox::PROXY.to_string(), single.id.clone())]
        } else {
            targets
                .iter()
                .enumerate()
                .map(|(i, p)| (singbox::server_tag(i), p.id.clone()))
                .collect()
        };
        let mut routing = store.routing.clone();
        if skip_iplist {
            routing.iplist_groups.clear();
        }
        if skip_ru {
            routing.direct_ru = false;
        }
        (
            singbox::build_config(&targets, &routing, &opts)?,
            tags,
            proxy_port,
        )
    };
    let config_path = ctx.workdir.join("config.json");
    std::fs::write(&config_path, serde_json::to_vec_pretty(&config).unwrap())
        .map_err(|e| format!("Не удалось записать конфигурацию: {e}"))?;

    let handle = app.clone();
    let sink: engine::EventSink = Arc::new(move |event| match event {
        CoreEvent::Log(line) => {
            let _ = handle.emit("core-log", line);
        }
        CoreEvent::Exited => {
            let handle = handle.clone();
            tauri::async_runtime::spawn(async move { reconnect(handle).await });
        }
    });
    // Core::start сначала останавливает прежнее ядро; если новое не
    // поднялось, VPN выключен — сообщаем об этом трею и интерфейсу.
    if let Err(e) = ctx
        .core
        .start(&Core::binary(), &config_path, &ctx.workdir, sink)
        .await
    {
        ctx.end_session();
        set_connected(app, false);
        return Err(e);
    }
    // Прежнее ядро остановлено — его системный прокси новое переписало сами.
    *ctx.session.lock().unwrap() = Some(Session {
        controller,
        secret,
        tags,
        started: Instant::now(),
        proxy_port,
    });
    set_connected(app, true);
    Ok(())
}

/// Ядро завершилось само (сбой, смена сети, сон компьютера) — поднимаем его
/// снова, если пользователь не отключался.
async fn reconnect(app: AppHandle) {
    let ctx = app.state::<AppCtx>();
    let lasted = ctx
        .session
        .lock()
        .unwrap()
        .as_ref()
        .map(|s| s.started.elapsed());
    // Упавшее ядро не успело снять системный прокси.
    ctx.end_session();
    // Долгая сессия — это не «падает при старте», счёт попыток заново.
    if lasted.is_some_and(|d| d > Duration::from_secs(60)) {
        ctx.reconnect_attempts.store(0, Ordering::SeqCst);
    }
    while ctx.wanted.load(Ordering::SeqCst) {
        let attempt = ctx.reconnect_attempts.fetch_add(1, Ordering::SeqCst) + 1;
        if attempt > MAX_RECONNECTS {
            break;
        }
        let _ = app.emit("core-reconnecting", attempt);
        tokio::time::sleep(Duration::from_secs(2 * attempt as u64)).await;
        if !ctx.wanted.load(Ordering::SeqCst) {
            return;
        }
        match start_vpn(&app).await {
            Ok(()) => return,
            Err(e) => {
                let _ = app.emit("core-log", format!("Переподключение не удалось: {e}"));
            }
        }
    }
    // Сюда попадаем и когда пользователь сам отключился во время попыток —
    // тогда о сбое не сообщаем.
    if ctx.wanted.swap(false, Ordering::SeqCst) {
        let _ = app.emit("core-failed", ());
        set_connected(&app, false);
    }
}

#[tauri::command]
async fn disconnect(app: AppHandle) -> Result<(), String> {
    vpn_off(&app).await;
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Stats {
    /// Байт отправлено / получено с начала подключения.
    upload: u64,
    download: u64,
    /// Профиль, через который сейчас идёт трафик (в «Авто» — выбор urltest).
    current: Option<String>,
}

#[tauri::command]
async fn stats(ctx: State<'_, AppCtx>) -> Result<Option<Stats>, String> {
    let Some(s) = ctx.session.lock().unwrap().clone() else {
        return Ok(None);
    };
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .map_err(|e| e.to_string())?;
    let get = |path: &str| {
        client
            .get(format!("http://{}{path}", s.controller))
            .header("Authorization", format!("Bearer {}", s.secret))
            .send()
    };
    let json = |resp: reqwest::Response| async move {
        serde_json::from_slice::<serde_json::Value>(&resp.bytes().await.ok()?).ok()
    };

    let Some(conns) = get("/connections").await.ok().map(json) else {
        return Ok(None);
    };
    let conns = conns.await.unwrap_or_default();
    let current = if let [(_, id)] = s.tags.as_slice() {
        Some(id.clone())
    } else {
        let now = match get(&format!("/proxies/{}", singbox::PROXY)).await {
            Ok(resp) => json(resp)
                .await
                .and_then(|v| v["now"].as_str().map(str::to_string)),
            Err(_) => None,
        };
        now.and_then(|tag| {
            s.tags
                .iter()
                .find(|(t, _)| *t == tag)
                .map(|(_, id)| id.clone())
        })
    };
    Ok(Some(Stats {
        upload: conns["uploadTotal"].as_u64().unwrap_or(0),
        download: conns["downloadTotal"].as_u64().unwrap_or(0),
        current,
    }))
}

#[tauri::command]
fn get_logs(ctx: State<'_, AppCtx>) -> Vec<String> {
    ctx.core.recent_logs(500)
}

fn no_servers_error(errors: &[String]) -> String {
    let mut msg = "Не найдено поддерживаемых серверов (VLESS, WireGuard).".to_string();
    for e in errors.iter().take(5) {
        msg.push_str("\n• ");
        msg.push_str(e);
    }
    msg
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        // Окно прячется в трей, и его легко запустить второй раз — вместо второго
        // экземпляра (и второго ядра) показываем уже запущенный.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_window(app)
        }))
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let state_file = dir.join("state.json");
            app.manage(AppCtx {
                store: Mutex::new(Store::load(&state_file)),
                core: Core::default(),
                state_file,
                workdir: dir,
                session: Mutex::new(None),
                wanted: AtomicBool::new(false),
                reconnect_attempts: AtomicU32::new(0),
                start_lock: tokio::sync::Mutex::new(()),
            });
            setup_tray(app)?;
            tauri::async_runtime::spawn(auto_refresh_subscriptions(app.handle().clone()));
            Ok(())
        })
        // Крестик прячет окно в трей: VPN продолжает работать. Выход — из меню трея.
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            import_text,
            refresh_subscriptions,
            delete_profile,
            delete_subscription,
            select,
            set_routing,
            set_proxy_only,
            ping_all,
            connect,
            disconnect,
            stats,
            get_logs,
        ])
        .build(tauri::generate_context!())
        .expect("ошибка запуска приложения");

    app.run(|app, event| match event {
        // Не оставляем sing-box (и маршруты TUN) после выхода.
        RunEvent::Exit => {
            let ctx = app.state::<AppCtx>();
            tauri::async_runtime::block_on(ctx.core.stop());
            ctx.end_session();
        }
        // macOS: клик по иконке в Dock возвращает спрятанное окно.
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_window(app),
        _ => {}
    });
}
