use std::path::Path;

use mail_builder::headers::address::Address as MbAddress;
use mail_builder::MessageBuilder;
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};
use crate::mime::{html_to_plain_text, sanitize_filename};
use crate::models::{EmailAddress, SendMailInput};

/// Maximum individual outgoing attachment size (50 MB safety bound).
const MAX_OUTGOING_ATTACHMENT_BYTES: u64 = 50 * 1024 * 1024;

/// Built RFC 5322 outgoing email ready for SMTP transmission and optional Sent-folder APPEND.
#[derive(Debug, Clone)]
pub struct BuiltMessage {
    pub raw: Vec<u8>,
    pub message_id: String,
    pub from: String,
    pub recipients: Vec<String>,
}

/// Builds an RFC 5322 multipart email from `SendMailInput` using `mail-builder`.
///
/// - Includes `multipart/alternative` (plain text + HTML).
/// - Attaches files from disk paths with sanitized filenames and guessed MIME types.
/// - Sets `In-Reply-To` and `References` headers when replying.
/// - Never writes `Bcc` recipients into message headers (only returns them in `recipients`).
pub fn build_outgoing_message(
    from: &EmailAddress,
    input: &SendMailInput,
) -> CoreResult<BuiltMessage> {
    let from_addr = from.addr.trim();
    if from_addr.is_empty() || !from_addr.contains('@') {
        return Err(CoreError::InvalidInput("发件人邮箱地址无效".into()));
    }

    let mut recipients: Vec<String> = Vec::new();
    for addr in input
        .to
        .iter()
        .chain(input.cc.iter())
        .chain(input.bcc.iter())
    {
        let trimmed = addr.addr.trim();
        if !trimmed.is_empty() {
            if !trimmed.contains('@') {
                return Err(CoreError::InvalidInput(format!(
                    "收件人邮箱地址无效: {trimmed}"
                )));
            }
            if !recipients.iter().any(|r| r.eq_ignore_ascii_case(trimmed)) {
                recipients.push(trimmed.to_string());
            }
        }
    }

    if recipients.is_empty() {
        return Err(CoreError::InvalidInput("请至少填写一位收件人".into()));
    }

    let domain = from_addr
        .rsplit_once('@')
        .map(|(_, d)| d.trim())
        .filter(|d| !d.is_empty())
        .unwrap_or("maildock.local");
    let raw_msg_id = format!("{}@{}", Uuid::new_v4(), domain);
    let bracketed_msg_id = format!("<{raw_msg_id}>");

    let mut builder = MessageBuilder::new()
        .from(to_mb_address(from))
        .subject(input.subject.trim())
        .message_id(raw_msg_id);

    if !input.to.is_empty() {
        builder = builder.to(to_mb_address_list(&input.to));
    }
    if !input.cc.is_empty() {
        builder = builder.cc(to_mb_address_list(&input.cc));
    }

    if let Some(irt) = input
        .in_reply_to
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let stripped = strip_angle_brackets(irt);
        if !stripped.is_empty() {
            builder = builder.in_reply_to(stripped.to_string());
        }
    }

    if let Some(refs) = input
        .references
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let ref_ids: Vec<String> = refs
            .split_whitespace()
            .map(strip_angle_brackets)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        if !ref_ids.is_empty() {
            builder = builder.references(ref_ids);
        }
    }

    let plain_body = input
        .body_text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| html_to_plain_text(&input.body_html));

    if !plain_body.is_empty() {
        builder = builder.text_body(plain_body);
    } else if input.body_html.trim().is_empty() {
        builder = builder.text_body(String::new());
    }

    if !input.body_html.trim().is_empty() {
        builder = builder.html_body(input.body_html.clone());
    }

    for att in &input.attachments {
        let path = Path::new(&att.path);
        let meta = std::fs::metadata(path).map_err(|e| {
            CoreError::Io(std::io::Error::new(
                e.kind(),
                format!("无法读取附件文件 '{}': {e}", att.filename),
            ))
        })?;
        if meta.len() > MAX_OUTGOING_ATTACHMENT_BYTES {
            return Err(CoreError::InvalidInput(format!(
                "附件 '{}' 超过单文件 50 MB 限制",
                att.filename
            )));
        }
        let data = std::fs::read(path)?;
        let safe_name = sanitize_filename(if att.filename.trim().is_empty() {
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("attachment.bin")
        } else {
            &att.filename
        });

        let mime_type = if !att.content_type.trim().is_empty() {
            att.content_type.trim().to_string()
        } else {
            mime_guess::from_path(&safe_name)
                .first_or_octet_stream()
                .essence_str()
                .to_string()
        };

        builder = builder.attachment(mime_type, safe_name, data);
    }

    let raw = builder
        .write_to_vec()
        .map_err(|e| CoreError::Mime(format!("构造发件 MIME 报文失败: {e}")))?;

    Ok(BuiltMessage {
        raw,
        message_id: bracketed_msg_id,
        from: from_addr.to_string(),
        recipients,
    })
}

fn to_mb_address(addr: &EmailAddress) -> MbAddress<'static> {
    let name = addr
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    MbAddress::new_address(name, addr.addr.trim().to_string())
}

fn to_mb_address_list(list: &[EmailAddress]) -> MbAddress<'static> {
    let items: Vec<MbAddress<'static>> = list
        .iter()
        .filter(|a| !a.addr.trim().is_empty())
        .map(to_mb_address)
        .collect();
    MbAddress::new_list(items)
}

fn strip_angle_brackets(s: &str) -> &str {
    s.trim()
        .strip_prefix('<')
        .unwrap_or(s.trim())
        .strip_suffix('>')
        .unwrap_or(s.trim())
        .trim()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mime::parse_raw_message;
    use crate::models::DraftAttachmentDto;

    #[test]
    fn builds_multipart_html_text_reply_with_attachment_and_hides_bcc() {
        let dir = tempfile::tempdir().expect("tempdir");
        let att_path = dir.path().join("report.txt");
        std::fs::write(&att_path, "2026 Q1 财务汇总数据").expect("write att");

        let from = EmailAddress {
            name: Some("张三".into()),
            addr: "zhangsan@163.com".into(),
        };
        let input = SendMailInput {
            account_id: "acc-1".into(),
            to: vec![EmailAddress {
                name: Some("李四".into()),
                addr: "lisi@gmail.com".into(),
            }],
            cc: vec![EmailAddress {
                name: None,
                addr: "cc@qq.com".into(),
            }],
            bcc: vec![EmailAddress {
                name: None,
                addr: "secret-bcc@outlook.com".into(),
            }],
            subject: "Re: 项目进度汇报".into(),
            body_html: "<p>你好，请查收<b>附件</b>。</p>".into(),
            body_text: Some("你好，请查收附件。".into()),
            in_reply_to: Some("<orig-001@gmail.com>".into()),
            references: Some("<root-000@gmail.com> <orig-001@gmail.com>".into()),
            attachments: vec![DraftAttachmentDto {
                path: att_path.to_string_lossy().into_owned(),
                filename: "财务报表.txt".into(),
                content_type: "text/plain".into(),
                size_bytes: 24,
            }],
            draft_id: None,
        };

        let built = build_outgoing_message(&from, &input).expect("build");
        assert_eq!(built.from, "zhangsan@163.com");
        assert_eq!(built.recipients.len(), 3);
        assert!(built.recipients.contains(&"secret-bcc@outlook.com".to_string()));

        // Bcc must NOT leak into RFC 5322 headers
        let raw_text = String::from_utf8_lossy(&built.raw);
        assert!(!raw_text.contains("secret-bcc@outlook.com"));

        // Parse back with our MIME engine to verify roundtrip
        let parsed = parse_raw_message(&built.raw).expect("parse built");
        assert_eq!(parsed.subject, "Re: 项目进度汇报");
        assert_eq!(parsed.from_addr, "zhangsan@163.com");
        assert_eq!(parsed.in_reply_to.as_deref(), Some("<orig-001@gmail.com>"));
        assert!(parsed
            .references_header
            .as_deref()
            .unwrap_or("")
            .contains("<root-000@gmail.com>"));
        assert!(parsed.body_html.as_deref().unwrap().contains("<b>附件</b>"));
        assert!(parsed.body_text.as_deref().unwrap().contains("请查收附件"));
        assert!(parsed.has_attachments);
        assert_eq!(parsed.attachments.len(), 1);
        assert_eq!(parsed.attachments[0].filename, "财务报表.txt");
        assert_eq!(parsed.attachments[0].data, "2026 Q1 财务汇总数据".as_bytes());
    }
}
