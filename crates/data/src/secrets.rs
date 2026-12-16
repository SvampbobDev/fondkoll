//! API keys entered in Settings, kept in the system's credential store
//! (Windows Credential Manager) instead of as plain text in `fondkoll.toml`.
//!
//! Only for the config in its normal place ([`Config::default_path`]): the
//! store is shared by everything the user runs, while a config named with
//! `--config` or `FONDKOLL_CONFIG` (development, tests) keeps its keys in the
//! file. A key is resolved as: environment variable, then a `value` in the file,
//! then the store. Values found in the file are newer input: they replace the
//! stored ones and are moved into the store at start and on every save from
//! Settings ([`move_values_to_store`]).

use crate::config::Config;
use crate::config_doc::{ConfigDocument, CredentialKey};
use crate::error::{DataError, Result};

/// Where saved API keys are kept.
pub trait SecretStore: Send + Sync {
    fn get(&self, key: CredentialKey) -> Option<String>;
    fn set(&self, key: CredentialKey, value: &str) -> Result<()>;
    fn delete(&self, key: CredentialKey) -> Result<()>;
}

/// The system's credential store, entries named `<key>` under `service`.
#[derive(Debug)]
pub struct SystemStore {
    service: String,
}

/// The service name Fondkoll's keys are saved under.
pub const SERVICE: &str = "fondkoll";

impl SystemStore {
    pub fn new(service: &str) -> Self {
        SystemStore {
            service: service.to_owned(),
        }
    }

    fn entry(&self, key: CredentialKey) -> Result<keyring::Entry> {
        keyring::Entry::new(&self.service, key.toml_key()).map_err(store_error)
    }

    /// Delete keys saved for sources Fondkoll no longer has
    /// ([`crate::config_doc::REMOVED_CREDENTIALS`]); missing ones are fine.
    pub fn forget_removed(&self) {
        for name in crate::config_doc::REMOVED_CREDENTIALS {
            let result = keyring::Entry::new(&self.service, name).and_then(|e| e.delete_credential());
            match result {
                Ok(()) => tracing::info!("deleted the saved {name}, which nothing uses any more"),
                Err(keyring::Error::NoEntry) => {}
                Err(e) => tracing::warn!("{}", store_error(e)),
            }
        }
    }
}

fn store_error(e: keyring::Error) -> DataError {
    DataError::Config(format!("Windows Credential Manager: {e}"))
}

impl SecretStore for SystemStore {
    fn get(&self, key: CredentialKey) -> Option<String> {
        let entry = self.entry(key).inspect_err(|e| tracing::warn!("{e}")).ok()?;
        match entry.get_password() {
            Ok(v) => Some(v).filter(|v| !v.trim().is_empty()),
            Err(keyring::Error::NoEntry) => None,
            Err(e) => {
                tracing::warn!("{}", store_error(e));
                None
            }
        }
    }

    fn set(&self, key: CredentialKey, value: &str) -> Result<()> {
        self.entry(key)?.set_password(value).map_err(store_error)
    }

    fn delete(&self, key: CredentialKey) -> Result<()> {
        match self.entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(store_error(e)),
        }
    }
}

/// The store for `cfg`'s keys: the system's for the config in its normal
/// place, none for any other file.
pub fn store_for(cfg_path: Option<&std::path::Path>) -> Option<SystemStore> {
    let default = Config::default_path();
    let is_default = cfg_path.is_some_and(|p| same_file(p, &default));
    is_default.then(|| SystemStore::new(SERVICE))
}

fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    let norm = |p: &std::path::Path| {
        std::path::absolute(p)
            .unwrap_or_else(|_| p.to_path_buf())
            .to_string_lossy()
            .replace('/', "\\")
            .to_lowercase()
    };
    norm(a) == norm(b)
}

/// Move every key saved as a `value` in `doc` into `store`, and remove it from
/// the document (the `env` setting stays). Returns how many were moved; a key
/// the store refuses stays in the document and fails the call.
pub fn move_values_to_store(doc: &mut ConfigDocument, store: &dyn SecretStore) -> Result<usize> {
    let mut moved = 0;
    for key in CredentialKey::ALL {
        let mut entry = doc.credential(key);
        let value = entry.value.trim().to_owned();
        if value.is_empty() {
            continue;
        }
        store.set(key, &value)?;
        entry.value.clear();
        doc.set_credential(key, &entry);
        moved += 1;
    }
    Ok(moved)
}

#[cfg(test)]
pub mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::*;

    /// An in-memory store for tests.
    #[derive(Debug, Default)]
    pub struct MemoryStore(pub Mutex<HashMap<&'static str, String>>);

    impl SecretStore for MemoryStore {
        fn get(&self, key: CredentialKey) -> Option<String> {
            self.0.lock().unwrap().get(key.toml_key()).cloned()
        }
        fn set(&self, key: CredentialKey, value: &str) -> Result<()> {
            self.0.lock().unwrap().insert(key.toml_key(), value.to_owned());
            Ok(())
        }
        fn delete(&self, key: CredentialKey) -> Result<()> {
            self.0.lock().unwrap().remove(key.toml_key());
            Ok(())
        }
    }

    #[test]
    fn values_move_from_the_file_into_the_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fondkoll.toml");
        std::fs::write(
            &path,
            "# keys\n[api]\nsec_user_agent = { env = \"MY_UA\", value = \"Jane jane@example.com\" }\nopenfigi_key = { value = \"abc\" }\n",
        )
        .unwrap();
        let mut doc = ConfigDocument::open(&path).unwrap();
        let store = MemoryStore::default();
        assert_eq!(move_values_to_store(&mut doc, &store).unwrap(), 2);
        let text = doc.text();
        assert!(!text.contains("jane@example.com") && !text.contains("abc"), "{text}");
        assert!(text.contains("MY_UA"), "the variable name stays: {text}");
        assert_eq!(
            store.get(CredentialKey::SecUserAgent).as_deref(),
            Some("Jane jane@example.com")
        );
        assert_eq!(store.get(CredentialKey::OpenFigi).as_deref(), Some("abc"));
        assert_eq!(move_values_to_store(&mut doc, &store).unwrap(), 0);
    }

    #[test]
    fn only_the_config_in_its_place_uses_the_system_store() {
        assert!(store_for(Some(&Config::default_path())).is_some());
        assert!(store_for(Some(std::path::Path::new("D:/somewhere/fondkoll.toml"))).is_none());
        assert!(store_for(None).is_none());
    }

    /// Against the real credential store, under a test service name.
    #[test]
    #[ignore = "writes to Windows Credential Manager"]
    fn system_store_round_trip() {
        let store = SystemStore::new("fondkoll-test");
        let key = CredentialKey::OpenFigi;
        store.delete(key).unwrap();
        assert_eq!(store.get(key), None);
        store.set(key, "secret-value").unwrap();
        assert_eq!(store.get(key).as_deref(), Some("secret-value"));
        store.delete(key).unwrap();
        assert_eq!(store.get(key), None);
    }
}
