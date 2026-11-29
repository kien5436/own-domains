import { useEffect, useRef, useState } from 'react';
import { BookOpen, Info, LayoutDashboard, Play, Power, Settings as SettingsIcon, Square, Stethoscope } from 'lucide-react';
import { DomainForm } from '../features/domains/DomainForm';
import { DomainTable } from '../features/domains/DomainTable';
import logoDarkUrl from '../../../crates/own-domains-desktop/icons/icon.png';
import logoLightUrl from '../assets/logo-light.png';
import { DeviceInstructions } from '../features/setup/DeviceInstructions';
import { AboutPage } from '../features/about/AboutPage';
import { NetworkSettingsEditor } from '../features/setup/NetworkSettingsEditor';
import { Notifications } from '../features/notifications/Notifications';
import { ThemeSelector } from '../features/theme/ThemeSelector';
import { StatusPanel } from '../features/status/StatusPanel';
import { Shell } from './Shell';
import { useRuntime } from '../features/runtime/use-runtime';
import { useTheme } from '../features/theme/use-theme';
import type { RuntimeStore } from '../features/runtime/runtime-store';
import { errorMessage, isRoutingActive, type RuntimeStatus } from '../lib/native-protocol';

export function NativeApp({ store, onStart, onStop, onQuit, onError, onShowAbout, onRoutingChanged, onSyncTray, onAutostartSet }: { store: RuntimeStore; onStart: () => Promise<void>; onStop: () => Promise<void>; onQuit: () => Promise<void>; onError?: (handler: (error: unknown) => void) => Promise<() => void>; onShowAbout?: (handler: () => void) => Promise<() => void>; onRoutingChanged?: (handler: (status: RuntimeStatus) => void) => Promise<() => void>; onSyncTray?: (status: RuntimeStatus) => Promise<void>; onAutostartSet?: (enabled: boolean) => Promise<void> }) {
  const state = useRuntime(store);
  const { resolved } = useTheme();
  const logoUrl = 'dark' === resolved ? logoDarkUrl : logoLightUrl;
  const [actionError, setActionError] = useState('');
  const [section, setSection] = useState('dashboard');

  useEffect(() => {
    let disposed = false;
    let errorCleanup: (() => void) | undefined;
    let aboutCleanup: (() => void) | undefined;
    let routingCleanup: (() => void) | undefined;

    void onError?.((error) => { if (!disposed) setActionError(errorMessage(error)); }).then((unlisten) => { if (disposed) unlisten(); else errorCleanup = unlisten; }).catch((error) => { if (!disposed) setActionError(errorMessage(error)); });

    void onShowAbout?.(() => { if (!disposed) setSection('about'); }).then((unlisten) => { if (disposed) unlisten(); else aboutCleanup = unlisten; }).catch((error) => { if (!disposed) setActionError(errorMessage(error)); });

    // Tray toggles bypass the dashboard buttons, so the store follows them here:
    // routing back on reconnects, routing off disconnects quietly.
    void onRoutingChanged?.((status) => { if (!disposed) void (isRoutingActive(status) ? store.connect() : store.disconnect()); }).then((unlisten) => { if (disposed) unlisten(); else routingCleanup = unlisten; }).catch((error) => { if (!disposed) setActionError(errorMessage(error)); });

    return () => { disposed = true; errorCleanup?.(); aboutCleanup?.(); routingCleanup?.() };
  }, [onError, onShowAbout, onRoutingChanged, store]);
  const [acting, setActing] = useState(false);
  const [dismissed, setDismissed] = useState<string[]>([]);
  const snapshot = state.snapshot;
  const revision = snapshot?.settings.revision ?? 0;
  const busy = state.busy || acting || state.connection !== 'connected';
  const canStop = state.connection === 'connected' && snapshot !== null && snapshot.runtimeStatus !== 'stopped';

  // The tray cannot see CLI start/stop (it bypasses the desktop app), so the
  // store pushes its converged status there whenever it changes. The backend
  // ignores repeats, so this stays quiet on re-renders.
  const syncedTray = useRef<RuntimeStatus | null>(null);

  useEffect(() => {
    // A retained snapshot plus a dead connection means the daemon went away
    // (CLI stop); until the first snapshot the tray already shows Start.
    const status = 'connected' === state.connection && null !== snapshot
      ? snapshot.runtimeStatus
      : (null !== syncedTray.current && 'disconnected' === state.connection ? 'stopped' : null);

    if (null === status || status === syncedTray.current) return;
    syncedTray.current = status;
    void onSyncTray?.(status).catch(() => { syncedTray.current = null });
  }, [snapshot, state.connection, onSyncTray]);

  async function action(operation: () => Promise<void>) {
    setActionError(''); setActing(true);

    try { await operation(); await store.connect() }
    catch (error) { setActionError(errorMessage(error)) }
    finally { setActing(false) }
  }

  async function startRouting() {
    setActionError(''); setActing(true);
    let startError: unknown;

    try {
      try { await onStart() }
      catch (error) { startError = error }

      // The daemon may be running even when start reported a runtime failure.
      // Reconnect so the user sees the current diagnostics instead of a stale disconnect.
      await store.connect();

      // A slow start can time out after the daemon has already applied the
      // configuration. Keep the warning only when the runtime is still unhealthy.
      if (startError && store.getSnapshot().snapshot?.runtimeStatus !== 'running') {
        setActionError(errorMessage(startError));
      }
    }
    catch (error) {
      setActionError(errorMessage(error));
    }
    finally {
      setActing(false);
    }
  }

  async function stopRouting() {
    setActionError(''); setActing(true);

    try {
      await onStop();
      // Stopping removes the daemon socket, so frontend cleanup may fail after routing stops.
      await store.disconnect().catch(() => undefined);
    }
    catch (error) {
      setActionError(errorMessage(error));
    }
    finally {
      setActing(false);
    }
  }

  return <>
    <Notifications notices={notices()} onDismiss={(id) => setDismissed((current) => [...current, id])} />
    <Shell active={section} onSelect={setSection} sections={SECTIONS}>
      {(id) => 'dashboard' === id ? dashboard() : 'settings' === id ? settings() : 'guide' === id ? guide() : 'about' === id ? <AboutPage /> : diagnostic()}
    </Shell>
  </>;

  function notices() {
    const all = [
      '' !== actionError && { id: `action:${actionError}`, message: actionError },
      null !== state.error && '' !== state.error && { id: `connection:${state.error}`, message: state.error },
    ];

    return all.filter((notice): notice is { id: string; message: string } => false !== notice && !dismissed.includes(notice.id));
  }

  function dashboard() {
    return <>
      <header className="mb-8 flex items-center gap-3"><img alt="Own Domains" className="h-10 w-10 rounded-xl" src={logoUrl} /><h1 className="text-2xl font-bold tracking-tight text-slate-950 sm:text-3xl dark:text-white">Local websites, memorable names.</h1></header>
      <div className="mb-6 flex flex-wrap items-center gap-3">{canStop
        ? <button aria-label="Stop routing" className="flex items-center gap-2 rounded-lg bg-primary px-4 py-2 font-semibold text-white hover:bg-primary-dark disabled:opacity-50" disabled={acting} onClick={() => void stopRouting()} type="button"><Square aria-hidden="true" size={16} />Stop</button>
        : <button aria-label="Start routing" className="flex items-center gap-2 rounded-lg bg-primary px-4 py-2 font-semibold text-white hover:bg-primary-dark disabled:opacity-50" disabled={acting} onClick={() => void startRouting()} type="button"><Play aria-hidden="true" size={16} />Start</button>}
      <button aria-label="Quit" className="flex items-center gap-2 rounded-lg border border-slate-300 px-4 py-2 font-semibold text-slate-600 hover:bg-slate-100 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800" disabled={acting} onClick={() => void action(onQuit)} title="Quit" type="button"><Power aria-hidden="true" size={16} />Quit</button></div>
      <div className="grid items-start gap-6">
        <section className="rounded-2xl border border-slate-200 bg-white p-5 shadow-sm dark:border-slate-700 dark:bg-slate-900"><h2 className="mb-3 text-lg font-semibold">Register a domain</h2><DomainForm busy={busy} isTaken={(hostname) => snapshot?.settings.mappings.some((mapping) => mapping.hostname === hostname) ?? false} onSubmit={(input) => store.mutate({ type: 'create', payload: { input, expected_revision: revision } })} /></section>
        <section className="rounded-2xl border border-slate-200 bg-white p-5 shadow-sm dark:border-slate-700 dark:bg-slate-900"><h2 className="mb-3 text-lg font-semibold">Your domains</h2>{snapshot
          ? <DomainTable busy={busy} mappings={snapshot.settings.mappings}
            onRemove={(mapping) => store.mutate({ type: 'remove', payload: { id: mapping.id, expected_revision: revision } })}
            onSetTls={(mapping) => store.mutate({ type: 'update', payload: { id: mapping.id, patch: { tls: !mapping.tls }, expected_revision: revision } })}
            onToggle={(mapping) => store.mutate({ type: 'update', payload: { id: mapping.id, patch: { enabled: !mapping.enabled }, expected_revision: revision } })}
            onUpdatePort={(mapping, upstreamPort) => store.mutate({ type: 'update', payload: { id: mapping.id, patch: { upstreamPort }, expected_revision: revision } })} />
          : 'disconnected' === state.connection ? <p>Routing is stopped. Press Start to load your domains.</p> : <p>Connecting to daemon…</p>}</section>
      </div>
    </>;
  }

  function settings() {
    if (!snapshot) return <p>Connecting to daemon…</p>;

    return <div className="grid items-start gap-6">
      <section className="rounded-2xl border border-slate-200 bg-white p-5 shadow-sm dark:border-slate-700 dark:bg-slate-900"><h2 className="mb-3 text-lg font-semibold">Network settings</h2><NetworkSettingsEditor busy={busy} initial={snapshot.settings} key={revision} onSave={(network) => store.mutate({ type: 'updateNetwork', payload: { lan_address: network.lanAddress, upstream_dns: network.upstreamDns, expected_revision: network.revision } })} /></section>
      <section className="rounded-2xl border border-slate-200 bg-white p-5 shadow-sm dark:border-slate-700 dark:bg-slate-900"><h2 className="mb-3 text-lg font-semibold">Startup</h2><AutostartToggle busy={busy} enabled={snapshot.settings.launchOnLogin ?? false} revision={revision} /></section>
      <section className="rounded-2xl border border-slate-200 bg-white p-5 shadow-sm dark:border-slate-700 dark:bg-slate-900"><h2 className="mb-3 text-lg font-semibold">Appearance</h2><ThemeSelector /></section>
    </div>;
  }

  function AutostartToggle({ busy: toggleBusy, enabled, revision: toggleRevision }: { busy: boolean; enabled: boolean; revision: number }) {
    async function toggle() {
      setActionError('');
      const next = !enabled;

      try {
        // Daemon first: a stale revision surfaces before the OS login item changes.
        await store.mutate({ type: 'updateAutostart', payload: { enabled: next, expected_revision: toggleRevision } });
        await onAutostartSet?.(next);
      }
      catch (error) {
        setActionError(errorMessage(error));
      }
    }

    return <div className="flex items-center justify-between gap-3">
      <span className="text-sm text-slate-600 dark:text-slate-300" id="autostart-label">Launch at login, minimized to the tray.</span>
      <button aria-checked={enabled} aria-labelledby="autostart-label" className="relative h-6 w-11 shrink-0 rounded-full bg-slate-300 transition-colors aria-checked:bg-primary dark:bg-slate-700" disabled={toggleBusy || !onAutostartSet} onClick={() => void toggle()} role="switch" type="button">
        <span className={`absolute top-0.5 h-5 w-5 rounded-full bg-white shadow transition-all ${enabled ? 'left-[22px]' : 'left-0.5'}`} />
      </button>
    </div>;
  }

  function guide() {
    return <DeviceInstructions lanAddress={snapshot?.settings.lanAddress ?? ''} />;
  }

  function diagnostic() {
    if (!snapshot) return <p>Connecting to daemon…</p>;

    return <StatusPanel appliedRevision={snapshot.appliedRevision} desiredRevision={snapshot.desiredRevision} diagnostics={snapshot.diagnostics} disabled={state.connection !== 'connected'} onRunDoctor={() => store.mutate({ type: 'doctor' })} runtimeStatus={snapshot.runtimeStatus} />;
  }
}

const SECTIONS = [
  { id: 'dashboard', label: 'Dashboard', Icon: LayoutDashboard },
  { id: 'settings', label: 'Settings', Icon: SettingsIcon },
  { id: 'guide', label: 'User guide', Icon: BookOpen },
  { id: 'diagnostic', label: 'Diagnostic', Icon: Stethoscope },
  { id: 'about', label: 'About', Icon: Info },
];
