import DOMPurify from 'dompurify';
import type { InlineImageDto } from '../types/ipc';

const FORBID_TAGS: string[] = [
  'script',
  'iframe',
  'object',
  'embed',
  'form',
  'input',
  'button',
  'textarea',
  'select',
  'meta',
  'base',
  'link',
  'applet',
  'frame',
  'frameset',
];

const FORBID_ATTR: string[] = [
  'onerror',
  'onload',
  'onclick',
  'onmouseover',
  'onfocus',
  'onblur',
  'onmouseenter',
  'onmouseleave',
  'onsubmit',
  'srcdoc',
  'formaction',
];

const COMPOSER_FORBID_TAGS: string[] = [
  ...FORBID_TAGS,
  'style',
  'svg',
  'math',
];

const COMPOSER_FORBID_ATTR: string[] = [
  ...FORBID_ATTR,
  'action',
  'xlink:href',
  'srcset',
];

/**
 * Strict allowlist for raster inline image data URLs.
 * Explicitly excludes image/svg+xml to prevent embedded SVG script vectors.
 */
const SAFE_RASTER_DATA_IMAGE_RE =
  /^data:image\/(png|jpeg|gif|webp|bmp|x-icon);base64,[a-z0-9+/=\s]+$/i;

const DANGEROUS_URI_SCHEME_RE = /^\s*(javascript|vbscript|data):/i;

const REMOTE_IMAGE_DETECT_RE =
  /(?:<(?:img|picture|source)\b[^>]*\b(?:src|srcset)\s*=\s*["']?\s*(?:https?:|\/\/))|(?:\bbackground\s*=\s*["']?\s*(?:https?:|\/\/))|(?:url\(\s*["']?\s*(?:https?:|\/\/))/i;

const REMOTE_CSS_URL_RE = /url\(\s*["']?\s*(?:https?:|\/\/)[^)]*\)/gi;
const ANY_CSS_URL_RE = /url\s*\([^)]*\)/gi;

export interface SanitizeEmailOptions {
  theme?: 'light' | 'dark';
}

export interface SanitizeEmailResult {
  srcDoc: string;
  sanitizedBodyHtml: string;
  csp: string;
  blockedRemoteResources: boolean;
}

export function isSafeRasterDataUrl(url: string): boolean {
  return SAFE_RASTER_DATA_IMAGE_RE.test(url.trim());
}

export function detectRemoteImages(html: string): boolean {
  if (!html) return false;
  return REMOTE_IMAGE_DETECT_RE.test(html);
}

export function buildEmailCsp(allowRemoteImages: boolean): string {
  if (allowRemoteImages) {
    return "default-src 'none'; img-src data: https: http:; style-src 'unsafe-inline'; font-src data:;";
  }
  return "default-src 'none'; img-src data:; style-src 'unsafe-inline'; font-src data:;";
}

function normalizeCid(raw: string): string {
  return raw
    .trim()
    .replace(/^cid:/i, '')
    .replace(/^[<>]+|[<>]+$/g, '')
    .trim()
    .toLowerCase();
}

export function escapeHtml(text: string): string {
  return text
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

function escapeHtmlAttr(value: string): string {
  return value
    .replace(/&/g, '&amp;')
    .replace(/"/g, '&quot;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;');
}

/**
 * Strictly sanitizes untrusted HTML before inserting into the privileged main-window
 * rich-text composer (`contentEditable` / `innerHTML`).
 * - Strips scripts, iframes, forms, styles, SVGs, event handlers, and dangerous URI schemes.
 * - Unconditionally blocks remote `http://`, `https://`, and `//` images and CSS `url(...)`
 *   so opening Reply/Forward never leaks tracking pixels from the main WebView.
 * - Preserves benign formatting and safe raster `cid:` -> `data:` inline images (never SVG).
 */
export function sanitizeHtmlForComposer(
  html: string,
  inlineImages: readonly InlineImageDto[] = [],
): string {
  if (!html) return '';

  const cidMap = new Map<string, string>();
  for (const item of inlineImages) {
    if (isSafeRasterDataUrl(item.dataUrl)) {
      cidMap.set(normalizeCid(item.cid), item.dataUrl.trim());
    }
  }

  const cleanFragment = DOMPurify.sanitize(html, {
    WHOLE_DOCUMENT: false,
    FORBID_TAGS: COMPOSER_FORBID_TAGS,
    FORBID_ATTR: COMPOSER_FORBID_ATTR,
    ALLOW_DATA_ATTR: false,
    ALLOWED_URI_REGEXP:
      /^(?:(?:https?|mailto|tel|cid):|data:image\/(?:png|jpeg|gif|webp|bmp|x-icon);base64,|#)/i,
  });

  const parser = new DOMParser();
  const parsed = parser.parseFromString(cleanFragment, 'text/html');

  const mediaElements = parsed.body.querySelectorAll('img, source');
  for (const el of mediaElements) {
    const src = el.getAttribute('src');
    if (src) {
      const trimmed = src.trim();
      if (/^cid:/i.test(trimmed)) {
        const resolved = cidMap.get(normalizeCid(trimmed));
        if (resolved) {
          el.setAttribute('src', resolved);
        } else {
          el.removeAttribute('src');
        }
      } else if (/^data:/i.test(trimmed)) {
        if (!isSafeRasterDataUrl(trimmed)) {
          el.removeAttribute('src');
        }
      } else if (/^(?:https?:|\/\/)/i.test(trimmed)) {
        el.removeAttribute('src');
        if (!el.getAttribute('alt')) {
          el.setAttribute('alt', '[已阻止远程图片]');
        }
      } else {
        el.removeAttribute('src');
      }
    }

    if (el.hasAttribute('srcset')) {
      el.removeAttribute('srcset');
    }
  }

  const allElements = parsed.body.querySelectorAll('*');
  for (const el of allElements) {
    const bg = el.getAttribute('background');
    if (bg) {
      const trimmedBg = bg.trim();
      if (/^cid:/i.test(trimmedBg)) {
        const resolved = cidMap.get(normalizeCid(trimmedBg));
        if (resolved) {
          el.setAttribute('background', resolved);
        } else {
          el.removeAttribute('background');
        }
      } else if (/^data:/i.test(trimmedBg) && isSafeRasterDataUrl(trimmedBg)) {
        el.setAttribute('background', trimmedBg);
      } else {
        el.removeAttribute('background');
      }
    }

    const style = el.getAttribute('style');
    if (style && ANY_CSS_URL_RE.test(style)) {
      el.setAttribute('style', style.replace(ANY_CSS_URL_RE, 'none'));
    }
    ANY_CSS_URL_RE.lastIndex = 0;

    for (const attr of Array.from(el.attributes)) {
      const lower = attr.name.toLowerCase();
      if (lower.startsWith('on') || lower === 'srcdoc' || lower === 'formaction') {
        el.removeAttribute(attr.name);
      }
    }
  }

  const links = parsed.body.querySelectorAll('a');
  for (const anchor of links) {
    const href = anchor.getAttribute('href');
    if (!href) continue;
    if (DANGEROUS_URI_SCHEME_RE.test(href.trim())) {
      anchor.removeAttribute('href');
      continue;
    }
    anchor.setAttribute('target', '_blank');
    anchor.setAttribute('rel', 'noopener noreferrer');
  }

  return parsed.body.innerHTML;
}

export interface QuotedReplyHtmlParams {
  mode?: 'reply' | 'reply_all' | 'forward';
  dateLabel: string;
  fromName?: string | null;
  fromAddr: string;
  subject?: string | null;
  bodyHtml?: string | null;
  bodyText?: string | null;
  inlineImages?: readonly InlineImageDto[];
}

export function buildQuotedReplyHtml(params: QuotedReplyHtmlParams): string {
  const safeDate = escapeHtml(params.dateLabel);
  const safeSenderName = escapeHtml(params.fromName || params.fromAddr);
  const safeSenderAddr = escapeHtml(params.fromAddr);
  const safeSubject = escapeHtml(params.subject ?? '');

  const headerHtml =
    params.mode === 'forward'
      ? `<p>---------- 转发邮件 ----------<br/>发件人：${safeSenderName} &lt;${safeSenderAddr}&gt;<br/>日期：${safeDate}<br/>主题：${safeSubject}</p>`
      : `<p>在 ${safeDate}，${safeSenderName} &lt;${safeSenderAddr}&gt; 写道：</p>`;

  const safeBody = params.bodyHtml
    ? sanitizeHtmlForComposer(params.bodyHtml, params.inlineImages ?? [])
    : `<pre>${escapeHtml(params.bodyText ?? '')}</pre>`;

  return `<br/><br/><blockquote>${headerHtml}${safeBody}</blockquote>`;
}

/**
 * Sanitizes untrusted email HTML for safe rendering inside a sandboxed iframe
 * (`sandbox="allow-popups allow-popups-to-escape-sandbox"` — NO `allow-scripts`, NO `allow-same-origin`).
 */
export function sanitizeEmailHtml(
  html: string,
  inlineImages: readonly InlineImageDto[],
  allowRemoteImages: boolean,
  options?: SanitizeEmailOptions,
): SanitizeEmailResult {
  const cidMap = new Map<string, string>();
  for (const item of inlineImages) {
    if (isSafeRasterDataUrl(item.dataUrl)) {
      cidMap.set(normalizeCid(item.cid), item.dataUrl.trim());
    }
  }

  // Step 1: DOMPurify strict sanitization (ALLOW_UNKNOWN_PROTOCOLS is false; handle cid: via custom safe regex)
  const cleanFragment = DOMPurify.sanitize(html, {
    WHOLE_DOCUMENT: false,
    FORBID_TAGS,
    FORBID_ATTR,
    ALLOW_DATA_ATTR: false,
    ALLOWED_URI_REGEXP:
      /^(?:(?:https?|mailto|tel|cid):|data:image\/(?:png|jpeg|gif|webp|bmp|x-icon);base64,|#)/i,
  });

  // Step 2: Parse sanitized fragment in a detached DOM document for CID rewrite, link hardening, and SVG/remote stripping
  const parser = new DOMParser();
  const parsed = parser.parseFromString(cleanFragment, 'text/html');
  let blockedRemoteResources = false;

  // Rewrite CID images & guard all <img> / <source>
  const mediaElements = parsed.body.querySelectorAll('img, source');
  for (const el of mediaElements) {
    const src = el.getAttribute('src');
    if (src) {
      const trimmed = src.trim();
      if (/^cid:/i.test(trimmed)) {
        const key = normalizeCid(trimmed);
        const resolved = cidMap.get(key);
        if (resolved) {
          el.setAttribute('src', resolved);
        } else {
          el.removeAttribute('src');
        }
      } else if (/^data:/i.test(trimmed)) {
        if (!isSafeRasterDataUrl(trimmed)) {
          el.removeAttribute('src');
        }
      } else if (/^(?:https?:|\/\/)/i.test(trimmed)) {
        if (!allowRemoteImages) {
          blockedRemoteResources = true;
          el.removeAttribute('src');
          if (!el.getAttribute('alt')) {
            el.setAttribute('alt', '[已阻止远程图片]');
          }
        }
      } else {
        // Any unknown or relative scheme cannot resolve safely inside srcdoc
        el.removeAttribute('src');
      }
    }

    const srcset = el.getAttribute('srcset');
    if (srcset && !allowRemoteImages) {
      blockedRemoteResources = true;
      el.removeAttribute('srcset');
    }
  }

  // Guard inline CSS `url(...)` and HTML `background` attributes
  const allElements = parsed.body.querySelectorAll('*');
  for (const el of allElements) {
    const bg = el.getAttribute('background');
    if (bg) {
      if (/^cid:/i.test(bg.trim())) {
        const resolved = cidMap.get(normalizeCid(bg));
        if (resolved) {
          el.setAttribute('background', resolved);
        } else {
          el.removeAttribute('background');
        }
      } else if (!allowRemoteImages && /^(?:https?:|\/\/)/i.test(bg.trim())) {
        blockedRemoteResources = true;
        el.removeAttribute('background');
      }
    }

    const style = el.getAttribute('style');
    if (style && !allowRemoteImages && REMOTE_CSS_URL_RE.test(style)) {
      blockedRemoteResources = true;
      el.setAttribute('style', style.replace(REMOTE_CSS_URL_RE, 'none'));
    }
    REMOTE_CSS_URL_RE.lastIndex = 0;

    // Strip any leftover inline event handlers (defense-in-depth)
    for (const attr of Array.from(el.attributes)) {
      if (attr.name.toLowerCase().startsWith('on')) {
        el.removeAttribute(attr.name);
      }
    }
  }

  // Harden all anchor links
  const links = parsed.body.querySelectorAll('a');
  for (const anchor of links) {
    const href = anchor.getAttribute('href');
    if (!href) continue;
    const trimmed = href.trim();
    if (DANGEROUS_URI_SCHEME_RE.test(trimmed)) {
      anchor.removeAttribute('href');
      continue;
    }
    anchor.setAttribute('target', '_blank');
    anchor.setAttribute('rel', 'noopener noreferrer');
  }

  // Also strip remote url() inside any retained <style> blocks when remote images are blocked
  if (!allowRemoteImages) {
    const styles = parsed.body.querySelectorAll('style');
    for (const styleEl of styles) {
      if (styleEl.textContent && REMOTE_CSS_URL_RE.test(styleEl.textContent)) {
        blockedRemoteResources = true;
        styleEl.textContent = styleEl.textContent.replace(REMOTE_CSS_URL_RE, 'none');
      }
      REMOTE_CSS_URL_RE.lastIndex = 0;
    }
  }

  const sanitizedBodyHtml = parsed.body.innerHTML;
  const csp = buildEmailCsp(allowRemoteImages);
  const isDark = options?.theme === 'dark';

  const baseCss = `
    :root { color-scheme: ${isDark ? 'dark' : 'light'}; }
    html, body {
      margin: 0;
      padding: 0;
      background: ${isDark ? '#181a20' : '#ffffff'};
      color: ${isDark ? '#e6e8ee' : '#1f2329'};
      font-family: 'Segoe UI Variable Text', 'Segoe UI', 'Microsoft YaHei UI', 'PingFang SC', -apple-system, BlinkMacSystemFont, sans-serif;
      font-size: 14px;
      line-height: 1.65;
      word-break: break-word;
      overflow-wrap: anywhere;
    }
    body { padding: 16px 20px 28px; }
    a { color: ${isDark ? '#6ea8fe' : '#2563eb'}; text-decoration: underline; text-underline-offset: 2px; }
    img { max-width: 100%; height: auto; }
    pre, code {
      font-family: 'Cascadia Mono', 'JetBrains Mono', Consolas, monospace;
      font-size: 13px;
    }
    pre {
      background: ${isDark ? '#22252e' : '#f5f7fa'};
      padding: 12px 14px;
      border-radius: 8px;
      overflow-x: auto;
    }
    blockquote {
      margin: 10px 0;
      padding: 4px 0 4px 12px;
      border-left: 3px solid ${isDark ? '#3a4152' : '#d0d7de'};
      color: ${isDark ? '#9aa3b2' : '#57606a'};
    }
    table { max-width: 100%; border-collapse: collapse; }
    hr { border: 0; border-top: 1px solid ${isDark ? '#2b303c' : '#e5e7eb'}; margin: 16px 0; }
  `;

  const srcDoc = `<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8" />
<meta name="referrer" content="no-referrer" />
<meta http-equiv="Content-Security-Policy" content="${escapeHtmlAttr(csp)}" />
<style>${baseCss}</style>
</head>
<body>${sanitizedBodyHtml}</body>
</html>`;

  return {
    srcDoc,
    sanitizedBodyHtml,
    csp,
    blockedRemoteResources,
  };
}

export interface SideBySideTranslationOptions {
  sanitized: SanitizeEmailResult;
  translatedSubject?: string | null;
  translatedText: string;
  theme?: 'light' | 'dark';
}

/**
 * Builds a single sandboxed `srcDoc` document displaying Original HTML (left) and
 * Translated text (right) side-by-side inside one shared scroll container so both
 * columns scroll in 100% lockstep while preserving strict CSP & zero-script sandboxing.
 */
export function buildSideBySideTranslationSrcDoc(
  options: SideBySideTranslationOptions,
): string {
  const { sanitized, translatedSubject, translatedText, theme } = options;
  const isDark = theme === 'dark';

  const safeSubjectHtml = translatedSubject
    ? `<div class="tr-subject"><span class="tr-subject-label">主题：</span>${escapeHtml(translatedSubject)}</div>`
    : '';
  const safeBodyHtml = escapeHtml(translatedText);

  const splitCss = `
    :root { color-scheme: ${isDark ? 'dark' : 'light'}; }
    * { box-sizing: border-box; }
    html, body {
      margin: 0;
      padding: 0;
      width: 100%;
      overflow-x: hidden;
      background: ${isDark ? '#181a20' : '#ffffff'};
      color: ${isDark ? '#e6e8ee' : '#1f2329'};
      font-family: 'Segoe UI Variable Text', 'Segoe UI', 'Microsoft YaHei UI', 'PingFang SC', -apple-system, BlinkMacSystemFont, sans-serif;
      font-size: 14px;
      line-height: 1.65;
      word-break: break-word;
      overflow-wrap: anywhere;
    }
    .split-grid {
      display: grid;
      grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
      width: 100%;
      min-height: 100vh;
      align-items: start;
    }
    .col-original {
      min-width: 0;
      max-width: 100%;
      overflow-x: auto;
      position: relative;
      isolation: isolate;
      padding: 16px 18px 28px;
      background: ${isDark ? '#181a20' : '#ffffff'};
    }
    .col-translation {
      min-width: 0;
      max-width: 100%;
      min-height: 100%;
      overflow-x: auto;
      position: relative;
      padding: 16px 18px 28px;
      border-left: 1px solid ${isDark ? '#2b303c' : '#e5e7eb'};
      background: ${isDark ? '#1d2029' : '#f8fafc'};
    }
    .col-badge {
      display: inline-block;
      font-size: 11px;
      font-weight: 600;
      letter-spacing: 0.02em;
      padding: 2px 8px;
      margin-bottom: 12px;
      border-radius: 999px;
      background: ${isDark ? 'rgba(148, 163, 184, 0.14)' : 'rgba(15, 23, 42, 0.06)'};
      color: ${isDark ? '#9aa3b2' : '#475569'};
    }
    .col-badge-tr {
      background: ${isDark ? 'rgba(59, 130, 246, 0.2)' : 'rgba(37, 99, 235, 0.1)'};
      color: ${isDark ? '#60a5fa' : '#2563eb'};
    }
    .tr-subject {
      font-size: 14.5px;
      font-weight: 600;
      margin-bottom: 12px;
      padding-bottom: 10px;
      border-bottom: 1px dashed ${isDark ? '#2e3444' : '#cbd5e1'};
      color: ${isDark ? '#f1f5f9' : '#0f172a'};
    }
    .tr-subject-label {
      color: ${isDark ? '#9aa3b2' : '#64748b'};
      font-weight: 500;
    }
    .tr-body {
      white-space: pre-wrap;
      word-break: break-word;
      font-size: 14px;
      line-height: 1.72;
      color: ${isDark ? '#e6e8ee' : '#1e293b'};
    }
    a { color: ${isDark ? '#6ea8fe' : '#2563eb'}; text-decoration: underline; text-underline-offset: 2px; }
    img { max-width: 100%; height: auto; }
    pre, code {
      font-family: 'Cascadia Mono', 'JetBrains Mono', Consolas, monospace;
      font-size: 13px;
    }
    pre {
      background: ${isDark ? '#22252e' : '#f5f7fa'};
      padding: 12px 14px;
      border-radius: 8px;
      overflow-x: auto;
    }
    blockquote {
      margin: 10px 0;
      padding: 4px 0 4px 12px;
      border-left: 3px solid ${isDark ? '#3a4152' : '#d0d7de'};
      color: ${isDark ? '#9aa3b2' : '#57606a'};
    }
    table { max-width: 100%; border-collapse: collapse; }
    hr { border: 0; border-top: 1px solid ${isDark ? '#2b303c' : '#e5e7eb'}; margin: 16px 0; }
  `;

  // Placed after sanitizedBodyHtml so email-embedded <style> blocks cannot defeat responsive column containment
  const reflowGuardCss = `
    .split-grid > .col-original > .orig-content {
      max-width: 100% !important;
      min-width: 0 !important;
      overflow-x: auto !important;
    }
    .split-grid > .col-original > .orig-content * {
      max-width: 100% !important;
      min-width: 0 !important;
      box-sizing: border-box !important;
    }
    .split-grid > .col-original > .orig-content table {
      width: auto !important;
      max-width: 100% !important;
      border-collapse: collapse;
    }
    .split-grid > .col-original > .orig-content td,
    .split-grid > .col-original > .orig-content th {
      width: auto !important;
      max-width: 100% !important;
      word-break: break-word !important;
      overflow-wrap: anywhere !important;
    }
    .split-grid > .col-original > .orig-content img {
      max-width: 100% !important;
      height: auto !important;
    }
  `;

  return `<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8" />
<meta name="referrer" content="no-referrer" />
<meta http-equiv="Content-Security-Policy" content="${escapeHtmlAttr(sanitized.csp)}" />
<style>${splitCss}</style>
</head>
<body>
  <div class="split-grid">
    <div class="col-original">
      <div class="col-badge">原文</div>
      <div class="orig-content">${sanitized.sanitizedBodyHtml}</div>
    </div>
    <div class="col-translation">
      <div class="col-badge col-badge-tr">译文</div>
      ${safeSubjectHtml}
      <div class="tr-body">${safeBodyHtml}</div>
    </div>
  </div>
  <style>${reflowGuardCss}</style>
</body>
</html>`;
}
