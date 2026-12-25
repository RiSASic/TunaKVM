import React, { useEffect, useState } from 'react';
import { AlertTriangle, Download, Loader2, RotateCw, X } from 'lucide-react';
import { client } from '@/lib/client';
import { Workspace } from './views/Workspace';
import { ReadinessPanel } from './components/ReadinessPanel';
import { Sidebar } from '@/components/Sidebar';
import { TopBar } from '@/components/TopBar';
import { PairModal } from '@/components/PairModal';
import { ToastHost } from '@/components/ui';
import { ConsoleView } from '@/views/ConsoleView';
import { DeviceDetailView } from '@/views/DeviceDetailView';
import { PermissionsView } from '@/views/PermissionsView';
import { MediaView } from '@/views/MediaView';
import { SettingsView } from '@/views/SettingsView';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';
import { isMacOsPlatform } from '@/lib/platform';

export const App: React.FC = () => {
  const tab = useTunaKvmStore((s) => s.tab);
  const setTab = useTunaKvmStore((s) => s.setTab);
  const theme = useTunaKvmStore((s) => s.theme);
  const initializing = useTunaKvmStore((s) => s.initializing);
  const status = useTunaKvmStore((s) => s.status);
  const daemonRuntime = useTunaKvmStore((s) => s.daemonRuntime);
  const daemonBusy = useTunaKvmStore((s) => s.daemonBusy);
  const bootstrap = useTunaKvmStore((s) => s.bootstrap);
  const pollFast = useTunaKvmStore((s) => s.pollFast);
  const restartDaemon = useTunaKvmStore((s) => s.restartDaemon);
  const [updateBanner, setUpdateBanner] = useState<{
    tag: string;
    url: string;
  } | null>(null);

  // 启动 5 秒后首次检查 GitHub Release，之后每 6 小时定时自动刷新更新状态
  useEffect(() => {
    let cancelled = false;
    const runCheck = async () => {
      try {
        const info = await client.checkGithubUpdate();
        if (!cancelled && info.has_update) {
          setUpdateBanner({ tag: info.tag_name || `v${info.latest_version}`, url: info.download_url || info.release_url });
        }
      } catch {
        // 离线或限流时静默忽略，不打扰用户
      }
    };
    const initialTimer = setTimeout(() => void runCheck(), 5000);
    const periodicTimer = setInterval(() => void runCheck(), 6 * 60 * 60 * 1000);
    return () => {
      cancelled = true;
      clearTimeout(initialTimer);
      clearInterval(periodicTimer);
    };
  }, []);

  useEffect(() => {
    const root = document.documentElement;
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const apply = () => {
      const dark = theme === 'dark' || (theme === 'system' && mq.matches);
      root.classList.toggle('dark', dark);
    };
    apply();
    mq.addEventListener('change', apply);
    return () => mq.removeEventListener('change', apply);
  }, [theme]);

  // 窗口隐藏或最小化时自动停止轮询，恢复可见时立即刷新
  useEffect(() => {
    void bootstrap();

    let timer: ReturnType<typeof setInterval> | null = null;

    const startPolling = () => {
      if (timer) return;
      timer = setInterval(() => {
        if (document.visibilityState === 'visible') {
          void pollFast();
        }
      }, 800);
    };

    const stopPolling = () => {
      if (timer) {
        clearInterval(timer);
        timer = null;
      }
    };

    const onVisibility = () => {
      if (document.visibilityState === 'visible') {
        void pollFast();
        startPolling();
      } else {
        stopPolling();
      }
    };

    if (document.visibilityState === 'visible') {
      startPolling();
    }
    document.addEventListener('visibilitychange', onVisibility);

    return () => {
      stopPolling();
      document.removeEventListener('visibilitychange', onVisibility);
    };
  }, [bootstrap, pollFast]);

  // macOS 原生快捷键（⌘, 打开设置，⌘W 关闭主窗口隐藏到托盘）
  useEffect(() => {
    const isMac = isMacOsPlatform();
    const onKeyDown = (e: KeyboardEvent) => {
      if (isMac && e.metaKey && !e.shiftKey && !e.altKey) {
        if (e.key === ',') {
          e.preventDefault();
          setTab('settings');
        } else if (e.key.toLowerCase() === 'w') {
          e.preventDefault();
          void client.windowClose();
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [setTab]);

  return (
    <div
      onContextMenu={(e) => {
        const tag = (e.target as HTMLElement | null)?.tagName;
        if (tag !== 'INPUT' && tag !== 'TEXTAREA' && !(e.target as HTMLElement | null)?.isContentEditable) {
          e.preventDefault();
        }
      }}
      className="flex h-full w-full overflow-hidden border border-[#E6E8EE] bg-[#F8F9FB] text-[#111827] antialiased dark:border-[#262933] dark:bg-[#17191E] dark:text-[#F3F4F6]"
    >
      <Sidebar />
      <div className="flex min-w-0 flex-1 flex-col overflow-hidden bg-[#F8F9FB] dark:bg-[#17191E]">
        <TopBar />
        {updateBanner && (
          <div className="flex shrink-0 items-center justify-between gap-3 border-b border-blue-200 bg-blue-50 px-5 py-2 text-xs text-blue-800 dark:border-blue-500/30 dark:bg-blue-950/40 dark:text-blue-200">
            <div className="flex min-w-0 items-center gap-2">
              <Download className="h-3.5 w-3.5 shrink-0 text-[#2563EB]" />
              <span className="truncate font-medium">
                发现 TunaKVM 新版本 {updateBanner.tag}（来源：GitHub Releases）
              </span>
            </div>
            <div className="flex shrink-0 items-center gap-2">
              <button
                type="button"
                onClick={() => void client.openExternalUrl(updateBanner.url)}
                className="rounded-md bg-[#2563EB] px-2.5 py-1 text-[11px] font-semibold text-white hover:bg-blue-700"
              >
                前往下载
              </button>
              <button
                type="button"
                onClick={() => setUpdateBanner(null)}
                className="rounded-md p-1 text-blue-600 hover:bg-blue-100 dark:text-blue-300 dark:hover:bg-blue-900/40"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          </div>
        )}
        {!initializing && !status?.listening && (
          <div className="flex shrink-0 items-center justify-between gap-3 border-b border-red-200 bg-red-50 px-5 py-2.5 text-xs text-red-800 dark:border-red-500/30 dark:bg-red-950/50 dark:text-red-200">
            <div className="flex min-w-0 items-center gap-2">
              <AlertTriangle className="h-4 w-4 shrink-0 text-[#EF4444]" />
              <span className="truncate font-medium">
                {daemonRuntime?.last_error ||
                  '后台核心服务未运行或已意外退出，请点击右侧按钮立即重启服务。'}
              </span>
            </div>
            <button
              type="button"
              disabled={daemonBusy}
              onClick={() => void restartDaemon()}
              className="inline-flex shrink-0 items-center gap-1.5 rounded-lg bg-[#EF4444] px-3 py-1.5 text-xs font-semibold text-white transition-colors hover:bg-red-600 disabled:opacity-60"
            >
              {daemonBusy ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <RotateCw className="h-3.5 w-3.5" />
              )}
              立即重启服务
            </button>
          </div>
        )}
        <main key={tab} className="flex flex-1 flex-col overflow-y-auto px-6 py-5">
          <div className="mx-auto flex w-full max-w-5xl flex-1 flex-col">
            {tab === 'screens' && <ConsoleView />}
            {tab === 'device' && <DeviceDetailView />}
            {tab === 'permissions' && <PermissionsView />}
            {(tab === 'media' || tab === 'usb') && <MediaView />}
            {tab === 'readiness' && <ReadinessPanel />}
            <Workspace />
            {tab === 'settings' && <SettingsView />}
          </div>
        </main>
      </div>
      <PairModal />
      <ToastHost />
    </div>
  );
};

export default App;
