//! kuvert's API keys in the OS credential store: Windows Credential Manager and the macOS
//! Keychain, through the `keyring` crate. Each key is one generic credential under service
//! [`SERVICE`], with the account name from [`Secret::account`].

pub const SERVICE: &str = "kuvert";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Secret {
    AnthropicApiKey,
    LinearApiKey,
    /// The HMAC secret Hermes signs its outbound webhooks with. kuvert generates it once.
    HermesWebhookSecret,
    /// A Slack user token (`xoxp-`), which reads and writes as the person who installed the app.
    SlackUserToken,
}

impl Secret {
    pub const ALL: [Secret; 4] = [
        Secret::AnthropicApiKey,
        Secret::LinearApiKey,
        Secret::HermesWebhookSecret,
        Secret::SlackUserToken,
    ];

    pub fn account(self) -> &'static str {
        match self {
            Secret::AnthropicApiKey => "anthropic-api-key",
            Secret::LinearApiKey => "linear-api-key",
            Secret::HermesWebhookSecret => "hermes-webhook-secret",
            Secret::SlackUserToken => "slack-user-token",
        }
    }
}

/// The credential store under one service name: [`SERVICE`] for the app, another (such as
/// `kuvert-selftest`) for tests, so a person's own keys are never touched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyring {
    service: String,
}

impl Keyring {
    pub fn new(service: impl Into<String>) -> Keyring {
        Keyring {
            service: service.into(),
        }
    }

    pub fn service(&self) -> &str {
        &self.service
    }

    pub fn get(&self, secret: Secret) -> Result<Option<String>, Error> {
        get_in(&self.service, secret)
    }

    pub fn set(&self, secret: Secret, value: &str) -> Result<(), Error> {
        set_in(&self.service, secret, value)
    }

    pub fn delete(&self, secret: Secret) -> Result<(), Error> {
        delete_in(&self.service, secret)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The store could not be reached or refused access (locked keychain, denied prompt, no
    /// session store).
    #[error("the credential store is unavailable: {0}")]
    Unavailable(String),
    /// The store rejected or could not decode the value (empty, too long, not UTF-8, ambiguous).
    #[error("the credential store cannot hold this value: {0}")]
    Unusable(String),
}

/// The stored value, or `None` when nothing is stored.
pub fn get(secret: Secret) -> Result<Option<String>, Error> {
    get_in(SERVICE, secret)
}

/// Store `value`, replacing what was there.
pub fn set(secret: Secret, value: &str) -> Result<(), Error> {
    set_in(SERVICE, secret, value)
}

/// Remove the value. Removing what is not there succeeds.
pub fn delete(secret: Secret) -> Result<(), Error> {
    delete_in(SERVICE, secret)
}

fn entry(service: &str, secret: Secret) -> Result<keyring::Entry, Error> {
    keyring::Entry::new(service, secret.account()).map_err(map)
}

fn get_in(service: &str, secret: Secret) -> Result<Option<String>, Error> {
    match entry(service, secret)?.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(map(e)),
    }
}

fn set_in(service: &str, secret: Secret, value: &str) -> Result<(), Error> {
    if value.is_empty() {
        return Err(Error::Unusable(
            "an empty value; delete the key instead".into(),
        ));
    }
    entry(service, secret)?.set_password(value).map_err(map)
}

fn delete_in(service: &str, secret: Secret) -> Result<(), Error> {
    match entry(service, secret)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(map(e)),
    }
}

fn map(e: keyring::Error) -> Error {
    match e {
        keyring::Error::PlatformFailure(_) | keyring::Error::NoStorageAccess(_) => {
            Error::Unavailable(e.to_string())
        }
        other => Error::Unusable(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_names_are_the_agreed_ones() {
        let accounts: Vec<_> = Secret::ALL.iter().map(|s| s.account()).collect();
        assert_eq!(
            accounts,
            [
                "anthropic-api-key",
                "linear-api-key",
                "hermes-webhook-secret",
                "slack-user-token"
            ]
        );
    }

    #[test]
    fn an_empty_value_is_refused_before_the_store() {
        assert!(matches!(
            set_in("kuvert-selftest", Secret::LinearApiKey, ""),
            Err(Error::Unusable(_))
        ));
    }

    /// A real round trip through the OS store, under a separate service so a person's own keys
    /// are never touched. Skipped on macOS: on a CI runner the login keychain can be locked, and
    /// an access prompt would hang the job.
    #[test]
    #[cfg_attr(target_os = "macos", ignore = "the keychain may be locked and prompt")]
    #[cfg_attr(
        not(any(windows, target_os = "macos")),
        ignore = "no native store on this platform"
    )]
    fn round_trip_through_the_os_store() {
        let service = "kuvert-selftest";
        for secret in Secret::ALL {
            delete_in(service, secret).unwrap();
            assert_eq!(get_in(service, secret).unwrap(), None);
            set_in(service, secret, "dummy-value-1").unwrap();
            set_in(service, secret, "dummy-value-2").unwrap();
            assert_eq!(
                get_in(service, secret).unwrap().as_deref(),
                Some("dummy-value-2")
            );
            delete_in(service, secret).unwrap();
            assert_eq!(get_in(service, secret).unwrap(), None);
            delete_in(service, secret).unwrap();
        }
    }
}
