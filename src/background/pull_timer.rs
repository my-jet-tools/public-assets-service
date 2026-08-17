use std::sync::Arc;

use my_logger::LogEventCtx;
use rust_extensions::{MyTimerTick, RepeatTimerIteration};

use crate::app::AppContext;

pub struct PullTimer {
    app: Arc<AppContext>,
}

impl PullTimer {
    pub fn new(app: Arc<AppContext>) -> Self {
        Self { app }
    }
}

#[async_trait::async_trait]
impl MyTimerTick for PullTimer {
    async fn tick(&self) -> RepeatTimerIteration {
        // A tick which could not reach the remote is not fatal: the previously published content
        // keeps being served and the next tick tries again. It is logged as an error rather than
        // swallowed, because a repository which has been unreachable for an hour is a real
        // problem even while every request is still being answered.
        if let Err(err) = crate::operations::sync_repo(&self.app).await {
            my_logger::LOGGER.write_error(
                "PullRepo",
                err,
                LogEventCtx::new()
                    .add("repoUrl", self.app.settings.repo_url.as_str())
                    .add("branch", self.app.settings.branch.as_str()),
            );
        }

        RepeatTimerIteration::WithInterval
    }
}
