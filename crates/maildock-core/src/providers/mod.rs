use crate::models::{AuthKind, ProviderKind, ProviderPresetDto, RouteMode, TlsMode};

/// Returns all built-in provider presets ordered for the account setup wizard (§5.1).
pub fn list_provider_presets() -> Vec<ProviderPresetDto> {
    vec![
        get_provider_preset(ProviderKind::Netease163),
        get_provider_preset(ProviderKind::Netease126),
        get_provider_preset(ProviderKind::Yeah),
        get_provider_preset(ProviderKind::Qq),
        get_provider_preset(ProviderKind::Gmail),
        get_provider_preset(ProviderKind::Outlook),
        get_provider_preset(ProviderKind::Custom),
    ]
}

/// Returns the preset configuration for a specific provider matching ARCHITECTURE.md §5.1.
pub fn get_provider_preset(provider: ProviderKind) -> ProviderPresetDto {
    match provider {
        ProviderKind::Netease163 => ProviderPresetDto {
            provider: ProviderKind::Netease163,
            label: "163 邮箱".into(),
            imap_host: "imap.163.com".into(),
            imap_port: 993,
            imap_tls: TlsMode::ImplicitTls,
            smtp_host: "smtp.163.com".into(),
            smtp_port: 465,
            smtp_tls: TlsMode::ImplicitTls,
            default_auth_kind: AuthKind::Password,
            requires_imap_id: true,
            default_route_mode: RouteMode::Direct,
            auth_hint: "请使用 163 邮箱「客户端授权密码」（非网页登录密码）：登录网页版 163 邮箱 → 设置 → POP3/SMTP/IMAP → 开启 IMAP/SMTP 服务并生成授权码。MailDock 会自动发送 RFC 2971 IMAP ID 标识以通过网易安全校验。".into(),
        },
        ProviderKind::Netease126 => ProviderPresetDto {
            provider: ProviderKind::Netease126,
            label: "126 邮箱".into(),
            imap_host: "imap.126.com".into(),
            imap_port: 993,
            imap_tls: TlsMode::ImplicitTls,
            smtp_host: "smtp.126.com".into(),
            smtp_port: 465,
            smtp_tls: TlsMode::ImplicitTls,
            default_auth_kind: AuthKind::Password,
            requires_imap_id: true,
            default_route_mode: RouteMode::Direct,
            auth_hint: "请使用 126 邮箱「客户端授权密码」（非网页登录密码）：登录网页版 126 邮箱 → 设置 → POP3/SMTP/IMAP → 开启 IMAP/SMTP 服务并生成授权码。MailDock 会自动发送 RFC 2971 IMAP ID 标识。".into(),
        },
        ProviderKind::Yeah => ProviderPresetDto {
            provider: ProviderKind::Yeah,
            label: "Yeah.net 邮箱".into(),
            imap_host: "imap.yeah.net".into(),
            imap_port: 993,
            imap_tls: TlsMode::ImplicitTls,
            smtp_host: "smtp.yeah.net".into(),
            smtp_port: 465,
            smtp_tls: TlsMode::ImplicitTls,
            default_auth_kind: AuthKind::Password,
            requires_imap_id: true,
            default_route_mode: RouteMode::Direct,
            auth_hint: "请使用 Yeah.net 邮箱「客户端授权密码」：登录网页版 → 设置 → POP3/SMTP/IMAP → 开启 IMAP/SMTP 服务并生成授权码。MailDock 会自动发送 RFC 2971 IMAP ID 标识。".into(),
        },
        ProviderKind::Qq => ProviderPresetDto {
            provider: ProviderKind::Qq,
            label: "QQ 邮箱".into(),
            imap_host: "imap.qq.com".into(),
            imap_port: 993,
            imap_tls: TlsMode::ImplicitTls,
            smtp_host: "smtp.qq.com".into(),
            smtp_port: 465,
            smtp_tls: TlsMode::ImplicitTls,
            default_auth_kind: AuthKind::Password,
            requires_imap_id: false,
            default_route_mode: RouteMode::Direct,
            auth_hint: "请使用 QQ 邮箱「16 位授权码」（非 QQ 密码）：登录网页版 QQ 邮箱 → 设置 → 账号 → POP3/IMAP/SMTP/Exchange/CardDAV/CalDAV 服务 → 开启 IMAP/SMTP 并生成授权码（支持 @qq.com 与 @foxmail.com）。".into(),
        },
        ProviderKind::Gmail => ProviderPresetDto {
            provider: ProviderKind::Gmail,
            label: "Gmail".into(),
            imap_host: "imap.gmail.com".into(),
            imap_port: 993,
            imap_tls: TlsMode::ImplicitTls,
            smtp_host: "smtp.gmail.com".into(),
            smtp_port: 465,
            smtp_tls: TlsMode::ImplicitTls,
            default_auth_kind: AuthKind::OAuth2,
            requires_imap_id: false,
            default_route_mode: RouteMode::AutoOverseas,
            auth_hint: "推荐使用 OAuth2 PKCE 授权（需在 Google Cloud Console 创建「桌面应用」Client ID，或改用已开启两步验证后的 16 位 Google 应用专用密码）。默认启用「海外智能路由」，本地代理不可用时自动切换至备用 VPS。".into(),
        },
        ProviderKind::Outlook => ProviderPresetDto {
            provider: ProviderKind::Outlook,
            label: "Outlook / Office 365".into(),
            imap_host: "outlook.office365.com".into(),
            imap_port: 993,
            imap_tls: TlsMode::ImplicitTls,
            smtp_host: "smtp.office365.com".into(),
            smtp_port: 587,
            smtp_tls: TlsMode::StartTls,
            default_auth_kind: AuthKind::OAuth2,
            requires_imap_id: false,
            default_route_mode: RouteMode::AutoOverseas,
            auth_hint: "微软个人版/企业版邮箱均要求 OAuth2（现代身份验证），请在 Microsoft Entra ID 注册桌面公共客户端应用（重定向 URI 配置 http://127.0.0.1），并填写应用程序 (Client) ID。SMTP 使用 587 端口 STARTTLS。".into(),
        },
        ProviderKind::Custom => ProviderPresetDto {
            provider: ProviderKind::Custom,
            label: "自定义 IMAP/SMTP".into(),
            imap_host: String::new(),
            imap_port: 993,
            imap_tls: TlsMode::ImplicitTls,
            smtp_host: String::new(),
            smtp_port: 465,
            smtp_tls: TlsMode::ImplicitTls,
            default_auth_kind: AuthKind::Password,
            requires_imap_id: false,
            default_route_mode: RouteMode::Direct,
            auth_hint: "请向您的企业邮箱或自建邮件服务器管理员获取 IMAP/SMTP 服务器地址、端口与加密方式（推荐 IMAPS 993 与 SMTPS 465 或 STARTTLS 587）。".into(),
        },
    }
}

/// Guesses the matching `ProviderKind` from an email address domain.
pub fn detect_provider_by_email(email: &str) -> ProviderKind {
    let domain = email
        .trim()
        .rsplit_once('@')
        .map(|(_, d)| d.to_ascii_lowercase())
        .unwrap_or_default();

    match domain.as_str() {
        "163.com" => ProviderKind::Netease163,
        "126.com" => ProviderKind::Netease126,
        "yeah.net" => ProviderKind::Yeah,
        "qq.com" | "foxmail.com" => ProviderKind::Qq,
        "gmail.com" | "googlemail.com" => ProviderKind::Gmail,
        "outlook.com" | "hotmail.com" | "live.com" | "msn.com" | "outlook.cn" => {
            ProviderKind::Outlook
        }
        _ => ProviderKind::Custom,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_match_architecture_spec() {
        let presets = list_provider_presets();
        assert_eq!(presets.len(), 7);

        let p163 = get_provider_preset(ProviderKind::Netease163);
        assert_eq!(p163.imap_host, "imap.163.com");
        assert_eq!(p163.imap_port, 993);
        assert_eq!(p163.smtp_host, "smtp.163.com");
        assert_eq!(p163.smtp_port, 465);
        assert!(p163.requires_imap_id);
        assert_eq!(p163.default_route_mode, RouteMode::Direct);

        assert!(get_provider_preset(ProviderKind::Netease126).requires_imap_id);
        assert!(get_provider_preset(ProviderKind::Yeah).requires_imap_id);
        assert!(!get_provider_preset(ProviderKind::Qq).requires_imap_id);

        let gmail = get_provider_preset(ProviderKind::Gmail);
        assert_eq!(gmail.default_auth_kind, AuthKind::OAuth2);
        assert_eq!(gmail.default_route_mode, RouteMode::AutoOverseas);
        assert_eq!(gmail.smtp_port, 465);
        assert_eq!(gmail.smtp_tls, TlsMode::ImplicitTls);

        let outlook = get_provider_preset(ProviderKind::Outlook);
        assert_eq!(outlook.imap_host, "outlook.office365.com");
        assert_eq!(outlook.smtp_host, "smtp.office365.com");
        assert_eq!(outlook.smtp_port, 587);
        assert_eq!(outlook.smtp_tls, TlsMode::StartTls);
        assert_eq!(outlook.default_auth_kind, AuthKind::OAuth2);
        assert_eq!(outlook.default_route_mode, RouteMode::AutoOverseas);

        assert_eq!(detect_provider_by_email("user@163.com"), ProviderKind::Netease163);
        assert_eq!(detect_provider_by_email("user@foxmail.com"), ProviderKind::Qq);
        assert_eq!(detect_provider_by_email("user@gmail.com"), ProviderKind::Gmail);
        assert_eq!(detect_provider_by_email("user@outlook.com"), ProviderKind::Outlook);
        assert_eq!(detect_provider_by_email("user@corp.example"), ProviderKind::Custom);
    }
}
