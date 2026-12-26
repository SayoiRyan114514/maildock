import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import './styles/theme.css';
import { App } from './App';
import { ToastPopup } from './ToastPopup';

const rootEl = document.getElementById('root');
if (!rootEl) {
  throw new Error('Root element #root not found');
}

const isToastView =
  window.location.hash === '#toast' ||
  new URLSearchParams(window.location.search).get('view') === 'toast';

if (isToastView) {
  document.documentElement.classList.add('toast-window');
}

createRoot(rootEl).render(
  <StrictMode>
    {isToastView ? <ToastPopup /> : <App />}
  </StrictMode>,
);
