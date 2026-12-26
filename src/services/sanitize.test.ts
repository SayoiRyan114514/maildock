// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import {
  buildEmailCsp,
  buildQuotedReplyHtml,
  buildSideBySideTranslationSrcDoc,
  detectRemoteImages,
  escapeHtml,
  isSafeRasterDataUrl,
  sanitizeEmailHtml,
  sanitizeHtmlForComposer,
} from './sanitize';
import { buildReplyReferences } from '../components/ComposeModal';
import type { InlineImageDto } from '../types/ipc';

const SAMPLE_PNG_DATA_URL =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';
const SAMPLE_SVG_DATA_URL =
  'data:image/svg+xml;base64,PHN2ZyBvbmxvYWQ9ImFsZXJ0KDEpIiB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciPjwvc3ZnPg==';

describe('sanitizeEmailHtml', () => {
  it('strips dangerous XSS vectors (<script>, onerror, onclick, javascript:, <iframe>, <form>)', () => {
    const malicious = `
      <div>
        <p>你好，世界</p>
        <script>alert('xss')</script>
        <img src="x" onerror="alert(1)" onclick="alert(2)" />
        <iframe src="https://evil.example/phish" srcdoc="<script>alert(3)</script>"></iframe>
        <a href="javascript:alert(4)">恶意链接</a>
        <a href="vbscript:msgbox(1)">VB链接</a>
        <a href="https://maildock.local/docs">正常链接</a>
        <form action="https://evil.example"><input name="pwd" /><button>提交</button></form>
        <object data="https://evil.example/a.swf"></object>
        <embed src="https://evil.example/b.swf" />
      </div>
    `;

    const result = sanitizeEmailHtml(malicious, [], false);

    expect(result.sanitizedBodyHtml).toContain('你好，世界');
    expect(result.sanitizedBodyHtml).not.toMatch(/<script/i);
    expect(result.sanitizedBodyHtml).not.toMatch(/onerror=/i);
    expect(result.sanitizedBodyHtml).not.toMatch(/onclick=/i);
    expect(result.sanitizedBodyHtml).not.toMatch(/<iframe/i);
    expect(result.sanitizedBodyHtml).not.toMatch(/srcdoc=/i);
    expect(result.sanitizedBodyHtml).not.toMatch(/javascript:/i);
    expect(result.sanitizedBodyHtml).not.toMatch(/vbscript:/i);
    expect(result.sanitizedBodyHtml).not.toMatch(/<form/i);
    expect(result.sanitizedBodyHtml).not.toMatch(/<input/i);
    expect(result.sanitizedBodyHtml).not.toMatch(/<object/i);
    expect(result.sanitizedBodyHtml).not.toMatch(/<embed/i);

    // Safe link must be hardened with target="_blank" and rel="noopener noreferrer"
    expect(result.sanitizedBodyHtml).toContain('href="https://maildock.local/docs"');
    expect(result.sanitizedBodyHtml).toContain('target="_blank"');
    expect(result.sanitizedBodyHtml).toContain('rel="noopener noreferrer"');
  });

  it('rewrites safe PNG cid: images and rejects SVG cid: images', () => {
    const inlineImages: InlineImageDto[] = [
      { cid: 'chart@maildock', dataUrl: SAMPLE_PNG_DATA_URL },
      { cid: 'evil-svg@maildock', dataUrl: SAMPLE_SVG_DATA_URL },
    ];
    const html = `
      <p>报表如下：</p>
      <img id="ok" src="cid:chart@maildock" alt="Q4 图表" />
      <img id="bad" src="cid:evil-svg@maildock" alt="恶意SVG" />
      <img id="direct-svg" src="${SAMPLE_SVG_DATA_URL}" alt="直出SVG" />
    `;

    const result = sanitizeEmailHtml(html, inlineImages, false);

    expect(result.sanitizedBodyHtml).toContain(`src="${SAMPLE_PNG_DATA_URL}"`);
    expect(result.sanitizedBodyHtml).not.toContain('image/svg+xml');
    expect(result.sanitizedBodyHtml).not.toContain('cid:chart@maildock');
    expect(result.sanitizedBodyHtml).not.toContain('cid:evil-svg@maildock');
  });

  it('blocks remote tracking images by default with strict CSP and strips remote src', () => {
    const html = `
      <p>欢迎订阅周报</p>
      <img src="https://tracker.example.com/pixel.png" width="1" height="1" />
      <div style="background-image: url('https://tracker.example.com/bg.jpg')">内容</div>
    `;

    const blocked = sanitizeEmailHtml(html, [], false);
    expect(blocked.csp).toBe(
      "default-src 'none'; img-src data:; style-src 'unsafe-inline'; font-src data:;",
    );
    expect(blocked.srcDoc).toContain('http-equiv="Content-Security-Policy"');
    expect(blocked.srcDoc).toContain("img-src data:;");
    expect(blocked.blockedRemoteResources).toBe(true);
    expect(blocked.sanitizedBodyHtml).not.toContain('https://tracker.example.com/pixel.png');
    expect(blocked.sanitizedBodyHtml).not.toContain('https://tracker.example.com/bg.jpg');

    const allowed = sanitizeEmailHtml(html, [], true);
    expect(allowed.csp).toBe(
      "default-src 'none'; img-src data: https: http:; style-src 'unsafe-inline'; font-src data:;",
    );
    expect(allowed.srcDoc).toContain("img-src data: https: http:;");
    expect(allowed.sanitizedBodyHtml).toContain('https://tracker.example.com/pixel.png');
  });

  it('validates raster data URL allowlist and detects remote image markers', () => {
    expect(isSafeRasterDataUrl(SAMPLE_PNG_DATA_URL)).toBe(true);
    expect(isSafeRasterDataUrl(SAMPLE_SVG_DATA_URL)).toBe(false);
    expect(buildEmailCsp(false)).not.toContain('https:');
    expect(buildEmailCsp(true)).toContain('https: http:');
    expect(detectRemoteImages('<img src="https://cdn.example.com/a.jpg" />')).toBe(true);
    expect(detectRemoteImages('<img src="cid:inline@test" />')).toBe(false);
  });
});

describe('escapeHtml & sanitizeHtmlForComposer (P0-1 regression)', () => {
  it('escapes HTML special characters in untrusted text fields', () => {
    const raw = `<img src=x onerror="alert('xss')">&`;
    expect(escapeHtml(raw)).toBe(
      '&lt;img src=x onerror=&quot;alert(&#39;xss&#39;)&quot;&gt;&amp;',
    );
  });

  it('neutralizes XSS vectors and strips remote tracking images while preserving benign formatting and safe raster cid images', () => {
    const inlineImages: InlineImageDto[] = [
      { cid: 'chart@maildock', dataUrl: SAMPLE_PNG_DATA_URL },
      { cid: 'svg-xss@maildock', dataUrl: SAMPLE_SVG_DATA_URL },
    ];
    const malicious = `
      <div>
        <p><strong>重要通知</strong>：请查收<em>本周</em>报表。</p>
        <script>window.__TAURI_INTERNALS__ && alert(1)</script>
        <img src="x" onerror="alert(2)" onclick="alert(3)" />
        <svg onload="alert(4)"><script>alert(5)</script></svg>
        <a href="javascript:alert(6)">恶意 JS 链接</a>
        <a href="https://maildock.example/report">安全链接</a>
        <iframe src="https://evil.example" srcdoc="<script>alert(7)</script>"></iframe>
        <style>body { background: url(https://tracker.example/css.gif); }</style>
        <form action="https://evil.example"><button formaction="https://evil.example/steal">提交</button></form>
        <img src="https://tracker.example/pixel.gif" width="1" height="1" />
        <img src="http://tracker.example/pixel2.png" srcset="https://tracker.example/pixel2x.png 2x" />
        <img src="//tracker.example/protocol-relative.gif" />
        <div style="background-image: url('https://tracker.example/bg.png'); color: green;">带背景块</div>
        <table background="https://tracker.example/table-bg.png"><tr><td>单元格</td></tr></table>
        <img src="cid:chart@maildock" alt="安全图表" />
        <img src="cid:svg-xss@maildock" alt="禁止SVG" />
        <img src="${SAMPLE_SVG_DATA_URL}" alt="直出SVG" />
      </div>
    `;

    const clean = sanitizeHtmlForComposer(malicious, inlineImages);

    // XSS vectors neutralized
    expect(clean).not.toMatch(/<script/i);
    expect(clean).not.toMatch(/onerror/i);
    expect(clean).not.toMatch(/onclick/i);
    expect(clean).not.toMatch(/<svg/i);
    expect(clean).not.toMatch(/onload/i);
    expect(clean).not.toMatch(/javascript:/i);
    expect(clean).not.toMatch(/<iframe/i);
    expect(clean).not.toMatch(/srcdoc/i);
    expect(clean).not.toMatch(/<style/i);
    expect(clean).not.toMatch(/<form/i);
    expect(clean).not.toMatch(/<button/i);
    expect(clean).not.toMatch(/formaction/i);

    // Remote tracking pixels and CSS url() stripped
    expect(clean).not.toContain('https://tracker.example/pixel.gif');
    expect(clean).not.toContain('http://tracker.example/pixel2.png');
    expect(clean).not.toContain('https://tracker.example/pixel2x.png');
    expect(clean).not.toContain('//tracker.example/protocol-relative.gif');
    expect(clean).not.toContain('https://tracker.example/bg.png');
    expect(clean).not.toContain('https://tracker.example/table-bg.png');
    expect(clean).not.toContain('https://tracker.example/css.gif');

    // Benign formatting & safe raster inline PNG preserved; SVG rejected
    expect(clean).toContain('<strong>重要通知</strong>');
    expect(clean).toContain('<em>本周</em>');
    expect(clean).toContain('href="https://maildock.example/report"');
    expect(clean).toContain(`src="${SAMPLE_PNG_DATA_URL}"`);
    expect(clean).not.toContain('image/svg+xml');
    expect(clean).not.toContain('cid:chart@maildock');

    // Defense-in-depth second pass (ComposeModal) remains idempotent
    const secondPass = sanitizeHtmlForComposer(clean, inlineImages);
    expect(secondPass).toContain(`src="${SAMPLE_PNG_DATA_URL}"`);
    expect(secondPass).toContain('<strong>重要通知</strong>');
    expect(secondPass).not.toContain('tracker.example');
  });

  it('builds safe quoted reply & forward HTML escaping sender, subject, and bodyText', () => {
    const replyQuote = buildQuotedReplyHtml({
      mode: 'reply',
      dateLabel: '2026/12/26 10:00',
      fromName: `<img src=x onerror=alert('name')>`,
      fromAddr: `attacker@evil.example"><script>alert(1)</script>`,
      bodyHtml: null,
      bodyText: `Hello <script>alert('text')</script> & <svg onload=alert(2)>`,
    });

    expect(replyQuote).not.toMatch(/<script/i);
    expect(replyQuote).not.toMatch(/<svg/i);
    expect(replyQuote).not.toMatch(/<img/i);
    expect(replyQuote).toContain('&lt;img src=x onerror=alert(&#39;name&#39;)&gt;');
    expect(replyQuote).toContain('&lt;script&gt;alert(&#39;text&#39;)&lt;/script&gt;');

    const forwardQuote = buildQuotedReplyHtml({
      mode: 'forward',
      dateLabel: '2026/12/26 10:00',
      fromName: 'Alice',
      fromAddr: 'alice@example.com',
      subject: `<svg onload=alert('subj')>季度计划`,
      bodyHtml: `<p>正文</p><img src="https://tracker.example/pixel.gif" /><img src="cid:ok@test" />`,
      inlineImages: [{ cid: 'ok@test', dataUrl: SAMPLE_PNG_DATA_URL }],
    });

    expect(forwardQuote).not.toMatch(/<svg/i);
    expect(forwardQuote).toContain('&lt;svg onload=alert(&#39;subj&#39;)&gt;季度计划');
    expect(forwardQuote).not.toContain('https://tracker.example/pixel.gif');
    expect(forwardQuote).toContain(`src="${SAMPLE_PNG_DATA_URL}"`);
  });
});

describe('buildSideBySideTranslationSrcDoc', () => {
  it('contains fixed-width email tables inside col-original and escapes translated HTML', () => {
    const html = `<table width="600" style="width:600px;min-width:600px"><tr><td>Dear Developer</td></tr></table>`;
    const sanitized = sanitizeEmailHtml(html, [], false);
    const doc = buildSideBySideTranslationSrcDoc({
      sanitized,
      translatedSubject: `<script>alert(1)</script>项目关闭`,
      translatedText: `亲爱的开发者 <b>你好</b>`,
      theme: 'light',
    });

    expect(doc).toContain('class="orig-content"');
    expect(doc).toContain('overflow-x: auto');
    expect(doc).toContain('max-width: 100% !important');
    expect(doc).toContain('width: auto !important');
    expect(doc).not.toContain('<script>alert(1)</script>');
    expect(doc).toContain('&lt;script&gt;alert(1)&lt;/script&gt;项目关闭');
    expect(doc).toContain('亲爱的开发者 &lt;b&gt;你好&lt;/b&gt;');
    // Reflow guard style must appear after the original body to override email styles
    expect(doc.lastIndexOf('<style>')).toBeGreaterThan(doc.indexOf('Dear Developer'));
  });
});

describe('buildReplyReferences (P1-4 regression)', () => {
  it('combines referencesHeader and messageIdHeader without dropping parent Message-ID', () => {
    expect(buildReplyReferences('<a@example.com>', '<b@example.com>')).toBe(
      '<a@example.com> <b@example.com>',
    );
    expect(
      buildReplyReferences('<a@example.com> <b@example.com>', '<b@example.com>'),
    ).toBe('<a@example.com> <b@example.com>');
    expect(buildReplyReferences(null, '<b@example.com>')).toBe('<b@example.com>');
    expect(buildReplyReferences('<a@example.com>', null)).toBe('<a@example.com>');
    expect(buildReplyReferences(null, null)).toBeNull();
  });
});
