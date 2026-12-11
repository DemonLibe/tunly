mod autostart;
mod engine;
mod net;
mod probe;
mod profile;
mod routing;
mod singbox;
mod store;
mod sysproxy;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};

use crate::engine::{Core, CoreEvent};
use crate::profile::{parse_import, Profile};
use crate::routing::RoutingSettings;
use crate::singbox::BuildOptions;
use crate::store::{AppSettings, Selection, Store, Subscription};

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
    probe_lock: tokio::sync::Mutex<()>,
    subscription_refresh_lock: tokio::sync::Mutex<()>,
    unavailable_servers: Mutex<HashSet<String>>,
    /// Ошибка автоподключения при запуске: интерфейс забирает её, когда загрузится.
    startup_notice: Mutex<Option<String>>,
    /// Работает kill switch: VPN оборвался, и трафик заблокирован.
    blocked: AtomicBool,
    /// В системе нет IPv6 — TUN строится без него (выясняется при первой ошибке).
    no_ipv6: AtomicBool,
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
    settings: AppSettings,
    /// Запускается ли Tunly при входе в систему.
    autostart: bool,
    /// Kill switch сработал: VPN отключился, интернет заблокирован.
    blocked: bool,
}

#[derive(Serialize)]
struct ImportReport {
    added: usize,
    errors: Vec<String>,
}

#[tauri::command]
async fn get_state(app: AppHandle, ctx: State<'_, AppCtx>) -> Result<StateView, String> {
    // Во время блокировки ядро тоже работает, но это не подключение.
    let running = ctx.core.is_running().await;
    let blocked = ctx.blocked.load(Ordering::SeqCst) && running;
    let connected = !blocked && running && ctx.session.lock().unwrap().is_some();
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
        settings: s.settings,
        autostart: autostart::is_enabled(&app),
        blocked,
    })
}

#[tauri::command]
fn set_settings(ctx: State<'_, AppCtx>, settings: AppSettings) -> Result<(), String> {
    ctx.update(|s| s.settings = settings)
}

#[tauri::command]
fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), String> {
    autostart::set(&app, enabled)
}

#[tauri::command]
fn rename_profile(app: AppHandle, id: String, name: String) -> Result<(), String> {
    app.state::<AppCtx>()
        .update(|s| s.rename_profile(&id, &name))??;
    refresh_tray_servers(&app);
    Ok(())
}

/// Буфер обмена читается на стороне Rust: во встроенном WebView
/// `navigator.clipboard` доступен не везде и спрашивает разрешение.
#[tauri::command]
fn read_clipboard(app: AppHandle) -> Result<String, String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    app.clipboard()
        .read_text()
        .map_err(|_| "В буфере обмена нет текста".to_string())
}

#[tauri::command]
fn write_clipboard(app: AppHandle, text: String) -> Result<(), String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    app.clipboard()
        .write_text(text)
        .map_err(|e| format!("Не удалось скопировать: {e}"))
}

#[tauri::command]
fn take_startup_notice(ctx: State<'_, AppCtx>) -> Option<String> {
    ctx.startup_notice.lock().unwrap().take()
}

#[derive(Serialize)]
struct IpInfo {
    ip: String,
    /// Двухбуквенный код страны.
    country: Option<String>,
}

/// Внешний IP, каким его видят сайты: наглядная проверка, что VPN работает.
/// В режиме системного прокси запрос идёт через локальный прокси, в TUN —
/// как любой трафик системы.
#[tauri::command]
async fn external_ip(ctx: State<'_, AppCtx>) -> Result<Option<IpInfo>, String> {
    let proxy_port = ctx
        .session
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|s| s.proxy_port);
    let mut builder = reqwest::Client::builder().timeout(Duration::from_secs(6));
    builder = match proxy_port {
        Some(port) => builder.proxy(
            reqwest::Proxy::all(format!("http://127.0.0.1:{port}")).map_err(|e| e.to_string())?,
        ),
        None => builder.no_proxy(),
    };
    let client = builder.build().map_err(|e| e.to_string())?;
    let Ok(resp) = client
        .get("https://www.cloudflare.com/cdn-cgi/trace")
        .send()
        .await
    else {
        return Ok(None);
    };
    let Ok(text) = resp.text().await else {
        return Ok(None);
    };
    Ok(parse_trace(&text))
}

/// Ответ Cloudflare `/cdn-cgi/trace`: строки `ключ=значение`.
fn parse_trace(text: &str) -> Option<IpInfo> {
    let field = |name: &str| {
        text.lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let ip = field("ip")?;
    ip.parse::<std::net::IpAddr>().ok()?;
    Some(IpInfo {
        ip,
        country: field("loc").filter(|c| c.len() == 2 && c != "XX"),
    })
}

/// Принимает всё, что пользователь мог вставить: ссылку на подписку,
/// одну или несколько ссылок `vless://` / `wireguard://`, base64 или конфиг WireGuard.
#[tauri::command]
async fn import_text(
    app: AppHandle,
    text: String,
    insecure: Option<bool>,
) -> Result<ImportReport, String> {
    let ctx = app.state::<AppCtx>();
    let text = text.trim();
    let is_subscription_url = (text.starts_with("https://") || text.starts_with("http://"))
        && !text.contains(char::is_whitespace);

    if is_subscription_url {
        let _refresh = ctx.subscription_refresh_lock.lock().await;
        let insecure = insecure.unwrap_or(false);
        let device_id = ctx.store.lock().unwrap().device_id.clone();
        let fetched = net::fetch_subscription(text, insecure, &device_id).await?;
        let (profiles, errors) = parse_import(&fetched.body);
        let profiles = real_servers(profiles, fetched.denial.as_deref())?;
        if profiles.is_empty() {
            return Err(no_servers_error(&errors));
        }
        let usage = fetched.usage;
        let added = ctx.update(|s| {
            let added = s.upsert_subscription(text, fetched.title, insecure, profiles);
            s.set_subscription_usage(text, usage);
            added
        })?;
        refresh_tray_servers(&app);
        return Ok(ImportReport { added, errors });
    }

    let (profiles, errors) = parse_import(text);
    if profiles.is_empty() {
        return Err(no_servers_error(&errors));
    }
    let added = ctx.update(|s| s.add_profiles(profiles))?;
    refresh_tray_servers(&app);
    Ok(ImportReport { added, errors })
}

#[tauri::command]
async fn refresh_subscriptions(app: AppHandle, id: Option<String>) -> Result<Vec<String>, String> {
    refresh_subs(&app, id.as_deref(), None).await
}

#[tauri::command]
fn rename_subscription(app: AppHandle, id: String, name: String) -> Result<(), String> {
    app.state::<AppCtx>()
        .update(|store| store.rename_subscription(&id, &name))??;
    refresh_tray_servers(&app);
    Ok(())
}

/// Обновляет подписки; с `older_than` — только те, что давно не обновлялись.
async fn refresh_subs(
    app: &AppHandle,
    id: Option<&str>,
    older_than: Option<Duration>,
) -> Result<Vec<String>, String> {
    let ctx = app.state::<AppCtx>();
    let _refresh = ctx.subscription_refresh_lock.lock().await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let subs: Vec<(String, String, bool)> = ctx
        .store
        .lock()
        .unwrap()
        .subscriptions
        .iter()
        .filter(|s| id.is_none_or(|id| s.id == id))
        .filter(|s| older_than.is_none_or(|age| now.saturating_sub(s.updated_at) >= age.as_secs()))
        .map(|s| (s.id.clone(), s.url.clone(), s.insecure))
        .collect();
    if subs.is_empty() {
        return if id.is_some() {
            Err("Подписка больше не существует".into())
        } else {
            Ok(vec![])
        };
    }
    let device_id = ctx.store.lock().unwrap().device_id.clone();
    let results = futures::future::join_all(
        subs.iter()
            .map(|(_, url, insecure)| net::fetch_subscription(url, *insecure, &device_id)),
    )
    .await;

    let mut errors = Vec::new();
    ctx.update(|store| {
        for ((id, url, insecure), result) in subs.iter().zip(results) {
            // Подписку могли удалить, пока сервер отвечал.
            if !store.subscriptions.iter().any(|sub| &sub.id == id) {
                continue;
            }
            // Отказ провайдера (одни заглушки) не должен стирать рабочие серверы.
            let parsed = result.and_then(|f| {
                let profiles = real_servers(parse_import(&f.body).0, f.denial.as_deref())?;
                Ok((f.title, f.usage, profiles))
            });
            match parsed {
                Ok((title, usage, profiles)) if !profiles.is_empty() => {
                    store.upsert_subscription(url, title, *insecure, profiles);
                    store.set_subscription_usage(url, usage);
                }
                Ok(_) => errors.push(format!("{}: нет поддерживаемых серверов", host_of(url))),
                Err(e) => errors.push(format!(
                    "{}: {}",
                    host_of(url),
                    e.strip_prefix(net::UNTRUSTED_CERT).unwrap_or(&e)
                )),
            }
        }
    })?;
    refresh_tray_servers(app);
    let _ = app.emit("state-changed", ());
    Ok(errors)
}

/// Подписки обновляются в фоне раз в 12 часов, пока приложение запущено.
async fn auto_refresh_subscriptions(app: AppHandle) {
    const EVERY: Duration = Duration::from_secs(12 * 60 * 60);
    loop {
        if let Err(e) = refresh_subs(&app, None, Some(EVERY)).await {
            eprintln!("автообновление подписок: {e}");
        }
        tokio::time::sleep(Duration::from_secs(30 * 60)).await;
    }
}

#[tauri::command]
fn delete_profile(app: AppHandle, id: String) -> Result<(), String> {
    app.state::<AppCtx>().update(|s| s.remove_profile(&id))?;
    refresh_tray_servers(&app);
    Ok(())
}

#[tauri::command]
fn delete_subscription(app: AppHandle, id: String) -> Result<(), String> {
    app.state::<AppCtx>()
        .update(|s| s.remove_subscription(&id))?;
    refresh_tray_servers(&app);
    Ok(())
}

#[tauri::command]
fn select(app: AppHandle, selection: Selection) -> Result<(), String> {
    set_selection(&app, selection)
}

fn set_selection(app: &AppHandle, selection: Selection) -> Result<(), String> {
    app.state::<AppCtx>().update(|store| {
        if let Selection::Profile(id) = &selection {
            if !store.profiles.iter().any(|profile| &profile.id == id) {
                return Err("Выбранный сервер больше не существует".to_string());
            }
        }
        store.selected = selection;
        Ok(())
    })??;
    refresh_tray_servers(app);
    Ok(())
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
async fn ping_all(
    app: AppHandle,
    subscription_id: Option<String>,
) -> Result<HashMap<String, Option<u32>>, String> {
    let ctx = app.state::<AppCtx>();
    let _probe = ctx.probe_lock.lock().await;
    measure_servers(&app, &ctx, subscription_id.as_deref()).await
}

async fn measure_servers(
    app: &AppHandle,
    ctx: &AppCtx,
    subscription_id: Option<&str>,
) -> Result<HashMap<String, Option<u32>>, String> {
    let profiles: Vec<Profile> = ctx
        .store
        .lock()
        .unwrap()
        .profiles
        .iter()
        .filter(|profile| {
            subscription_id.is_none_or(|id| profile.subscription_id.as_deref() == Some(id))
        })
        .cloned()
        .collect();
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
    let results: HashMap<_, _> = profiles.into_iter().map(|p| p.id).zip(delays).collect();
    {
        let mut unavailable = ctx.unavailable_servers.lock().unwrap();
        if subscription_id.is_none() {
            unavailable.clear();
        }
        for (id, delay) in &results {
            if delay.is_none() {
                unavailable.insert(id.clone());
            } else {
                unavailable.remove(id);
            }
        }
    }
    refresh_tray_servers(app);
    Ok(results)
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
    // Отключение вручную снимает и блокировку kill switch.
    ctx.blocked.store(false, Ordering::SeqCst);
    set_connected(app, false);
}

/// Kill switch: поднимает «блокирующее» ядро вместо упавшего VPN. Вызывается
/// под `start_lock`. Возвращает, включилась ли блокировка.
async fn engage_killswitch(app: &AppHandle) -> bool {
    let ctx = app.state::<AppCtx>();
    let config = {
        let store = ctx.store.lock().unwrap();
        // В режиме системного прокси блокировать нечем: TUN не используется.
        if !store.settings.kill_switch || store.proxy_only {
            return false;
        }
        let Ok(targets) = store.connect_targets() else {
            return false;
        };
        let opts = BuildOptions {
            ipv6: !ctx.no_ipv6.load(Ordering::SeqCst),
            ..Default::default()
        };
        singbox::build_config(&targets, &store.routing, &opts)
            .ok()
            .map(singbox::to_killswitch)
    };
    let Some(config) = config else {
        return false;
    };
    let path = ctx.workdir.join("killswitch.json");
    if std::fs::write(&path, serde_json::to_vec_pretty(&config).unwrap()).is_err() {
        return false;
    }
    let handle = app.clone();
    let sink: engine::EventSink = Arc::new(move |event| match event {
        CoreEvent::Log(line) => {
            let _ = handle.emit("core-log", line);
        }
        // Блокирующее ядро само завершилось — блокировки больше нет.
        CoreEvent::Exited => {
            handle
                .state::<AppCtx>()
                .blocked
                .store(false, Ordering::SeqCst);
            set_connected(&handle, false);
        }
    });
    let engaged = ctx
        .core
        .start(&Core::binary(), &path, &ctx.workdir, sink)
        .await
        .is_ok();
    ctx.blocked.store(engaged, Ordering::SeqCst);
    set_connected(app, false);
    engaged
}

const TRAY_ID: &str = "tunly-tray";

#[derive(Clone, Copy)]
enum TrayStatus {
    Offline,
    Connected,
    Blocked,
}

impl TrayStatus {
    fn tooltip(self) -> &'static str {
        match self {
            Self::Offline => "Tunly — отключено",
            Self::Connected => "Tunly — защищено",
            Self::Blocked => "Tunly — интернет заблокирован (kill switch)",
        }
    }

    fn image(self) -> tauri::Result<tauri::image::Image<'static>> {
        #[cfg(target_os = "macos")]
        let png: &[u8] = match self {
            Self::Offline => include_bytes!("../icons/tray-mac-off.png"),
            Self::Connected => include_bytes!("../icons/tray-mac-on.png"),
            Self::Blocked => include_bytes!("../icons/tray-mac-blocked.png"),
        };
        #[cfg(not(target_os = "macos"))]
        let png: &[u8] = match self {
            Self::Offline => include_bytes!("../icons/tray-off.png"),
            Self::Connected => include_bytes!("../icons/tray-on.png"),
            Self::Blocked => include_bytes!("../icons/tray-blocked.png"),
        };
        tauri::image::Image::from_bytes(png)
    }
}

/// Сообщает интерфейсу и трею состояние VPN.
fn set_connected(app: &AppHandle, connected: bool) {
    let blocked = app.state::<AppCtx>().blocked.load(Ordering::SeqCst);
    let status = if connected {
        TrayStatus::Connected
    } else if blocked {
        TrayStatus::Blocked
    } else {
        TrayStatus::Offline
    };
    let _ = app.emit("core-state", connected);

    if let Some(tray) = app.try_state::<TrayItems>() {
        let _ = tray.toggle.set_text(match status {
            TrayStatus::Connected => "Отключить VPN",
            TrayStatus::Offline | TrayStatus::Blocked => "Подключить VPN",
        });
        let _ = tray
            .unblock
            .set_enabled(matches!(status, TrayStatus::Blocked));
        if let Some(icon) = app.tray_by_id(TRAY_ID) {
            if let Ok(image) = status.image() {
                let _ = icon.set_icon_with_as_template(Some(image), cfg!(target_os = "macos"));
            }
            let _ = icon.set_tooltip(Some(status.tooltip()));
        }
    }
}

struct TrayItems {
    toggle: MenuItem<tauri::Wry>,
    unblock: MenuItem<tauri::Wry>,
    servers: Submenu<tauri::Wry>,
    show_servers: CheckMenuItem<tauri::Wry>,
    action: tokio::sync::Mutex<()>,
}

fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        #[cfg(target_os = "macos")]
        let _ = app.show();
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

const TRAY_AUTO: &str = "tray-server-auto";
const TRAY_PROFILE_PREFIX: &str = "tray-profile:";

struct TrayServerGroup<'a> {
    name: &'a str,
    servers: Vec<&'a Profile>,
    unavailable: Vec<&'a Profile>,
}

fn tray_server_groups<'a>(
    store: &'a Store,
    unavailable: &HashSet<String>,
) -> Vec<TrayServerGroup<'a>> {
    let group = |name| TrayServerGroup {
        name,
        servers: Vec::new(),
        unavailable: Vec::new(),
    };
    let mut groups = vec![group("Добавленные вручную")];
    let mut indexes = HashMap::new();
    for subscription in &store.subscriptions {
        indexes.insert(subscription.id.as_str(), groups.len());
        groups.push(group(subscription.display_name()));
    }
    for profile in &store.profiles {
        let index = profile
            .subscription_id
            .as_deref()
            .and_then(|id| indexes.get(id).copied())
            .unwrap_or_default();
        let group = &mut groups[index];
        if unavailable.contains(&profile.id) {
            group.unavailable.push(profile);
        } else {
            group.servers.push(profile);
        }
    }
    groups.retain(|group| !group.servers.is_empty() || !group.unavailable.is_empty());
    groups
}

fn append_tray_profiles(
    app: &AppHandle,
    menu: &Submenu<tauri::Wry>,
    profiles: Vec<&Profile>,
    selected: &Selection,
) -> tauri::Result<()> {
    for profile in profiles {
        menu.append(&CheckMenuItem::with_id(
            app,
            format!("{TRAY_PROFILE_PREFIX}{}", profile.id),
            &profile.name,
            true,
            matches!(selected, Selection::Profile(id) if id == &profile.id),
            None::<&str>,
        )?)?;
    }
    Ok(())
}

fn populate_tray_servers(
    app: &AppHandle,
    menu: &Submenu<tauri::Wry>,
    store: &Store,
    unavailable: &HashSet<String>,
) -> tauri::Result<()> {
    for index in (0..menu.items()?.len()).rev() {
        menu.remove_at(index)?;
    }
    menu.set_enabled(!store.profiles.is_empty())?;
    menu.append(&CheckMenuItem::with_id(
        app,
        TRAY_AUTO,
        "Авто — самый быстрый",
        true,
        store.selected == Selection::Auto,
        None::<&str>,
    )?)?;
    if !store.hide_tray_servers {
        menu.append(&MenuItem::with_id(
            app,
            "tray-check-servers",
            "Проверить доступность",
            true,
            None::<&str>,
        )?)?;
        for entry in tray_server_groups(store, unavailable) {
            let group = Submenu::new(app, entry.name, true)?;
            append_tray_profiles(app, &group, entry.servers, &store.selected)?;
            if !entry.unavailable.is_empty() {
                let submenu = Submenu::new(app, "Недоступно", true)?;
                append_tray_profiles(app, &submenu, entry.unavailable, &store.selected)?;
                group.append(&submenu)?;
            }
            menu.append(&group)?;
        }
    }
    Ok(())
}

fn refresh_tray_servers(app: &AppHandle) {
    if app.try_state::<TrayItems>().is_none() {
        return;
    }
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let tray = handle.state::<TrayItems>();
        let ctx = handle.state::<AppCtx>();
        let store = ctx.store.lock().unwrap().clone();
        let unavailable = ctx.unavailable_servers.lock().unwrap().clone();
        if let Err(error) = tray
            .show_servers
            .set_checked(!store.hide_tray_servers)
            .and_then(|_| populate_tray_servers(&handle, &tray.servers, &store, &unavailable))
        {
            eprintln!("Не удалось обновить серверы в трее: {error}");
        }
    });
}

fn show_tray_error(app: &AppHandle, error: String) {
    *app.state::<AppCtx>().startup_notice.lock().unwrap() = Some(error);
    show_window(app);
    let _ = app.emit("notice-pending", ());
}

fn select_tray_server(app: &AppHandle, selection: Selection) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let tray = app.state::<TrayItems>();
        let Ok(_action) = tray.action.try_lock() else {
            refresh_tray_servers(&app);
            return;
        };
        let ctx = app.state::<AppCtx>();
        if ctx.store.lock().unwrap().selected == selection {
            refresh_tray_servers(&app);
            return;
        }
        if let Err(error) = set_selection(&app, selection) {
            refresh_tray_servers(&app);
            show_tray_error(&app, error);
            return;
        }
        let _ = app.emit("state-changed", ());
        if !ctx.blocked.load(Ordering::SeqCst) && ctx.core.is_running().await {
            if let Err(error) = vpn_on(&app).await {
                show_tray_error(&app, error);
            }
        }
    });
}

fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "tray-show", "Открыть Tunly", true, None::<&str>)?;
    let toggle = MenuItem::with_id(app, "tray-toggle", "Подключить VPN", true, None::<&str>)?;
    let unblock = MenuItem::with_id(
        app,
        "tray-unblock",
        "Разблокировать интернет",
        false,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, "tray-quit", "Выход из Tunly", true, None::<&str>)?;
    let ctx = app.state::<AppCtx>();
    let store = ctx.store.lock().unwrap().clone();
    let servers = Submenu::new(app, "Серверы", true)?;
    populate_tray_servers(app.handle(), &servers, &store, &HashSet::new())?;
    let show_servers = CheckMenuItem::with_id(
        app,
        "tray-show-servers",
        "Показывать списки серверов",
        true,
        !store.hide_tray_servers,
        None::<&str>,
    )?;
    let menu = Menu::with_items(
        app,
        &[
            &show,
            &PredefinedMenuItem::separator(app)?,
            &toggle,
            &unblock,
            &servers,
            &show_servers,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(TrayStatus::Offline.image()?)
        .icon_as_template(cfg!(target_os = "macos"))
        .tooltip(TrayStatus::Offline.tooltip())
        .menu(&menu)
        // macOS: обычный клик открывает меню строки меню. Windows: он открывает окно.
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| match event.id.as_ref() {
            "tray-show" => show_window(app),
            TRAY_AUTO => select_tray_server(app, Selection::Auto),
            "tray-check-servers" => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let ctx = app.state::<AppCtx>();
                    let Ok(_probe) = ctx.probe_lock.try_lock() else {
                        return;
                    };
                    if let Err(error) = measure_servers(&app, &ctx, None).await {
                        show_tray_error(&app, error);
                    }
                });
            }
            "tray-show-servers" => {
                let ctx = app.state::<AppCtx>();
                if let Err(error) =
                    ctx.update(|store| store.hide_tray_servers = !store.hide_tray_servers)
                {
                    show_tray_error(app, error);
                }
                refresh_tray_servers(app);
            }
            id if id.starts_with(TRAY_PROFILE_PREFIX) => {
                let id = id.trim_start_matches(TRAY_PROFILE_PREFIX);
                select_tray_server(app, Selection::Profile(id.to_owned()));
            }
            "tray-toggle" | "tray-unblock" => {
                let unblock = event.id.as_ref() == "tray-unblock";
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let tray = app.state::<TrayItems>();
                    let Ok(_action) = tray.action.try_lock() else {
                        return;
                    };
                    let ctx = app.state::<AppCtx>();
                    let blocked = ctx.blocked.load(Ordering::SeqCst);
                    if unblock {
                        if blocked {
                            vpn_off(&app).await;
                        }
                    } else if ctx.core.is_running().await && !blocked {
                        vpn_off(&app).await;
                    } else if let Err(error) = vpn_on(&app).await {
                        show_tray_error(&app, error);
                    }
                });
            }
            "tray-quit" => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let tray = app.state::<TrayItems>();
                    let _action = tray.action.lock().await;
                    vpn_off(&app).await;
                    app.exit(0);
                });
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if !cfg!(target_os = "macos")
                && matches!(
                    event,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    }
                )
            {
                show_window(tray.app_handle());
            }
        })
        .build(app)?;
    app.manage(TrayItems {
        toggle,
        unblock,
        servers,
        show_servers,
        action: tokio::sync::Mutex::new(()),
    });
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
    let config_path = ctx.workdir.join("config.json");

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

    // Сначала с IPv6; если в системе его нет — один повтор без него.
    let mut ipv6 = !ctx.no_ipv6.load(Ordering::SeqCst);
    #[cfg(target_os = "macos")]
    let mut retried_proxy = false;
    let (tags, proxy_port) = loop {
        if !ctx.wanted.load(Ordering::SeqCst) {
            return Err("Подключение отменено".into());
        }
        let (config, tags, proxy_port) = {
            let store = ctx.store.lock().unwrap();
            let targets = store.connect_targets()?;
            let opts = BuildOptions {
                tun: !store.proxy_only,
                mixed_port,
                controller: Some((controller.clone(), secret.clone())),
                ipv6,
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
        std::fs::write(&config_path, serde_json::to_vec_pretty(&config).unwrap())
            .map_err(|e| format!("Не удалось записать конфигурацию: {e}"))?;

        // Core::start сначала останавливает прежнее ядро; если новое не
        // поднялось, VPN выключен — сообщаем об этом трею и интерфейсу.
        match ctx
            .core
            .start(&Core::binary(), &config_path, &ctx.workdir, sink.clone())
            .await
        {
            Ok(()) => {
                #[cfg(target_os = "macos")]
                if let Some(port) = proxy_port {
                    if let Err(error) = sysproxy::verify_macos_proxy(port).await {
                        ctx.core.stop().await;
                        ctx.end_session();
                        if ctx.wanted.load(Ordering::SeqCst) && !retried_proxy {
                            retried_proxy = true;
                            // sing-box может пропустить настройку прокси, пока
                            // ещё не определён сетевой интерфейс по умолчанию.
                            continue;
                        }
                        if ctx.blocked.load(Ordering::SeqCst) && ctx.wanted.load(Ordering::SeqCst) {
                            engage_killswitch(app).await;
                        } else {
                            set_connected(app, false);
                        }
                        return Err(error);
                    }
                }
                break (tags, proxy_port);
            }
            Err(e) if ipv6 && proxy_port.is_none() && ipv6_unsupported(&e) => {
                ctx.no_ipv6.store(true, Ordering::SeqCst);
                ipv6 = false;
            }
            Err(e) => {
                // Конфигурация не прошла проверку — прежнее ядро (VPN или
                // блокировка) не тронуто и продолжает работать.
                if ctx.core.is_running().await {
                    return Err(e);
                }
                ctx.end_session();
                // Прежнее ядро остановлено. Если это была блокировка kill
                // switch — возвращаем её, иначе трафик пошёл бы напрямую.
                if ctx.blocked.load(Ordering::SeqCst) {
                    engage_killswitch(app).await;
                } else {
                    set_connected(app, false);
                }
                return Err(e);
            }
        }
    };
    ctx.blocked.store(false, Ordering::SeqCst);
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

/// TUN не создаётся, потому что в системе нет IPv6.
fn ipv6_unsupported(error: &str) -> bool {
    let e = error.to_lowercase();
    e.contains("address family not supported") || e.contains("operation not supported")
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
    // Сразу закрываем трафик, пока идут попытки переподключения.
    {
        let _guard = ctx.start_lock.lock().await;
        if ctx.wanted.load(Ordering::SeqCst) && engage_killswitch(&app).await {
            let _ = app.emit(
                "core-log",
                "Kill switch: VPN отключился, интернет заблокирован.",
            );
        }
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
        let _ = app.emit("core-failed", ctx.blocked.load(Ordering::SeqCst));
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

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ConnectionsSnapshot {
    upload_total: u64,
    download_total: u64,
    connections: Vec<ActiveConnection>,
}

#[derive(Deserialize, Serialize)]
struct ActiveConnection {
    id: String,
    metadata: ConnectionMetadata,
    upload: u64,
    download: u64,
    chains: Vec<String>,
    rule: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ConnectionMetadata {
    #[serde(rename = "destinationIP")]
    destination_ip: String,
    destination_port: String,
    host: String,
    network: String,
    process_path: String,
}

async fn connection_request(
    session: Session,
    method: reqwest::Method,
    path: &str,
) -> Result<reqwest::Response, String> {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .map_err(|error| error.to_string())?
        .request(method, format!("http://{}{path}", session.controller))
        .bearer_auth(session.secret)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| format!("Не удалось получить ответ от sing-box: {error}"))
}

#[tauri::command]
async fn get_connections(ctx: State<'_, AppCtx>) -> Result<Option<ConnectionsSnapshot>, String> {
    let Some(session) = ctx.session.lock().unwrap().clone() else {
        return Ok(None);
    };
    let response = connection_request(session, reqwest::Method::GET, "/connections").await?;
    let body = response.bytes().await.map_err(|error| error.to_string())?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|error| format!("Не удалось прочитать список соединений: {error}"))
}

#[tauri::command]
async fn close_connection(ctx: State<'_, AppCtx>, id: String) -> Result<(), String> {
    // Только UUID из списка соединений может стать частью URL контроллера.
    let id = uuid::Uuid::parse_str(&id).map_err(|_| "Неверный ID соединения".to_string())?;
    let session = ctx.session.lock().unwrap().clone();
    if let Some(session) = session {
        connection_request(
            session,
            reqwest::Method::DELETE,
            &format!("/connections/{id}"),
        )
        .await?;
    }
    Ok(())
}

#[tauri::command]
fn get_logs(ctx: State<'_, AppCtx>) -> Vec<String> {
    ctx.core.recent_logs(500)
}

/// Отбрасывает серверы-заглушки, которыми панели передают сообщения. Если
/// кроме них ничего нет — это отказ провайдера: возвращаем его текст.
fn real_servers(profiles: Vec<Profile>, denial: Option<&str>) -> Result<Vec<Profile>, String> {
    let (stubs, real): (Vec<Profile>, Vec<Profile>) =
        profiles.into_iter().partition(|p| p.server.is_stub());
    if real.is_empty() && !stubs.is_empty() {
        let names: Vec<&str> = stubs.iter().map(|p| p.name.as_str()).take(3).collect();
        let mut msg = format!(
            "Провайдер подписки не выдал серверы и ответил: «{}».",
            names.join("», «")
        );
        if let Some(reason) = denial {
            msg.push_str("\n\nПричина: ");
            msg.push_str(reason);
        }
        return Err(msg);
    }
    Ok(real)
}

/// Адрес подписки содержит токен доступа — в сообщениях показываем только хост.
fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| "подписка".into())
}

fn no_servers_error(errors: &[String]) -> String {
    let mut msg = "Не найдено серверов, которые умеет Tunly.".to_string();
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
        .plugin(tauri_plugin_clipboard_manager::init())
        // Окно помнит размер и положение. Видимостью управляем сами (трей).
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(
                    tauri_plugin_window_state::StateFlags::SIZE
                        | tauri_plugin_window_state::StateFlags::POSITION,
                )
                .build(),
        )
        .setup(|app| {
            #[cfg(not(windows))]
            app.handle().plugin(tauri_plugin_autostart::init(
                tauri_plugin_autostart::MacosLauncher::LaunchAgent,
                Some(vec![autostart::HIDDEN_ARG]),
            ))?;
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let state_file = dir.join("state.json");
            let mut store = Store::load(&state_file);
            if store.device_id.is_empty() {
                store.device_id = uuid::Uuid::new_v4().simple().to_string();
                let _ = store.save(&state_file);
            }
            app.manage(AppCtx {
                store: Mutex::new(store),
                core: Core::default(),
                state_file,
                workdir: dir,
                session: Mutex::new(None),
                wanted: AtomicBool::new(false),
                reconnect_attempts: AtomicU32::new(0),
                start_lock: tokio::sync::Mutex::new(()),
                probe_lock: tokio::sync::Mutex::new(()),
                subscription_refresh_lock: tokio::sync::Mutex::new(()),
                unavailable_servers: Mutex::new(HashSet::new()),
                startup_notice: Mutex::new(None),
                blocked: AtomicBool::new(false),
                no_ipv6: AtomicBool::new(false),
            });
            let tray_ready = match setup_tray(app) {
                Ok(()) => true,
                Err(error) => {
                    let ctx = app.state::<AppCtx>();
                    *ctx.startup_notice.lock().unwrap() =
                        Some(format!("Не удалось создать значок Tunly.\n{error}"));
                    false
                }
            };
            // При автозапуске прячем окно только если его можно открыть из трея.
            if !tray_ready || !std::env::args().any(|a| a == autostart::HIDDEN_ARG) {
                show_window(app.handle());
            }
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let ctx = handle.state::<AppCtx>();
                let wanted = {
                    let store = ctx.store.lock().unwrap();
                    store.settings.autoconnect && !store.profiles.is_empty()
                };
                if wanted {
                    if let Err(e) = vpn_on(&handle).await {
                        *ctx.startup_notice.lock().unwrap() =
                            Some(format!("Автоподключение не удалось.\n{e}"));
                        let _ = handle.emit("notice-pending", ());
                    }
                }
            });
            tauri::async_runtime::spawn(auto_refresh_subscriptions(app.handle().clone()));
            Ok(())
        })
        // Крестик прячет окно в трей: VPN продолжает работать. Выход — из меню трея.
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" && window.app_handle().tray_by_id(TRAY_ID).is_some() {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            import_text,
            refresh_subscriptions,
            rename_subscription,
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
            get_connections,
            close_connection,
            set_settings,
            set_autostart,
            rename_profile,
            read_clipboard,
            write_clipboard,
            take_startup_notice,
            external_ip,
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

#[cfg(test)]
mod tests {
    use super::{parse_trace, real_servers};
    use crate::profile::parse_link;

    #[test]
    fn provider_stub_becomes_a_clear_error() {
        let stub = parse_link("vless://id@0.0.0.0:1?type=tcp#%E2%9D%8C%20%D0%9D%D0%B5%D0%B8%D0%B7%D0%B2%D0%B5%D1%81%D1%82%D0%BD%D0%BE%D0%B5%20%D1%83%D1%81%D1%82%D1%80%D0%BE%D0%B9%D1%81%D1%82%D0%B2%D0%BE").unwrap();
        let err = real_servers(vec![stub.clone()], Some("лимит устройств")).unwrap_err();
        assert!(err.contains("Неизвестное устройство"), "{err}");
        assert!(err.contains("Причина: лимит устройств"), "{err}");
        // Настоящий сервер рядом с заглушкой — заглушка просто отбрасывается.
        let real = parse_link("vless://id@de.example:443#DE").unwrap();
        let kept = real_servers(vec![stub, real.clone()], None).unwrap();
        assert_eq!(kept, vec![real]);
        assert!(real_servers(vec![], None).unwrap().is_empty());
    }

    #[test]
    fn tray_groups_preserve_subscription_order_and_keep_manual_servers() {
        let mut store = super::Store::default();
        let server = |name| parse_link(&format!("vless://id@{name}.example:443#{name}")).unwrap();
        store.add_profiles(vec![server("manual")]);
        let mut orphan = server("orphan");
        orphan.subscription_id = Some("missing".into());
        store.profiles.push(orphan);
        store.upsert_subscription(
            "https://example.test/first",
            Some("Первая".into()),
            false,
            vec![server("one"), server("two")],
        );
        store.upsert_subscription(
            "https://example.test/second",
            Some("Вторая".into()),
            false,
            vec![server("three")],
        );
        let unavailable = store
            .profiles
            .iter()
            .filter(|p| p.name == "two" || p.name == "three")
            .map(|p| p.id.clone())
            .collect();
        let groups = super::tray_server_groups(&store, &unavailable);
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].name, "Добавленные вручную");
        assert_eq!(groups[0].servers[0].name, "manual");
        assert_eq!(groups[0].servers[1].name, "orphan");
        assert!(groups[0].unavailable.is_empty());
        assert_eq!(groups[1].name, "Первая");
        assert_eq!(groups[1].servers[0].name, "one");
        assert_eq!(groups[1].unavailable[0].name, "two");
        assert_eq!(groups[2].name, "Вторая");
        assert!(groups[2].servers.is_empty());
        assert_eq!(groups[2].unavailable[0].name, "three");

        let rechecked = super::tray_server_groups(&store, &Default::default());
        assert!(rechecked[1].unavailable.is_empty());
        assert_eq!(rechecked[1].servers[1].name, "two");
    }

    #[test]
    fn cloudflare_trace() {
        let info =
            parse_trace("fl=1\nh=www.cloudflare.com\nip=203.0.113.7\nts=1\nloc=DE\n").unwrap();
        assert_eq!(info.ip, "203.0.113.7");
        assert_eq!(info.country.as_deref(), Some("DE"));
        assert!(parse_trace("<html>blocked</html>").is_none());
        assert!(parse_trace("ip=not-an-ip\nloc=DE").is_none());
    }
}
