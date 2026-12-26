use crate::db::DbHandle;
use crate::models::{
    AccountInput, AppSettings, AttachmentDisposition, AuthKind, DraftDto, DraftMode, EmailAddress,
    FolderDto, FolderRole, NetworkProfileInput, NetworkProfileKind, NewAttachmentRecord,
    NewMessageRecord, ProviderKind, RouteMode, SearchQuery, SshAuthKind, SyncStateRecord,
    ThemeMode, TlsMode,
};

fn sample_account_input(email: &str) -> AccountInput {
    AccountInput {
        id: None,
        provider: ProviderKind::Netease163,
        display_name: "测试账号".into(),
        email: email.into(),
        imap_host: "imap.163.com".into(),
        imap_port: 993,
        imap_tls: TlsMode::ImplicitTls,
        smtp_host: "smtp.163.com".into(),
        smtp_port: 465,
        smtp_tls: TlsMode::ImplicitTls,
        auth_kind: AuthKind::Password,
        requires_imap_id: Some(true),
        oauth_client_id: None,
        oauth_tenant: None,
        password: None,
        route_mode: RouteMode::Direct,
        primary_profile_id: None,
        fallback_profile_id: None,
        sync_window_count: Some(200),
        sync_window_days: Some(90),
        poll_interval_secs: Some(180),
        enabled: Some(true),
        sort_order: Some(0),
    }
}

fn sample_folder(account_id: &str, remote_name: &str, role: FolderRole) -> FolderDto {
    FolderDto {
        id: String::new(),
        account_id: account_id.into(),
        remote_name: remote_name.into(),
        display_name: remote_name.into(),
        role,
        delimiter: "/".into(),
        selectable: true,
        unread_count: 0,
        total_count: 0,
        sort_order: 10,
    }
}

fn sample_message(
    account_id: &str,
    folder_id: &str,
    uid: u32,
    subject: &str,
    from_name: &str,
    from_addr: &str,
    body_text: &str,
    date_ts: i64,
    is_seen: bool,
) -> NewMessageRecord {
    NewMessageRecord {
        id: None,
        account_id: account_id.into(),
        folder_id: folder_id.into(),
        uid,
        message_id_header: Some(format!("<msg-{uid}@example.com>")),
        in_reply_to: None,
        references_header: None,
        thread_key: Some(format!("thread-{uid}")),
        subject: subject.into(),
        from_name: Some(from_name.into()),
        from_addr: from_addr.into(),
        to: vec![EmailAddress {
            name: Some("收件人".into()),
            addr: "me@163.com".into(),
        }],
        cc: vec![],
        bcc: vec![],
        reply_to: vec![],
        date_ts,
        snippet: body_text.chars().take(120).collect(),
        body_text: Some(body_text.into()),
        body_html: Some(format!("<p>{body_text}</p>")),
        body_fetched: true,
        has_attachments: false,
        has_inline_images: false,
        has_remote_images: false,
        is_seen,
        is_flagged: false,
        is_answered: false,
        is_draft: false,
        size_bytes: 1024,
        raw_charset: Some("UTF-8".into()),
    }
}

#[test]
fn migration_idempotency_and_cascade_delete() {
    let db = DbHandle::open_in_memory().expect("open_in_memory");
    assert_eq!(db.schema_version().unwrap(), 1);
    // Re-running migration multiple times must be strictly idempotent
    assert_eq!(db.run_migrations().unwrap(), 1);
    assert_eq!(db.run_migrations().unwrap(), 1);

    // Create network profile and link it to account
    let profile = db
        .upsert_network_profile(
            &NetworkProfileInput {
                id: None,
                name: "本地 Clash".into(),
                kind: NetworkProfileKind::Socks5,
                host: "127.0.0.1".into(),
                port: 7890,
                username: None,
                password: None,
                ssh_auth_kind: None,
                ssh_private_key_path: None,
                ssh_key_passphrase: None,
                ssh_host_key_fingerprint: None,
                connect_timeout_ms: Some(2500),
                is_default_primary: Some(true),
                is_default_fallback: Some(false),
            },
            None,
            None,
        )
        .expect("upsert profile");

    let mut acc_in = sample_account_input("cascade@163.com");
    acc_in.route_mode = RouteMode::Proxy;
    acc_in.primary_profile_id = Some(profile.id.clone());
    let account = db.upsert_account(&acc_in, Some("account:k:imap_secret".into())).unwrap();

    // Deleting the profile should SET NULL on account.primary_profile_id (not fail FK)
    assert!(db.delete_network_profile(&profile.id).unwrap());
    let reloaded_acc = db.get_account(&account.id).unwrap().unwrap();
    assert_eq!(reloaded_acc.primary_profile_id, None);

    // Create folder, sync_state, message, attachment, and draft under account
    let folder = db
        .upsert_folder(&sample_folder(&account.id, "INBOX", FolderRole::Inbox))
        .unwrap();
    db.upsert_sync_state(&SyncStateRecord {
        folder_id: folder.id.clone(),
        uid_validity: Some(42),
        highest_uid: 10,
        lowest_uid: Some(1),
        highest_modseq: None,
        server_exists: 10,
        has_more_older: true,
        last_full_sync_at: Some(1_700_000_000),
        last_idle_at: None,
        last_error: None,
    })
    .unwrap();

    let msg_id = db
        .upsert_message(&sample_message(
            &account.id,
            &folder.id,
            10,
            "级联删除测试邮件",
            "张三",
            "zhangsan@example.com",
            "这是一封用于测试级联删除的邮件正文",
            1_700_000_100,
            false,
        ))
        .unwrap();

    db.replace_message_attachments(
        &msg_id,
        &[NewAttachmentRecord {
            id: None,
            message_id: msg_id.clone(),
            part_id: "1.2".into(),
            filename: "report.pdf".into(),
            content_type: "application/pdf".into(),
            content_id: None,
            disposition: AttachmentDisposition::Attachment,
            size_bytes: 2048,
            local_path: None,
            downloaded_at: None,
        }],
    )
    .unwrap();

    let draft = db
        .save_draft(&DraftDto {
            id: String::new(),
            account_id: account.id.clone(),
            mode: DraftMode::Reply,
            reply_to_message_id: Some(msg_id.clone()),
            to: vec![],
            cc: vec![],
            bcc: vec![],
            subject: "Re: 级联删除测试邮件".into(),
            body_html: "<p>草稿</p>".into(),
            body_text: "草稿".into(),
            attachments: vec![],
            updated_at: 0,
        })
        .unwrap();

    assert!(db.get_message_detail(&msg_id).unwrap().is_some());
    assert!(db.get_draft(&draft.id).unwrap().is_some());

    // Delete account -> cascades folders, sync_state, messages, attachments, drafts, and FTS5 index!
    assert!(db.delete_account(&account.id).unwrap());
    assert!(db.list_folders(&account.id).unwrap().is_empty());
    assert!(db.get_sync_state(&folder.id).unwrap().is_none());
    assert!(db.get_message_summary(&msg_id).unwrap().is_none());
    assert!(db.list_attachments_for_message(&msg_id).unwrap().is_empty());
    assert!(db.get_draft(&draft.id).unwrap().is_none());

    // Verify FTS5 index was also cleaned via DELETE trigger
    let search = db
        .search_messages(&SearchQuery {
            query: Some("级联删除".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(search.total, 0);
}

#[test]
fn fts5_trigram_short_cjk_like_and_malformed_syntax_safety() {
    let db = DbHandle::open_in_memory().unwrap();
    let acc = db
        .upsert_account(&sample_account_input("search@163.com"), None)
        .unwrap();
    let inbox = db
        .upsert_folder(&sample_folder(&acc.id, "INBOX", FolderRole::Inbox))
        .unwrap();
    let sent = db
        .upsert_folder(&sample_folder(&acc.id, "Sent", FolderRole::Sent))
        .unwrap();

    db.upsert_message(&sample_message(
        &acc.id,
        &inbox.id,
        1,
        "2026年Q1测试项目进度汇报",
        "李四",
        "lisi@company.cn",
        "关于测试项目的里程碑已经完成 100%，请查收。",
        1_700_000_001,
        false,
    ))
    .unwrap();

    db.upsert_message(&sample_message(
        &acc.id,
        &inbox.id,
        2,
        "差旅费用报销单审批通知",
        "财务部",
        "finance@company.cn",
        "您的机票报销申请已通过审批，金额 1000 元。",
        1_700_000_002,
        true,
    ))
    .unwrap();

    db.upsert_message(&sample_message(
        &acc.id,
        &sent.id,
        3,
        "Re: foo:bar OR (a 特殊语法测试",
        "王五",
        "wangwu@company.cn",
        "测试特殊字符 foo:bar AND (test 以及下划线 a_b。",
        1_700_000_003,
        true,
    ))
    .unwrap();

    // 1. FTS5 trigram search (>= 3 Unicode chars: "测试项目")
    let res_trigram = db
        .search_messages(&SearchQuery {
            query: Some("测试项目".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(res_trigram.total, 1);
    assert_eq!(res_trigram.items[0].uid, 1);

    // 2. Short CJK LIKE fallback (< 3 chars: "报销")
    let res_short_cjk = db
        .search_messages(&SearchQuery {
            query: Some("报销".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(res_short_cjk.total, 1);
    assert_eq!(res_short_cjk.items[0].uid, 2);

    // 3. LIKE wildcard escaping ("100%" must match "100%" only, NOT "1000")
    // Force LIKE path by adding short token or checking via direct LIKE fallback ("0%" is 2 chars)
    let res_percent = db
        .search_messages(&SearchQuery {
            query: Some("0%".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(res_percent.total, 1);
    assert_eq!(res_percent.items[0].uid, 1);

    // 4. Malformed FTS5 syntax ("foo:bar OR (a") — must NOT error!
    let res_malformed_short = db
        .search_messages(&SearchQuery {
            query: Some("foo:bar OR (a".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(res_malformed_short.total, 1);
    assert_eq!(res_malformed_short.items[0].uid, 3);

    // 5. Malformed FTS5 syntax with all tokens >= 3 chars (exercises FTS5 quoting path!)
    let res_malformed_fts = db
        .search_messages(&SearchQuery {
            query: Some("foo:bar AND (test".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(res_malformed_fts.total, 1);
    assert_eq!(res_malformed_fts.items[0].uid, 3);

    // 6. Unclosed double quote in FTS5 path — must NOT error!
    let res_quote = db
        .search_messages(&SearchQuery {
            query: Some("\"测试项目".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(res_quote.total, 0);

    // 7. Unified inbox + unread_only filter
    let res_unified_unread = db
        .search_messages(&SearchQuery {
            unified_inbox: Some(true),
            unread_only: Some(true),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(res_unified_unread.total, 1);
    assert_eq!(res_unified_unread.items[0].uid, 1);
}

#[test]
fn app_settings_and_network_profile_tofu_lifecycle() {
    let db = DbHandle::open_in_memory().unwrap();
    let defaults = db.get_app_settings().unwrap();
    assert_eq!(defaults.theme, ThemeMode::System);
    assert!(defaults.close_to_tray);
    assert!(defaults.block_remote_images);

    let updated = AppSettings {
        theme: ThemeMode::Dark,
        close_to_tray: false,
        autostart: true,
        default_poll_interval_secs: 120,
        block_remote_images: true,
        desktop_notifications: true,
        default_sync_window_count: 300,
        default_sync_window_days: 60,
    };
    db.save_app_settings(&updated).unwrap();
    assert_eq!(db.get_app_settings().unwrap(), updated);

    // SSH profile TOFU fingerprint persistence & invalidation on host change
    let ssh_prof = db
        .upsert_network_profile(
            &NetworkProfileInput {
                id: None,
                name: "VPS 节点".into(),
                kind: NetworkProfileKind::SshTunnel,
                host: "vps1.example.com".into(),
                port: 22,
                username: Some("root".into()),
                password: None,
                ssh_auth_kind: Some(SshAuthKind::PrivateKey),
                ssh_private_key_path: Some("C:\\keys\\id_ed25519".into()),
                ssh_key_passphrase: None,
                ssh_host_key_fingerprint: None,
                connect_timeout_ms: Some(3000),
                is_default_primary: Some(false),
                is_default_fallback: Some(true),
            },
            None,
            None,
        )
        .unwrap();
    assert_eq!(ssh_prof.ssh_host_key_fingerprint, None);

    db.set_ssh_host_key_fingerprint(&ssh_prof.id, "SHA256:abc123def456")
        .unwrap();
    let loaded = db.get_network_profile(&ssh_prof.id).unwrap().unwrap();
    assert_eq!(
        loaded.ssh_host_key_fingerprint.as_deref(),
        Some("SHA256:abc123def456")
    );

    // Updating host must invalidate previous TOFU fingerprint so new host is re-verified
    let moved = db
        .upsert_network_profile(
            &NetworkProfileInput {
                id: Some(ssh_prof.id.clone()),
                name: "VPS 节点".into(),
                kind: NetworkProfileKind::SshTunnel,
                host: "vps2.example.com".into(),
                port: 22,
                username: Some("root".into()),
                password: None,
                ssh_auth_kind: Some(SshAuthKind::PrivateKey),
                ssh_private_key_path: Some("C:\\keys\\id_ed25519".into()),
                ssh_key_passphrase: None,
                ssh_host_key_fingerprint: None,
                connect_timeout_ms: Some(3000),
                is_default_primary: Some(false),
                is_default_fallback: Some(true),
            },
            None,
            None,
        )
        .unwrap();
    assert_eq!(moved.ssh_host_key_fingerprint, None);
}

#[test]
fn switching_account_auth_kind_clears_stale_secret_ref() {
    let db = DbHandle::open_in_memory().unwrap();

    // 1. Create Password account with password secret_ref
    let mut input = sample_account_input("switch@gmail.com");
    input.provider = ProviderKind::Gmail;
    input.auth_kind = AuthKind::Password;
    let created = db
        .upsert_account(&input, Some("account:acc1:imap_secret".into()))
        .unwrap();
    assert_eq!(
        created.secret_ref.as_deref(),
        Some("account:acc1:imap_secret")
    );

    // 2. Updating display name with SAME auth_kind and secret_ref=None preserves existing secret_ref
    let mut edit_same = input.clone();
    edit_same.id = Some(created.id.clone());
    edit_same.display_name = "Updated Name".into();
    let kept = db.upsert_account(&edit_same, None).unwrap();
    assert_eq!(kept.secret_ref.as_deref(), Some("account:acc1:imap_secret"));

    // 3. Switching Password -> OAuth2 with secret_ref=None MUST clear stale secret_ref
    let mut to_oauth = edit_same.clone();
    to_oauth.auth_kind = AuthKind::OAuth2;
    let switched_oauth = db.upsert_account(&to_oauth, None).unwrap();
    assert_eq!(switched_oauth.auth_kind, AuthKind::OAuth2);
    assert_eq!(switched_oauth.secret_ref, None);

    // 4. Save an OAuth2 token secret_ref, then switch OAuth2 -> Password without new password -> clears
    db.update_account_secret_ref(&created.id, Some("account:acc1:oauth_token"))
        .unwrap();
    let mut back_to_pw = to_oauth.clone();
    back_to_pw.auth_kind = AuthKind::Password;
    let switched_pw_no_secret = db.upsert_account(&back_to_pw, None).unwrap();
    assert_eq!(switched_pw_no_secret.auth_kind, AuthKind::Password);
    assert_eq!(switched_pw_no_secret.secret_ref, None);

    // 5. Switching with an explicit new secret_ref replaces it cleanly
    let mut back_to_oauth_with_ref = back_to_pw;
    back_to_oauth_with_ref.auth_kind = AuthKind::OAuth2;
    let switched_with_new = db
        .upsert_account(
            &back_to_oauth_with_ref,
            Some("account:acc1:oauth_token".into()),
        )
        .unwrap();
    assert_eq!(
        switched_with_new.secret_ref.as_deref(),
        Some("account:acc1:oauth_token")
    );
}

#[test]
fn unified_inbox_has_more_older_on_server_reflects_enabled_inboxes() {
    let db = DbHandle::open_in_memory().unwrap();

    let acc1 = db
        .upsert_account(&sample_account_input("u1@163.com"), None)
        .unwrap();
    let mut acc2_in = sample_account_input("u2@163.com");
    acc2_in.enabled = Some(false);
    let acc2_disabled = db.upsert_account(&acc2_in, None).unwrap();

    let acc1_inbox = db
        .upsert_folder(&sample_folder(&acc1.id, "INBOX", FolderRole::Inbox))
        .unwrap();
    let acc1_sent = db
        .upsert_folder(&sample_folder(&acc1.id, "Sent", FolderRole::Sent))
        .unwrap();
    let acc2_inbox = db
        .upsert_folder(&sample_folder(&acc2_disabled.id, "INBOX", FolderRole::Inbox))
        .unwrap();

    // Sent folder and disabled account inbox have has_more_older=1, enabled inbox has 0 -> false
    db.upsert_sync_state(&SyncStateRecord {
        folder_id: acc1_inbox.id.clone(),
        uid_validity: Some(1),
        highest_uid: 10,
        lowest_uid: Some(1),
        highest_modseq: None,
        server_exists: 10,
        has_more_older: false,
        last_full_sync_at: Some(1_700_000_000),
        last_idle_at: None,
        last_error: None,
    })
    .unwrap();
    db.upsert_sync_state(&SyncStateRecord {
        folder_id: acc1_sent.id.clone(),
        uid_validity: Some(1),
        highest_uid: 10,
        lowest_uid: Some(5),
        highest_modseq: None,
        server_exists: 10,
        has_more_older: true,
        last_full_sync_at: Some(1_700_000_000),
        last_idle_at: None,
        last_error: None,
    })
    .unwrap();
    db.upsert_sync_state(&SyncStateRecord {
        folder_id: acc2_inbox.id.clone(),
        uid_validity: Some(1),
        highest_uid: 10,
        lowest_uid: Some(5),
        highest_modseq: None,
        server_exists: 10,
        has_more_older: true,
        last_full_sync_at: Some(1_700_000_000),
        last_idle_at: None,
        last_error: None,
    })
    .unwrap();

    let res_before = db
        .search_messages(&SearchQuery {
            unified_inbox: Some(true),
            ..Default::default()
        })
        .unwrap();
    assert!(!res_before.has_more_older_on_server);

    // Enable has_more_older=1 on enabled account's inbox -> true
    db.upsert_sync_state(&SyncStateRecord {
        folder_id: acc1_inbox.id.clone(),
        uid_validity: Some(1),
        highest_uid: 100,
        lowest_uid: Some(50),
        highest_modseq: None,
        server_exists: 100,
        has_more_older: true,
        last_full_sync_at: Some(1_700_000_000),
        last_idle_at: None,
        last_error: None,
    })
    .unwrap();

    let res_after = db
        .search_messages(&SearchQuery {
            unified_inbox: Some(true),
            ..Default::default()
        })
        .unwrap();
    assert!(res_after.has_more_older_on_server);
}
