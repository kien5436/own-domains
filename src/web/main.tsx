import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';

import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { NativeApp } from './app/NativeApp';
import { RuntimeStore } from './features/runtime/runtime-store';
import { createNativeClient, listenDesktopErrors } from './lib/native-client';
import type { RuntimeStatus } from './lib/native-protocol';

import './styles/app.css';

// Single shell: the legacy browser/HTTP app is retired. Outside Tauri the
// store simply never connects and the shell renders its disconnected state.
const store = new RuntimeStore(createNativeClient());

createRoot(document.getElementById('root')!).render(<StrictMode><NativeApp onError={listenDesktopErrors} onShowAbout={(handler) => listen('show-about', handler)} onRoutingChanged={(handler) => listen<RuntimeStatus>('routing-changed', (event) => handler(event.payload))} onSyncTray={(status) => invoke('desktop_sync_tray', { status })} store={store} onStart={() => invoke('daemon_start')} onStop={() => invoke('daemon_stop')} onQuit={() => invoke('desktop_quit')} onAutostartSet={(enabled) => invoke('desktop_autostart_set', { enabled })} /></StrictMode>);
