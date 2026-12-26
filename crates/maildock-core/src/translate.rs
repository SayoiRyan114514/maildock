//! Built-in zero-config email translation routed through `TransportRouter`
//! (automatically uses local proxy or fails over to VPS SSH tunnel when proxy is off).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, CoreResult};
use crate::models::{AccountRouteSpec, MessageDetailDto};
use crate::net::TransportRouter;

const MAX_CHUNK_CHARS: usize = 2_400;
const MAX_TOTAL_CHARS: usize = 24_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslateEmailResult {
    pub message_id: String,
    pub detected_source_lang: Option<String>,
    pub target_lang: String,
    pub translated_subject: Option<String>,
    pub translated_text: String,
    pub truncated: bool,
    pub engine: String,
}

/// Translates a message's subject and readable body into `target_lang` (e.g. `"zh-CN"`, `"en"`, `"ja"`),
/// routing HTTPS calls through `TransportRouter` so overseas translation works seamlessly both
/// with a local proxy and after automatic VPS SSH failover.
pub async fn translate_email(
    router: &TransportRouter,
    route_spec: &AccountRouteSpec,
    detail: &MessageDetailDto,
    target_lang: &str,
) -> CoreResult<TranslateEmailResult> {
    let target = normalize_target_lang(target_lang);
    let source_text = extract_message_source_text(detail);
    if source_text.trim().is_empty() && detail.summary.subject.trim().is_empty() {
        return Err(CoreError::InvalidInput("当前邮件没有可翻译的文本内容".into()));
    }

    let (bounded_text, truncated) = truncate_chars(&source_text, MAX_TOTAL_CHARS);
    let (http_client, _route) = router.build_http_client(route_spec).await?;

    let mut detected_lang: Option<String> = None;

    let translated_subject = if !detail.summary.subject.trim().is_empty() {
        let (subj_tr, det) = google_translate_chunk(&http_client, detail.summary.subject.trim(), &target).await?;
        if detected_lang.is_none() {
            detected_lang = det;
        }
        Some(subj_tr)
    } else {
        None
    };

    let chunks = split_into_chunks(&bounded_text, MAX_CHUNK_CHARS);
    let mut translated_parts = Vec::with_capacity(chunks.len());

    for chunk in chunks {
        if chunk.trim().is_empty() {
            continue;
        }
        let (part, det) = google_translate_chunk(&http_client, &chunk, &target).await?;
        if detected_lang.is_none() {
            detected_lang = det;
        }
        translated_parts.push(part);
    }

    let mut translated_text = translated_parts.join("\n\n");
    if truncated {
        translated_text.push_str("\n\n…（原邮件正文较长，已翻译前 24,000 字符）");
    }

    Ok(TranslateEmailResult {
        message_id: detail.summary.id.clone(),
        detected_source_lang: detected_lang,
        target_lang: target,
        translated_subject,
        translated_text,
        truncated,
        engine: "Google 翻译".into(),
    })
}

fn normalize_target_lang(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "" | "zh" | "zh-cn" | "zh_cn" | "zh-hans" => "zh-CN".into(),
        "zh-tw" | "zh_tw" | "zh-hant" => "zh-TW".into(),
        "en" | "en-us" | "en-gb" => "en".into(),
        "ja" | "jp" => "ja".into(),
        "ko" | "kr" => "ko".into(),
        "fr" => "fr".into(),
        "de" => "de".into(),
        "es" => "es".into(),
        "ru" => "ru".into(),
        _ => trimmed.to_string(),
    }
}

async fn google_translate_chunk(
    client: &reqwest::Client,
    text: &str,
    target_lang: &str,
) -> CoreResult<(String, Option<String>)> {
    let resp = client
        .get("https://translate.googleapis.com/translate_a/single")
        .query(&[
            ("client", "gtx"),
            ("sl", "auto"),
            ("tl", target_lang),
            ("dt", "t"),
            ("q", text),
        ])
        .header("User-Agent", "MailDock/0.1")
        .send()
        .await
        .map_err(|e| CoreError::Network(format!("请求翻译服务失败: {e}")))?;

    let status = resp.status();
    if !status.is_success() {
        return Err(CoreError::Network(format!(
            "翻译服务返回异常状态码 ({status})"
        )));
    }

    let body = resp
        .text()
        .await
        .map_err(|e| CoreError::Network(format!("读取翻译响应失败: {e}")))?;

    parse_google_translate_response(&body)
}

/// Parses Google Translate `translate_a/single` JSON payload:
/// `[ [ ["translated", "source", ...], ... ], null, "en", ... ]`.
pub fn parse_google_translate_response(json_str: &str) -> CoreResult<(String, Option<String>)> {
    let val: Value = serde_json::from_str(json_str)
        .map_err(|e| CoreError::Protocol(format!("解析翻译响应 JSON 失败: {e}")))?;

    let root = val
        .as_array()
        .ok_or_else(|| CoreError::Protocol("翻译响应格式无效".into()))?;

    let segments = root
        .first()
        .and_then(Value::as_array)
        .ok_or_else(|| CoreError::Protocol("翻译响应缺少译文段落".into()))?;

    let mut out = String::new();
    for seg in segments {
        if let Some(piece) = seg.as_array().and_then(|arr| arr.first()).and_then(Value::as_str) {
            out.push_str(piece);
        }
    }

    let detected = root
        .get(2)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    Ok((out, detected))
}

/// Extracts clean readable text from a message (prefers `body_text`, falls back to HTML stripping).
pub fn extract_message_source_text(detail: &MessageDetailDto) -> String {
    if let Some(plain) = detail.body_text.as_deref() {
        let cleaned = normalize_whitespace(plain);
        if !cleaned.is_empty() {
            return cleaned;
        }
    }
    if let Some(html) = detail.body_html.as_deref() {
        let stripped = html_to_plain_text(html);
        if !stripped.is_empty() {
            return stripped;
        }
    }
    normalize_whitespace(&detail.summary.snippet)
}

/// Strips `<style>`, `<script>`, `<head>`, and HTML tags while preserving paragraph breaks
/// and decoding common HTML entities.
pub fn html_to_plain_text(html: &str) -> String {
    let without_blocks = strip_tag_blocks(html, &["script", "style", "head", "noscript"]);
    let mut out = String::with_capacity(without_blocks.len() / 2);
    let mut in_tag = false;
    let mut tag_buf = String::new();

    for ch in without_blocks.chars() {
        if ch == '<' {
            in_tag = true;
            tag_buf.clear();
            continue;
        }
        if in_tag {
            if ch == '>' {
                in_tag = false;
                let tag_lower = tag_buf
                    .trim()
                    .trim_start_matches('/')
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_end_matches('/')
                    .to_ascii_lowercase();
                if matches!(
                    tag_lower.as_str(),
                    "br" | "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "hr"
                ) {
                    out.push('\n');
                }
            } else if tag_buf.len() < 48 {
                tag_buf.push(ch);
            }
            continue;
        }
        out.push(ch);
    }

    let decoded = decode_basic_html_entities(&out);
    normalize_whitespace(&decoded)
}

fn strip_tag_blocks(input: &str, tags: &[&str]) -> String {
    let mut current = input.to_string();
    for tag in tags {
        let open_needle = format!("<{tag}");
        let close_needle = format!("</{tag}>");
        loop {
            let lower = current.to_ascii_lowercase();
            let Some(start) = lower.find(&open_needle) else {
                break;
            };
            let search_from = start + open_needle.len();
            if let Some(rel_end) = lower[search_from..].find(&close_needle) {
                let end = search_from + rel_end + close_needle.len();
                current.replace_range(start..end, " ");
            } else {
                current.truncate(start);
                break;
            }
        }
    }
    current
}

fn decode_basic_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(rel_semi) = input[i..].find(';') {
                if rel_semi <= 12 {
                    let entity = &input[i + 1..i + rel_semi];
                    let replacement = match entity {
                        "nbsp" => Some(" ".to_string()),
                        "amp" => Some("&".to_string()),
                        "lt" => Some("<".to_string()),
                        "gt" => Some(">".to_string()),
                        "quot" => Some("\"".to_string()),
                        "apos" | "#39" | "#x27" => Some("'".to_string()),
                        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                            u32::from_str_radix(&entity[2..], 16)
                                .ok()
                                .and_then(char::from_u32)
                                .map(|c| c.to_string())
                        }
                        _ if entity.starts_with('#') => entity[1..]
                            .parse::<u32>()
                            .ok()
                            .and_then(char::from_u32)
                            .map(|c| c.to_string()),
                        _ => None,
                    };
                    if let Some(rep) = replacement {
                        out.push_str(&rep);
                        i += rel_semi + 1;
                        continue;
                    }
                }
            }
        }
        let ch = input[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn normalize_whitespace(input: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut empty_run = 0usize;

    for raw_line in input.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let collapsed: String = raw_line
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if collapsed.is_empty() {
            empty_run += 1;
            if empty_run <= 1 && !lines.is_empty() {
                lines.push(String::new());
            }
        } else {
            empty_run = 0;
            lines.push(collapsed);
        }
    }

    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.join("\n")
}

fn truncate_chars(input: &str, max_chars: usize) -> (String, bool) {
    let mut count = 0usize;
    for (idx, _) in input.char_indices() {
        if count == max_chars {
            return (input[..idx].to_string(), true);
        }
        count += 1;
    }
    (input.to_string(), false)
}

/// Splits text into UTF-8 safe chunks no longer than `max_chars`, preferring paragraph/line boundaries.
pub fn split_into_chunks(input: &str, max_chars: usize) -> Vec<String> {
    if input.trim().is_empty() {
        return Vec::new();
    }
    let limit = max_chars.max(200);
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut current_len = 0usize;

    for line in input.split('\n') {
        let line_len = line.chars().count();
        if line_len > limit {
            if !current.is_empty() {
                chunks.push(std::mem::take(&mut current));
                current_len = 0;
            }
            let mut slice_buf = String::new();
            let mut slice_len = 0usize;
            for ch in line.chars() {
                slice_buf.push(ch);
                slice_len += 1;
                if slice_len >= limit {
                    chunks.push(std::mem::take(&mut slice_buf));
                    slice_len = 0;
                }
            }
            if !slice_buf.is_empty() {
                current = slice_buf;
                current_len = slice_len;
            }
            continue;
        }

        let extra = if current.is_empty() { line_len } else { line_len + 1 };
        if current_len + extra > limit && !current.is_empty() {
            chunks.push(std::mem::take(&mut current));
            current_len = 0;
        }

        if !current.is_empty() {
            current.push('\n');
            current_len += 1;
        }
        current.push_str(line);
        current_len += line_len;
    }

    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_to_plain_text_strips_style_script_and_decodes_entities() {
        let html = r#"<html><head><style>body{color:red}</style><script>alert(1)</script></head>
        <body><h1>Hello &amp; Welcome</h1><p>Line 1 &nbsp; &lt;ok&gt;</p><p>Second &#39;para&#39;</p></body></html>"#;
        let text = html_to_plain_text(html);
        assert!(!text.contains("color:red"));
        assert!(!text.contains("alert(1)"));
        assert!(text.contains("Hello & Welcome"));
        assert!(text.contains("Line 1 <ok>"));
        assert!(text.contains("Second 'para'"));
    }

    #[test]
    fn parse_google_translate_response_joins_segments_and_extracts_lang() {
        let sample = r#"[[["你好，世界！\n","Hello, world!\n",null,null,10],["测试邮件。","Test email.",null,null,10]],null,"en"]"#;
        let (tr, lang) = parse_google_translate_response(sample).expect("parse");
        assert_eq!(tr, "你好，世界！\n测试邮件。");
        assert_eq!(lang.as_deref(), Some("en"));
    }

    #[test]
    fn split_into_chunks_respects_utf8_boundaries() {
        let para = "中文段落测试内容。".repeat(30); // 270 chars
        let text = format!("{para}\n{para}\n{para}");
        let chunks = split_into_chunks(&text, 300);
        assert_eq!(chunks.len(), 3);
        for c in &chunks {
            assert!(c.chars().count() <= 300);
        }
    }
}
