use std::sync::Arc;

use arc_swap::ArcSwapOption;
use rust_extensions::AppStates;

use crate::content::AssetsSnapshot;
use crate::git::GitRepo;
use crate::settings_reader::SettingsModel;

pub const APP_NAME: &'static str = env!("CARGO_PKG_NAME");
pub const APP_VERSION: &'static str = env!("CARGO_PKG_VERSION");

pub struct AppContext {
    pub settings: Arc<SettingsModel>,
    pub states: Arc<AppStates>,
    pub git_repo: GitRepo,

    /// `None` until the first successful sync. It is not an empty snapshot on purpose: "the
    /// repository has not been read yet" and "the repository is empty" are different answers, and
    /// the first one deserves a 503 rather than a 404.
    ///
    /// `ArcSwapOption` because this is read on every single request and written once a minute at
    /// most - a lock here would put every reader behind the one writer for no reason.
    snapshot: ArcSwapOption<AssetsSnapshot>,

    /// Serializes the repository update across its two entry points - the pull timer and the
    /// force-pull endpoint. Two `git` processes rewriting the same folder at the same time is the
    /// one way this service can corrupt itself.
    pub sync_lock: tokio::sync::Mutex<()>,
}

impl AppContext {
    pub fn new(settings: Arc<SettingsModel>) -> Self {
        Self {
            git_repo: GitRepo::new(settings.clone()),
            settings,
            states: Arc::new(AppStates::create_un_initialized()),
            snapshot: ArcSwapOption::empty(),
            sync_lock: tokio::sync::Mutex::new(()),
        }
    }

    pub fn get_snapshot(&self) -> Option<Arc<AssetsSnapshot>> {
        self.snapshot.load_full()
    }

    pub fn set_snapshot(&self, snapshot: AssetsSnapshot) {
        self.snapshot.store(Some(Arc::new(snapshot)));
    }

    /// The commit the content currently being served was built from.
    pub fn get_current_commit(&self) -> Option<String> {
        let snapshot = self.snapshot.load();
        let snapshot = snapshot.as_ref()?;
        Some(snapshot.commit.clone())
    }
}
