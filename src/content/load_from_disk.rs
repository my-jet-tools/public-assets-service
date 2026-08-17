use std::sync::Arc;

use ahash::AHashMap;

use super::{AssetFile, AssetsSnapshot};

/// Reads the whole checkout into a new snapshot.
///
/// The walk is done with an explicit stack rather than by recursion - an async fn which calls
/// itself needs to be boxed at every level, and there is nothing here which the stack does not
/// express just as well.
pub async fn load_snapshot(folder: &str, commit: String) -> Result<AssetsSnapshot, std::io::Error> {
    let mut files: AHashMap<String, Arc<AssetFile>> = AHashMap::new();
    let mut total_size = 0;

    let mut to_visit = vec![(std::path::PathBuf::from(folder), String::new())];

    while let Some((fs_folder, url_prefix)) = to_visit.pop() {
        let mut dir = tokio::fs::read_dir(fs_folder.as_path()).await?;

        while let Some(entry) = dir.next_entry().await? {
            let file_name = entry.file_name();

            let Some(file_name) = file_name.to_str() else {
                // A name which is not utf8 can not be addressed by a url anyway.
                continue;
            };

            // The bookkeeping of the checkout itself is not content. It is skipped at every level
            // and not only at the root - a repository is allowed to contain a nested one, and
            // `git clean -ffdx` would have wiped it anyway.
            if file_name == ".git" {
                continue;
            }

            let file_type = entry.file_type().await?;

            let url_path = format!("{}/{}", url_prefix, file_name);

            if file_type.is_dir() {
                to_visit.push((entry.path(), url_path));
                continue;
            }

            // `file_type` does not follow symlinks, so a link is neither a file nor a directory
            // here and falls out. That is deliberate: a committed symlink may point anywhere on
            // the host, and following it would serve files which are not in the repository.
            if !file_type.is_file() {
                continue;
            }

            let content = tokio::fs::read(entry.path()).await?;

            total_size += content.len();

            files.insert(
                url_path.to_lowercase(),
                Arc::new(AssetFile::new(content, url_path.as_str())),
            );
        }
    }

    Ok(AssetsSnapshot::new(files, commit, total_size))
}
