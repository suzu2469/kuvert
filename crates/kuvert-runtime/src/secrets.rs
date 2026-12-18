//! API keys and the webhook secret: only ever in the credential store, never in SQLite or logs.
//!
//! The app uses the OS credential store under one service name. The headless runner (CI, where
//! there is no credential store) keeps them in memory, read once from its stdin.

use std::collections::HashMap;
use std::sync::Mutex;

use kuvert_secrets::{Keyring, Secret};

pub trait Secrets: Send + Sync {
    fn get(&self, secret: Secret) -> Option<String>;
    fn set(&self, secret: Secret, value: &str) -> Result<(), String>;
    fn delete(&self, secret: Secret) -> Result<(), String>;
}

/// The OS credential store (Windows Credential Manager, macOS Keychain).
pub struct KeyringSecrets(pub Keyring);

impl Secrets for KeyringSecrets {
    fn get(&self, secret: Secret) -> Option<String> {
        self.0.get(secret).ok().flatten()
    }
    fn set(&self, secret: Secret, value: &str) -> Result<(), String> {
        self.0.set(secret, value).map_err(|e| e.to_string())
    }
    fn delete(&self, secret: Secret) -> Result<(), String> {
        self.0.delete(secret).map_err(|e| e.to_string())
    }
}

/// In memory only (the headless runner and tests).
#[derive(Default)]
pub struct MemorySecrets(Mutex<HashMap<&'static str, String>>);

impl MemorySecrets {
    pub fn with(values: &[(Secret, &str)]) -> MemorySecrets {
        let s = MemorySecrets::default();
        for (k, v) in values {
            let _ = s.set(*k, v);
        }
        s
    }
}

impl Secrets for MemorySecrets {
    fn get(&self, secret: Secret) -> Option<String> {
        self.0.lock().ok()?.get(secret.account()).cloned()
    }
    fn set(&self, secret: Secret, value: &str) -> Result<(), String> {
        if value.is_empty() {
            return Err("an empty value".into());
        }
        self.0
            .lock()
            .map_err(|e| e.to_string())?
            .insert(secret.account(), value.to_owned());
        Ok(())
    }
    fn delete(&self, secret: Secret) -> Result<(), String> {
        self.0
            .lock()
            .map_err(|e| e.to_string())?
            .remove(secret.account());
        Ok(())
    }
}

/// The webhook secret, generated once (32 random bytes, hex) and kept in the credential store.
pub fn webhook_secret(secrets: &dyn Secrets) -> Result<String, String> {
    if let Some(s) = secrets.get(Secret::HermesWebhookSecret) {
        return Ok(s);
    }
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    let secret = hex::encode(bytes);
    secrets.set(Secret::HermesWebhookSecret, &secret)?;
    Ok(secret)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_webhook_secret_is_generated_once() {
        let s = MemorySecrets::default();
        let first = webhook_secret(&s).unwrap();
        assert_eq!(first.len(), 64);
        assert_eq!(webhook_secret(&s).unwrap(), first);
    }
}
