//! Files that end up inside the output as `data:` URLs.

use std::path::Path;

use base64::{Engine, prelude::BASE64_STANDARD};

/// The MIME type of a file that can be inlined, by its extension.
pub fn mime(path: &str) -> Option<&'static str> {
    Some(match Path::new(path).extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => return None,
    })
}

pub fn data_url(path: &str, content: &[u8]) -> String {
    let mime = mime(path).unwrap_or("application/octet-stream");
    format!("data:{mime};base64,{}", BASE64_STANDARD.encode(content))
}
