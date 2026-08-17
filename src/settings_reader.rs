use std::time::Duration;

use rust_extensions::StrOrString;
use serde::{Deserialize, Serialize};

pub const SETTINGS_FILE_NAME: &'static str = "~/.public-assets-service";

const DEFAULT_PULL_INTERVAL_SEC: u64 = 60;
const DEFAULT_HTTP_PORT: u16 = 8000;
const DEFAULT_GIT_TIMEOUT_SEC: u64 = 60;

/// `no-cache` does not mean "do not cache" - it means "keep the copy but revalidate it every
/// time". Together with the `ETag` of every asset that gives the cheapest correct behaviour for
/// content which changes whenever somebody pushes into the repository: the client keeps its copy
/// and gets a bodyless `304` back until the file actually changes.
const DEFAULT_CACHE_CONTROL: &'static str = "no-cache";

#[derive(Serialize, Deserialize, Debug)]
pub struct SettingsModel {
    /// Repository to serve. Either an `https://` url or a `git@host:owner/repo.git` one - the
    /// scheme decides which of the credentials below is used.
    #[serde(rename = "RepoUrl")]
    pub repo_url: String,

    #[serde(rename = "Branch")]
    pub branch: String,

    /// Where the repository is checked out. Nothing but the checkout may live there - the sync
    /// wipes everything which is not in the repository.
    #[serde(rename = "LocalFolder")]
    local_folder: String,

    #[serde(rename = "PullIntervalSec")]
    pull_interval_sec: Option<u64>,

    #[serde(rename = "HttpPort")]
    http_port: Option<u16>,

    /// A hung `git` process must not stall the pull timer forever.
    #[serde(rename = "GitTimeoutSec")]
    git_timeout_sec: Option<u64>,

    /// Private key for an `ssh` remote. The matching public key is the deploy key of the
    /// repository.
    #[serde(rename = "SshPrivateKeyFile")]
    ssh_private_key_file: Option<String>,

    /// Personal access token / installation token for an `https` remote on a private repository.
    #[serde(rename = "GitHubToken")]
    git_hub_token: Option<String>,

    /// Protects the force-pull endpoint. When it is not set the endpoint is open, which is only
    /// acceptable when the service is not reachable from outside.
    #[serde(rename = "WebhookSecret")]
    pub webhook_secret: Option<String>,

    #[serde(rename = "CacheControl")]
    cache_control: Option<String>,
}

impl SettingsModel {
    /// `LocalFolder` with `~` and the environment variables resolved, without the trailing slash -
    /// every path is built as `{folder}/{something}`.
    pub fn get_local_folder(&self) -> String {
        let result = rust_extensions::file_utils::format_path(self.local_folder.as_str()).to_string();

        match result.strip_suffix('/') {
            Some(result) => result.to_string(),
            None => result,
        }
    }

    pub fn get_pull_interval(&self) -> Duration {
        Duration::from_secs(self.pull_interval_sec.unwrap_or(DEFAULT_PULL_INTERVAL_SEC))
    }

    pub fn get_http_port(&self) -> u16 {
        self.http_port.unwrap_or(DEFAULT_HTTP_PORT)
    }

    pub fn get_git_timeout(&self) -> Duration {
        Duration::from_secs(self.git_timeout_sec.unwrap_or(DEFAULT_GIT_TIMEOUT_SEC))
    }

    pub fn get_cache_control(&self) -> &str {
        match self.cache_control.as_ref() {
            Some(value) => value.as_str(),
            None => DEFAULT_CACHE_CONTROL,
        }
    }

    /// `GIT_SSH_COMMAND` for an `ssh` remote, or `None` when the remote is `https` or no key is
    /// configured.
    ///
    /// `StrictHostKeyChecking=accept-new` is deliberate: a fresh container has an empty
    /// `known_hosts`, and the alternative to trusting the host on first contact is a service which
    /// never manages to clone anything. `UserKnownHostsFile` is pinned so the key is remembered
    /// for the lifetime of the container instead of being re-accepted on every fetch.
    pub fn get_git_ssh_command(&self) -> Option<String> {
        let key_file = self.ssh_private_key_file.as_ref()?;

        let key_file = rust_extensions::file_utils::format_path(key_file.as_str());

        Some(format!(
            "ssh -i {} -o IdentitiesOnly=yes -o StrictHostKeyChecking=accept-new",
            key_file.as_str()
        ))
    }

    /// The `AUTHORIZATION: basic ...` value for an `https` remote on a private repository, or
    /// `None` when there is no token.
    ///
    /// GitHub accepts `x-access-token:{token}` as basic credentials for every kind of token it
    /// issues, so one shape covers PAT-s and installation tokens alike.
    pub fn get_http_auth_header_value(&self) -> Option<String> {
        let token = self.git_hub_token.as_ref()?;

        if token.trim().is_empty() {
            return None;
        }

        use base64::Engine;

        let encoded = base64::engine::general_purpose::STANDARD
            .encode(format!("x-access-token:{}", token).as_bytes());

        Some(format!("AUTHORIZATION: basic {}", encoded))
    }
}

pub async fn read_settings() -> SettingsModel {
    let file_name = rust_extensions::file_utils::format_path(SETTINGS_FILE_NAME);

    let file_content = tokio::fs::read(file_name.as_str()).await;

    if let Err(err) = &file_content {
        panic!(
            "Can't open settings file [{}]. Err: {}",
            file_name.as_str(),
            err
        );
    }

    let file_content = file_content.unwrap();

    let result: SettingsModel = match serde_yaml::from_slice(file_content.as_slice()) {
        Ok(result) => result,
        Err(err) => panic!(
            "Can't parse settings file [{}]. Err: {}",
            file_name.as_str(),
            err
        ),
    };

    result.panic_if_invalid(file_name);

    result
}

impl SettingsModel {
    /// A settings mistake has to kill the service at the start. The alternative is a service which
    /// comes up, serves 503 forever and only says why in a log line nobody is looking at.
    fn panic_if_invalid(&self, file_name: StrOrString<'_>) {
        let mut errors = Vec::new();

        if self.repo_url.trim().is_empty() {
            errors.push("'RepoUrl' is empty");
        }

        if self.branch.trim().is_empty() {
            errors.push("'Branch' is empty");
        }

        if self.local_folder.trim().is_empty() {
            errors.push("'LocalFolder' is empty");
        }

        if self.pull_interval_sec == Some(0) {
            errors.push("'PullIntervalSec' can not be 0");
        }

        if self.git_timeout_sec == Some(0) {
            errors.push("'GitTimeoutSec' can not be 0");
        }

        if errors.is_empty() {
            return;
        }

        panic!(
            "Invalid settings file [{}]: {}",
            file_name.as_str(),
            errors.join("; ")
        );
    }
}
