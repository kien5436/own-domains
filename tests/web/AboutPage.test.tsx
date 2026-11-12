// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';

import { AboutPage } from '../../src/web/features/about/AboutPage';
import { NativeApp } from '../../src/web/app/NativeApp';
import { RuntimeStore } from '../../src/web/features/runtime/runtime-store';
import type { NativeClient } from '../../src/web/lib/native-client';
import type { StateSnapshot } from '../../src/web/lib/native-protocol';

describe('AboutPage', () => {
  it('shows app name, version, author, and home page', () => {
    render(<AboutPage />);

    expect(screen.getByRole('heading', { name: 'Own Domains' })).toBeInTheDocument();
    expect(screen.getByText('0.1.0')).toBeInTheDocument();
    expect(screen.getByText(/Phạm Trung Kiên/)).toBeInTheDocument();

    const home = screen.getByRole('link', { name: /github/i });

    expect(home).toHaveAttribute('href', 'https://github.com/kien5436/own-domains');
  });

  it('opens from the About nav item', async () => {
    const state: StateSnapshot = { settings: { schemaVersion: 1, revision: 0, lanAddress: '', upstreamDns: ['1.1.1.1'], mappings: [] }, runtimeStatus: 'stopped', desiredRevision: 0, appliedRevision: 0, diagnostics: [], latestEventSequence: 0 };
    const client: NativeClient = {
      subscribe: async () => async () => {},
      request: async (command) => {
        if (command.type !== 'snapshot') throw new Error(`Unexpected command: ${command.type}`);

        return { type: 'snapshot', payload: structuredClone(state) };
      },
    };
    const store = new RuntimeStore(client);
    const user = userEvent.setup();
    const view = render(<NativeApp store={store} onStart={async () => {}} onStop={async () => {}} onQuit={async () => {}} />);

    await user.click(await screen.findByRole('button', { name: 'About' }));

    expect(await screen.findByRole('heading', { name: 'Own Domains' })).toBeInTheDocument();
    expect(screen.getByText('0.1.0')).toBeInTheDocument();
    view.unmount();
  });

  it('switches to About when the native menu requests it', async () => {
    const state: StateSnapshot = { settings: { schemaVersion: 1, revision: 0, lanAddress: '', upstreamDns: ['1.1.1.1'], mappings: [] }, runtimeStatus: 'stopped', desiredRevision: 0, appliedRevision: 0, diagnostics: [], latestEventSequence: 0 };
    const client: NativeClient = {
      subscribe: async () => async () => {},
      request: async (command) => {
        if (command.type !== 'snapshot') throw new Error(`Unexpected command: ${command.type}`);

        return { type: 'snapshot', payload: structuredClone(state) };
      },
    };
    const store = new RuntimeStore(client);
    let showAbout!: () => void;
    const view = render(<NativeApp store={store} onStart={async () => {}} onStop={async () => {}} onQuit={async () => {}} onShowAbout={async (handler) => {
      showAbout = handler;

      return () => {};
    }} />);

    await screen.findByRole('button', { name: 'Start routing' });

    showAbout();

    expect(await screen.findByRole('heading', { name: 'Own Domains' })).toBeInTheDocument();
    view.unmount();
  });
});
