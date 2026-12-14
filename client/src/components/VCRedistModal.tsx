import { useTranslation } from 'react-i18next';

export function VCRedistModal({ show, onClose }: { show: boolean; onClose: () => void }) {
  const { t } = useTranslation();
  if (!show) return null;
  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50">
      <section role="alertdialog" aria-modal="true" aria-labelledby="runtime-title" className="mp-card p-6">
        <h2 id="runtime-title" className="mp-card-title">{t('vcredist.title')}</h2>
        <p className="my-4">{t('vcredist.offline', '请先离线安装 Microsoft Visual C++ 运行库，再重启应用。')}</p>
        <button type="button" onClick={onClose} className="mp-btn mp-btn-primary">{t('common.close')}</button>
      </section>
    </div>
  );
}
