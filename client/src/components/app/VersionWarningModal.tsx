import { useTranslation } from 'react-i18next';


interface VersionWarningModalProps {
  current: string;
  minimum: string;
  onClose: () => void;
}

export function VersionWarningModal({ current, minimum, onClose }: VersionWarningModalProps) {
  const { t } = useTranslation();

  return (
    <div
      role="status"
      aria-live="polite"
      className="shrink-0 min-h-[40px] px-4 sm:px-6 py-2 flex flex-wrap items-center justify-between gap-x-4 gap-y-1.5 border-b text-[13px] bg-bg-primary"
      style={{
        backgroundImage: 'linear-gradient(var(--mp-warn-btn-bg), var(--mp-warn-btn-bg))',
        borderColor: 'var(--mp-warn-btn-border)',
        color: 'var(--mp-warn-btn-text)',
      }}
    >
      <div className="flex items-start sm:items-center gap-2 min-w-0 flex-1 tabular-nums">
        <span className="w-2 h-2 rounded-full bg-warning shrink-0 mt-1.5 sm:mt-0" />
        <span className="leading-5 break-words">
          {t('versionWarning.message', {
            current,
            minimum,
          })}
        </span>
      </div>
      <div className="flex items-center gap-4 shrink-0">
        <button
          type="button"
          onClick={onClose}
          className="text-xs opacity-75 hover:opacity-100 transition-opacity whitespace-nowrap"
          style={{ color: 'var(--mp-warn-btn-text)' }}
        >
          {t('versionWarning.dismiss', '忽略')}
        </button>
      </div>
    </div>
  );
}
