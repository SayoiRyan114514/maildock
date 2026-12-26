import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Mail, X } from 'lucide-react';

interface ToastPopupPayload {
  id: number;
  title: string;
  sender: string;
  body: string;
  count: number;
  theme: 'light' | 'dark' | 'system';
  timestamp: number;
}

const AUTO_DISMISS_MS = 6500;

function playGentleChime() {
  try {
    const AudioCtx =
      window.AudioContext ||
      (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!AudioCtx) return;
    const ctx = new AudioCtx();
    const now = ctx.currentTime;

    const notes = [659.25, 880.0]; // E5 -> A5 gentle mail chime
    notes.forEach((freq, idx) => {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = 'sine';
      osc.frequency.setValueAtTime(freq, now + idx * 0.11);
      gain.gain.setValueAtTime(0.0001, now + idx * 0.11);
      gain.gain.exponentialRampToValueAtTime(0.07, now + idx * 0.11 + 0.02);
      gain.gain.exponentialRampToValueAtTime(0.0001, now + idx * 0.11 + 0.24);
      osc.connect(gain);
      gain.connect(ctx.destination);
      osc.start(now + idx * 0.11);
      osc.stop(now + idx * 0.11 + 0.26);
    });

    setTimeout(() => {
      void ctx.close();
    }, 600);
  } catch {
    // Ignore audio errors if device has no output
  }
}

export function ToastPopup() {
  const [payload, setPayload] = useState<ToastPopupPayload | null>(null);
  const [hovered, setHovered] = useState(false);
  const [remainingMs, setRemainingMs] = useState(AUTO_DISMISS_MS);
  const hoveredRef = useRef(false);

  useEffect(() => {
    hoveredRef.current = hovered;
  }, [hovered]);

  // Force completely transparent html/body background so rounded corners have zero square border
  useEffect(() => {
    document.documentElement.style.background = 'transparent';
    document.body.style.background = 'transparent';
    document.body.style.margin = '0';
    document.body.style.overflow = 'hidden';
  }, []);

  // Apply matching Light / Dark theme
  useEffect(() => {
    const pref = payload?.theme ?? 'system';
    const media = window.matchMedia('(prefers-color-scheme: dark)');
    const apply = () => {
      const resolved = pref === 'system' ? (media.matches ? 'dark' : 'light') : pref;
      document.documentElement.setAttribute('data-theme', resolved);
    };
    apply();
    media.addEventListener('change', apply);
    return () => media.removeEventListener('change', apply);
  }, [payload?.theme]);

  // Hydrate initial payload + listen for live updates when another email arrives
  useEffect(() => {
    let active = true;
    void invoke<ToastPopupPayload | null>('get_pending_toast').then((initial) => {
      if (!active || !initial) return;
      setPayload(initial);
      setRemainingMs(AUTO_DISMISS_MS);
      playGentleChime();
    });

    let unlisten: (() => void) | undefined;
    void listen<ToastPopupPayload>('toast:update', (ev) => {
      if (!active) return;
      setPayload(ev.payload);
      setRemainingMs(AUTO_DISMISS_MS);
      playGentleChime();
    }).then((fn) => {
      unlisten = fn;
    });

    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  // Auto-dismiss countdown (pauses while hovered so user can read comfortably)
  useEffect(() => {
    if (!payload) return;
    const step = 50;
    const timer = window.setInterval(() => {
      if (hoveredRef.current) return;
      setRemainingMs((prev) => {
        const next = prev - step;
        if (next <= 0) {
          window.clearInterval(timer);
          void invoke('dismiss_toast');
          return 0;
        }
        return next;
      });
    }, step);
    return () => window.clearInterval(timer);
  }, [payload?.id]);

  const handleOpen = () => {
    void invoke('open_main_from_toast');
  };

  const handleClose = (e: React.MouseEvent) => {
    e.stopPropagation();
    void invoke('dismiss_toast');
  };

  if (!payload) return null;

  const progressPct = Math.max(0, Math.min(100, (remainingMs / AUTO_DISMISS_MS) * 100));

  return (
    <div
      style={{
        width: '100vw',
        height: '100vh',
        padding: 10,
        boxSizing: 'border-box',
        background: 'transparent',
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
      }}
    >
      <div
        role="alert"
        onClick={handleOpen}
        onMouseEnter={() => setHovered(true)}
        onMouseLeave={() => setHovered(false)}
        style={{
          width: '100%',
          height: '100%',
          borderRadius: 14,
          background: 'var(--bg-surface, #ffffff)',
          border: '1px solid var(--border-strong, rgba(15, 23, 42, 0.14))',
          boxShadow: '0 10px 24px rgba(15, 23, 42, 0.22), 0 2px 6px rgba(15, 23, 42, 0.12)',
          display: 'flex',
          flexDirection: 'column',
          justifyContent: 'space-between',
          overflow: 'hidden',
          cursor: 'pointer',
          userSelect: 'none',
          transition: 'transform 140ms ease, border-color 140ms ease',
        }}
      >
        <div style={{ padding: '12px 14px 8px 14px', display: 'flex', flexDirection: 'column', gap: 6 }}>
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
              <span
                style={{
                  width: 24,
                  height: 24,
                  borderRadius: 7,
                  background: 'linear-gradient(135deg, #2563eb 0%, #3b82f6 100%)',
                  color: '#ffffff',
                  display: 'inline-flex',
                  alignItems: 'center',
                  justifyContent: 'center',
                  flexShrink: 0,
                }}
              >
                <Mail size={13} />
              </span>
              <span
                style={{
                  fontSize: 12,
                  fontWeight: 600,
                  color: 'var(--accent, #2563eb)',
                  whiteSpace: 'nowrap',
                  overflow: 'hidden',
                  textOverflow: 'ellipsis',
                }}
              >
                {payload.title}
              </span>
              {payload.count > 1 && (
                <span
                  style={{
                    fontSize: 11,
                    fontWeight: 600,
                    padding: '1px 6px',
                    borderRadius: 999,
                    background: 'var(--accent-soft, rgba(37, 99, 235, 0.12))',
                    color: 'var(--accent, #2563eb)',
                    flexShrink: 0,
                  }}
                >
                  +{payload.count}
                </span>
              )}
            </div>

            <button
              type="button"
              aria-label="关闭通知"
              onClick={handleClose}
              style={{
                width: 22,
                height: 22,
                borderRadius: 6,
                border: 'none',
                background: 'transparent',
                color: 'var(--text-muted, #64748b)',
                display: 'inline-flex',
                alignItems: 'center',
                justifyContent: 'center',
                cursor: 'pointer',
                flexShrink: 0,
              }}
            >
              <X size={14} />
            </button>
          </div>

          <div
            style={{
              fontSize: 13.5,
              fontWeight: 600,
              color: 'var(--text-primary, #0f172a)',
              whiteSpace: 'nowrap',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
            }}
          >
            {payload.sender}
          </div>

          <div
            style={{
              fontSize: 12.5,
              lineHeight: 1.4,
              color: 'var(--text-secondary, #475569)',
              display: '-webkit-box',
              WebkitLineClamp: 2,
              WebkitBoxOrient: 'vertical',
              overflow: 'hidden',
            }}
          >
            {payload.body}
          </div>
        </div>

        <div
          style={{
            height: 3,
            width: '100%',
            background: 'var(--border, rgba(148, 163, 184, 0.2))',
          }}
        >
          <div
            style={{
              height: '100%',
              width: `${progressPct}%`,
              background: 'linear-gradient(90deg, #2563eb 0%, #60a5fa 100%)',
              transition: hovered ? 'none' : 'width 50ms linear',
            }}
          />
        </div>
      </div>
    </div>
  );
}
