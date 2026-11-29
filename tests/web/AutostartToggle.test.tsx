// @vitest-environment jsdom
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { NativeApp } from '../../src/web/app/NativeApp';
import { RuntimeStore } from '../../src/web/features/runtime/runtime-store';
import type { NativeClient } from '../../src/web/lib/native-client';
import type { StateSnapshot } from '../../src/web/lib/native-protocol';

function snapshotWith(launchOnLogin: boolean): StateSnapshot {
  return {
    settings: { schemaVersion: 1, revision: 4, lanAddress: '192.168.1.20', upstreamDns: ['1.1.1.1'], mappings: [], launchOnLogin },
    runtimeStatus: 'running',
    desiredRevision: 4,
    appliedRevision: 4,
    diagnostics: [],
    latestEventSequence: 0,
  };
}

it('toggles launch at login through the daemon and the OS login item', async () => {
  let state = snapshotWith(false);
  const request = vi.fn<NativeClient['request']>(async (command) => {
    if (command.type === 'snapshot') return { type: 'snapshot', payload: structuredClone(state) };

    if (command.type === 'updateAutostart') {
      state = { ...state, settings: { ...state.settings, launchOnLogin: command.payload.enabled, revision: 5 }, desiredRevision: 5, latestEventSequence: 1 };

      return { type: 'mutation', payload: { settings: structuredClone(state.settings), apply: null } };
    }

    throw new Error(`Unexpected command: ${command.type}`);
  });
  const client: NativeClient = { subscribe: async () => async () => {}, request };
  const onAutostartSet = vi.fn(async () => {});
  const store = new RuntimeStore(client);
  const user = userEvent.setup();
  const view = render(<NativeApp store={store} onStart={async () => {}} onStop={async () => {}} onQuit={async () => {}} onAutostartSet={onAutostartSet} />);

  await screen.findByRole('button', { name: 'Stop routing' });
  await user.click(screen.getByRole('button', { name: 'Settings' }));
  const toggle = await screen.findByRole('switch', { name: /launch at login/i });

  expect(toggle).toHaveAttribute('aria-checked', 'false');
  await user.click(toggle);

  await waitFor(() => expect(request).toHaveBeenCalledWith({ type: 'updateAutostart', payload: { enabled: true, expected_revision: 4 } }));
  expect(onAutostartSet).toHaveBeenCalledWith(true);
  await waitFor(() => expect(screen.getByRole('switch', { name: /launch at login/i })).toHaveAttribute('aria-checked', 'true'));
  view.unmount();
});

it('shows an error when the OS login item cannot be updated', async () => {
  const state = snapshotWith(true);
  const client: NativeClient = {
    subscribe: async () => async () => {},
    request: async (command) => {
      if (command.type === 'snapshot') return { type: 'snapshot', payload: structuredClone(state) };
      if (command.type === 'updateAutostart') return { type: 'mutation', payload: { settings: structuredClone(state.settings), apply: null } };
      throw new Error(`Unexpected command: ${command.type}`);
    },
  };
  const store = new RuntimeStore(client);
  const user = userEvent.setup();
  const view = render(<NativeApp store={store} onStart={async () => {}} onStop={async () => {}} onQuit={async () => {}} onAutostartSet={async () => { throw new Error('OS login item unavailable') }} />);

  await screen.findByRole('button', { name: 'Stop routing' });
  await user.click(screen.getByRole('button', { name: 'Settings' }));
  await user.click(await screen.findByRole('switch', { name: /launch at login/i }));
  await screen.findByText('OS login item unavailable');
  view.unmount();
});
