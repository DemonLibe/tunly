mod engine;
mod net;
mod probe;
mod profile;
mod routing;
mod singbox;
mod store;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State};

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
}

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
async fn refresh_subscriptions(ctx: State<'_, AppCtx>) -> Result<Vec<String>, String> {
    let subs: Vec<(String, bool)> = ctx
        .store
        .lock()
        .unwrap()
        .subscriptions
        .iter()
        .map(|s| (s.url.clone(), s.insecure))
        .collect();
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
    Ok(errors)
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
fn set_routing(
    ctx: State<'_, AppCtx>,
    routing: RoutingSettings,
) -> Result<RoutingSettings, String> {
    let routing = routing.normalized()?;
    ctx.update(|s| s.routing = routing.clone())?;
    Ok(routing)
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
async fn connect(app: AppHandle, ctx: State<'_, AppCtx>) -> Result<(), String> {
    let groups = ctx.store.lock().unwrap().routing.iplist_groups.clone();
    net::prefetch_iplist(&singbox::iplist_files(&groups), &ctx.workdir).await?;

    let config = {
        let store = ctx.store.lock().unwrap();
        let opts = BuildOptions {
            tun: !store.proxy_only,
            ..Default::default()
        };
        singbox::build_config(&store.connect_targets()?, &store.routing, &opts)?
    };
    let config_path = ctx.workdir.join("config.json");
    std::fs::write(&config_path, serde_json::to_vec_pretty(&config).unwrap())
        .map_err(|e| format!("Не удалось записать конфигурацию: {e}"))?;

    let sink: engine::EventSink = Arc::new(move |event| match event {
        CoreEvent::Log(line) => {
            let _ = app.emit("core-log", line);
        }
        CoreEvent::Exited => {
            let _ = app.emit("core-state", false);
        }
    });
    ctx.core
        .start(&Core::binary(), &config_path, &ctx.workdir, sink)
        .await
}

#[tauri::command]
async fn disconnect(ctx: State<'_, AppCtx>) -> Result<(), String> {
    ctx.core.stop().await;
    Ok(())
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
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let state_file = dir.join("state.json");
            app.manage(AppCtx {
                store: Mutex::new(Store::load(&state_file)),
                core: Core::default(),
                state_file,
                workdir: dir,
            });
            Ok(())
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
            get_logs,
        ])
        .build(tauri::generate_context!())
        .expect("ошибка запуска приложения");

    app.run(|app, event| {
        // Не оставляем sing-box (и маршруты TUN) после закрытия окна.
        if let RunEvent::Exit = event {
            let ctx = app.state::<AppCtx>();
            tauri::async_runtime::block_on(ctx.core.stop());
        }
    });
}
