import { useEffect } from 'react';
import { X } from 'lucide-react';
import { AccountWizard } from './components/AccountWizard';
import { ComposeModal } from './components/ComposeModal';
import { MessageList } from './components/MessageList';
import { MessageReader } from './components/MessageReader';
import { SettingsModal } from './components/SettingsModal';
import { Sidebar } from './components/Sidebar';
import { SshHostKeyModal } from './components/SshHostKeyModal';
import { useMailStore } from './store/useMailStore';

export function App() {
  const themeSetting = useMailStore((s) => s.settings.theme);
  const toasts = useMailStore((s) => s.toasts);
  const bootstrap = useMailStore((s) => s.bootstrap);
  const subscribeEvents = useMailStore((s) => s.subscribeEvents);
  const setResolvedTheme = useMailStore((s) => s.setResolvedTheme);
  const dismissToast = useMailStore((s) => s.dismissToast);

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
      <div className="app-shell">
        <Sidebar />
        <MessageList />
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
