import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { useTranslation } from 'react-i18next';
import { SwitchButton } from '@/components/FormControls';

type Status = { enabled: boolean; bound: boolean; minutes: number; last?: string };
type QR = { session: string; image: string };
const call = <T,>(action: string, fields = {}) =>
  invoke<T>('qq_private', { request: { action, ...fields } });
const button = 'rounded-lg border border-border px-3 py-2 text-sm hover:bg-bg-hover disabled:opacity-50';

export function QQPrivateSection() {
  const { t } = useTranslation();
  const [status, setStatus] = useState<Status>();
  const [minutes, setMinutes] = useState('');
  const [qr, setQR] = useState<QR>();
  const [scanned, setScanned] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [confirm, setConfirm] = useState(false);

  function apply(next: Status) {
    setStatus(next);
    setMinutes(String(next.minutes));
    setQR(undefined);
    setConfirm(false);
  }

  useEffect(() => {
    let active = true;
    call<Status>('status').then(s => { if (active) apply(s); })
      .catch(e => { if (active) setError(String(e)); });
    return () => { active = false; void call('cancel').catch(() => {}); };
  }, []);

  useEffect(() => {
    if (!qr) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        const result = await call<Status | { scanned: boolean }>('poll', { session: qr.session });
        if (!active) return;
        if ('bound' in result) { apply(result); return; }
        setScanned(result.scanned);
        timer = setTimeout(poll, 2500);
      } catch (e) {
        if (active) { setQR(undefined); setError(String(e)); }
      }
    };
    timer = setTimeout(poll, 2500);
    return () => { active = false; clearTimeout(timer); };
  }, [qr]);

  async function act(action: string, fields = {}) {
    setBusy(true);
    setError('');
    try {
      if (action === 'start') {
        setScanned(false);
        setQR(await call<QR>('start'));
      } else {
        apply(await call<Status>(action, fields));
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="space-y-4 text-text-primary">
      <h2 className="text-base font-bold">{t('qqPrivate.title')}</h2>
      <div className="mp-card">
        <div className="mp-set-row">
          <div className="mp-set-row-left">
            <div className="mp-set-row-label">{t('qqPrivate.enable')}</div>
            <p className="text-xs text-text-secondary">{t('qqPrivate.privacy')}</p>
          </div>
          {status && <SwitchButton ariaLabel={t('qqPrivate.enable')} value={status.enabled} disabled={busy}
            onChange={enabled => void act('configure', { enabled, minutes: status.minutes })} />}
        </div>
      </div>
      {status && <div className="mp-card p-4 space-y-3">
        <p className="text-sm font-semibold">{t(status.bound ? 'qqPrivate.bound' : 'qqPrivate.unbound')}</p>
        {status.enabled && !status.bound && (
          <>
            <p className="text-sm text-text-secondary">{t('qqPrivate.hint')}</p>
            {qr ? <div className="space-y-2">
              <img width="224" height="224" src={qr.image} alt={t('qqPrivate.bind')} />
              <p role="status">{t(scanned ? 'qqPrivate.scanned' : 'qqPrivate.wait')}</p>
              <button className={button} disabled={busy} onClick={() => void act('cancel')}>{t('qqPrivate.cancel')}</button>
            </div> : <button className={button} disabled={busy} onClick={() => void act('start')}>{t('qqPrivate.bind')}</button>}
          </>
        )}
        {status.bound && <>
          <div className="flex flex-wrap gap-2">
            {status.enabled && <button className={button} disabled={busy} onClick={() => void act('test')}>{t('qqPrivate.test')}</button>}
            <button className={button} disabled={busy} onClick={() => confirm ? void act('unbind') : setConfirm(true)}>
              {t(confirm ? 'qqPrivate.confirm' : 'qqPrivate.unbind')}
            </button>
            {confirm && <button className={button} onClick={() => setConfirm(false)}>{t('qqPrivate.cancel')}</button>}
          </div>
          {status.last && <p className="text-xs text-text-muted" role="status">{status.last}</p>}
        </>}
      </div>}
      {status?.enabled && !qr && <div className="mp-card p-4 space-y-3">
        <label className="flex flex-wrap items-center gap-3 text-sm">
          {t('qqPrivate.interval')}
          <input type="number" min={1} max={1440} value={minutes} onChange={e => setMinutes(e.target.value)}
            className="w-24 bg-bg-canvas border border-border rounded-lg p-2" />
          <button className={button} disabled={busy || !Number.isInteger(+minutes) || +minutes < 1 || +minutes > 1440 || +minutes === status.minutes}
            onClick={() => void act('configure', { enabled: true, minutes: +minutes })}>{t('qqPrivate.save')}</button>
        </label>
        <p className="text-xs text-text-secondary">{t('qqPrivate.fishing')}</p>
      </div>}
      {error && <p role="alert" className="text-sm text-red-500">{error}</p>}
    </section>
  );
}
