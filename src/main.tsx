import React from 'react';
import ReactDOM from 'react-dom/client';
import App from './App.tsx';
import './styles/base.css';
import './styles/app.css';
import './styles/chat.css';

async function start() {
  // Dev only: run the UI in a browser against a pretend backend.
  // `import.meta.env.DEV` is false in builds, so none of it is bundled.
  if (import.meta.env.DEV && import.meta.env.VITE_FAKE_BACKEND === '1') {
    const { installFakeBackend } = await import('./dev/fakeBackend.ts');
    installFakeBackend();
  }
  ReactDOM.createRoot(document.getElementById('root')!).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  );
}

void start();
