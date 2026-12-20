//! Where kuvert keeps its data and which endpoints it talks to.
//!
//! The `KUVERT_*` overrides are for tests only (README, "テスト用の環境変数"): the sample, a data
//! directory, fake Linear, Slack and Claude servers, and a separate credential service.

use std::path::PathBuf;
use std::time::Duration;

/// The default loopback port of the Hermes webhook receiver.
pub const DEFAULT_WEBHOOK_PORT: u16 = 47821;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// `KUVERT_SAMPLE=1`: the fictional sample in memory, no network.
    pub sample: bool,
    /// The SQLite file lives here.
    pub data_dir: PathBuf,
    pub linear_endpoint: String,
    /// `KUVERT_SLACK_ENDPOINT`: the Slack Web API base URL (a fake in tests).
    pub slack_endpoint: String,
    /// `KUVERT_SLACK_CHECK_AFTER_MS`: how long after a lost Slack answer the conversation is read
    /// (C5: 30 s).
    pub slack_check_after: Duration,
    /// `KUVERT_SLACK_TIMEOUT_MS`: how long one Slack call may take (default 30 s).
    pub slack_timeout: Duration,
    pub claude_base_url: String,
    /// The credential store service name (`kuvert`; tests use `kuvert-selftest`).
    pub secret_service: String,
}

impl Config {
    pub fn from_env() -> Config {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        Config {
            sample: var("KUVERT_SAMPLE").is_some_and(|v| v != "0"),
            data_dir: var("KUVERT_DATA_DIR").map_or_else(default_data_dir, PathBuf::from),
            linear_endpoint: var("KUVERT_LINEAR_ENDPOINT")
                .unwrap_or_else(|| kuvert_linear::ENDPOINT.to_owned()),
            slack_endpoint: var("KUVERT_SLACK_ENDPOINT")
                .unwrap_or_else(|| kuvert_slack::BASE_URL.to_owned()),
            slack_check_after: var("KUVERT_SLACK_CHECK_AFTER_MS")
                .and_then(|v| v.parse().ok())
                .map_or(crate::slack::CHECK_AFTER, Duration::from_millis),
            slack_timeout: var("KUVERT_SLACK_TIMEOUT_MS")
                .and_then(|v| v.parse().ok())
                .map_or(kuvert_slack::DEFAULT_TIMEOUT, Duration::from_millis),
            claude_base_url: var("KUVERT_CLAUDE_BASE_URL")
                .unwrap_or_else(|| kuvert_claude::BASE_URL.to_owned()),
            secret_service: var("KUVERT_SECRET_SERVICE")
                .unwrap_or_else(|| kuvert_secrets::SERVICE.to_owned()),
        }
    }

    pub fn database(&self) -> PathBuf {
        self.data_dir.join("kuvert.sqlite3")
    }
}

/// `%APPDATA%/kuvert` on Windows, `~/Library/Application Support/kuvert` on macOS,
/// `$XDG_DATA_HOME/kuvert` (or `~/.local/share/kuvert`) elsewhere.
pub fn default_data_dir() -> PathBuf {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let home = env("HOME")
        .or_else(|| env("USERPROFILE"))
        .unwrap_or_else(|| PathBuf::from("."));
    let base = if cfg!(windows) {
        env("APPDATA").unwrap_or_else(|| home.join("AppData").join("Roaming"))
    } else if cfg!(target_os = "macos") {
        home.join("Library").join("Application Support")
    } else {
        env("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local").join("share"))
    };
    base.join("kuvert")
}
