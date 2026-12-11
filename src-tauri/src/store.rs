//! Состояние приложения, которое сохраняется между запусками (`state.json`).

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::profile::{new_id, Profile};
use crate::routing::RoutingSettings;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(tag = "kind", content = "id", rename_all = "lowercase")]
pub enum Selection {
    /// Самый быстрый из всех серверов (sing-box `urltest`).
    #[default]
    Auto,
    Profile(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Subscription {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_name: Option<String>,
    pub url: String,
    /// Время последнего обновления, секунды Unix.
    pub updated_at: u64,
    /// Загружать без проверки TLS-сертификата (пользователь согласился).
    #[serde(default)]
    pub insecure: bool,
    /// Расход трафика и срок действия, если панель их сообщает.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<SubscriptionUsage>,
}

impl Subscription {
    pub fn display_name(&self) -> &str {
        self.custom_name.as_deref().unwrap_or(&self.name)
    }
}

/// Заголовок `subscription-userinfo` (Marzban, 3x-ui, Remnawave и др.).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SubscriptionUsage {
    /// Израсходовано байт (отдача + загрузка).
    pub used: u64,
    /// Лимит в байтах; 0 — безлимит.
    pub total: u64,
    /// Окончание подписки, секунды Unix; 0 — бессрочно.
    pub expire: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    /// Подключаться сразу после запуска приложения.
    pub autoconnect: bool,
    pub theme: Theme,
    /// Блокировать интернет, если VPN неожиданно отключился (режим TUN).
    pub kill_switch: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Store {
    pub profiles: Vec<Profile>,
    pub subscriptions: Vec<Subscription>,
    pub routing: RoutingSettings,
    pub selected: Selection,
    /// Не создавать TUN, а только поднять локальный прокси 127.0.0.1:2080
    /// (работает без прав администратора).
    pub proxy_only: bool,
    pub hide_tray_servers: bool,
    pub settings: AppSettings,
    /// Случайный идентификатор этой установки. Передаётся серверам подписок
    /// (`x-hwid`): провайдеры с лимитом устройств без него не выдают серверы.
    pub device_id: String,
}

impl Store {
    pub fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self {
                // На macOS для TUN нужен root, а приложение запускается от
                // пользователя — по умолчанию работаем через системный прокси.
                proxy_only: cfg!(target_os = "macos"),
                ..Self::default()
            };
        };
        let backup = || {
            let _ = std::fs::copy(path, path.with_extension("json.bak"));
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            eprintln!("state.json повреждён, начинаем с чистого состояния");
            backup();
            return Self::default();
        };
        let (store, skipped) = Self::from_value(&value);
        if skipped > 0 {
            // Копия исходного файла — на случай, если пропущенное ещё понадобится.
            eprintln!("state.json: пропущено нечитаемых записей: {skipped}");
            backup();
        }
        store
    }

    /// Разбирает состояние по частям: одна нечитаемая запись (например,
    /// профиль протокола, который не знает эта версия) не должна стирать
    /// все серверы и настройки разом. Возвращает число пропущенных записей.
    fn from_value(value: &serde_json::Value) -> (Self, usize) {
        let mut skipped = 0;
        let list = |key: &str| -> Vec<serde_json::Value> {
            let items = value[key].as_array().cloned().unwrap_or_default();
            items
        };
        let profiles: Vec<Profile> = list("profiles")
            .into_iter()
            .filter_map(|v| {
                serde_json::from_value(v).ok().or_else(|| {
                    skipped += 1;
                    None
                })
            })
            .collect();
        let subscriptions: Vec<Subscription> = list("subscriptions")
            .into_iter()
            .filter_map(|v| {
                serde_json::from_value(v).ok().or_else(|| {
                    skipped += 1;
                    None
                })
            })
            .collect();
        let part = |key: &str| -> Option<serde_json::Value> {
            let v = value.get(key)?.clone();
            Some(v)
        };
        let routing = part("routing")
            .map(|v| {
                serde_json::from_value(v).unwrap_or_else(|_| {
                    skipped += 1;
                    RoutingSettings::default()
                })
            })
            .unwrap_or_default();
        let selected = part("selected")
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let mut store = Self {
            profiles,
            subscriptions,
            routing,
            selected,
            proxy_only: value["proxyOnly"]
                .as_bool()
                .unwrap_or(cfg!(target_os = "macos")),
            hide_tray_servers: value["hideTrayServers"].as_bool().unwrap_or(false),
            settings: part("settings")
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default(),
            device_id: value["deviceId"].as_str().unwrap_or_default().to_string(),
        };
        store.fix_selection();
        (store, skipped)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        let err =
            |e: std::io::Error| format!("Не удалось сохранить настройки в {}: {e}", path.display());
        std::fs::write(&tmp, &json).map_err(err)?;
        // На Windows замену файла может временно не дать антивирус или
        // индексатор — тогда пишем напрямую.
        if std::fs::rename(&tmp, path).is_err() {
            let _ = std::fs::remove_file(&tmp);
            std::fs::write(path, json).map_err(err)?;
        }
        Ok(())
    }

    /// Серверы, к которым нужно подключаться при текущем выборе.
    pub fn connect_targets(&self) -> Result<Vec<&Profile>, String> {
        match &self.selected {
            Selection::Auto => Ok(self.profiles.iter().collect()),
            Selection::Profile(id) => self
                .profiles
                .iter()
                .find(|p| &p.id == id)
                .map(|p| vec![p])
                .ok_or_else(|| "Выбранный сервер больше не существует".into()),
        }
    }

    pub fn add_profiles(&mut self, profiles: Vec<Profile>) -> usize {
        let mut added = 0;
        for p in profiles {
            // Повторный импорт той же ссылки не должен плодить дубликаты.
            if !self.profiles.iter().any(|e| e.server == p.server) {
                self.profiles.push(p);
                added += 1;
            }
        }
        added
    }

    /// Добавляет или обновляет подписку и полностью заменяет её серверы.
    pub fn upsert_subscription(
        &mut self,
        url: &str,
        title: Option<String>,
        insecure: bool,
        mut profiles: Vec<Profile>,
    ) -> usize {
        let sub_id = match self.subscriptions.iter_mut().find(|s| s.url == url) {
            Some(sub) => {
                if let Some(title) = title {
                    sub.name = title;
                }
                sub.updated_at = now();
                sub.insecure = insecure;
                sub.id.clone()
            }
            None => {
                let sub = Subscription {
                    id: new_id(),
                    name: title.unwrap_or_else(|| host_of(url)),
                    custom_name: None,
                    url: url.to_string(),
                    updated_at: now(),
                    insecure,
                    usage: None,
                };
                let id = sub.id.clone();
                self.subscriptions.push(sub);
                id
            }
        };

        // Сохраняем id серверов, которые остались в подписке, чтобы не сбивался выбор.
        let old: Vec<Profile> = self.take_subscription_profiles(&sub_id);
        for p in &mut profiles {
            p.subscription_id = Some(sub_id.clone());
            if let Some(prev) = old.iter().find(|o| o.server == p.server) {
                p.id = prev.id.clone();
            }
        }
        let count = profiles.len();
        self.profiles.extend(profiles);
        self.fix_selection();
        count
    }

    pub fn rename_subscription(&mut self, id: &str, name: &str) -> Result<(), String> {
        let subscription = self
            .subscriptions
            .iter_mut()
            .find(|sub| sub.id == id)
            .ok_or_else(|| "Подписка больше не существует".to_string())?;
        let name = name.trim();
        subscription.custom_name = (!name.is_empty()).then(|| name.to_owned());
        Ok(())
    }

    pub fn remove_subscription(&mut self, id: &str) {
        self.subscriptions.retain(|s| s.id != id);
        self.take_subscription_profiles(id);
        self.fix_selection();
    }

    /// Переименовывает сервер, добавленный вручную. Имена серверов подписки
    /// задаёт панель: при обновлении они всё равно вернулись бы.
    pub fn rename_profile(&mut self, id: &str, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Название не может быть пустым".into());
        }
        let profile = self
            .profiles
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or("Сервер не найден")?;
        if profile.subscription_id.is_some() {
            return Err("Серверы из подписки переименовать нельзя".into());
        }
        profile.name = name.chars().take(80).collect();
        // Имя в ссылке — после «#»: обновляем, чтобы по QR-коду сервер
        // переносился уже с новым названием.
        if let Some((base, _)) = profile.link.as_deref().and_then(|l| l.split_once('#')) {
            let encoded: String =
                url::form_urlencoded::byte_serialize(profile.name.as_bytes()).collect();
            profile.link = Some(format!("{base}#{}", encoded.replace('+', "%20")));
        }
        Ok(())
    }

    pub fn set_subscription_usage(&mut self, url: &str, usage: Option<SubscriptionUsage>) {
        if let Some(sub) = self.subscriptions.iter_mut().find(|s| s.url == url) {
            sub.usage = usage;
        }
    }

    pub fn remove_profile(&mut self, id: &str) {
        self.profiles.retain(|p| p.id != id);
        self.fix_selection();
    }

    fn take_subscription_profiles(&mut self, sub_id: &str) -> Vec<Profile> {
        let (taken, kept) = std::mem::take(&mut self.profiles)
            .into_iter()
            .partition(|p| p.subscription_id.as_deref() == Some(sub_id));
        self.profiles = kept;
        taken
    }

    fn fix_selection(&mut self) {
        if let Selection::Profile(id) = &self.selected {
            if !self.profiles.iter().any(|p| &p.id == id) {
                self.selected = Selection::Auto;
            }
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| "Подписка".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::parse_link;

    fn link(n: u16) -> Profile {
        parse_link(&format!("vless://id@h{n}.example:443#S{n}")).unwrap()
    }

    #[test]
    fn subscription_alias_survives_refresh_and_reload() {
        let url = "https://sub.example/x";
        let mut store = Store::default();
        store.upsert_subscription(url, None, false, vec![link(1)]);
        let id = store.subscriptions[0].id.clone();
        store.rename_subscription(&id, "  Работа  ").unwrap();
        store.upsert_subscription(url, Some("Провайдер".into()), false, vec![link(1)]);
        let data = serde_json::to_value(store).unwrap();
        let (mut restored, skipped) = Store::from_value(&data);
        assert_eq!(skipped, 0);
        assert_eq!(restored.subscriptions[0].display_name(), "Работа");
        restored.rename_subscription(&id, " ").unwrap();
        assert_eq!(restored.subscriptions[0].display_name(), "Провайдер");
    }

    #[test]
    fn subscription_refresh_keeps_ids_and_selection() {
        let mut s = Store::default();
        s.upsert_subscription("https://sub.example/x", None, false, vec![link(1), link(2)]);
        assert_eq!(s.subscriptions[0].name, "sub.example");
        let kept_id = s.profiles[1].id.clone();
        s.selected = Selection::Profile(kept_id.clone());

        s.upsert_subscription(
            "https://sub.example/x",
            Some("Мой VPN".into()),
            false,
            vec![link(2), link(3)],
        );
        assert_eq!(s.subscriptions.len(), 1);
        assert_eq!(s.subscriptions[0].name, "Мой VPN");
        assert_eq!(s.profiles.len(), 2);
        assert_eq!(s.profiles[0].id, kept_id);
        assert_eq!(s.selected, Selection::Profile(kept_id));

        s.remove_subscription(&s.subscriptions[0].id.clone());
        assert!(s.profiles.is_empty());
        assert_eq!(s.selected, Selection::Auto);
    }

    #[test]
    fn unknown_profile_does_not_wipe_state() {
        let json = serde_json::json!({
            "profiles": [
                { "id": "a", "name": "ok", "server": { "protocol": "shadowsocks", "host": "h", "port": 1, "method": "m", "password": "p" } },
                { "id": "b", "name": "future", "server": { "protocol": "naive", "host": "h" } },
            ],
            "subscriptions": [],
            "routing": { "mode": "only", "domains": ["a.com"], "directRu": true, "iplistGroups": ["youtube"] },
            "selected": { "kind": "profile", "id": "b" },
            "proxyOnly": true,
        });
        let (s, skipped) = Store::from_value(&json);
        assert_eq!(skipped, 1);
        assert_eq!(s.profiles.len(), 1);
        assert_eq!(s.routing.mode, crate::routing::SplitMode::Only);
        assert_eq!(s.routing.iplist_groups, vec!["youtube"]);
        assert!(s.proxy_only);
        assert!(!s.hide_tray_servers);
        // Выбранный профиль пропал — выбор сбрасывается на «Авто».
        assert_eq!(s.selected, Selection::Auto);
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = std::env::temp_dir().join(format!("tunly-store-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        let mut s = Store::default();
        s.add_profiles(vec![link(1)]);
        s.routing.iplist_groups = vec!["discord".into()];
        s.routing.direct_ru = true;
        s.proxy_only = true;
        s.hide_tray_servers = true;
        s.save(&path).unwrap();
        s.save(&path).unwrap(); // повторная запись поверх существующего файла
        let loaded = Store::load(&path);
        assert_eq!(loaded.profiles, s.profiles);
        assert_eq!(loaded.routing, s.routing);
        assert!(loaded.proxy_only);
        assert!(loaded.hide_tray_servers);
        assert!(!path.with_extension("json.bak").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rename_only_manual_servers() {
        let mut s = Store::default();
        s.add_profiles(vec![link(1)]);
        s.upsert_subscription("https://sub.example/x", None, false, vec![link(2)]);
        let (manual, from_sub) = (s.profiles[0].id.clone(), s.profiles[1].id.clone());
        s.rename_profile(&manual, "  Домашний  ").unwrap();
        assert_eq!(s.profiles[0].name, "Домашний");
        assert!(s.rename_profile(&manual, "  ").is_err());
        assert!(s.rename_profile(&from_sub, "x").is_err());
        // Ссылка для «Поделиться» сохраняется при импорте.
        // Ссылка для «Поделиться» получает новое имя.
        assert_eq!(
            s.profiles[0].link.as_deref(),
            Some("vless://id@h1.example:443#%D0%94%D0%BE%D0%BC%D0%B0%D1%88%D0%BD%D0%B8%D0%B9")
        );
        s.rename_profile(&manual, "Home DE").unwrap();
        assert_eq!(
            s.profiles[0].link.as_deref(),
            Some("vless://id@h1.example:443#Home%20DE")
        );
    }

    #[test]
    fn duplicate_links_are_skipped() {
        let mut s = Store::default();
        assert_eq!(s.add_profiles(vec![link(1), link(1), link(2)]), 2);
    }
}
