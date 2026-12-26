use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;

use crate::models::InlineImageDto;

/// Maximum allowed byte size for a single inline CID image (5 MB per §5.6).
pub const MAX_INLINE_IMAGE_BYTES: usize = 5 * 1024 * 1024;

/// Maximum cumulative byte size for all inline CID images in a single message (15 MB per §5.6).
pub const MAX_TOTAL_INLINE_BYTES: usize = 15 * 1024 * 1024;

/// Strict MIME allowlist for inline CID `data:` URLs.
///
/// SECURITY: `image/svg+xml` is EXPLICITLY EXCLUDED to prevent SVG-based script vectors.
pub const ALLOWED_INLINE_IMAGE_MIMES: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/jpg",
    "image/gif",
    "image/webp",
    "image/bmp",
    "image/x-icon",
    "image/vnd.microsoft.icon",
];

/// Extracted inline CID image payload ready for caching or `data:` URL conversion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedInlineImage {
    pub part_id: String,
    pub cid: String,
    pub content_type: String,
    pub filename: String,
    pub data: Vec<u8>,
}

/// Normalizes a `Content-ID` header value: trims whitespace, strips surrounding `<` / `>`,
/// strips optional `cid:` prefix, and lowercases for case-insensitive matching.
pub fn normalize_cid(raw: &str) -> String {
    let stripped = raw.trim().trim_matches(|c| c == '<' || c == '>').trim();
    let lower = stripped.to_ascii_lowercase();
    let without_scheme = lower.strip_prefix("cid:").unwrap_or(&lower);
    without_scheme
        .trim()
        .trim_matches(|c| c == '<' || c == '>')
        .trim()
        .to_string()
}

/// Extracts the normalized base MIME type (without parameters like `; name=...`).
pub fn normalize_mime_type(raw: &str) -> String {
    raw.split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

/// Returns `true` ONLY for strictly allowlisted raster image MIME types.
/// Explicitly rejects `image/svg+xml` and all non-image types.
pub fn is_allowed_inline_image_mime(mime: &str) -> bool {
    let base = normalize_mime_type(mime);
    if base == "image/svg+xml" || base.contains("svg") {
        return false;
    }
    ALLOWED_INLINE_IMAGE_MIMES.contains(&base.as_str())
}

/// Builds a bounded `data:{mime};base64,{payload}` URL if the MIME type is allowlisted
/// and the payload size does not exceed `MAX_INLINE_IMAGE_BYTES`.
pub fn build_inline_data_url(content_type: &str, bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() || bytes.len() > MAX_INLINE_IMAGE_BYTES {
        return None;
    }
    if !is_allowed_inline_image_mime(content_type) {
        return None;
    }
    let normalized_mime = normalize_mime_type(content_type);
    let canonical_mime = if normalized_mime == "image/jpg" {
        "image/jpeg"
    } else {
        normalized_mime.as_str()
    };
    let encoded = BASE64_STANDARD.encode(bytes);
    Some(format!("data:{canonical_mime};base64,{encoded}"))
}

/// Converts a slice of `(cid, content_type, bytes)` items into `Vec<InlineImageDto>`,
/// enforcing both the per-image cap (5 MB) and per-message cumulative cap (15 MB)
/// as well as the strict MIME allowlist (excluding `image/svg+xml`).
pub fn build_inline_image_dtos<'a, I>(items: I) -> Vec<InlineImageDto>
where
    I: IntoIterator<Item = (&'a str, &'a str, &'a [u8])>,
{
    let mut out = Vec::new();
    let mut total_bytes = 0usize;

    for (cid, content_type, bytes) in items {
        let norm_cid = normalize_cid(cid);
        if norm_cid.is_empty() {
            continue;
        }
        if bytes.is_empty() || bytes.len() > MAX_INLINE_IMAGE_BYTES {
            continue;
        }
        if total_bytes.saturating_add(bytes.len()) > MAX_TOTAL_INLINE_BYTES {
            continue;
        }
        if let Some(data_url) = build_inline_data_url(content_type, bytes) {
            total_bytes = total_bytes.saturating_add(bytes.len());
            out.push(InlineImageDto {
                cid: norm_cid,
                data_url,
            });
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cid_normalization_and_svg_rejection() {
        assert_eq!(normalize_cid(" <Logo.PNG@MailDock> "), "logo.png@maildock");
        assert_eq!(normalize_cid("CID:img001@corp"), "img001@corp");
        // Unmatched angle bracket edge cases
        assert_eq!(normalize_cid("<unclosed@id"), "unclosed@id");
        assert_eq!(normalize_cid("unopened@id>"), "unopened@id");
        assert_eq!(normalize_cid("cid:<mixed@id"), "mixed@id");
        assert_eq!(normalize_cid("<CID:Mixed.Case@Host>"), "mixed.case@host");

        assert!(is_allowed_inline_image_mime("image/png"));
        assert!(is_allowed_inline_image_mime("IMAGE/JPEG; name=\"a.jpg\""));
        assert!(is_allowed_inline_image_mime("image/webp"));
        assert!(is_allowed_inline_image_mime("image/gif"));
        assert!(is_allowed_inline_image_mime("image/bmp"));
        assert!(is_allowed_inline_image_mime("image/x-icon"));

        // SVG MUST be rejected!
        assert!(!is_allowed_inline_image_mime("image/svg+xml"));
        assert!(!is_allowed_inline_image_mime("image/svg+xml; charset=utf-8"));
        assert!(!is_allowed_inline_image_mime("text/html"));
        assert!(!is_allowed_inline_image_mime("application/javascript"));

        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>";

        let dtos = build_inline_image_dtos([
            ("<logo@test>", "image/png", png.as_slice()),
            ("<evil@test>", "image/svg+xml", svg.as_slice()),
        ]);
        assert_eq!(dtos.len(), 1);
        assert_eq!(dtos[0].cid, "logo@test");
        assert!(dtos[0].data_url.starts_with("data:image/png;base64,"));
    }

    #[test]
    fn inline_image_size_caps_enforced() {
        let too_big = vec![0u8; MAX_INLINE_IMAGE_BYTES + 1];
        assert!(build_inline_data_url("image/png", &too_big).is_none());

        let four_mb = vec![1u8; 4 * 1024 * 1024];
        let dtos = build_inline_image_dtos([
            ("img1", "image/png", four_mb.as_slice()),
            ("img2", "image/png", four_mb.as_slice()),
            ("img3", "image/png", four_mb.as_slice()),
            ("img4", "image/png", four_mb.as_slice()), // would exceed 15 MB total
        ]);
        assert_eq!(dtos.len(), 3);
    }
}
