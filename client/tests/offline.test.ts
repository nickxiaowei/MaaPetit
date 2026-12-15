import { readFileSync } from 'node:fs';
import { expect, it, vi } from 'vitest';
import { dispatchExternalNotification } from '../src/utils/sendExternalNotification';

const read = (name: string) => readFileSync(new URL(name, import.meta.url), 'utf8');

it('ships without endpoints, update scheduling, upload or privileged HTTP commands', () => {
  const pi = JSON.parse(read('../../interface.json'));
  expect(pi.auto_update_ui).toBe(false);
  expect(pi.auto_update_maafw).toBe(false);
  expect(read('../src/services/aggregatorService.ts')).not.toMatch(/\bfetch\(|aggregator_fetch|aggregator_mutate|apiPost\(/);
  expect(read('../src/components/settings/FeedbackSection.tsx')).not.toMatch(/openUrl|feedbackUrl/);
  expect(read('../src-tauri/src/lib.rs')).not.toMatch(/wx_start|wx_restore|qq_bind_start|diagnostic_upload/);
  for (const key of ['telemetry', 'github', 'mirrorchyan_rid']) expect(pi).not.toHaveProperty(key);
  expect(read('../src/App.tsx')).not.toMatch(/silentUpdater|initTelemetry|tryAutoInstallUpdate|getPendingUpdateInfo/);
  expect(read('../src-tauri/src/lib.rs')).not.toMatch(/tauri_plugin_http|telemetry::|download_file|apply_full_update|start_web_server|send_external_notifications|aggregator_fetch/);
  expect(read('../src-tauri/capabilities/default.json')).not.toContain('http:');
  const csp = JSON.parse(read('../src-tauri/tauri.conf.json')).app.security.csp;
  expect(csp).toContain("connect-src 'self' ipc: http://ipc.localhost https://ipc.localhost;");
});

it('ignores external notification destinations from legacy configs', async () => {
  const fetcher = vi.spyOn(globalThis, 'fetch');
  try {
    await dispatchExternalNotification([{ type: 'webhook', url: 'https://example.invalid' }], 'title', 'text');
    expect(fetcher).not.toHaveBeenCalled();
  } finally {
    fetcher.mockRestore();
  }
});
