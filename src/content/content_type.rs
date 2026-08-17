use my_http_server::WebContentType;

/// What a browser is told the file is.
///
/// `WebContentType::detect_by_extension` of my-http-server covers what a web UI is built of, and
/// this repository is served as-is - fonts, images, archives and everything else a human decided
/// to commit into it - so the table below fills in the rest and falls back to
/// `application/octet-stream` instead of sending a file with no content type at all.
pub fn detect_content_type(path: &str) -> WebContentType {
    let Some(extension) = get_extension(path) else {
        return WebContentType::Raw("application/octet-stream".to_string());
    };

    let extension = extension.to_lowercase();

    let known = match extension.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",

        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "eot" => "application/vnd.ms-fontobject",

        "mjs" => "text/javascript",
        "map" => "application/json",
        "xml" => "application/xml",
        "csv" => "text/csv",
        "md" => "text/markdown; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",

        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "gz" => "application/gzip",

        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",

        _ => {
            return match WebContentType::detect_by_extension(path) {
                Some(content_type) => content_type,
                None => WebContentType::Raw("application/octet-stream".to_string()),
            }
        }
    };

    WebContentType::Raw(known.to_string())
}

/// The extension of the last segment of the path, or `None` when it has none.
///
/// The dot has to be inside the file name: `/flags.v2/ABW` is a file without an extension, not a
/// file with the extension `v2/ABW`.
fn get_extension(path: &str) -> Option<&str> {
    let file_name = match path.rfind('/') {
        Some(position) => &path[position + 1..],
        None => path,
    };

    let dot_position = file_name.rfind('.')?;

    Some(&file_name[dot_position + 1..])
}

#[cfg(test)]
mod tests {
    use super::{detect_content_type, get_extension};

    #[test]
    fn extension_of_a_nested_file() {
        assert_eq!(get_extension("/flags/ABW.svg"), Some("svg"));
    }

    #[test]
    fn file_without_extension() {
        assert_eq!(get_extension("/LICENSE"), None);
    }

    #[test]
    fn dot_in_the_folder_name_is_not_an_extension() {
        assert_eq!(get_extension("/flags.v2/ABW"), None);
    }

    #[test]
    fn svg_is_resolved_by_the_framework_table() {
        assert_eq!(detect_content_type("/flags/ABW.svg").as_str(), "image/svg+xml");
    }

    #[test]
    fn extension_the_framework_does_not_know() {
        assert_eq!(detect_content_type("/fonts/inter.woff2").as_str(), "font/woff2");
    }

    #[test]
    fn unknown_extension_falls_back_to_octet_stream() {
        assert_eq!(
            detect_content_type("/dumps/backup.bin").as_str(),
            "application/octet-stream"
        );
    }

    #[test]
    fn upper_case_extension_is_resolved_as_well() {
        assert_eq!(detect_content_type("/flags/ABW.SVG").as_str(), "image/svg+xml");
    }
}
