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
}

impl AssetsMiddleware {
    pub fn new(app: Arc<AppContext>) -> Self {
        Self { app }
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

        let Some(lookup_key) = build_lookup_key(path) else {
            return Some(
                HttpOutput::from_builder()
                    .set_status_code(400)
                    .set_content_as_text("Path is not a valid url encoded string")
                    .into_ok_result(false),
            );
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

/// Turns a url path into the key the snapshot is indexed by.
///
/// A path which points at a folder is answered with its `index.html` - the one convention of a
/// static server which is worth keeping even though the mapping is otherwise one to one.
///
/// `..` in a decoded path is harmless here and needs no special handling: the result is looked up
/// in a hash map built from the files which are actually in the repository, and nothing touches
/// the file system while a request is being served.
fn build_lookup_key(path: &str) -> Option<String> {
    let decoded = percent_decode(path)?;

    let mut result = decoded.to_lowercase();

    if result.ends_with('/') {
        result.push_str("index.html");
    }

    Some(result)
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
    use super::{build_lookup_key, if_none_match_matches, percent_decode};

    #[test]
    fn path_is_lower_cased() {
        assert_eq!(
            build_lookup_key("/flags/ABW.svg").unwrap(),
            "/flags/abw.svg"
        );
    }

    #[test]
    fn folder_path_resolves_to_its_index_file() {
        assert_eq!(build_lookup_key("/docs/").unwrap(), "/docs/index.html");
    }

    #[test]
    fn root_resolves_to_the_index_file() {
        assert_eq!(build_lookup_key("/").unwrap(), "/index.html");
    }

    #[test]
    fn escaped_space_is_decoded() {
        assert_eq!(
            build_lookup_key("/some%20folder/a%20file.svg").unwrap(),
            "/some folder/a file.svg"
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
