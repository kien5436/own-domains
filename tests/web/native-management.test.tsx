// @vitest-environment jsdom
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { NativeApp } from '../../src/web/app/NativeApp';
import { RuntimeStore } from '../../src/web/features/runtime/runtime-store';
import type { NativeClient } from '../../src/web/lib/native-client';
import type { EventEnvelope, RuntimeStatus, StateSnapshot } from '../../src/web/lib/native-protocol';

it('manages domains and network through IPC without HTTP and shows stopped truthfully', async () => {
  const fetch = vi.spyOn(globalThis, 'fetch').mockRejectedValue(new Error('Native management must not use HTTP'));
  let state: StateSnapshot = { settings: { schemaVersion: 1, revision: 0, lanAddress: '', upstreamDns: ['1.1.1.1'], mappings: [] }, runtimeStatus: 'stopped', desiredRevision: 0, appliedRevision: 0, diagnostics: [], latestEventSequence: 0 };
  let emit!: (event: EventEnvelope) => void;
  const client: NativeClient = {
    subscribe: async (_after, onEvent) => {
      emit = onEvent;

      return async () => {};
    },
    request: vi.fn<NativeClient['request']>(async (command) => {
      if (command.type === 'snapshot') return { type: 'snapshot', payload: structuredClone(state) };
      if (command.type === 'create') state.settings.mappings.push({ ...command.payload.input, id: 'one' });
      if (command.type === 'update') Object.assign(state.settings.mappings[0], command.payload.patch);
      if (command.type === 'remove') state.settings.mappings = [];

      if (command.type === 'updateNetwork') { state.settings.lanAddress = command.payload.lan_address; state.settings.upstreamDns = command.payload.upstream_dns }

      state.settings.revision++; state.desiredRevision++; state.latestEventSequence++;
      const apply = command.type === 'updateNetwork' ? { desiredRevision: state.desiredRevision, appliedRevision: state.appliedRevision, status: 'error' as const, message: 'reload failed' } : null;

      if (apply) state.runtimeStatus = 'degraded';

      return { type: 'mutation', payload: { settings: structuredClone(state.settings), apply } };
    }),
  };
  const user = userEvent.setup(); const store = new RuntimeStore(client);
  const view = render(<NativeApp store={store} onStart={async () => { throw new Error('Runtime unavailable') }} onStop={async () => {}} onQuit={async () => {}} />);

  await screen.findByText('No domains registered yet.');
  expect(screen.getByRole('button', { name: 'Start routing' })).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Start routing' })).toBeEnabled();
  expect(screen.queryByRole('button', { name: 'Stop routing' })).not.toBeInTheDocument();
  expect(screen.queryByText(/Configuration applied/)).not.toBeInTheDocument();
  await user.type(screen.getByLabelText('Search domains'), 'shop'); await user.click(screen.getByRole('button', { name: 'Register domain' }));
  await screen.findByText('shop.own');
  await user.click(screen.getByRole('switch', { name: 'Enable shop.own' }));
  expect(screen.getByRole('switch', { name: 'Enable shop.own' })).toHaveAttribute('aria-checked', 'false');
  await user.click(screen.getByRole('switch', { name: 'HTTPS for shop.own' }));
  await screen.findByText('127.0.0.1:3000');
  await user.click(screen.getByRole('button', { name: 'Edit shop.own' }));
  await user.clear(screen.getByLabelText('Upstream port for shop.own'));
  await user.type(screen.getByLabelText('Upstream port for shop.own'), '4000');
  await user.click(screen.getByRole('button', { name: 'Save' }));
  await screen.findByText('127.0.0.1:4000');
  const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);

  await user.click(screen.getByRole('button', { name: 'Delete shop.own' }));
  expect(confirm).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Confirm delete' }));
  await screen.findByText('No domains registered yet.');
  confirm.mockRestore();
  await user.click(screen.getByRole('button', { name: 'Settings' }));
  await user.type(screen.getByLabelText('Mac LAN IPv4'), '192.168.1.20'); await user.click(screen.getByRole('button', { name: 'Save network settings' }));
  await waitFor(() => expect(state.settings.lanAddress).toBe('192.168.1.20'));
  await user.click(screen.getByRole('button', { name: 'Dashboard' }));
  await screen.findByRole('button', { name: 'Stop routing' });
  expect(screen.getByRole('button', { name: 'Stop routing' })).toBeEnabled();
  await user.click(screen.getByRole('button', { name: 'Diagnostic' }));
  expect(screen.getByText(/pending: desired 6, applied 0/)).toBeInTheDocument();
  expect(screen.getByRole('alert')).toHaveTextContent('reload failed');
  state = { ...state, settings: { ...state.settings, revision: 9, mappings: [{ id: 'cli', hostname: 'cli.own', upstreamPort: 8080, enabled: true, tls: false }] }, desiredRevision: 9, latestEventSequence: 9 };
  emit({ protocolVersion: 3, sequence: 9, event: { type: 'settingsChanged', payload: { revision: 9 } } });
  await user.click(screen.getByRole('button', { name: 'Dashboard' }));
  await screen.findByText('cli.own'); expect(screen.queryByText(/Revision/)).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Stop routing' }));
  await screen.findByRole('button', { name: 'Start routing' });
  await user.click(screen.getByRole('button', { name: 'Start routing' }));
  await screen.findByText('Runtime unavailable');
  expect(fetch).not.toHaveBeenCalled(); view.unmount(); fetch.mockRestore();
});

it('stops routing through the desktop lifecycle command without quitting', async () => {
  const state: StateSnapshot = { settings: { schemaVersion: 1, revision: 2, lanAddress: '192.168.1.20', upstreamDns: ['1.1.1.1'], mappings: [] }, runtimeStatus: 'running', desiredRevision: 2, appliedRevision: 2, diagnostics: [], latestEventSequence: 0 };
  const client: NativeClient = {
    subscribe: async () => async () => {},
    request: vi.fn<NativeClient['request']>(async (command) => {
      if (command.type !== 'snapshot') throw new Error(`Unexpected command: ${command.type}`);

      return { type: 'snapshot', payload: structuredClone(state) };
    }),
  };
  const onStop = vi.fn(async () => {});
  const onQuit = vi.fn(async () => {});
  const user = userEvent.setup();
  const store = new RuntimeStore(client);
  const view = render(<NativeApp store={store} onStart={async () => {}} onStop={onStop} onQuit={onQuit} />);

  await screen.findByRole('button', { name: 'Stop routing' });
  await user.click(screen.getByRole('button', { name: 'Stop routing' }));

  expect(onStop).toHaveBeenCalledOnce();
  expect(onQuit).not.toHaveBeenCalled();
  expect(await screen.findByRole('button', { name: 'Start routing' })).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Start routing' })).toBeEnabled();
  expect(screen.queryByRole('button', { name: 'Stop routing' })).not.toBeInTheDocument();
  view.unmount();
});

it('stops routing while degraded without quitting', async () => {
  const state: StateSnapshot = {
    settings: { schemaVersion: 1, revision: 4, lanAddress: '192.168.1.20', upstreamDns: ['1.1.1.1'], mappings: [] },
    runtimeStatus: 'degraded',
    desiredRevision: 4,
    appliedRevision: 3,
    diagnostics: [{ code: 'injectedCandidateFailure', status: 'error', message: 'The previous route remains active.' }],
    latestEventSequence: 4,
  };
  const client: NativeClient = {
    subscribe: async () => async () => {},
    request: vi.fn<NativeClient['request']>(async (command) => {
      if (command.type !== 'snapshot') throw new Error(`Unexpected command: ${command.type}`);

      return { type: 'snapshot', payload: structuredClone(state) };
    }),
  };
  const onStop = vi.fn(async () => {});
  const onQuit = vi.fn(async () => {});
  const user = userEvent.setup();
  const store = new RuntimeStore(client);
  const view = render(<NativeApp store={store} onStart={async () => {}} onStop={onStop} onQuit={onQuit} />);

  await screen.findByRole('button', { name: 'Stop routing' });
  expect(screen.getByRole('button', { name: 'Stop routing' })).toBeEnabled();
  await user.click(screen.getByRole('button', { name: 'Stop routing' }));

  expect(onStop).toHaveBeenCalledOnce();
  expect(onQuit).not.toHaveBeenCalled();
  expect(await screen.findByRole('button', { name: 'Start routing' })).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Start routing' })).toBeEnabled();
  expect(screen.queryByRole('button', { name: 'Stop routing' })).not.toBeInTheDocument();
  view.unmount();
});

it('clears a slow Start error when the reconnected runtime is running', async () => {
  const state: StateSnapshot = { settings: { schemaVersion: 1, revision: 2, lanAddress: '192.168.1.20', upstreamDns: ['1.1.1.1'], mappings: [] }, runtimeStatus: 'running', desiredRevision: 2, appliedRevision: 2, diagnostics: [], latestEventSequence: 0 };
  const client: NativeClient = {
    subscribe: async () => async () => {},
    request: vi.fn<NativeClient['request']>(async (command) => {
      if (command.type !== 'snapshot') throw new Error(`Unexpected command: ${command.type}`);

      return { type: 'snapshot', payload: structuredClone(state) };
    }),
  };
  const onStart = vi.fn(async () => { throw new Error('Resource temporarily unavailable (os error 35)') });
  const user = userEvent.setup();
  const store = new RuntimeStore(client);
  const view = render(<NativeApp store={store} onStart={onStart} onStop={async () => {}} onQuit={async () => {}} />);

  await screen.findByRole('button', { name: 'Stop routing' });
  await user.click(screen.getByRole('button', { name: 'Stop routing' }));
  await screen.findByRole('button', { name: 'Start routing' });
  await user.click(screen.getByRole('button', { name: 'Start routing' }));

  await waitFor(() => expect(screen.queryByRole('alert')).not.toBeInTheDocument());
  expect(screen.getByRole('button', { name: 'Stop routing' })).toBeEnabled();
  view.unmount();
});

it('reconnects after a failed Start following Stop', async () => {
  let state: StateSnapshot = { settings: { schemaVersion: 1, revision: 2, lanAddress: '192.168.1.20', upstreamDns: ['1.1.1.1'], mappings: [] }, runtimeStatus: 'running', desiredRevision: 2, appliedRevision: 2, diagnostics: [], latestEventSequence: 0 };
  const subscribe = vi.fn(async () => async () => {});
  const client: NativeClient = {
    subscribe,
    request: vi.fn<NativeClient['request']>(async (command) => {
      if (command.type !== 'snapshot') throw new Error(`Unexpected command: ${command.type}`);

      return { type: 'snapshot', payload: structuredClone(state) };
    }),
  };
  const onStart = vi.fn(async () => {
    state = { ...state, runtimeStatus: 'error', diagnostics: [{ code: 'setupMissing', status: 'error', message: 'Own Domains host setup is missing.', remedy: 'Run privileged setup.' }] };
    throw new Error('setupMissing: Own Domains host setup is missing.');
  });
  const user = userEvent.setup();
  const store = new RuntimeStore(client);
  const view = render(<NativeApp store={store} onStart={onStart} onStop={async () => {}} onQuit={async () => {}} />);

  await screen.findByRole('button', { name: 'Stop routing' });
  await user.click(screen.getByRole('button', { name: 'Stop routing' }));
  await screen.findByRole('button', { name: 'Start routing' });
  expect(subscribe).toHaveBeenCalledOnce();

  await user.click(screen.getByRole('button', { name: 'Start routing' }));

  await screen.findByRole('button', { name: 'Stop routing' });
  expect(subscribe).toHaveBeenCalledTimes(2);
  expect(screen.getByRole('button', { name: 'Stop routing' })).toBeEnabled();
  expect(screen.getByRole('alert')).toHaveTextContent('setupMissing');
  view.unmount();
});

it('does not relabel Register while an unrelated action is running', async () => {
  const state: StateSnapshot = { settings: { schemaVersion: 1, revision: 0, lanAddress: '', upstreamDns: ['1.1.1.1'], mappings: [] }, runtimeStatus: 'stopped', desiredRevision: 0, appliedRevision: 0, diagnostics: [], latestEventSequence: 0 };
  let releaseStart!: () => void;
  const onStart = vi.fn(() => new Promise<void>((resolve) => { releaseStart = resolve }));
  const client: NativeClient = {
    subscribe: async () => async () => {},
    request: vi.fn<NativeClient['request']>(async (command) => {
      if (command.type !== 'snapshot') throw new Error(`Unexpected command: ${command.type}`);

      return { type: 'snapshot', payload: structuredClone(state) };
    }),
  };
  const user = userEvent.setup();
  const store = new RuntimeStore(client);
  const view = render(<NativeApp store={store} onStart={onStart} onStop={async () => {}} onQuit={async () => {}} />);

  await screen.findByRole('button', { name: 'Start routing' });
  await user.type(screen.getByLabelText('Search domains'), 'shop');
  await user.click(screen.getByRole('button', { name: 'Start routing' }));

  expect(screen.getByRole('button', { name: 'Register domain' })).toBeDisabled();
  expect(screen.queryByRole('button', { name: 'Registering…' })).not.toBeInTheDocument();

  releaseStart();
  await waitFor(() => expect(screen.getByRole('button', { name: 'Register domain' })).toBeEnabled());
  view.unmount();
});

it('saves a LAN address change without asking for privileged setup', async () => {
  const state: StateSnapshot = {
    settings: { schemaVersion: 1, revision: 3, lanAddress: '192.168.1.20', upstreamDns: ['1.1.1.1'], mappings: [] },
    runtimeStatus: 'running',
    desiredRevision: 3,
    appliedRevision: 3,
    diagnostics: [],
    latestEventSequence: 0,
  };
  const request = vi.fn<NativeClient['request']>(async (command) => {
    if (command.type === 'snapshot') return { type: 'snapshot', payload: structuredClone(state) };

    if (command.type === 'updateNetwork') {
      state.settings = { ...state.settings, lanAddress: command.payload.lan_address, revision: 4 };
      state.desiredRevision = 4;
      state.appliedRevision = 4;
      state.latestEventSequence = 1;

      return {
        type: 'mutation',
        payload: {
          settings: structuredClone(state.settings),
          apply: { desiredRevision: 4, appliedRevision: 4, status: 'applied' as const },
        },
      };
    }

    throw new Error(`Unexpected command: ${command.type}`);
  });
  const client: NativeClient = { subscribe: async () => async () => {}, request };
  const user = userEvent.setup();
  const store = new RuntimeStore(client);
  const view = render(<NativeApp store={store} onStart={async () => {}} onStop={async () => {}} onQuit={async () => {}} />);

  await screen.findByRole('button', { name: 'Stop routing' });
  await user.click(screen.getByRole('button', { name: 'Settings' }));
  const input = screen.getByLabelText('Mac LAN IPv4');

  await user.clear(input);
  await user.type(input, '192.168.1.21');
  await user.click(screen.getByRole('button', { name: 'Save network settings' }));

  await waitFor(() => expect(screen.getByLabelText('Mac LAN IPv4')).toHaveValue('192.168.1.21'));
  expect(request).toHaveBeenCalledWith(expect.objectContaining({
    type: 'updateNetwork',
    payload: { lan_address: '192.168.1.21', upstream_dns: ['1.1.1.1'], expected_revision: 3 },
  }));
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  expect(screen.queryByText(/setupRequired|privileged setup/i)).not.toBeInTheDocument();
  view.unmount();
});

it('follows tray routing toggles by reconnecting or disconnecting the store', async () => {
  const state: StateSnapshot = { settings: { schemaVersion: 1, revision: 2, lanAddress: '192.168.1.20', upstreamDns: ['1.1.1.1'], mappings: [] }, runtimeStatus: 'running', desiredRevision: 2, appliedRevision: 2, diagnostics: [], latestEventSequence: 0 };
  const client: NativeClient = {
    subscribe: async () => async () => {},
    request: vi.fn<NativeClient['request']>(async (command) => {
      if (command.type !== 'snapshot') throw new Error(`Unexpected command: ${command.type}`);

      return { type: 'snapshot', payload: structuredClone(state) };
    }),
  };
  let routingHandler!: (status: 'running' | 'stopped') => void;
  const store = new RuntimeStore(client);

  const onRoutingChanged = async (handler: (status: RuntimeStatus) => void) => {
    routingHandler = handler as (status: 'running' | 'stopped') => void;

    return () => {};
  };

  const view = render(<NativeApp store={store} onStart={async () => {}} onStop={async () => {}} onQuit={async () => {}} onRoutingChanged={onRoutingChanged} />);

  await screen.findByRole('button', { name: 'Stop routing' });
  routingHandler('stopped');
  await screen.findByRole('button', { name: 'Start routing' });
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  routingHandler('running');
  await screen.findByRole('button', { name: 'Stop routing' });
  view.unmount();
});

it('syncs the tray label whenever the routing status changes', async () => {
  let state: StateSnapshot = { settings: { schemaVersion: 1, revision: 2, lanAddress: '192.168.1.20', upstreamDns: ['1.1.1.1'], mappings: [] }, runtimeStatus: 'running', desiredRevision: 2, appliedRevision: 2, diagnostics: [], latestEventSequence: 2 };
  let emit!: (event: EventEnvelope) => void;

  const client: NativeClient = {
    subscribe: async (_after, onEvent) => {
      emit = onEvent;

      return async () => {};
    },
    request: vi.fn<NativeClient['request']>(async (command) => {
      if (command.type !== 'snapshot') throw new Error(`Unexpected command: ${command.type}`);

      return { type: 'snapshot', payload: structuredClone(state) };
    }),
  };
  const synced: RuntimeStatus[] = [];

  const onSyncTray = async (status: RuntimeStatus) => {
    synced.push(status);
  };

  const store = new RuntimeStore(client);
  const view = render(<NativeApp store={store} onStart={async () => {}} onStop={async () => {}} onQuit={async () => {}} onSyncTray={onSyncTray} />);

  await screen.findByRole('button', { name: 'Stop routing' });
  await waitFor(() => expect(synced).toEqual(['running']));
  state = { ...state, runtimeStatus: 'stopped', latestEventSequence: 3 };
  emit({ protocolVersion: 3, sequence: 3, event: { type: 'settingsChanged', payload: { revision: 2 } } });
  await screen.findByRole('button', { name: 'Start routing' });
  await waitFor(() => expect(synced).toEqual(['running', 'stopped']));
  view.unmount();
});

it('syncs stopped to the tray when the daemon connection drops with a stale snapshot', async () => {
  const state: StateSnapshot = { settings: { schemaVersion: 1, revision: 2, lanAddress: '192.168.1.20', upstreamDns: ['1.1.1.1'], mappings: [] }, runtimeStatus: 'running', desiredRevision: 2, appliedRevision: 2, diagnostics: [], latestEventSequence: 2 };
  let disconnect!: (error: unknown) => void;

  const client: NativeClient = {
    subscribe: async (_after, _onEvent, onDisconnect) => {
      disconnect = onDisconnect;

      return async () => {};
    },
    request: vi.fn<NativeClient['request']>(async (command) => {
      if (command.type !== 'snapshot') throw new Error(`Unexpected command: ${command.type}`);

      return { type: 'snapshot', payload: structuredClone(state) };
    }),
  };
  const synced: RuntimeStatus[] = [];

  const onSyncTray = async (status: RuntimeStatus) => {
    synced.push(status);
  };

  const store = new RuntimeStore(client);
  const view = render(<NativeApp store={store} onStart={async () => {}} onStop={async () => {}} onQuit={async () => {}} onSyncTray={onSyncTray} />);

  await screen.findByRole('button', { name: 'Stop routing' });
  await waitFor(() => expect(synced).toEqual(['running']));
  disconnect({ code: 'unavailable', message: 'daemon unavailable at /tmp/own.sock: No such file or directory (os error 2)' });
  await screen.findByRole('button', { name: 'Start routing' });
  await waitFor(() => expect(synced).toEqual(['running', 'stopped']));
  // The retained snapshot keeps the domain list visible while stopped.
  await screen.findByText('No domains registered yet.');
  expect(screen.queryByText(/Connecting to daemon/)).not.toBeInTheDocument();
  view.unmount();
});
