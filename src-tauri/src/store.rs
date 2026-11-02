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
    pub url: String,
    /// Время последнего обновления, секунды Unix.
    pub updated_at: u64,
    /// Загружать без проверки TLS-сертификата (пользователь согласился).
    #[serde(default)]
    pub insecure: bool,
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
            proxy_only: value["proxyOnly"].as_bool().unwrap_or(false),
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
                    url: url.to_string(),
                    updated_at: now(),
                    insecure,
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

    pub fn remove_subscription(&mut self, id: &str) {
        self.subscriptions.retain(|s| s.id != id);
        self.take_subscription_profiles(id);
        self.fix_selection();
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
        s.save(&path).unwrap();
        s.save(&path).unwrap(); // повторная запись поверх существующего файла
        let loaded = Store::load(&path);
        assert_eq!(loaded.profiles, s.profiles);
        assert_eq!(loaded.routing, s.routing);
        assert!(loaded.proxy_only);
        assert!(!path.with_extension("json.bak").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn duplicate_links_are_skipped() {
        let mut s = Store::default();
        assert_eq!(s.add_profiles(vec![link(1), link(1), link(2)]), 2);
    }
}
