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
  // The host now registers commands and HTTP routes in separate crates.
  expect(read('../src-tauri/Cargo.toml')).not.toMatch(/tauri-plugin-http|maapetit-(telemetry|notification|aggregator|update)/);
  expect(read('../src-tauri/src/commands/mod.rs')).not.toMatch(/telemetry_init|download_file|send_external_notifications|aggregator_fetch|wx_start|qq_bind_start/);
  const web = read('../src-tauri/crates/maapetit-web/src/lib.rs');
  expect(web).not.toMatch(/UdpSocket|\/(updates|notifications|aggregator)\b/);
  const server = read('../src-tauri/crates/maapetit-web/src/server.rs');
  expect(server).toContain('let ip = Ipv4Addr::LOCALHOST;');
  expect(server).not.toMatch(/Ipv4Addr::UNSPECIFIED|Ipv6Addr::UNSPECIFIED/);
  expect(read('../src-tauri/crates/maapetit-maa/src/mxu_actions.rs')).not.toContain('MXU_WEBHOOK_ACTION');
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
