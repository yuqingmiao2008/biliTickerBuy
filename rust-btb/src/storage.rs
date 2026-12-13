use std::fs;
use std::path::{Path, PathBuf};

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub uid: String,
    pub name: String,
    pub cookie_str: String,
    #[serde(default)]
    pub level: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StoreData {
    #[serde(default)]
    pub accounts: Vec<Account>,
    #[serde(default)]
    pub active_uid: Option<String>,
    #[serde(default)]
    pub bark_url: String,
    #[serde(default)]
    pub serverchan_key: String,
    #[serde(default)]
    pub pushplus_token: String,
}

pub struct LocalStore {
    path: PathBuf,
    data: RwLock<StoreData>,
}

impl LocalStore {
    pub fn open(dir: &Path) -> Self {
        let _ = fs::create_dir_all(dir);
        let path = dir.join("btb_rust_store.json");
        let data = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<StoreData>(&s).ok())
            .unwrap_or_default();
        Self {
            path,
            data: RwLock::new(data),
        }
    }

    pub fn snapshot(&self) -> StoreData {
        self.data.read().clone()
    }

    pub fn upsert_account(&self, account: Account) {
        let mut guard = self.data.write();
        guard.accounts.retain(|a| a.uid != account.uid);
        let uid = account.uid.clone();
        guard.accounts.push(account);
        if guard.active_uid.is_none() {
            guard.active_uid = Some(uid);
        }
        self.persist_locked(&guard);
    }

    pub fn remove_account(&self, uid: &str) {
        let mut guard = self.data.write();
        guard.accounts.retain(|a| a.uid != uid);
        if guard.active_uid.as_deref() == Some(uid) {
            guard.active_uid = guard.accounts.first().map(|a| a.uid.clone());
        }
        self.persist_locked(&guard);
    }

    pub fn set_active_uid(&self, uid: String) {
        let mut guard = self.data.write();
        guard.active_uid = Some(uid);
        self.persist_locked(&guard);
    }

    pub fn get_account(&self, uid: Option<&str>) -> Option<Account> {
        let guard = self.data.read();
        let target = uid.or(guard.active_uid.as_deref());
        if let Some(id) = target {
            if let Some(acc) = guard.accounts.iter().find(|a| a.uid == id) {
                return Some(acc.clone());
            }
        }
        guard.accounts.first().cloned()
    }

    pub fn update_notify(&self, bark_url: String, serverchan_key: String, pushplus_token: String) {
        let mut guard = self.data.write();
        guard.bark_url = bark_url;
        guard.serverchan_key = serverchan_key;
        guard.pushplus_token = pushplus_token;
        self.persist_locked(&guard);
    }

    fn persist_locked(&self, data: &StoreData) {
        if let Ok(json) = serde_json::to_string_pretty(data) {
            let tmp = self.path.with_extension("json.tmp");
            if fs::write(&tmp, json).is_ok() {
                let _ = fs::rename(tmp, &self.path);
            }
        }
    }
}
