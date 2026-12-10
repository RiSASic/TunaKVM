import React, { useEffect } from 'react';
import { AlertTriangle, Loader2, RotateCw } from 'lucide-react';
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

export const App: React.FC = () => {
  const tab = useTunaKvmStore((s) => s.tab);
  const theme = useTunaKvmStore((s) => s.theme);
  const initializing = useTunaKvmStore((s) => s.initializing);
  const status = useTunaKvmStore((s) => s.status);
  const daemonRuntime = useTunaKvmStore((s) => s.daemonRuntime);
  const daemonBusy = useTunaKvmStore((s) => s.daemonBusy);
  const bootstrap = useTunaKvmStore((s) => s.bootstrap);
  const pollFast = useTunaKvmStore((s) => s.pollFast);
  const restartDaemon = useTunaKvmStore((s) => s.restartDaemon);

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

  return (
    <div className="flex h-full w-full overflow-hidden border border-[#E5E7EB] bg-[#FFFFFF] text-[#111827] dark:border-[#2A2D35] dark:bg-[#1E2025] dark:text-[#F3F4F6]">
      <Sidebar />
      <div className="flex min-w-0 flex-1 flex-col overflow-hidden bg-[#FFFFFF] dark:bg-[#1E2025]">
        <TopBar />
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
        <main className="flex flex-1 flex-col overflow-y-auto px-6 py-5">
          <div className="mx-auto flex w-full max-w-5xl flex-1 flex-col">
            {tab === 'console' && <ConsoleView />}
            {tab === 'device' && <DeviceDetailView />}
            {tab === 'permissions' && <PermissionsView />}
            {tab === 'media' && <MediaView />}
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
