use std::fmt;

const SERVICE: &str = "com.kerwincarpede.grabit";
pub(crate) const ACCOUNT: &str = "ai-endpoint-api-key";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyStoreError {
    pub message: String,
    pub locked: bool,
}

impl fmt::Display for KeyStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for KeyStoreError {}

pub trait KeyStore: Send + Sync + fmt::Debug {
    fn get(&self, account: &str) -> Result<Option<String>, KeyStoreError>;
    fn set(&self, account: &str, key: &str) -> Result<(), KeyStoreError>;
    fn delete(&self, account: &str) -> Result<(), KeyStoreError>;
}

#[derive(Debug, Default)]
pub struct OsKeyStore;

impl OsKeyStore {
    fn entry(account: &str) -> Result<keyring::Entry, KeyStoreError> {
        keyring::Entry::new(SERVICE, account).map_err(failed)
    }
}

fn failed(err: keyring::Error) -> KeyStoreError {
    KeyStoreError {
        message: err.to_string(),
        locked: cfg!(target_os = "macos") || matches!(err, keyring::Error::NoStorageAccess(_)),
    }
}

impl KeyStore for OsKeyStore {
    fn get(&self, account: &str) -> Result<Option<String>, KeyStoreError> {
        match Self::entry(account)?.get_password() {
            Ok(key) => Ok(Some(key)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(failed(err)),
        }
    }

    fn set(&self, account: &str, key: &str) -> Result<(), KeyStoreError> {
        Self::entry(account)?.set_password(key).map_err(failed)
    }

    fn delete(&self, account: &str) -> Result<(), KeyStoreError> {
        match Self::entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(failed(err)),
        }
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Default)]
pub struct MemoryKeyStore {
    key: std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<String, String>>>,
    broken: std::sync::Arc<std::sync::atomic::AtomicBool>,
    undeletable: std::sync::Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>,
    locked: bool,
}

#[cfg(test)]
impl MemoryKeyStore {
    pub fn with_key(key: &str) -> Self {
        let store = Self::default();
        store.key.lock().unwrap().insert(ACCOUNT.into(), key.into());
        store
    }

    pub fn unavailable() -> Self {
        let store = Self::default();
        store.set_broken(true);
        store
    }

    pub fn locked_with_key(key: &str) -> Self {
        let store = Self {
            locked: true,
            ..Self::with_key(key)
        };
        store.set_broken(true);
        store
    }

    pub fn set_broken(&self, broken: bool) {
        self.broken
            .store(broken, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn refuse_delete(&self, account: &str) {
        self.undeletable.lock().unwrap().insert(account.into());
    }

    pub fn stored(&self) -> Option<String> {
        self.key.lock().unwrap().values().next().cloned()
    }

    fn check(&self) -> Result<(), KeyStoreError> {
        if self.broken.load(std::sync::atomic::Ordering::SeqCst) {
            Err(KeyStoreError {
                message: "no credential store".into(),
                locked: self.locked,
            })
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
impl KeyStore for MemoryKeyStore {
    fn get(&self, account: &str) -> Result<Option<String>, KeyStoreError> {
        self.check()?;
        Ok(self.key.lock().unwrap().get(account).cloned())
    }

    fn set(&self, account: &str, key: &str) -> Result<(), KeyStoreError> {
        self.check()?;
        self.key.lock().unwrap().insert(account.into(), key.into());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), KeyStoreError> {
        self.check()?;
        if self.undeletable.lock().unwrap().contains(account) {
            return Err(KeyStoreError {
                message: "access denied".into(),
                locked: false,
            });
        }
        self.key.lock().unwrap().remove(account);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_store_sets_gets_and_deletes() {
        let store = MemoryKeyStore::default();
        assert_eq!(store.get(ACCOUNT), Ok(None));
        store.set(ACCOUNT, "sk-1").unwrap();
        assert_eq!(store.get(ACCOUNT), Ok(Some("sk-1".into())));
        assert_eq!(store.clone().stored().as_deref(), Some("sk-1"));
        store.delete(ACCOUNT).unwrap();
        store.delete(ACCOUNT).unwrap();
        assert_eq!(store.get(ACCOUNT), Ok(None));
    }

    #[test]
    fn an_unavailable_store_fails_every_call() {
        let store = MemoryKeyStore::unavailable();
        assert!(store.get(ACCOUNT).is_err());
        assert!(store.set(ACCOUNT, "sk-1").is_err());
        assert!(store.delete(ACCOUNT).is_err());
        assert_eq!(store.stored(), None);
    }
}
