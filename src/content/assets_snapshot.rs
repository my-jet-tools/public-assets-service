use std::sync::Arc;

use ahash::AHashMap;

use super::AssetFile;

/// The whole repository as it was at one commit, held in memory.
///
/// It is immutable by design: a pull builds a new one and swaps it in as a whole, so a request is
/// never served half of one commit and half of another, and nothing has to be locked while `git`
/// is rewriting the folder on the disk.
pub struct AssetsSnapshot {
    /// Keyed by the lower-cased url path (`/flags/abw.svg`). Lower-cased because path comparison
    /// is case-insensitive everywhere else in my-http-server, and because a human typing a flag
    /// code in a browser should not have to guess how the file was named in the repository.
    files: AHashMap<String, Arc<AssetFile>>,
    pub commit: String,
    pub total_size: usize,
}

impl AssetsSnapshot {
    pub fn new(files: AHashMap<String, Arc<AssetFile>>, commit: String, total_size: usize) -> Self {
        Self {
            files,
            commit,
            total_size,
        }
    }

    /// `path` has to be the lower-cased url path, starting with a `/`.
    pub fn get(&self, path: &str) -> Option<&Arc<AssetFile>> {
        self.files.get(path)
    }

    pub fn files_amount(&self) -> usize {
        self.files.len()
    }
}
