use std::sync::Arc;

use my_http_server::hyper::Method;
use my_http_server::{
    HttpContext, HttpFailResult, HttpOkResult, HttpOutput, HttpRequestHeaders, HttpServerMiddleware,
};

use crate::app::AppContext;

/// Serves the repository as it is: `GET /flags/ABW.svg` answers with `flags/ABW.svg` of the
/// checked out commit.
///
/// Nothing is read from the disk while a request is being handled - the content, its `ETag` and
/// its content type were all prepared when the commit was published, so a request is a hash map
/// lookup. That is also what makes a pull invisible to the readers: `git` rewrites the folder
/// while the previous snapshot keeps answering, and the new one is swapped in whole.
pub struct AssetsMiddleware {
    app: Arc<AppContext>,

    /// Url prefix the repository is mounted under, already normalized - or `None` for the root.
    /// Resolved once here rather than per request: the settings do not change while the service
    /// runs.
    path_prefix: Option<String>,
}

impl AssetsMiddleware {
    pub fn new(app: Arc<AppContext>) -> Self {
        let path_prefix = app.settings.get_path_prefix();

        Self { app, path_prefix }
    }
}

#[async_trait::async_trait]
impl HttpServerMiddleware for AssetsMiddleware {
    async fn handle_request(
        &self,
        ctx: &mut HttpContext,
    ) -> Option<Result<HttpOkResult, HttpFailResult>> {
        if ctx.request.method != Method::GET {
            return None;
        }

        let path = ctx.request.http_path.as_str();

        let lookup_key = match resolve_path(path, self.path_prefix.as_deref()) {
            PathResolution::Key(lookup_key) => lookup_key,

            // Nothing of this service lives at that url. Returning `None` rather than a 404 of our
            // own keeps the answer the framework's standard one, and this middleware is the last in
            // the chain anyway.
            PathResolution::Outside => return None,

            PathResolution::Malformed => {
                return Some(
                    HttpOutput::from_builder()
                        .set_status_code(400)
                        .set_content_as_text("Path is not a valid url encoded string")
                        .into_ok_result(false),
                )
            }
        };

        let Some(snapshot) = self.app.get_snapshot() else {
            // Not a 404: the service simply has not managed to read the repository yet, and
            // saying "this file does not exist" would be a lie a cache could pick up.
            return Some(
                HttpOutput::from_builder()
                    .set_status_code(503)
                    .add_header("Retry-After", "5")
                    .set_content_as_text("Repository has not been synchronized yet")
                    .into_ok_result(false),
            );
        };

        let Some(file) = snapshot.get(lookup_key.as_str()) else {
            return Some(
                HttpOutput::from_builder()
                    .set_status_code(404)
                    .set_content_as_text(format!("File [{}] is not found", path))
                    .into_ok_result(false),
            );
        };

        let cache_control = self.app.settings.get_cache_control().to_string();
        let etag_header = format!("\"{}\"", file.etag);

        if let Some(if_none_match) = ctx
            .request
            .get_headers()
            .try_get_case_insensitive("if-none-match")
        {
            if let Ok(if_none_match) = if_none_match.as_str() {
                if if_none_match_matches(if_none_match, file.etag.as_str()) {
                    return Some(
                        HttpOutput::as_not_modified()
                            .add_header("ETag", etag_header)
                            .add_header("Cache-Control", cache_control)
                            .into_ok_result(false),
                    );
                }
            }
        }

        Some(
            HttpOutput::from_builder()
                .set_content_type(file.content_type.clone())
                .add_header("ETag", etag_header)
                .add_header("Cache-Control", cache_control)
                .set_content(file.content.clone())
                .into_ok_result(false),
        )
    }
}

/// What a requested url turned out to be.
#[derive(Debug, PartialEq, Eq)]
enum PathResolution {
    /// Inside the served tree - this is the key to look the file up by.
    Key(String),
    /// Outside the configured prefix, so it is not this middleware's business.
    Outside,
    /// Not a valid percent encoded string, so it can not name a file at all.
    Malformed,
}

/// Turns a url path into the key the snapshot is indexed by.
///
/// With a `prefix` configured the repository is mounted under it: `/public-assets/flags/ABW.svg`
/// becomes `/flags/abw.svg`, and a url outside the prefix is not ours. Without one the mapping is
/// straight from the root.
///
/// A path which points at a folder is answered with its `index.html` - the one convention of a
/// static server which is worth keeping even though the mapping is otherwise one to one.
///
/// `..` in a decoded path is harmless here and needs no special handling: the result is looked up
/// in a hash map built from the files which are actually in the repository, and nothing touches
/// the file system while a request is being served.
fn resolve_path(path: &str, prefix: Option<&str>) -> PathResolution {
    let Some(decoded) = percent_decode(path) else {
        return PathResolution::Malformed;
    };

    let mut result = decoded.to_lowercase();

    if let Some(prefix) = prefix {
        // The prefix is already lower cased and carries no trailing slash, so the comparison is a
        // plain one against the lower cased path.
        let stripped = match result.strip_prefix(prefix) {
            // `/public-assets` itself is the root of the served tree.
            Some(rest) if rest.is_empty() => "/".to_string(),
            Some(rest) if rest.starts_with('/') => rest.to_string(),
            // Either it does not start with the prefix at all, or it starts with the same letters
            // and continues into a different word - `/public-assets-old/...` is not ours.
            _ => return PathResolution::Outside,
        };

        result = stripped;
    }

    if result.ends_with('/') {
        result.push_str("index.html");
    }

    PathResolution::Key(result)
}

/// `None` when the escape sequences are broken or do not decode into utf8 - such a path can not
/// name a file, and a 400 says more about it than a 404 would.
fn percent_decode(src: &str) -> Option<String> {
    if !src.contains('%') {
        return Some(src.to_string());
    }

    let src = src.as_bytes();

    let mut result = Vec::with_capacity(src.len());
    let mut position = 0;

    while position < src.len() {
        if src[position] != b'%' {
            result.push(src[position]);
            position += 1;
            continue;
        }

        if position + 2 >= src.len() {
            return None;
        }

        let high = hex_digit(src[position + 1])?;
        let low = hex_digit(src[position + 2])?;

        result.push(high * 16 + low);
        position += 3;
    }

    String::from_utf8(result).ok()
}

fn hex_digit(src: u8) -> Option<u8> {
    match src {
        b'0'..=b'9' => Some(src - b'0'),
        b'a'..=b'f' => Some(src - b'a' + 10),
        b'A'..=b'F' => Some(src - b'A' + 10),
        _ => None,
    }
}

/// `If-None-Match` is a comma separated list, every entry of which may be quoted and may be marked
/// weak. Ours are always strong and quoted, but what comes back has been through whatever proxies
/// sit in front of the service, so all the shapes are accepted.
fn if_none_match_matches(header: &str, etag: &str) -> bool {
    for candidate in header.split(',') {
        let candidate = candidate.trim();

        if candidate == "*" {
            return true;
        }

        let candidate = match candidate.strip_prefix("W/") {
            Some(candidate) => candidate,
            None => candidate,
        };

        if candidate.trim_matches('"') == etag {
            return true;
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::{if_none_match_matches, percent_decode, resolve_path, PathResolution};

    /// The key `path` resolves to when the repository is served from the root.
    fn key(path: &str) -> String {
        match resolve_path(path, None) {
            PathResolution::Key(key) => key,
            other => panic!("expected a key, got {:?}", other),
        }
    }

    /// The key `path` resolves to when the repository is mounted under `/public-assets`.
    fn mounted_key(path: &str) -> String {
        match resolve_path(path, Some("/public-assets")) {
            PathResolution::Key(key) => key,
            other => panic!("expected a key, got {:?}", other),
        }
    }

    #[test]
    fn path_is_lower_cased() {
        assert_eq!(key("/flags/ABW.svg"), "/flags/abw.svg");
    }

    #[test]
    fn folder_path_resolves_to_its_index_file() {
        assert_eq!(key("/docs/"), "/docs/index.html");
    }

    #[test]
    fn root_resolves_to_the_index_file() {
        assert_eq!(key("/"), "/index.html");
    }

    #[test]
    fn escaped_space_is_decoded() {
        assert_eq!(
            key("/some%20folder/a%20file.svg"),
            "/some folder/a file.svg"
        );
    }

    #[test]
    fn malformed_path_is_reported_as_such() {
        assert_eq!(resolve_path("/flags/ABW%2", None), PathResolution::Malformed);
    }

    #[test]
    fn mounted_repository_strips_the_prefix() {
        assert_eq!(mounted_key("/public-assets/flags/ABW.svg"), "/flags/abw.svg");
    }

    #[test]
    fn mounted_prefix_is_matched_case_insensitively() {
        assert_eq!(mounted_key("/Public-Assets/flags/ABW.svg"), "/flags/abw.svg");
    }

    #[test]
    fn mounted_root_with_a_trailing_slash_resolves_to_the_index_file() {
        assert_eq!(mounted_key("/public-assets/"), "/index.html");
    }

    #[test]
    fn mounted_root_without_a_trailing_slash_resolves_to_the_index_file() {
        assert_eq!(mounted_key("/public-assets"), "/index.html");
    }

    #[test]
    fn mounted_nested_folder_resolves_to_its_index_file() {
        assert_eq!(mounted_key("/public-assets/docs/"), "/docs/index.html");
    }

    #[test]
    fn path_outside_the_prefix_is_not_ours() {
        assert_eq!(
            resolve_path("/flags/ABW.svg", Some("/public-assets")),
            PathResolution::Outside
        );
    }

    #[test]
    fn root_is_not_ours_when_the_repository_is_mounted() {
        assert_eq!(resolve_path("/", Some("/public-assets")), PathResolution::Outside);
    }

    /// The prefix has to end on a segment boundary - a neighbour whose name merely starts with the
    /// same letters must not be swallowed.
    #[test]
    fn prefix_matches_whole_segments_only() {
        assert_eq!(
            resolve_path("/public-assets-old/flags/ABW.svg", Some("/public-assets")),
            PathResolution::Outside
        );
    }

    #[test]
    fn a_file_named_like_the_prefix_is_still_reachable_under_it() {
        assert_eq!(
            mounted_key("/public-assets/public-assets/a.svg"),
            "/public-assets/a.svg"
        );
    }

    #[test]
    fn path_without_escapes_is_taken_as_is() {
        assert_eq!(percent_decode("/flags/ABW.svg").unwrap(), "/flags/ABW.svg");
    }

    #[test]
    fn truncated_escape_sequence_is_rejected() {
        assert!(percent_decode("/flags/ABW%2").is_none());
    }

    #[test]
    fn non_hex_escape_sequence_is_rejected() {
        assert!(percent_decode("/flags/ABW%zz.svg").is_none());
    }

    #[test]
    fn quoted_etag_matches() {
        assert!(if_none_match_matches("\"abc\"", "abc"));
    }

    #[test]
    fn weak_etag_matches() {
        assert!(if_none_match_matches("W/\"abc\"", "abc"));
    }

    #[test]
    fn one_of_several_etags_matches() {
        assert!(if_none_match_matches("\"xyz\", \"abc\"", "abc"));
    }

    #[test]
    fn star_matches_anything() {
        assert!(if_none_match_matches("*", "abc"));
    }

    #[test]
    fn different_etag_does_not_match() {
        assert!(!if_none_match_matches("\"xyz\"", "abc"));
    }
}
