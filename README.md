# MailDock

基于 **Rust + Tauri v2 + React 19 / TypeScript** 构建的轻量级多邮箱聚合桌面客户端，支持 **163、126、Yeah.net、QQ 邮箱、Gmail、Outlook** 及任意标准 IMAP/SMTP 邮箱。

[![License: MIT + Anti-Claude](https://img.shields.io/badge/License-MIT%20%2B%20Anti--Claude-red.svg)](./LICENSE)
[![Build Windows EXE](https://github.com/SayoiRyan114514/maildock/actions/workflows/build-windows.yml/badge.svg)](https://github.com/SayoiRyan114514/maildock/actions/workflows/build-windows.yml)
[![Rust](https://img.shields.io/badge/Rust-2021-orange.svg)](https://www.rust-lang.org/)
[![Tauri v2](https://img.shields.io/badge/Tauri-v2-24C8DB.svg)](https://v2.tauri.app/)

---

## 为什么做 MailDock？

桌面端传统邮箱客户端（Electron / 浏览器多标签）往往动辄占用 300–800 MB 内存；而在国内同时使用 163、QQ 与 Gmail、Outlook 等海外邮箱时，还经常遇到代理冲突、关闭代理软件后海外收信中断、中文 GBK/GB18030 乱码以及系统通知被勿扰模式拦截等痛点。

**MailDock** 专注于：**后台超低内存、全协议安全渲染、国内外邮箱智能分流**。

---

## 核心功能

### 1. 主流邮箱一站聚合
- 内置 **163、126、Yeah.net、QQ 邮箱、Gmail、Outlook / Office 365** 一键预设，并支持任意自定义 IMAP/SMTP 邮箱。
- **163 / 126 / Yeah** 登录后自动发送 RFC 2971 IMAP `ID` 握手指令，避免 `Unsafe Login` 拦截。
- **Gmail / Outlook** 支持纯本地 **OAuth2 PKCE**（本机回环回调、零中转服务器、并发刷新锁）与 `XOAUTH2` SASL，同时兼容 Gmail 16 位应用专用密码。

### 2. 关窗销毁 WebView2，后台极低内存常驻
- 关闭主窗口时自动**销毁 WebView2 渲染进程**（而非仅隐藏窗口），释放 ~100 MB 渲染内存，仅留纯 Rust Tokio 引擎、SQLite 与系统托盘后台常驻（约 15–25 MB）。
- 点击系统托盘图标或新邮件弹窗时瞬时重建窗口，并从本地 SQLite 恢复全部状态。

### 3. 海外邮箱智能分流 + VPS SSH 自动故障转移
- 支持四种路由模式：`直连`、`SOCKS5 / HTTP 代理`、`纯 Rust SSH 加密隧道（russh）`、`海外自动分流（AutoOverseas）`。
- 国内邮箱（163 / QQ）默认直连，海外邮箱（Gmail / Outlook）默认优先走本地代理；当本地代理关闭或不可达时，自动无缝切换至备用 **VPS SOCKS5/HTTP 或 VPS SSH 加密隧道**，全程覆盖 IMAP、SMTP 与 OAuth2 令牌刷新。
- 内置严格 **SSH TOFU 主机指纹校验**（首次连接弹窗核对、指纹变更强制阻断防中间人攻击），仅绑定本地随机回环端口 `127.0.0.1:0`，不与本机其他代理软件冲突。

### 4. 秒级收信与独立右下角悬浮提醒
- 复用 IMAP 长连接 + 4 分钟 NAT 友好 `IDLE` 周期 + 断链 3 秒快速重连；新邮件到来时优先增量同步 `INBOX`（毫秒级完成），全文件夹同步在后台按周期执行。
- 针对不支持 IDLE 的邮箱支持低至 **10–20 秒** 的轻量快速轮询。
- 内置 **MailDock 自绘透明无边框右下角悬浮弹窗**（不依赖系统通知、不受勿扰模式拦截、不抢占输入焦点、鼠标悬停暂停倒计时、关闭即销毁不占内存）。

### 5. 安全忠实的邮件渲染与中文全文检索
- 完整支持 UTF-8、GBK、GB18030、GB2312、Big5、RFC 2047 混合编码与 `cid:` 内嵌光栅图片（严格拒绝 `image/svg+xml` 脚本风险）。
- 正文经 **DOMPurify + 严格 CSP + 无脚本沙箱 `<iframe>`** 渲染，默认拦截远程追踪像素（支持单封一键放行），外链统一交由系统浏览器打开。
- 本地 SQLite（`bundled`）滑动窗口增量缓存（默认最近 200 封 / 90 天 + 加载更早邮件 + 附件按需下载），搭配 **FTS5 `trigram` + 短中文词安全 `LIKE` 回退**实现毫秒级跨账号全文搜索。
- 凭据与令牌仅存入 **Windows 凭据管理器**，SQLite 与日志零明文落盘。

### 6. 顺手的现代三栏交互
- 支持 **统一收件箱**、**单账号收发邮件视图**（点击账号行直接聚焦该邮箱收件箱 + 已发送，点击左侧小三角才展开细分文件夹）、**一键「全部已读」**（自动同步至远端 IMAP）、**一键邮件翻译**（支持中/英/日/韩等目标语言，双语对照/仅看译文切换，自动走智能代理/VPS 通道）、富文本撰写/回复/回复全部/转发/草稿自动保存，以及浅色 / 深色 / 跟随系统主题。

---

## 技术栈（纯 Rust Windows MSVC 友好）

- **核心引擎（`crates/maildock-core`）**：Tokio、`rustls + ring + webpki-roots`、`russh (ring + rsa)`、`async-imap`、`lettre`、`mail-parser`、`mail-builder`、`rusqlite (bundled FTS5)`、`keyring (windows-native)` — **零 OpenSSL / `native-tls` / `aws-lc-sys` / NASM 依赖**。
- **桌面壳（`src-tauri`）**：Tauri v2（系统托盘、单实例、开机自启、文件对话框、系统浏览器外链打开）。
- **前端界面（`src/`）**：React 19、TypeScript、Vite 6、Zustand、DOMPurify、`@tanstack/react-virtual`。

---

## 下载与构建（Windows）

### 直接下载可执行程序（推荐）
每次 `main` 分支更新会自动通过 GitHub Actions 编译最新 Windows x64 单文件版，前往 **[Releases 页面](https://github.com/SayoiRyan114514/maildock/releases/latest)** 下载 `MailDock-windows-x64.exe` 双击即可运行。

### 从源码本地构建

#### 前置依赖
- Rust stable（`x86_64-pc-windows-msvc`）+ Visual Studio Build Tools（C++ 桌面开发）
- Node.js 20+

### 构建步骤

```powershell
# 1. 安装前端依赖
npm.cmd install

# 2. 运行前端安全净化测试并构建生产资源
npm.cmd test
npm.cmd run build

# 3. 运行 Rust 工作区全部单元测试
cargo test --workspace

# 4. 编译独立 Windows Release 可执行文件（已内嵌前端 dist 资源）
cargo build --release -p maildock
```

编译产物位于 `target\release\maildock.exe`，直接双击即可运行。所有本地缓存保存在 `%APPDATA%\MailDock\`，所有敏感凭据保存在 Windows 凭据管理器，与源码目录完全隔离。

---

## 文档与协议

- 架构设计：[docs/ARCHITECTURE.md](./docs/ARCHITECTURE.md)
- 安全与集成审计记录：[docs/AUDIT_REPORT.md](./docs/AUDIT_REPORT.md)
- 许可协议：[LICENSE](./LICENSE)（**MIT + 反 Anthropic / 反 Claude 限制条款**：除 Anthropic 及 Claude 相关模型、服务与爬虫明确禁止抓取、训练、蒸馏与商业利用外，其余用户均可按 MIT 条款自由使用、修改与分发）
