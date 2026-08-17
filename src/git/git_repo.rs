use std::process::Stdio;
use std::sync::Arc;

use crate::settings_reader::SettingsModel;

use super::GitError;

/// Keeps a local folder equal to the tip of a branch of a remote repository.
///
/// Everything is done by shelling out to the `git` binary, which is what makes the credentials
/// work the way they do everywhere else: an `ssh` remote goes through `ssh` with the configured
/// deploy key, an `https` one through an `AUTHORIZATION` header built from the token.
pub struct GitRepo {
    settings: Arc<SettingsModel>,
    local_folder: String,
}

impl GitRepo {
    pub fn new(settings: Arc<SettingsModel>) -> Self {
        let local_folder = settings.get_local_folder();
        Self {
            settings,
            local_folder,
        }
    }

    pub fn get_local_folder(&self) -> &str {
        self.local_folder.as_str()
    }

    /// Brings the local folder to the tip of the configured branch and returns the commit it ended
    /// on.
    ///
    /// `fetch` + `reset --hard` rather than `git pull`: the checkout is a read-only mirror, so
    /// there is nothing to merge and no way to end up in a conflicted state which would need a
    /// human. Whatever the folder was left in - a half-finished previous fetch, a file somebody
    /// edited by hand, a branch which was renamed in the settings - one pass puts it exactly at
    /// the tip of the branch.
    ///
    /// The remote is named by its url on every fetch instead of through an `origin` remote, so a
    /// changed `RepoUrl` (or a rotated token) takes effect on the next tick without anybody having
    /// to wipe the folder first.
    pub async fn sync(&self) -> Result<String, GitError> {
        self.init_folder_if_needed().await?;

        let folder = self.local_folder.as_str();

        self.execute(&[
            "-C",
            folder,
            "fetch",
            "--depth",
            "1",
            "--no-tags",
            "--force",
            self.settings.repo_url.as_str(),
            self.settings.branch.as_str(),
        ])
        .await?;

        self.execute(&["-C", folder, "reset", "--hard", "--quiet", "FETCH_HEAD"])
            .await?;

        // A file which was deleted from the repository is untracked after the reset, and an
        // untracked file would keep being served forever. `-ffdx` also takes nested repositories
        // and ignored files - in a mirror nothing but the checkout is supposed to live here.
        self.execute(&["-C", folder, "clean", "-ffdxq"]).await?;

        self.get_head_commit().await
    }

    pub async fn get_head_commit(&self) -> Result<String, GitError> {
        let result = self
            .execute(&["-C", self.local_folder.as_str(), "rev-parse", "HEAD"])
            .await?;

        Ok(result.trim().to_string())
    }

    /// `git init` is only needed once - the folder survives restarts when it is a volume, and
    /// re-initializing an existing repository would be a no-op anyway.
    async fn init_folder_if_needed(&self) -> Result<(), GitError> {
        let git_folder = format!("{}/.git", self.local_folder);

        if tokio::fs::metadata(git_folder.as_str()).await.is_ok() {
            return Ok(());
        }

        if let Err(err) = tokio::fs::create_dir_all(self.local_folder.as_str()).await {
            return Err(GitError::LocalFolderIsNotAvailable {
                folder: self.local_folder.to_string(),
                err: err.to_string(),
            });
        }

        self.execute(&["-C", self.local_folder.as_str(), "init", "--quiet"])
            .await?;

        Ok(())
    }

    async fn execute(&self, args: &[&str]) -> Result<String, GitError> {
        let command_as_text = describe_command(args);

        let mut command = tokio::process::Command::new("git");

        command
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        // There is no terminal behind this process. Without these, a repository which needs
        // credentials we do not have makes `git` sit on a prompt until the timeout kills it, and
        // the reason never reaches the log.
        command.env("GIT_TERMINAL_PROMPT", "0");

        if let Some(ssh_command) = self.settings.get_git_ssh_command() {
            command.env("GIT_SSH_COMMAND", ssh_command);
        }

        // The checkout folder is usually a mounted volume, and git refuses to work with a
        // repository owned by another uid ("detected dubious ownership") unless it is declared
        // safe.
        command
            .arg("-c")
            .arg(format!("safe.directory={}", self.local_folder));

        // The token travels as a per-invocation `-c` override, so it is never written into
        // .git/config and never becomes part of the remote url on the disk. It is visible in the
        // argv of the child while it runs - acceptable in a container running this service alone,
        // and the reason `command_as_text` above is built from `args` only.
        if let Some(auth_header) = self.settings.get_http_auth_header_value() {
            command
                .arg("-c")
                .arg(format!("http.extraheader={}", auth_header));
        }

        command.args(args);

        let timeout = self.settings.get_git_timeout();

        // `kill_on_drop` turns the timeout into a real one: when the future is dropped the child
        // is killed instead of being left behind holding the folder.
        let output = match tokio::time::timeout(timeout, command.output()).await {
            Ok(output) => output,
            Err(_) => {
                return Err(GitError::Timeout {
                    command: command_as_text,
                    timeout,
                })
            }
        };

        let output = match output {
            Ok(output) => output,
            Err(err) => {
                return Err(GitError::CanNotStartGit {
                    command: command_as_text,
                    err: err.to_string(),
                })
            }
        };

        if !output.status.success() {
            return Err(GitError::ExitedWithError {
                command: command_as_text,
                exit_code: output.status.code(),
                std_err: redact_credentials(String::from_utf8_lossy(&output.stderr).trim()),
            });
        }

        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }
}

fn describe_command(args: &[&str]) -> String {
    let mut result = String::from("git");

    for arg in args {
        result.push(' ');
        result.push_str(redact_credentials(arg).as_str());
    }

    result
}

/// Masks the `user:password@` part of any url in the text.
///
/// The token normally travels in a header rather than in the url, but `RepoUrl` is a free-form
/// string a human writes, and a `https://{token}@github.com/...` in it must not end up in a log
/// line - neither through the command we are about to run nor through what git says back about it.
fn redact_credentials(src: &str) -> String {
    let Some(scheme_ends) = src.find("://") else {
        return src.to_string();
    };

    let userinfo_starts = scheme_ends + 3;

    let rest = &src[userinfo_starts..];

    // The `@` has to belong to this url and not to something further down the line, so anything
    // which ends the authority part of the url ends the search as well.
    let Some(at_position) = rest.find('@') else {
        return src.to_string();
    };

    let userinfo = &rest[..at_position];

    if userinfo.contains('/') || userinfo.contains(' ') {
        return src.to_string();
    }

    format!("{}***@{}", &src[..userinfo_starts], &rest[at_position + 1..])
}

#[cfg(test)]
mod tests {
    use super::{describe_command, redact_credentials};

    #[test]
    fn url_without_credentials_is_left_alone() {
        assert_eq!(
            redact_credentials("https://github.com/MyJetTools/public-assets.git"),
            "https://github.com/MyJetTools/public-assets.git"
        );
    }

    #[test]
    fn token_in_the_url_is_masked() {
        assert_eq!(
            redact_credentials("https://ghp_secret@github.com/MyJetTools/public-assets.git"),
            "https://***@github.com/MyJetTools/public-assets.git"
        );
    }

    #[test]
    fn user_and_password_are_masked() {
        assert_eq!(
            redact_credentials("https://user:ghp_secret@github.com/owner/repo.git"),
            "https://***@github.com/owner/repo.git"
        );
    }

    #[test]
    fn at_sign_after_the_path_is_not_treated_as_credentials() {
        assert_eq!(
            redact_credentials("https://github.com/owner/repo.git@branch"),
            "https://github.com/owner/repo.git@branch"
        );
    }

    #[test]
    fn ssh_remote_is_left_alone() {
        assert_eq!(
            redact_credentials("git@github.com:MyJetTools/public-assets.git"),
            "git@github.com:MyJetTools/public-assets.git"
        );
    }

    #[test]
    fn described_command_carries_no_token() {
        let described = describe_command(&[
            "-C",
            "/repo",
            "fetch",
            "https://ghp_secret@github.com/owner/repo.git",
            "main",
        ]);

        assert_eq!(
            described,
            "git -C /repo fetch https://***@github.com/owner/repo.git main"
        );
    }
}
