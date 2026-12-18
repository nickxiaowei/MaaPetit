import { useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import clsx from 'clsx';
import { ChevronDown, ChevronUp, Moon, Sun } from 'lucide-react';
import { useShallow } from 'zustand/react/shallow';
import { resolveThemeMode } from '@/themes';
import { useAppStore } from '@/stores/appStore';
import { nextDailyResetCountdown } from '@/stores/accountStateStore';
import { useExplorationStore } from '@/services/explorationService';
import { ASSIST_ITEMS } from '@/components/ResidentAssistModal';
import { isWin32Instance } from '@/utils/idleRelease';
import { isTauri } from '@/utils/paths';
import { useIsMobile } from '@/hooks/useIsMobile';
import { useShell } from './ShellContext';
import { WindowPinControl } from './WindowPinControl';
import { IntegrityBadge } from './IntegrityNotice';

export function StatusBar() {
  const { t } = useTranslation();
  const isMobile = useIsMobile();
  const { connectAnchorRef, connectPopoverOpen, toggleConnectPopover, navigateRootPage, sidebarCollapsed } =
    useShell();
  const [now, setNow] = useState(() => Date.now());

  const {
    activeInstanceId,
    instances,
    instanceConnectionStatus,
    explorationSettings,
    releaseWindowWhenIdle,
    projectInterface,
    selectedController,
    hotkeys,
    theme,
    setTheme,
  } = useAppStore(
    useShallow((state) => ({
      activeInstanceId: state.activeInstanceId,
      instances: state.instances,
      instanceConnectionStatus: state.instanceConnectionStatus,
      explorationSettings: state.explorationSettings,
      releaseWindowWhenIdle: state.releaseWindowWhenIdle,
      projectInterface: state.projectInterface,
      selectedController: state.selectedController,
      hotkeys: state.hotkeys,
      theme: state.theme,
      setTheme: state.setTheme,
    })),
  );

  const { enabled: assistEnabled, status: assistStatus } = useExplorationStore();

  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(timer);
  }, []);

  const activeInstance = useMemo(
    () => instances.find((i) => i.id === activeInstanceId),
    [instances, activeInstanceId],
  );
  const connectionStatus = activeInstanceId ? instanceConnectionStatus[activeInstanceId] : undefined;
  // 优先级：已连接 > 连接中 > 空闲 > 未连接。
  // 常驻辅助用自己的连接，它在运行时游戏窗口其实是连着的，启动时也算连接中；
  // 开着「空闲时断开游戏窗口」时没连接是正常的，开始任务时会自动连接，显示为空闲。
  const connectionState: 'connected' | 'connecting' | 'idle' | 'disconnected' =
    connectionStatus === 'Connected' || assistStatus === 'running'
      ? 'connected'
      : connectionStatus === 'Connecting' || assistStatus === 'starting'
        ? 'connecting'
        : releaseWindowWhenIdle &&
            isWin32Instance(
              projectInterface,
              activeInstanceId ? selectedController[activeInstanceId] : undefined,
            )
          ? 'idle'
          : 'disconnected';

  const deviceLabel = useMemo(() => {
    const saved = activeInstance?.savedDevice;
    return (
      saved?.windowName ||
      saved?.adbDeviceName ||
      saved?.playcoverAddress ||
      (saved?.gamescopeDisplayNo !== undefined ? `gamescope-${saved.gamescopeDisplayNo}` : '')
    );
  }, [activeInstance]);

  const rawDialogueHotkey = hotkeys?.toggleDialogue || 'F9';
  const dialogueHotkey =
    rawDialogueHotkey === 'MouseX1'
      ? t('mouseKey.x1')
      : rawDialogueHotkey === 'MouseX2'
        ? t('mouseKey.x2')
        : rawDialogueHotkey === 'MouseMiddle'
          ? t('mouseKey.middle')
          : rawDialogueHotkey;

  // Count strictly from upstream ASSIST_ITEMS (never counting AssistPickupMode in globalOptionValues)
  const selectedCount = useMemo(
    () => ASSIST_ITEMS.filter((item) => Boolean(explorationSettings[item.key])).length,
    [explorationSettings],
  );
  const resetCountdown = nextDailyResetCountdown(now);
  const tauriRuntime = isTauri();
  const isDark = resolveThemeMode(theme) === 'dark';

  const withDevice = (label: string) => (deviceLabel ? `${label} · ${deviceLabel}` : label);
  const connectionPill = {
    connected: {
      className: clsx('mp-conn-pill-ok', connectPopoverOpen && 'open'),
      dotClassName: 'bg-success',
      label: withDevice(t('controller.connected')),
    },
    connecting: {
      className: 'mp-conn-pill-connecting',
      dotClassName: 'bg-accent animate-pulse',
      label: t('controller.connecting'),
    },
    idle: {
      className: 'mp-conn-pill-idle',
      dotClassName: 'bg-text-muted',
      label: withDevice(t('controller.idleStandby')),
    },
    disconnected: {
      className: 'mp-conn-pill-warn',
      dotClassName: 'bg-warning',
      label: t('controller.disconnected'),
    },
  }[connectionState];
  const connectionTitle = connectionState === 'idle' ? t('controller.idleStandbyHint') : undefined;

  if (isMobile) {
    return (
      <footer className="min-h-10 shrink-0 bg-bg-chrome border-t border-border-chrome px-3 py-1.5 pb-[max(0.375rem,env(safe-area-inset-bottom))] flex items-center justify-between gap-2 text-xs text-text-secondary select-none">
        <button
          id="connection-panel"
          ref={connectAnchorRef}
          type="button"
          data-connect-trigger="true"
          onClick={(e) => toggleConnectPopover(e.currentTarget)}
          aria-expanded={connectPopoverOpen}
          className={clsx(
            'mp-conn-pill min-w-0 !h-7',
            connectionPill.className,
          )}
          title={connectionTitle}
        >
          <span
            className={clsx('w-[7px] h-[7px] rounded-full shrink-0', connectionPill.dotClassName)}
          />
          <span className="truncate">{connectionPill.label}</span>
          {connectPopoverOpen ? (
            <ChevronDown className="w-3.5 h-3.5 shrink-0 opacity-75" aria-hidden="true" />
          ) : (
            <ChevronUp className="w-3.5 h-3.5 shrink-0 opacity-75" aria-hidden="true" />
          )}
        </button>

        <div className="flex items-center gap-1.5 shrink-0">
          <IntegrityBadge compact />
          <button
            type="button"
            onClick={() => setTheme(isDark ? 'light' : 'dark')}
            aria-label={isDark ? t('settings.themeLight', '浅色模式') : t('settings.themeDark', '深色模式')}
            title={isDark ? t('settings.themeLight', '浅色模式') : t('settings.themeDark', '深色模式')}
            className="w-7 h-7 rounded-[6px] border border-border-strong bg-bg-elevated inline-flex items-center justify-center text-text-secondary hover:bg-bg-hover hover:text-text-primary transition-colors shrink-0"
          >
            {isDark ? <Sun className="w-3.5 h-3.5" /> : <Moon className="w-3.5 h-3.5" />}
          </button>
        </div>
      </footer>
    );
  }

  return (
    <footer className="h-8 shrink-0 bg-bg-chrome border-t border-border-chrome flex items-stretch text-xs text-text-secondary select-none">
      {/* Left block flush-aligned with DesktopSidebar seam; follows the rail width when collapsed */}
      <div
        className={clsx(
          'shrink-0 border-r border-border-chrome flex items-center min-w-0',
          sidebarCollapsed
            ? 'w-[var(--mp-sidebar-collapsed-width)] justify-center px-0'
            : 'w-[var(--mp-sidebar-width)] justify-start px-3',
        )}
      >
        <button
          id="connection-panel"
          ref={connectAnchorRef}
          type="button"
          data-connect-trigger="true"
          onClick={(e) => toggleConnectPopover(e.currentTarget)}
          aria-expanded={connectPopoverOpen}
          aria-label={sidebarCollapsed ? connectionPill.label : undefined}
          className={clsx(
            'mp-conn-pill min-w-0',
            connectionPill.className,
            sidebarCollapsed && '!w-6 !px-0 !gap-0 justify-center',
          )}
          title={sidebarCollapsed ? (connectionTitle ?? connectionPill.label) : connectionTitle}
        >
          <span
            className={clsx('w-[7px] h-[7px] rounded-full shrink-0', connectionPill.dotClassName)}
          />
          {!sidebarCollapsed && <span className="truncate">{connectionPill.label}</span>}
          {!sidebarCollapsed &&
            (connectPopoverOpen ? (
              <ChevronDown className="w-3.5 h-3.5 shrink-0 opacity-75" aria-hidden="true" />
            ) : (
              <ChevronUp className="w-3.5 h-3.5 shrink-0 opacity-75" aria-hidden="true" />
            ))}
        </button>
      </div>

      {/* Right main status bar zone */}
      <div className="flex-1 min-w-0 px-4 flex items-center justify-between gap-4">
        <div className="flex items-center gap-2 min-w-0">
          {tauriRuntime && (
            <button
              type="button"
              onClick={() => navigateRootPage('assist')}
              title={t('residentAssist.title')}
              className="inline-flex items-center gap-2 h-6 px-2 -ml-2 rounded-[4px] text-text-secondary hover:bg-bg-hover hover:text-text-primary transition-colors whitespace-nowrap font-medium"
            >
              <span>{t('residentAssist.title', '常驻辅助')}</span>
              <kbd className="mp-kbd !h-5 !px-1.5 !rounded-[4px]">{dialogueHotkey}</kbd>
              <span
                className={clsx(
                  'mp-pill !h-5',
                  assistEnabled ? 'mp-pill-ok' : 'mp-pill-neutral',
                )}
              >
                {assistEnabled
                  ? `${t('redesign.status.on', '开')} · ${selectedCount}/${ASSIST_ITEMS.length}`
                  : t('redesign.status.off', '关')}
              </span>
            </button>
          )}
        </div>

        <div className="flex items-center gap-2 shrink-0">
          <IntegrityBadge />
          <span className="tabular-nums whitespace-nowrap text-text-muted px-1">
            {t('redesign.status.dailyReset', { time: resetCountdown })}
          </span>

          <span className="w-px h-3 bg-border-strong shrink-0" aria-hidden="true" />

          {tauriRuntime && <WindowPinControl />}

          <button
            type="button"
            onClick={() => setTheme(isDark ? 'light' : 'dark')}
            aria-label={isDark ? t('settings.themeLight', '浅色模式') : t('settings.themeDark', '深色模式')}
            title={isDark ? t('settings.themeLight', '浅色模式') : t('settings.themeDark', '深色模式')}
            className="w-6 h-6 rounded-[4px] inline-flex items-center justify-center text-text-secondary hover:bg-bg-hover hover:text-text-primary transition-colors"
          >
            {isDark ? <Sun className="w-3.5 h-3.5" /> : <Moon className="w-3.5 h-3.5" />}
          </button>
        </div>
      </div>

    </footer>
  );
}
