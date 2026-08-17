use my_http_server::WebContentType;

/// A single file of the repository, held in memory ready to be written into a response.
///
/// The `ETag` and the content type are computed once, while the snapshot is being built, and not
/// per request: a pull happens once a minute at most, a request happens as often as somebody asks.
pub struct AssetFile {
    pub content: Vec<u8>,
    pub etag: String,
    pub content_type: WebContentType,
}

impl AssetFile {
    pub fn new(content: Vec<u8>, path: &str) -> Self {
        Self {
            etag: calc_etag(content.as_slice()),
            content_type: crate::content::detect_content_type(path),
            content,
        }
    }
}

/// Sha256 of the content as base64 without the padding - the same shape the static files
/// middleware of my-http-server produces.
///
/// It is a checksum of the content rather than of the commit: a file which did not change between
/// two commits keeps its ETag, so a push which touches one flag does not invalidate the other 216.
pub fn calc_etag(content: &[u8]) -> String {
    use base64::Engine;
    use sha2::Digest;

    let mut sha_256 = sha2::Sha256::new();
    sha_256.update(content);

    let mut result = base64::engine::general_purpose::STANDARD.encode(sha_256.finalize());

    if result.ends_with('=') {
        result.pop();
    }

    result
}
