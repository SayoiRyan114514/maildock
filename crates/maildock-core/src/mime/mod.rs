pub mod builder;
pub mod cid;

use std::borrow::Cow;
use std::collections::HashSet;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use chrono::Utc;
use encoding_rs::Encoding;
use mail_parser::{
    Address, Encoding as PartEncoding, HeaderName, HeaderValue, Message, MessageParser,
    MessagePart, MimeHeaders, PartType,
};

use crate::error::{CoreError, CoreResult};
use crate::mime::cid::{
    is_allowed_inline_image_mime, normalize_cid, normalize_mime_type, ExtractedInlineImage,
    MAX_INLINE_IMAGE_BYTES, MAX_TOTAL_INLINE_BYTES,
};
use crate::models::{AttachmentDisposition, EmailAddress};

/// Maximum sanitized attachment filename length in Unicode scalar values.
const MAX_FILENAME_CHARS: usize = 120;

/// Windows reserved device filenames (case-insensitive, with or without extension).
const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Parsed attachment metadata + decoded payload bytes.
#[derive(Debug, Clone)]
pub struct ParsedAttachment {
    pub part_id: String,
    pub filename: String,
    pub content_type: String,
    pub content_id: Option<String>,
    pub disposition: AttachmentDisposition,
    pub size_bytes: u64,
    pub data: Vec<u8>,
}

/// Complete decoded email representation produced by `parse_raw_message`.
#[derive(Debug, Clone)]
pub struct ParsedEmail {
    pub message_id_header: Option<String>,
    pub in_reply_to: Option<String>,
    pub references_header: Option<String>,
    pub thread_key: Option<String>,
    pub subject: String,
    pub from_name: Option<String>,
    pub from_addr: String,
    pub to: Vec<EmailAddress>,
    pub cc: Vec<EmailAddress>,
    pub bcc: Vec<EmailAddress>,
    pub reply_to: Vec<EmailAddress>,
    pub date_ts: i64,
    pub snippet: String,
    pub body_text: Option<String>,
    pub body_html: Option<String>,
    pub has_attachments: bool,
    pub has_inline_images: bool,
    pub has_remote_images: bool,
    pub raw_charset: Option<String>,
    pub attachments: Vec<ParsedAttachment>,
    pub inline_images: Vec<ExtractedInlineImage>,
}

/// Parses a raw RFC 5322 / MIME email byte slice with full CJK charset safety nets,
/// RFC 2047 mixed-charset header handling, CID inline image filtering, and remote-image detection.
pub fn parse_raw_message(raw: &[u8]) -> CoreResult<ParsedEmail> {
    if raw.is_empty() {
        return Err(CoreError::Mime("邮件内容为空，无法解析".into()));
    }

    let message = MessageParser::default()
        .parse(raw)
        .ok_or_else(|| CoreError::Mime("无法解析 RFC 5322 邮件格式".into()))?;

    let message_id_header = message
        .message_id()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format_message_id_bracketed(s));

    let in_reply_to = extract_header_text_joined(message.in_reply_to());
    let references_header = extract_header_text_joined(message.references());

    let subject = decode_subject(&message, raw);

    let from_list = extract_addresses(message.from());
    let (from_name, from_addr) = match from_list.into_iter().next() {
        Some(first) => (first.name, first.addr),
        None => (None, String::new()),
    };

    let to = extract_addresses(message.to());
    let cc = extract_addresses(message.cc());
    let bcc = extract_addresses(message.bcc());
    let reply_to = extract_addresses(message.reply_to());

    let date_ts = message
        .date()
        .map(|dt| dt.to_timestamp())
        .unwrap_or_else(|| Utc::now().timestamp());

    let mut raw_charset: Option<String> = None;

    // Decode text/plain and text/html parts with explicit GB18030 superset & HTML <meta> safety net
    let mut text_parts: Vec<String> = Vec::new();
    for &part_idx in &message.text_body {
        if let Some(part) = message.parts.get(part_idx as usize) {
            if let Some(cs) = part_declared_charset(part) {
                if raw_charset.is_none() {
                    raw_charset = Some(cs.to_string());
                }
            }
            if let Some(decoded) = decode_text_part(raw, part, false) {
                if !decoded.is_empty() {
                    text_parts.push(decoded);
                }
            }
        }
    }

    let mut html_parts: Vec<String> = Vec::new();
    for &part_idx in &message.html_body {
        if let Some(part) = message.parts.get(part_idx as usize) {
            if let Some(cs) = part_declared_charset(part) {
                if raw_charset.is_none() {
                    raw_charset = Some(cs.to_string());
                }
            }
            if let Some(decoded) = decode_text_part(raw, part, true) {
                if !decoded.is_empty() {
                    html_parts.push(decoded);
                }
            }
        }
    }

    let body_html = if html_parts.is_empty() {
        None
    } else {
        Some(html_parts.join("\n"))
    };

    let body_text = if !text_parts.is_empty() {
        Some(text_parts.join("\n"))
    } else {
        body_html.as_deref().map(html_to_plain_text)
    };

    // Extract attachments and inline CID images
    let mut attachments: Vec<ParsedAttachment> = Vec::new();
    let mut inline_images: Vec<ExtractedInlineImage> = Vec::new();
    let mut inline_total_bytes = 0usize;
    let mut seen_part_ids: HashSet<usize> = HashSet::new();

    for (idx, part) in message.parts.iter().enumerate() {
        if matches!(part.body, PartType::Multipart(_)) {
            continue;
        }
        let is_body_part = message.text_body.contains(&(idx as u32))
            || message.html_body.contains(&(idx as u32));
        let cid_opt = part.content_id().map(normalize_cid).filter(|s| !s.is_empty());
        let is_attachment_idx = message.attachments.contains(&(idx as u32));
        let disp_inline = part
            .content_disposition()
            .map(|d| d.is_inline())
            .unwrap_or(false)
            || matches!(part.body, PartType::InlineBinary(_));

        if is_body_part && cid_opt.is_none() && !is_attachment_idx {
            continue;
        }
        if !seen_part_ids.insert(idx) {
            continue;
        }

        let content_type = part_mime_type(part);
        let data = extract_part_bytes(part);
        if data.is_empty() && !is_attachment_idx {
            continue;
        }

        let part_id = format!("{}", idx + 1);
        let default_name = match &cid_opt {
            Some(c) => format!("{c}.bin"),
            None => format!("attachment_{}.bin", idx + 1),
        };
        let raw_filename = part
            .attachment_name()
            .or_else(|| {
                part.content_type()
                    .and_then(|ct| ct.attribute("name"))
            })
            .unwrap_or(&default_name);
        let filename = sanitize_filename(raw_filename);

        if let Some(cid) = cid_opt.clone() {
            if disp_inline || content_type.starts_with("image/") {
                // Strictly validate allowlist (rejects image/svg+xml!) & size caps
                if is_allowed_inline_image_mime(&content_type)
                    && !data.is_empty()
                    && data.len() <= MAX_INLINE_IMAGE_BYTES
                    && inline_total_bytes.saturating_add(data.len()) <= MAX_TOTAL_INLINE_BYTES
                {
                    inline_total_bytes = inline_total_bytes.saturating_add(data.len());
                    inline_images.push(ExtractedInlineImage {
                        part_id: part_id.clone(),
                        cid: cid.clone(),
                        content_type: content_type.clone(),
                        filename: filename.clone(),
                        data: data.clone(),
                    });
                    attachments.push(ParsedAttachment {
                        part_id,
                        filename,
                        content_type,
                        content_id: Some(cid),
                        disposition: AttachmentDisposition::Inline,
                        size_bytes: data.len() as u64,
                        data,
                    });
                }
                // Disallowed inline types (like image/svg+xml) are intentionally NOT added to inline_images
                continue;
            }
        }

        if is_attachment_idx || matches!(part.body, PartType::Binary(_) | PartType::Message(_)) {
            attachments.push(ParsedAttachment {
                part_id,
                filename,
                content_type,
                content_id: cid_opt,
                disposition: AttachmentDisposition::Attachment,
                size_bytes: data.len() as u64,
                data,
            });
        }
    }

    let has_attachments = attachments
        .iter()
        .any(|a| a.disposition == AttachmentDisposition::Attachment);
    let has_inline_images = !inline_images.is_empty();
    let has_remote_images = body_html
        .as_deref()
        .map(detect_remote_images)
        .unwrap_or(false);

    let snippet = make_snippet(body_text.as_deref(), body_html.as_deref());
    let thread_key = derive_thread_key(
        references_header.as_deref(),
        in_reply_to.as_deref(),
        message_id_header.as_deref(),
        &subject,
    );

    Ok(ParsedEmail {
        message_id_header,
        in_reply_to,
        references_header,
        thread_key,
        subject,
        from_name,
        from_addr,
        to,
        cc,
        bcc,
        reply_to,
        date_ts,
        snippet,
        body_text,
        body_html,
        has_attachments,
        has_inline_images,
        has_remote_images,
        raw_charset,
        attachments,
        inline_images,
    })
}

/// Resolves a charset label to an `encoding_rs::Encoding`, explicitly upgrading
/// `gb2312` / `gbk` / `cp936` / `ms936` to the **GB18030** superset (§5.6).
pub fn resolve_encoding_superset(label: &str) -> Option<&'static Encoding> {
    let norm = label.trim().trim_matches('"').trim_matches('\'').to_ascii_lowercase();
    if norm.is_empty() {
        return None;
    }
    match norm.as_str() {
        "gb2312" | "gb_2312" | "gb_2312-80" | "csgb2312" | "gbk" | "x-gbk" | "cp936"
        | "ms936" | "windows-936" | "gb18030" | "gb-18030" => Some(encoding_rs::GB18030),
        "big5" | "big5-hkscs" | "csbig5" | "x-x-big5" | "cp950" => Some(encoding_rs::BIG5),
        "utf8" | "utf-8" => Some(encoding_rs::UTF_8),
        _ => Encoding::for_label(norm.as_bytes()),
    }
}

fn is_gb_family(label: &str) -> bool {
    matches!(
        label.trim().trim_matches('"').to_ascii_lowercase().as_str(),
        "gb2312"
            | "gb_2312"
            | "gb_2312-80"
            | "csgb2312"
            | "gbk"
            | "x-gbk"
            | "cp936"
            | "ms936"
            | "windows-936"
            | "gb18030"
            | "gb-18030"
    )
}

fn is_ascii_or_absent(label: Option<&str>) -> bool {
    match label {
        None => true,
        Some(s) => {
            let l = s.trim().to_ascii_lowercase();
            l.is_empty() || l == "us-ascii" || l == "ascii" || l == "ansi_x3.4-1968"
        }
    }
}

fn part_declared_charset<'a>(part: &'a MessagePart<'a>) -> Option<&'a str> {
    part.content_type()
        .and_then(|ct| ct.attribute("charset"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn part_mime_type(part: &MessagePart<'_>) -> String {
    if let Some(ct) = part.content_type() {
        let base = match ct.subtype() {
            Some(sub) => format!("{}/{}", ct.ctype(), sub),
            None => ct.ctype().to_string(),
        };
        return normalize_mime_type(&base);
    }
    match &part.body {
        PartType::Text(_) => "text/plain".into(),
        PartType::Html(_) => "text/html".into(),
        PartType::Message(_) => "message/rfc822".into(),
        _ => "application/octet-stream".into(),
    }
}

fn extract_part_bytes(part: &MessagePart<'_>) -> Vec<u8> {
    match &part.body {
        PartType::Binary(b) | PartType::InlineBinary(b) => b.as_ref().to_vec(),
        PartType::Text(t) | PartType::Html(t) => t.as_bytes().to_vec(),
        PartType::Message(m) => m.raw_message.as_ref().to_vec(),
        PartType::Multipart(_) => Vec::new(),
    }
}

/// Transfer-decodes the raw body slice of a MIME part (base64 / quoted-printable / raw).
fn transfer_decode_raw_part(raw_message: &[u8], part: &MessagePart<'_>) -> Option<Vec<u8>> {
    let start = part.offset_body as usize;
    let end = part.offset_end as usize;
    if start >= end || end > raw_message.len() {
        return None;
    }
    let slice = &raw_message[start..end];
    match part.encoding {
        PartEncoding::Base64 => {
            let cleaned: Vec<u8> = slice
                .iter()
                .copied()
                .filter(|b| !b.is_ascii_whitespace())
                .collect();
            BASE64_STANDARD.decode(&cleaned).ok()
        }
        PartEncoding::QuotedPrintable => Some(decode_quoted_printable(slice, false)),
        PartEncoding::None => Some(slice.to_vec()),
    }
}

fn decode_text_part(raw_message: &[u8], part: &MessagePart<'_>, is_html: bool) -> Option<String> {
    let declared_charset = part_declared_charset(part);
    let parsed_str = match &part.body {
        PartType::Text(s) | PartType::Html(s) => Some(s.as_ref()),
        _ => None,
    };

    // Determine whether we should apply our explicit encoding_rs safety net:
    // 1. Declared charset is GBK/GB2312/GB18030 (ensure GB18030 superset)
    // 2. mail-parser flagged an encoding problem or output replacement characters
    // 3. Declared charset is absent/us-ascii (check HTML <meta charset> or UTF-8 / GB18030)
    let needs_override = declared_charset.is_some_and(is_gb_family)
        || part.is_encoding_problem
        || parsed_str.is_some_and(|s| s.contains('\u{FFFD}'))
        || (is_ascii_or_absent(declared_charset) && is_html);

    if needs_override {
        if let Some(raw_bytes) = transfer_decode_raw_part(raw_message, part) {
            // 1. Explicit header charset (upgraded via superset)
            if let Some(cs) = declared_charset.filter(|c| !is_ascii_or_absent(Some(c))) {
                if let Some(enc) = resolve_encoding_superset(cs) {
                    let (decoded, _, _) = enc.decode(&raw_bytes);
                    return Some(decoded.into_owned());
                }
            }

            // 2. HTML <meta charset=...> fallback when header charset is absent/ascii
            if is_html {
                if let Some(meta_cs) = extract_html_meta_charset(&raw_bytes) {
                    if let Some(enc) = resolve_encoding_superset(&meta_cs) {
                        let (decoded, _, _) = enc.decode(&raw_bytes);
                        return Some(decoded.into_owned());
                    }
                }
            }

            // 3. Valid UTF-8 check, otherwise fallback to GB18030 if non-ASCII bytes exist
            if let Ok(utf8) = std::str::from_utf8(&raw_bytes) {
                return Some(utf8.to_string());
            }
            if raw_bytes.iter().any(|&b| b >= 0x80) {
                let (decoded, _, _) = encoding_rs::GB18030.decode(&raw_bytes);
                return Some(decoded.into_owned());
            }
        }
    }

    parsed_str.map(ToOwned::to_owned)
}

/// Scans the head of an HTML byte buffer for `<meta charset="...">` or
/// `<meta http-equiv="Content-Type" content="text/html; charset=...">`.
pub fn extract_html_meta_charset(html_bytes: &[u8]) -> Option<String> {
    let inspect_len = html_bytes.len().min(4096);
    let head = String::from_utf8_lossy(&html_bytes[..inspect_len]);
    let lower = head.to_ascii_lowercase();

    let mut search_from = 0usize;
    while let Some(rel) = lower[search_from..].find("charset") {
        let idx = search_from + rel + "charset".len();
        let rest = &lower[idx..];
        let trimmed = rest.trim_start();
        if let Some(after_eq) = trimmed.strip_prefix('=') {
            let after_ws = after_eq.trim_start();
            let val = if let Some(quoted) = after_ws.strip_prefix('"') {
                quoted.split('"').next().unwrap_or("")
            } else if let Some(quoted) = after_ws.strip_prefix('\'') {
                quoted.split('\'').next().unwrap_or("")
            } else {
                after_ws
                    .split(|c: char| {
                        c.is_ascii_whitespace() || c == ';' || c == '"' || c == '\'' || c == '>'
                    })
                    .next()
                    .unwrap_or("")
            };
            let cleaned = val.trim();
            if !cleaned.is_empty() && cleaned.len() <= 40 {
                return Some(cleaned.to_string());
            }
        }
        search_from = idx;
    }
    None
}

/// Decodes Subject header, applying an explicit GB18030-superset RFC 2047 pass on the raw
/// Subject header bytes if `mail-parser` encountered replacement characters or raw encoded words.
fn decode_subject(message: &Message<'_>, raw: &[u8]) -> String {
    let parsed = message.subject().unwrap_or("").trim().to_string();

    // Check raw Subject header value in case GB2312 rare chars or mixed RFC 2047 words need GB18030 superset
    if let Some(hdr) = message
        .parts
        .first()
        .and_then(|p| p.headers.iter().find(|h| h.name == HeaderName::Subject))
    {
        let start = hdr.offset_start as usize;
        let end = hdr.offset_end as usize;
        if start < end && end <= raw.len() {
            let raw_val = &raw[start..end];
            let raw_ascii = String::from_utf8_lossy(raw_val);
            let has_gb_encoded_word = raw_ascii.to_ascii_lowercase().contains("=?gb");
            let has_unparsed_word = parsed.contains("=?") && parsed.contains("?=");
            let has_replacement = parsed.contains('\u{FFFD}');

            if has_gb_encoded_word || has_unparsed_word || has_replacement {
                let unfolded = unfold_header(raw_val);
                let decoded = decode_rfc2047_header(&unfolded);
                if !decoded.is_empty() && !decoded.contains('\u{FFFD}') {
                    return decoded;
                }
            }
        }
    }

    parsed
}

fn unfold_header(raw: &[u8]) -> String {
    // Strip leading ':' if offset_start includes it
    let mut s = String::from_utf8_lossy(raw).into_owned();
    if let Some(stripped) = s.strip_prefix(':') {
        s = stripped.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
            i += 2;
            if i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
                out.push(' ');
                while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
                    i += 1;
                }
            }
        } else if bytes[i] == b'\n' {
            i += 1;
            if i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
                out.push(' ');
                while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
                    i += 1;
                }
            }
        } else {
            out.push(bytes[i] as char);
            i += 1;
        }
    }
    out.trim().to_string()
}

/// Decodes RFC 2047 encoded words (`=?charset?B|Q?text?=`), collapsing whitespace between
/// adjacent encoded words (per RFC 2047 §6.2) and upgrading GBK/GB2312 to GB18030.
pub fn decode_rfc2047_header(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    let mut last_was_encoded = false;

    while let Some(start) = rest.find("=?") {
        let prefix = &rest[..start];
        if !(last_was_encoded && prefix.chars().all(|c| c.is_ascii_whitespace())) {
            out.push_str(prefix);
        }

        let after_start = &rest[start + 2..];
        let Some(q1) = after_start.find('?') else {
            out.push_str(&rest[start..]);
            return out.trim().to_string();
        };
        let charset = &after_start[..q1];
        let after_q1 = &after_start[q1 + 1..];
        let Some(q2) = after_q1.find('?') else {
            out.push_str(&rest[start..]);
            return out.trim().to_string();
        };
        let enc_kind = &after_q1[..q2];
        let after_q2 = &after_q1[q2 + 1..];
        let Some(end) = after_q2.find("?=") else {
            out.push_str(&rest[start..]);
            return out.trim().to_string();
        };
        let payload = &after_q2[..end];

        let decoded_bytes = match enc_kind.to_ascii_uppercase().as_str() {
            "B" => BASE64_STANDARD.decode(payload.as_bytes()).ok(),
            "Q" => Some(decode_quoted_printable(payload.as_bytes(), true)),
            _ => None,
        };

        if let Some(bytes) = decoded_bytes {
            // Strip optional RFC 2231 language tag (e.g. "gbk*zh-CN")
            let clean_cs = charset.split('*').next().unwrap_or(charset);
            let enc = resolve_encoding_superset(clean_cs).unwrap_or(encoding_rs::UTF_8);
            let (text, _, _) = enc.decode(&bytes);
            out.push_str(&text);
            last_was_encoded = true;
        } else {
            out.push_str(&rest[start..start + 2 + q1 + 1 + q2 + 1 + end + 2]);
            last_was_encoded = false;
        }

        rest = &after_q2[end + 2..];
    }

    out.push_str(rest);
    out.trim().to_string()
}

fn decode_quoted_printable(input: &[u8], rfc2047_q: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        let b = input[i];
        if rfc2047_q && b == b'_' {
            out.push(b' ');
            i += 1;
        } else if b == b'=' {
            if !rfc2047_q && i + 1 < input.len() && input[i + 1] == b'\n' {
                i += 2;
            } else if !rfc2047_q
                && i + 2 < input.len()
                && input[i + 1] == b'\r'
                && input[i + 2] == b'\n'
            {
                i += 3;
            } else if i + 2 < input.len() {
                if let (Some(h1), Some(h2)) = (hex_val(input[i + 1]), hex_val(input[i + 2])) {
                    out.push((h1 << 4) | h2);
                    i += 3;
                } else {
                    out.push(b);
                    i += 1;
                }
            } else {
                out.push(b);
                i += 1;
            }
        } else {
            out.push(b);
            i += 1;
        }
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn extract_addresses(addr: Option<&Address<'_>>) -> Vec<EmailAddress> {
    let Some(addr) = addr else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in addr.iter() {
        let Some(email) = item.address.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let name = item
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|n| {
                if n.contains("=?") && n.contains("?=") {
                    decode_rfc2047_header(n)
                } else {
                    n.to_string()
                }
            });
        out.push(EmailAddress {
            name,
            addr: email.to_string(),
        });
    }
    out
}

fn extract_header_text_joined(val: &HeaderValue<'_>) -> Option<String> {
    match val {
        HeaderValue::Text(t) => {
            let trimmed = t.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(format_message_id_bracketed(trimmed))
            }
        }
        HeaderValue::TextList(list) => {
            let joined: Vec<String> = list
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(format_message_id_bracketed)
                .collect();
            if joined.is_empty() {
                None
            } else {
                Some(joined.join(" "))
            }
        }
        _ => None,
    }
}

fn format_message_id_bracketed(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.starts_with('<') && trimmed.ends_with('>') {
        trimmed.to_string()
    } else if trimmed.contains(' ') {
        trimmed.to_string()
    } else {
        format!("<{trimmed}>")
    }
}

/// Detects whether an HTML email contains external/remote image resources
/// (`<img`, `<picture`, `<source`, `background=`, or CSS `url(` referencing
/// `http://`, `https://`, or protocol-relative `//`) (§5.6).
pub fn detect_remote_images(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    let bytes = lower.as_bytes();

    // 1. Check CSS `url(...)`
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("url(") {
        let start = pos + rel + 4;
        if let Some(end_rel) = lower[start..].find(')') {
            let inside = lower[start..start + end_rel]
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .trim();
            if is_remote_url(inside) {
                return true;
            }
            pos = start + end_rel + 1;
        } else {
            break;
        }
    }

    // 2. Check HTML tags (<img, <picture, <source) and any `background=` attribute
    let mut idx = 0usize;
    while idx < bytes.len() {
        if bytes[idx] == b'<' {
            let tag_start = idx + 1;
            let Some(tag_end_rel) = lower[tag_start..].find('>') else {
                break;
            };
            let tag_content = &lower[tag_start..tag_start + tag_end_rel];
            let tag_name = tag_content
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .unwrap_or("");

            if matches!(tag_name, "img" | "picture" | "source") {
                if tag_attr_has_remote_url(tag_content, "src")
                    || tag_attr_has_remote_url(tag_content, "srcset")
                {
                    return true;
                }
            }
            if tag_attr_has_remote_url(tag_content, "background") {
                return true;
            }
            idx = tag_start + tag_end_rel + 1;
        } else {
            idx += 1;
        }
    }

    false
}

fn is_remote_url(val: &str) -> bool {
    let v = val.trim();
    v.starts_with("http://") || v.starts_with("https://") || v.starts_with("//")
}

fn tag_attr_has_remote_url(tag_lower: &str, attr_name: &str) -> bool {
    let mut search = 0usize;
    while let Some(rel) = tag_lower[search..].find(attr_name) {
        let abs = search + rel;
        // Verify attribute boundary before attr_name
        let boundary_ok = abs == 0
            || tag_lower.as_bytes()[abs - 1].is_ascii_whitespace()
            || tag_lower.as_bytes()[abs - 1] == b'/';
        let after_name = &tag_lower[abs + attr_name.len()..];
        let trimmed = after_name.trim_start();
        if boundary_ok && trimmed.starts_with('=') {
            let after_eq = trimmed[1..].trim_start();
            let val = if let Some(q) = after_eq.strip_prefix('"') {
                q.split('"').next().unwrap_or("")
            } else if let Some(q) = after_eq.strip_prefix('\'') {
                q.split('\'').next().unwrap_or("")
            } else {
                after_eq
                    .split(|c: char| c.is_ascii_whitespace() || c == '>')
                    .next()
                    .unwrap_or("")
            };

            // For `srcset`, split by comma and inspect each URL candidate
            for candidate in val.split(',') {
                let url_part = candidate.split_whitespace().next().unwrap_or("");
                if is_remote_url(url_part) {
                    return true;
                }
            }
        }
        search = abs + attr_name.len();
    }
    false
}

/// Strictly sanitizes an untrusted attachment filename before writing to disk (§5.6, §8):
/// - Strips directory traversal (`..`, `/`, `\`)
/// - Removes control characters (`\0`–`\x1f`, `\x7f`) and Windows illegal chars (`<>:"/\|?*`)
/// - Neutralizes Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`)
/// - Bounds length to `MAX_FILENAME_CHARS` while preserving file extension and UTF-8 boundaries.
pub fn sanitize_filename(raw: &str) -> String {
    // 1. Strip any path components separated by `/` or `\`
    let last_segment = raw
        .replace('\0', "")
        .split(['/', '\\'])
        .filter(|seg| !seg.is_empty() && *seg != "." && *seg != "..")
        .last()
        .unwrap_or("")
        .to_string();

    // 2. Filter out control chars & Windows forbidden filename characters
    let mut cleaned = String::with_capacity(last_segment.len());
    for ch in last_segment.chars() {
        if ch.is_control()
            || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        {
            continue;
        }
        cleaned.push(ch);
    }

    // Remove residual `..` runs that could survive weird combinations
    while cleaned.contains("..") {
        cleaned = cleaned.replace("..", ".");
    }

    // Trim whitespace and Windows-illegal trailing dots/spaces
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']).trim_start_matches('.');
    let mut candidate = if trimmed.is_empty() {
        "attachment.bin".to_string()
    } else {
        trimmed.to_string()
    };

    // 3. Guard Windows reserved device names (e.g. CON, CON.txt, nul.pdf, com1)
    let stem = candidate.split('.').next().unwrap_or("");
    if WINDOWS_RESERVED_NAMES
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
    {
        candidate = format!("_{candidate}");
    }

    // 4. Bound length while preserving extension
    if candidate.chars().count() > MAX_FILENAME_CHARS {
        if let Some((base, ext)) = candidate.rsplit_once('.') {
            let ext_len = ext.chars().count();
            if ext_len > 0 && ext_len <= 16 && !base.is_empty() {
                let max_base = MAX_FILENAME_CHARS.saturating_sub(ext_len + 1);
                let trunc_base: String = base.chars().take(max_base).collect();
                return format!("{trunc_base}.{ext}");
            }
        }
        return candidate.chars().take(MAX_FILENAME_CHARS).collect();
    }

    candidate
}

/// Converts HTML into a clean plain-text string (for snippet generation and plain-text fallback).
pub fn html_to_plain_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut in_tag = false;
    let mut skip_block: Option<&'static str> = None;
    let lower = html.to_ascii_lowercase();
    let chars: Vec<char> = html.chars().collect();
    let lower_chars: Vec<char> = lower.chars().collect();
    let mut i = 0usize;

    while i < chars.len() {
        if let Some(end_tag) = skip_block {
            let rem: String = lower_chars[i..].iter().take(end_tag.len()).collect();
            if rem == end_tag {
                i += end_tag.len();
                skip_block = None;
                continue;
            }
            i += 1;
            continue;
        }

        let c = chars[i];
        if c == '<' {
            let peek: String = lower_chars[i..].iter().take(8).collect();
            if peek.starts_with("<style") {
                skip_block = Some("</style>");
                i += 6;
                continue;
            }
            if peek.starts_with("<script") {
                skip_block = Some("</script>");
                i += 7;
                continue;
            }
            if peek.starts_with("<br") || peek.starts_with("</p") || peek.starts_with("</div") {
                out.push(' ');
            }
            in_tag = true;
            i += 1;
            continue;
        }
        if c == '>' {
            in_tag = false;
            i += 1;
            continue;
        }
        if !in_tag {
            out.push(c);
        }
        i += 1;
    }

    decode_basic_html_entities(&out)
}

fn decode_basic_html_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

/// Generates a ~160-character single-line preview snippet from plain text or HTML body.
pub fn make_snippet(text: Option<&str>, html: Option<&str>) -> String {
    let source: Cow<'_, str> = match text {
        Some(t) if !t.trim().is_empty() => Cow::Borrowed(t),
        _ => match html {
            Some(h) if !h.trim().is_empty() => Cow::Owned(html_to_plain_text(h)),
            _ => return String::new(),
        },
    };

    let mut collapsed = String::with_capacity(180);
    let mut prev_space = true;
    let mut count = 0usize;

    for ch in source.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                collapsed.push(' ');
                prev_space = true;
                count += 1;
            }
        } else if !ch.is_control() {
            collapsed.push(ch);
            prev_space = false;
            count += 1;
        }
        if count >= 160 {
            break;
        }
    }

    collapsed.trim().to_string()
}

/// Derives a conversation thread key from RFC 5322 `References` / `In-Reply-To` / `Message-ID`
/// or normalized subject fallback.
pub fn derive_thread_key(
    references: Option<&str>,
    in_reply_to: Option<&str>,
    message_id: Option<&str>,
    subject: &str,
) -> Option<String> {
    if let Some(refs) = references {
        if let Some(first) = refs.split_whitespace().next().filter(|s| !s.is_empty()) {
            return Some(first.to_string());
        }
    }
    if let Some(irt) = in_reply_to {
        if let Some(first) = irt.split_whitespace().next().filter(|s| !s.is_empty()) {
            return Some(first.to_string());
        }
    }
    if let Some(mid) = message_id.filter(|s| !s.trim().is_empty()) {
        return Some(mid.trim().to_string());
    }
    let norm = normalize_subject_for_thread(subject);
    if norm.is_empty() {
        None
    } else {
        Some(format!("subj:{norm}"))
    }
}

fn normalize_subject_for_thread(subject: &str) -> String {
    let mut s = subject.trim();
    loop {
        let lower = s.to_ascii_lowercase();
        let next = if lower.starts_with("re:") {
            s[3..].trim_start()
        } else if lower.starts_with("fwd:") {
            s[4..].trim_start()
        } else if lower.starts_with("fw:") {
            s[3..].trim_start()
        } else if let Some(rest) = s.strip_prefix("回复:").or_else(|| s.strip_prefix("回复：")) {
            rest.trim_start()
        } else if let Some(rest) = s.strip_prefix("转发:").or_else(|| s.strip_prefix("转发：")) {
            rest.trim_start()
        } else {
            break;
        };
        s = next;
    }
    s.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_decodes_gbk_gb18030_gb2312_superset_and_big5() {
        // 1. GBK plain text
        let gbk_text = "你好，这是GBK中文测试邮件！";
        let (gbk_bytes, _, _) = encoding_rs::GBK.encode(gbk_text);
        let mut raw_gbk = b"From: sender@163.com\r\nTo: me@163.com\r\nSubject: GBK Test\r\nContent-Type: text/plain; charset=gbk\r\n\r\n".to_vec();
        raw_gbk.extend_from_slice(&gbk_bytes);
        let parsed_gbk = parse_raw_message(&raw_gbk).expect("parse gbk");
        assert_eq!(parsed_gbk.body_text.as_deref(), Some(gbk_text));

        // 2. GB2312 header carrying GB18030-only rare characters (e.g. 鎔, €, ·, 𠮷) -> upgraded to GB18030 superset
        let rare_text = "测试生僻字：镕基·€100";
        let (gb18030_bytes, _, _) = encoding_rs::GB18030.encode(rare_text);
        let mut raw_gb2312 = b"From: hr@corp.cn\r\nTo: me@163.com\r\nSubject: GB2312 Superset\r\nContent-Type: text/plain; charset=gb2312\r\n\r\n".to_vec();
        raw_gb2312.extend_from_slice(&gb18030_bytes);
        let parsed_gb2312 = parse_raw_message(&raw_gb2312).expect("parse gb2312 superset");
        assert_eq!(parsed_gb2312.body_text.as_deref(), Some(rare_text));

        // 3. HTML with no header charset but <meta charset="gb18030">
        let html_str = "<html><head><meta charset=\"gb18030\"></head><body><p>報銷單與鎔鑄測試</p></body></html>";
        let (html_gb18030, _, _) = encoding_rs::GB18030.encode(html_str);
        let mut raw_html_meta = b"From: finance@corp.cn\r\nTo: me@163.com\r\nSubject: Meta Fallback\r\nContent-Type: text/html\r\n\r\n".to_vec();
        raw_html_meta.extend_from_slice(&html_gb18030);
        let parsed_meta = parse_raw_message(&raw_html_meta).expect("parse html meta");
        assert!(parsed_meta
            .body_html
            .as_deref()
            .unwrap()
            .contains("報銷單與鎔鑄測試"));

        // 4. Big5 Traditional Chinese
        let big5_text = "繁體中文測試：歡迎使用 MailDock";
        let (big5_bytes, _, _) = encoding_rs::BIG5.encode(big5_text);
        let mut raw_big5 = b"From: taipei@example.tw\r\nTo: me@gmail.com\r\nSubject: Big5\r\nContent-Type: text/plain; charset=big5\r\n\r\n".to_vec();
        raw_big5.extend_from_slice(&big5_bytes);
        let parsed_big5 = parse_raw_message(&raw_big5).expect("parse big5");
        assert_eq!(parsed_big5.body_text.as_deref(), Some(big5_text));
    }

    #[test]
    fn mime_decodes_rfc2047_mixed_charset_subject() {
        let part1 = BASE64_STANDARD.encode("【重要】".as_bytes());
        let (gb_part, _, _) = encoding_rs::GB18030.encode("财务报销通知-镕");
        let part2 = BASE64_STANDARD.encode(&gb_part);
        let raw = format!(
            "From: boss@163.com\r\nTo: me@163.com\r\nSubject: =?UTF-8?B?{part1}?=\r\n =?gb2312?B?{part2}?= 2026\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nBody"
        );
        let parsed = parse_raw_message(raw.as_bytes()).expect("parse mixed rfc2047");
        assert_eq!(parsed.subject, "【重要】财务报销通知-镕 2026");
    }

    #[test]
    fn mime_allows_cid_png_blocks_cid_svg_and_detects_remote_tracker() {
        let png_b64 = BASE64_STANDARD.encode([0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        let svg_b64 = BASE64_STANDARD.encode(b"<svg><script>alert(1)</script></svg>");

        let raw = format!(
            "From: news@example.com\r\n\
To: me@gmail.com\r\n\
Subject: CID & Tracker Test\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/related; boundary=\"b1\"\r\n\
\r\n\
--b1\r\n\
Content-Type: text/html; charset=utf-8\r\n\
\r\n\
<html><body>\
<img src=\"cid:logo@maildock\" />\
<img src=\"cid:evilsvg@maildock\" />\
<img src=\"https://track.example.com/pixel.gif\" width=\"1\" height=\"1\" />\
</body></html>\r\n\
--b1\r\n\
Content-Type: image/png; name=\"logo.png\"\r\n\
Content-Disposition: inline; filename=\"logo.png\"\r\n\
Content-ID: <Logo@MailDock>\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
{png_b64}\r\n\
--b1\r\n\
Content-Type: image/svg+xml; name=\"evil.svg\"\r\n\
Content-Disposition: inline; filename=\"evil.svg\"\r\n\
Content-ID: <evilsvg@maildock>\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
{svg_b64}\r\n\
--b1--\r\n"
        );

        let parsed = parse_raw_message(raw.as_bytes()).expect("parse cid message");
        assert!(parsed.has_inline_images);
        assert!(parsed.has_remote_images);
        assert_eq!(parsed.inline_images.len(), 1);
        assert_eq!(parsed.inline_images[0].cid, "logo@maildock");
        assert_eq!(parsed.inline_images[0].content_type, "image/png");

        // Verify pure cid-only HTML is NOT flagged as remote images
        assert!(!detect_remote_images("<p><img src=\"cid:logo@maildock\"></p>"));
        assert!(!detect_remote_images("<p><img src=\"data:image/png;base64,AAAA\"></p>"));
        // Verify protocol-relative and CSS url() remote images ARE detected
        assert!(detect_remote_images("<div style=\"background: url(https://cdn.x/a.png)\"></div>"));
        assert!(detect_remote_images("<table background=\"http://cdn.x/bg.jpg\"></table>"));
        assert!(detect_remote_images("<picture><source srcset=\"//cdn.x/hero.webp 2x\"></picture>"));
    }

    #[test]
    fn sanitize_filename_blocks_traversal_and_windows_reserved_names() {
        assert_eq!(sanitize_filename(r"..\..\evil.exe"), "evil.exe");
        assert_eq!(sanitize_filename("/etc/passwd"), "passwd");
        assert_eq!(sanitize_filename("CON.txt"), "_CON.txt");
        assert_eq!(sanitize_filename("nul"), "_nul");
        assert_eq!(sanitize_filename("COM1.pdf"), "_COM1.pdf");
        assert_eq!(sanitize_filename("lpt9.docx"), "_lpt9.docx");
        assert_eq!(sanitize_filename("a\0b\nc:d*e?f\"g<h>i|j.txt"), "abcdefghij.txt");
        assert_eq!(sanitize_filename("..."), "attachment.bin");
        assert_eq!(sanitize_filename("报销明细 2026.xlsx"), "报销明细 2026.xlsx");

        let long_name = format!("{}.pdf", "测".repeat(200));
        let sanitized_long = sanitize_filename(&long_name);
        assert!(sanitized_long.ends_with(".pdf"));
        assert!(sanitized_long.chars().count() <= MAX_FILENAME_CHARS);
    }
}
