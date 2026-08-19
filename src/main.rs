use std::sync::Arc;

use my_logger::LogEventCtx;
use rust_extensions::MyTimer;

use crate::app::AppContext;
use crate::background::PullTimer;

mod app;
mod background;
mod content;
mod git;
mod http_server;
mod operations;
mod settings_reader;

#[tokio::main]
async fn main() {
    let settings = Arc::new(settings_reader::read_settings().await);

    // The mount point is worth saying out loud: a `path` typo is otherwise only visible as every
    // request answering 404.
    let mount_point = match settings.get_path_prefix() {
        Some(prefix) => format!("{}/", prefix),
        None => "/".to_string(),
    };

    println!(
        "Serving [{}] branch [{}] from [{}] at [{}], pulling every {} sec",
        settings.repo_url,
        settings.get_branch(),
        settings.get_local_folder(),
        mount_point,
        settings.get_pull_interval().as_secs()
    );

    let app = Arc::new(AppContext::new(settings));

    // The first pull happens before the port is opened, so the very first request already has
    // something to answer with. A failure is not fatal on purpose: an unreachable remote at the
    // moment of a restart must not turn into a crash loop. The service comes up, answers 503 and
    // keeps trying on the timer.
    if let Err(err) = crate::operations::sync_repo(&app).await {
        my_logger::LOGGER.write_fatal_error(
            "Startup",
            format!("Initial repository sync failed: {}", err),
            LogEventCtx::new()
                .add("repoUrl", app.settings.repo_url.as_str())
                .add("branch", app.settings.get_branch()),
        );
    }

    crate::http_server::start_up::setup_server(&app);

    let mut pull_timer = MyTimer::new(app.settings.get_pull_interval());
    pull_timer.register_timer("PullRepo", Arc::new(PullTimer::new(app.clone())));
    pull_timer.start(app.states.clone(), my_logger::LOGGER.clone());

    app.states.set_initialized();

    app.states.wait_until_shutdown().await;
}
