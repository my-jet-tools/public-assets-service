use std::sync::Arc;

use my_logger::LogEventCtx;

use crate::app::AppContext;

pub enum SyncResult {
    Updated {
        commit: String,
    },
    /// The remote is at the same commit the content in memory was built from, so nothing was
    /// re-read from the disk. This is what almost every tick answers.
    AlreadyUpToDate {
        commit: String,
    },
}

impl SyncResult {
    pub fn get_commit(&self) -> &str {
        match self {
            SyncResult::Updated { commit, .. } => commit.as_str(),
            SyncResult::AlreadyUpToDate { commit } => commit.as_str(),
        }
    }

    pub fn is_updated(&self) -> bool {
        match self {
            SyncResult::Updated { .. } => true,
            SyncResult::AlreadyUpToDate { .. } => false,
        }
    }
}

/// Pulls the repository and, if it moved, republishes its content.
///
/// Both entry points - the timer and the force-pull endpoint - come here, and the lock makes them
/// take turns. A caller which arrives while another sync is running simply waits for it and then
/// does its own pass, which by then is a cheap no-op fetch.
pub async fn sync_repo(app: &Arc<AppContext>) -> Result<SyncResult, String> {
    let _lock = app.sync_lock.lock().await;

    let commit = match app.git_repo.sync().await {
        Ok(commit) => commit,
        Err(err) => return Err(err.to_string()),
    };

    if let Some(current_commit) = app.get_current_commit() {
        if current_commit == commit {
            return Ok(SyncResult::AlreadyUpToDate { commit });
        }
    }

    let folder = app.git_repo.get_local_folder();

    let snapshot = match crate::content::load_snapshot(folder, commit.clone()).await {
        Ok(snapshot) => snapshot,
        Err(err) => {
            // The checkout is at the new commit but could not be read. The content in memory is
            // left as it was - stale content is better than no content - and since the commit
            // this service reports is the one it actually serves, the next tick tries again.
            return Err(format!(
                "Repository is at commit [{}], but its content can not be read from [{}]. Err: {}",
                commit, folder, err
            ));
        }
    };

    let files_amount = snapshot.files_amount();
    let total_size = snapshot.total_size;

    app.set_snapshot(snapshot);

    my_logger::LOGGER.write_info(
        "SyncRepo",
        format!(
            "Published {} files ({} bytes) from commit {}",
            files_amount, total_size, commit
        ),
        LogEventCtx::new()
            .add("commit", commit.as_str())
            .add("filesAmount", files_amount.to_string()),
    );

    Ok(SyncResult::Updated { commit })
}
