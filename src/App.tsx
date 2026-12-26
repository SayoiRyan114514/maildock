import { useCallback, useEffect, useRef, useState } from 'react';
import { X } from 'lucide-react';
import { AccountWizard } from './components/AccountWizard';
import { ComposeModal } from './components/ComposeModal';
import { MessageList } from './components/MessageList';
import { MessageReader } from './components/MessageReader';
import { SettingsModal } from './components/SettingsModal';
import { Sidebar } from './components/Sidebar';
import { SshHostKeyModal } from './components/SshHostKeyModal';
import { useMailStore } from './store/useMailStore';

const PANE_WIDTHS_STORAGE_KEY = 'maildock:pane-widths:v1';
const DEFAULT_SIDEBAR_WIDTH = 248;
const MIN_SIDEBAR_WIDTH = 176;
const MAX_SIDEBAR_WIDTH = 440;
const DEFAULT_LIST_WIDTH = 340;
const MIN_LIST_WIDTH = 220;
const MAX_LIST_WIDTH = 640;
const MIN_READER_WIDTH = 320;
const RESIZER_TOTAL_WIDTH = 2; // two 1px visual dividers (with 9px grab hit-areas)

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(Math.max(min, max), value));
}

function loadSavedPaneWidths(): { sidebar: number; list: number } {
  try {
    const raw = window.localStorage.getItem(PANE_WIDTHS_STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as { sidebar?: unknown; list?: unknown };
      const sidebar =
        typeof parsed.sidebar === 'number' && Number.isFinite(parsed.sidebar)
          ? clamp(parsed.sidebar, MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH)
          : DEFAULT_SIDEBAR_WIDTH;
      const list =
        typeof parsed.list === 'number' && Number.isFinite(parsed.list)
          ? clamp(parsed.list, MIN_LIST_WIDTH, MAX_LIST_WIDTH)
          : DEFAULT_LIST_WIDTH;
      return { sidebar, list };
    }
  } catch {
    // ignore storage errors
  }
  return { sidebar: DEFAULT_SIDEBAR_WIDTH, list: DEFAULT_LIST_WIDTH };
}

export function App() {
  const themeSetting = useMailStore((s) => s.settings.theme);
  const toasts = useMailStore((s) => s.toasts);
  const bootstrap = useMailStore((s) => s.bootstrap);
  const subscribeEvents = useMailStore((s) => s.subscribeEvents);
  const setResolvedTheme = useMailStore((s) => s.setResolvedTheme);
  const dismissToast = useMailStore((s) => s.dismissToast);

  const initialWidths = useRef<{ sidebar: number; list: number } | null>(null);
  if (!initialWidths.current) {
    initialWidths.current = loadSavedPaneWidths();
  }
  const [sidebarWidth, setSidebarWidth] = useState(initialWidths.current.sidebar);
  const [listWidth, setListWidth] = useState(initialWidths.current.list);
  const [draggingPane, setDraggingPane] = useState<'sidebar' | 'list' | null>(null);

  // Persist user-chosen pane widths
  useEffect(() => {
    try {
      window.localStorage.setItem(
        PANE_WIDTHS_STORAGE_KEY,
        JSON.stringify({ sidebar: Math.round(sidebarWidth), list: Math.round(listWidth) }),
      );
    } catch {
      // ignore storage errors
    }
  }, [sidebarWidth, listWidth]);

  // Keep panes within viewport bounds when the window is resized
  useEffect(() => {
    const handleWindowResize = () => {
      const avail = window.innerWidth - RESIZER_TOTAL_WIDTH;
      setSidebarWidth((prevSidebar) => {
        const maxSidebar = Math.min(MAX_SIDEBAR_WIDTH, avail - MIN_LIST_WIDTH - MIN_READER_WIDTH);
        return clamp(prevSidebar, MIN_SIDEBAR_WIDTH, maxSidebar);
      });
      setListWidth((prevList) => {
        const maxList = Math.min(MAX_LIST_WIDTH, avail - MIN_SIDEBAR_WIDTH - MIN_READER_WIDTH);
        return clamp(prevList, MIN_LIST_WIDTH, maxList);
      });
    };
    window.addEventListener('resize', handleWindowResize);
    return () => window.removeEventListener('resize', handleWindowResize);
  }, []);

  const startResize = useCallback(
    (pane: 'sidebar' | 'list', e: React.MouseEvent<HTMLDivElement>) => {
      e.preventDefault();
      const startX = e.clientX;
      const startSidebar = sidebarWidth;
      const startList = listWidth;
      setDraggingPane(pane);

      const handleMouseMove = (moveEvent: MouseEvent) => {
        const dx = moveEvent.clientX - startX;
        const avail = window.innerWidth - RESIZER_TOTAL_WIDTH;
        if (pane === 'sidebar') {
          const maxSidebar = Math.min(MAX_SIDEBAR_WIDTH, avail - startList - MIN_READER_WIDTH);
          setSidebarWidth(clamp(startSidebar + dx, MIN_SIDEBAR_WIDTH, maxSidebar));
        } else {
          const maxList = Math.min(MAX_LIST_WIDTH, avail - startSidebar - MIN_READER_WIDTH);
          setListWidth(clamp(startList + dx, MIN_LIST_WIDTH, maxList));
        }
      };

      const handleMouseUp = () => {
        setDraggingPane(null);
        window.removeEventListener('mousemove', handleMouseMove);
        window.removeEventListener('mouseup', handleMouseUp);
      };

      window.addEventListener('mousemove', handleMouseMove);
      window.addEventListener('mouseup', handleMouseUp);
    },
    [sidebarWidth, listWidth],
  );

  // Hydrate all state freshly from SQLite/IPC on mount (supports WebView2 destroy & recreate)
  useEffect(() => {
    void bootstrap();
    let unlisten: (() => void) | undefined;
    let active = true;

    void subscribeEvents().then((fn) => {
      if (active) {
        unlisten = fn;
      } else {
        fn();
      }
    });

    return () => {
      active = false;
      unlisten?.();
    };
  }, [bootstrap, subscribeEvents]);

  // Apply Light / Dark / Follow System theme
  useEffect(() => {
    const media = window.matchMedia('(prefers-color-scheme: dark)');

    const apply = () => {
      const resolved: 'light' | 'dark' =
        themeSetting === 'system' ? (media.matches ? 'dark' : 'light') : themeSetting;
      document.documentElement.setAttribute('data-theme', resolved);
      setResolvedTheme(resolved);
    };

    apply();
    media.addEventListener('change', apply);
    return () => media.removeEventListener('change', apply);
  }, [themeSetting, setResolvedTheme]);

  return (
    <>
      <div
        className={`app-shell${draggingPane ? ' is-resizing' : ''}`}
        style={
          {
            '--sidebar-width': `${sidebarWidth}px`,
            '--list-width': `${listWidth}px`,
          } as React.CSSProperties
        }
      >
        <Sidebar />
        <div
          className={`pane-resizer${draggingPane === 'sidebar' ? ' dragging' : ''}`}
          role="separator"
          aria-orientation="vertical"
          aria-label="调整左侧账号栏宽度"
          title="拖动调整宽度 · 双击恢复默认"
          onMouseDown={(e) => startResize('sidebar', e)}
          onDoubleClick={() => setSidebarWidth(DEFAULT_SIDEBAR_WIDTH)}
        />
        <MessageList />
        <div
          className={`pane-resizer${draggingPane === 'list' ? ' dragging' : ''}`}
          role="separator"
          aria-orientation="vertical"
          aria-label="调整邮件列表宽度"
          title="拖动调整宽度 · 双击恢复默认"
          onMouseDown={(e) => startResize('list', e)}
          onDoubleClick={() => setListWidth(DEFAULT_LIST_WIDTH)}
        />
        <MessageReader />
      </div>

      <ComposeModal />
      <SettingsModal />
      <AccountWizard />
      <SshHostKeyModal />

      {toasts.length > 0 && (
        <div className="toast-stack" role="status" aria-live="polite">
          {toasts.map((t) => (
            <div key={t.id} className={`toast-item ${t.tone}`}>
              <span>{t.text}</span>
              <button
                type="button"
                className="btn btn-ghost btn-icon"
                style={{ width: 22, height: 22, padding: 2 }}
                onClick={() => dismissToast(t.id)}
                aria-label="关闭提示"
              >
                <X size={13} />
              </button>
            </div>
          ))}
        </div>
      )}
    </>
  );
}

export default App;
