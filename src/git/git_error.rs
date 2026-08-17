use std::time::Duration;

#[derive(Debug)]
pub enum GitError {
    LocalFolderIsNotAvailable {
        folder: String,
        err: String,
    },
    /// `git` is not in the `PATH` of the container, or the OS refused to start it.
    CanNotStartGit {
        command: String,
        err: String,
    },
    Timeout {
        command: String,
        timeout: Duration,
    },
    ExitedWithError {
        command: String,
        exit_code: Option<i32>,
        std_err: String,
    },
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GitError::LocalFolderIsNotAvailable { folder, err } => {
                write!(f, "Local folder [{}] is not available. Err: {}", folder, err)
            }
            GitError::CanNotStartGit { command, err } => {
                write!(f, "Can not start [{}]. Err: {}", command, err)
            }
            GitError::Timeout { command, timeout } => {
                write!(
                    f,
                    "Command [{}] did not finish within {} sec and was killed",
                    command,
                    timeout.as_secs()
                )
            }
            GitError::ExitedWithError {
                command,
                exit_code,
                std_err,
            } => {
                let exit_code = match exit_code {
                    Some(exit_code) => exit_code.to_string(),
                    None => "terminated by a signal".to_string(),
                };

                write!(
                    f,
                    "Command [{}] exited with code [{}]. StdErr: {}",
                    command, exit_code, std_err
                )
            }
        }
    }
}
