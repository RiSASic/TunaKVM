import React, { useEffect, useState } from 'react';
import {
  ArrowDownToLine,
  Bell,
  Copy,
  Keyboard,
  Loader2,
  Minus,
  Monitor,
  Route,
  RotateCcw,
  Server,
  Square,
  Trash2,
  Video,
  X,
  XCircle,
} from 'lucide-react';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';
import { client } from '@/lib/client';
import { formatBytes } from '@/lib/i18n';
import { isMacOsPlatform } from '@/lib/platform';

interface GroupServerMiniStatus {
  connected?: boolean;
  active?: boolean;
  path?: string;
  transport?: string;
}

export const TopBar: React.FC = () => {
  const status = useTunaKvmStore((s) => s.status);
  const modeStatus = useTunaKvmStore((s) => s.modeStatus);
  const videoStatus = useTunaKvmStore((s) => s.videoStatus);
  const daemonRuntime = useTunaKvmStore((s) => s.daemonRuntime);
  const initializing = useTunaKvmStore((s) => s.initializing);
  const daemonBusy = useTunaKvmStore((s) => s.daemonBusy);
  const clipboardStatus = useTunaKvmStore((s) => s.clipboardStatus);
  const transferOpen = useTunaKvmStore((s) => s.transferPopoverOpen);
  const setTransferOpen = useTunaKvmStore((s) => s.setTransferPopoverOpen);
  const cancelClipboard = useTunaKvmStore((s) => s.cancelClipboard);
  const resumeClipboard = useTunaKvmStore((s) => s.resumeClipboard);
  const clearClipboardCache = useTunaKvmStore((s) => s.clearClipboardCache);
  const logs = useTunaKvmStore((s) => s.logs);
  const refreshLogs = useTunaKvmStore((s) => s.refreshLogs);

  const [bellOpen, setBellOpen] = useState(false);
  const [groupSrv, setGroupSrv] = useState<GroupServerMiniStatus | null>(null);

  const isMac = isMacOsPlatform();

  useEffect(() => {
    let active = true;
    const poll = async () => {
      try {
        const res = await client.rpc<GroupServerMiniStatus>('group.server.status', {});
        if (active) setGroupSrv(res);
      } catch {
        if (active) setGroupSrv(null);
      }
    };
    void poll();
    const timer = setInterval(() => void poll(), 5000);
    return () => {
      active = false;
      clearInterval(timer);
    };
  }, []);

  const serviceRunning = Boolean(status?.listening);
  const groupConnected = Boolean(groupSrv?.connected || groupSrv?.active);
  const peersCount = status?.peers?.length ?? 0;
  const firstPeer = status?.peers?.[0] ?? null;
  const videoRunning = Boolean(modeStatus?.video?.running || status?.mode?.video?.running);
  const videoReady = Boolean(videoStatus?.driver?.ready);
  const inputLocked = Boolean(status?.input?.emergency_latched);
  const inputRemote = Boolean(status && status.focus && status.focus !== 'local');

  // 路径判定：LAN / P2P / Relay
  const pathLabel = (() => {
    const raw = (groupSrv?.path || groupSrv?.transport || '').toUpperCase();
    if (raw.includes('RELAY')) return 'Relay';
    if (raw.includes('P2P')) return 'P2P';
    if (raw.includes('LAN')) return 'LAN';
    if (firstPeer) {
      const ip = firstPeer.address.split(':')[0] || '';
      if (/^(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.|127\.)/.test(ip)) return 'LAN';
      return 'P2P';
    }
    return groupConnected ? 'Relay' : '待机';
  })();

  const servicePid = daemonRuntime?.active_pid ?? daemonRuntime?.managed_pid ?? null;
  const memMib = status?.working_set_bytes
    ? `${(status.working_set_bytes / 1024 / 1024).toFixed(1)} MiB`
    : '—';
  const listenText = status?.listen || `0.0.0.0:${daemonRuntime?.listen_port ?? 24872}`;
  const serviceTooltip = [
    `后台服务: ${serviceRunning ? `运行中 (PID ${servicePid ?? '-'})` : '未运行'}`,
    `中央组网: ${groupConnected ? '已连接' : '未接入'}`,
    `监听端口: ${listenText}`,
    `内存占用: ${memMib}`,
  ].join('\n');

  const offerFile = clipboardStatus?.offer?.files?.[0];
  const totalBytes = offerFile?.size ?? 0;
  const doneBytes = clipboardStatus?.transfer?.bytes ?? 0;
  const pct = totalBytes > 0 ? Math.min(100, Math.round((doneBytes / totalBytes) * 100)) : 0;
  const activeTransfer =
    totalBytes > 0 && doneBytes < totalBytes && !clipboardStatus?.transfer?.cancelled;

  const pillCls = (tone: 'green' | 'blue' | 'amber' | 'red' | 'neutral') => {
    const map = {
      green:
        'border-emerald-200/90 bg-emerald-50/75 text-emerald-700 dark:border-emerald-500/30 dark:bg-emerald-500/10 dark:text-emerald-300',
      blue: 'border-blue-200/90 bg-blue-50/75 text-[#2563EB] dark:border-blue-500/30 dark:bg-blue-500/10 dark:text-[#60A5FA]',
      amber:
        'border-amber-200/90 bg-amber-50/80 text-amber-700 dark:border-amber-500/30 dark:bg-amber-500/10 dark:text-amber-300',
      red: 'border-red-200/90 bg-red-50/85 text-red-700 dark:border-red-500/30 dark:bg-red-500/10 dark:text-red-300',
      neutral:
        'border-[#E6E8EE] bg-[#F4F5F8] text-[#6B7280] dark:border-[#2E323D] dark:bg-[#1E2129] dark:text-[#9CA3AF]',
    };
    return `inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[11px] font-medium tabular-nums whitespace-nowrap transition-colors ${map[tone]}`;
  };

  return (
    <header
      data-tauri-drag-region
      onContextMenu={(e) => e.preventDefault()}
      onDoubleClick={(e) => {
        if ((e.target as HTMLElement).closest('button')) return;
        void client.windowToggleMaximize();
      }}
      className="relative flex h-12 shrink-0 items-center justify-between gap-2 border-b border-[#E6E8EE] bg-[#FFFFFF]/90 px-4 backdrop-blur-md select-none dark:border-[#262933] dark:bg-[#1B1E24]/90"
    >
      {/* 五段独立状态徽章：服务器 / 设备 / 路径(LAN·P2P·Relay) / 视频 / 输入 */}
      <div className="flex min-w-0 items-center gap-1.5 overflow-x-auto py-0.5">
        <div
          title={serviceTooltip}
          className={pillCls(
            !serviceRunning
              ? initializing || daemonBusy
                ? 'blue'
                : 'red'
              : groupConnected
                ? 'green'
                : 'blue'
          )}
        >
          {initializing || daemonBusy ? (
            <Loader2 className="h-3 w-3 animate-spin" />
          ) : (
            <Server className="h-3 w-3 opacity-80" />
          )}
          <span>
            服务器:{' '}
            {!serviceRunning
              ? initializing || daemonBusy
                ? '启动中'
                : '离线'
              : groupConnected
                ? '组网在线'
                : '本地就绪'}
          </span>
        </div>

        <div className={pillCls(peersCount > 0 ? 'green' : 'neutral')}>
          <Monitor className="h-3 w-3 opacity-80" />
          <span>设备: {peersCount > 0 ? `${peersCount} 台在线` : '待连接'}</span>
        </div>

        <div
          title={firstPeer ? `当前延迟 ${firstPeer.rtt_ms.toFixed(1)} ms` : '连接路径'}
          className={pillCls(
            pathLabel === 'LAN'
              ? 'green'
              : pathLabel === 'P2P'
                ? 'blue'
                : pathLabel === 'Relay'
                  ? 'amber'
                  : 'neutral'
          )}
        >
          <Route className="h-3 w-3 opacity-80" />
          <span>
            路径: {pathLabel}
            {firstPeer ? ` · ${firstPeer.rtt_ms.toFixed(0)}ms` : ''}
          </span>
        </div>

        <div className={pillCls(videoRunning ? 'blue' : videoReady ? 'green' : 'neutral')}>
          <Video className="h-3 w-3 opacity-80" />
          <span>视频: {videoRunning ? '推流中' : videoReady ? '硬编就绪' : '待机'}</span>
        </div>

        <div
          className={pillCls(
            inputLocked ? 'red' : inputRemote ? 'blue' : serviceRunning ? 'green' : 'neutral'
          )}
        >
          <Keyboard className="h-3 w-3 opacity-80" />
          <span>
            输入: {inputLocked ? '已锁定' : inputRemote ? '远控中' : serviceRunning ? '本机' : '停用'}
          </span>
        </div>
      </div>

      <div data-tauri-drag-region className="h-full flex-1" />

      {/* 右侧功能区 */}
      <div className="flex shrink-0 items-center gap-1">
        {/* 跨机文件传输浮层触发按钮 */}
        <div className="relative">
          <button
            type="button"
            title="文件传输"
            onClick={() => {
              setBellOpen(false);
              setTransferOpen(!transferOpen);
            }}
            className={`relative flex h-8 w-8 items-center justify-center rounded-lg transition-colors ${
              transferOpen
                ? 'bg-[#EFF6FF] text-[#2563EB] dark:bg-blue-500/15 dark:text-[#60A5FA]'
                : 'text-[#6B7280] hover:bg-[#F3F5F8] hover:text-[#111827] dark:text-[#9CA3AF] dark:hover:bg-[#2A2D36] dark:hover:text-[#F3F4F6]'
            }`}
          >
            <ArrowDownToLine className="h-4 w-4" />
            {activeTransfer && (
              <span className="absolute right-1.5 top-1.5 h-2 w-2 rounded-full bg-[#2563EB]" />
            )}
          </button>

          {transferOpen && (
            <div className="absolute right-0 top-10 z-40 w-80 rounded-xl border border-[#E6E8EE] bg-[#FFFFFF] p-3.5 shadow-lg dark:border-[#343844] dark:bg-[#23262D]">
              <div className="mb-2.5 flex items-center justify-between">
                <span className="text-xs font-semibold text-[#111827] dark:text-[#F3F4F6]">
                  跨机文件传输
                </span>
                <button
                  type="button"
                  onClick={() => setTransferOpen(false)}
                  className="text-[#6B7280] hover:text-[#111827] dark:text-[#9CA3AF]"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              </div>

              {offerFile ? (
                <div className="space-y-2 rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] p-2.5 dark:border-[#343844] dark:bg-[#1A1C22]">
                  <div className="flex items-center justify-between gap-2">
                    <span className="truncate text-xs font-medium text-[#111827] dark:text-[#F3F4F6]">
                      {offerFile.path}
                    </span>
                    <span className="shrink-0 font-mono text-xs tabular-nums text-[#2563EB] dark:text-[#60A5FA]">
                      {pct}%
                    </span>
                  </div>
                  <div className="flex items-center justify-between text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
                    <span className="font-mono tabular-nums">
                      {formatBytes(doneBytes)} / {formatBytes(totalBytes)}
                    </span>
                    <span>
                      {clipboardStatus?.transfer?.cancelled
                        ? '已取消'
                        : activeTransfer
                          ? '正在高速传输…'
                          : '传输完成'}
                    </span>
                  </div>
                  <div className="h-1.5 w-full overflow-hidden rounded-full bg-[#E5E7EB] dark:bg-[#323640]">
                    <div
                      className={`h-full rounded-full transition-all duration-200 ${
                        clipboardStatus?.transfer?.cancelled
                          ? 'bg-[#F59E0B]'
                          : pct >= 100
                            ? 'bg-[#10B981]'
                            : 'bg-[#2563EB]'
                      }`}
                      style={{ width: `${pct}%` }}
                    />
                  </div>
                  <div className="flex justify-end gap-1.5 pt-1">
                    {clipboardStatus?.transfer?.cancelled ? (
                      <button
                        type="button"
                        onClick={() => void resumeClipboard()}
                        className="inline-flex items-center gap-1 rounded-md border border-[#E5E7EB] bg-[#FFFFFF] px-2 py-1 text-[11px] text-[#111827] dark:border-[#343844] dark:bg-[#23262D] dark:text-[#F3F4F6]"
                      >
                        <RotateCcw className="h-3 w-3" />
                        恢复就绪
                      </button>
                    ) : (
                      <button
                        type="button"
                        onClick={() => void cancelClipboard()}
                        className="inline-flex items-center gap-1 rounded-md border border-red-200 bg-red-50 px-2 py-1 text-[11px] text-[#EF4444] dark:border-red-500/30 dark:bg-red-500/10"
                      >
                        <XCircle className="h-3 w-3" />
                        取消传输
                      </button>
                    )}
                  </div>
                </div>
              ) : (
                <div className="rounded-lg border border-dashed border-[#E5E7EB] py-5 text-center text-xs text-[#6B7280] dark:border-[#343844] dark:text-[#9CA3AF]">
                  <Copy className="mx-auto mb-1.5 h-4 w-4 opacity-60" />
                  在一台电脑复制文件，去另一台粘贴即可自动传输
                </div>
              )}

              <div className="mt-3 flex items-center justify-between border-t border-[#E5E7EB] pt-2.5 text-[11px] dark:border-[#343844]">
                <span className="text-[#6B7280] dark:text-[#9CA3AF]">按需直传，不占多余磁盘</span>
                <button
                  type="button"
                  onClick={() => void clearClipboardCache()}
                  className="inline-flex items-center gap-1 rounded-md border border-[#E5E7EB] px-2 py-1 text-[11px] font-medium text-[#4B5563] hover:bg-[#F4F5F7] dark:border-[#343844] dark:text-[#9CA3AF] dark:hover:bg-[#2A2D36]"
                >
                  <Trash2 className="h-3 w-3" />
                  清理临时缓存
                </button>
              </div>
            </div>
          )}
        </div>

        {/* 最近动态 */}
        <div className="relative">
          <button
            type="button"
            title="最近动态"
            onClick={() => {
              setTransferOpen(false);
              const next = !bellOpen;
              setBellOpen(next);
              if (next) void refreshLogs();
            }}
            className={`flex h-8 w-8 items-center justify-center rounded-lg transition-colors ${
              bellOpen
                ? 'bg-[#EFF6FF] text-[#2563EB] dark:bg-blue-500/15 dark:text-[#60A5FA]'
                : 'text-[#6B7280] hover:bg-[#F3F5F8] hover:text-[#111827] dark:text-[#9CA3AF] dark:hover:bg-[#2A2D36] dark:hover:text-[#F3F4F6]'
            }`}
          >
            <Bell className="h-4 w-4" />
          </button>

          {bellOpen && (
            <div className="absolute right-0 top-10 z-40 w-72 rounded-xl border border-[#E6E8EE] bg-[#FFFFFF] p-3 shadow-lg dark:border-[#343844] dark:bg-[#23262D]">
              <div className="mb-2 flex items-center justify-between">
                <span className="text-xs font-semibold text-[#111827] dark:text-[#F3F4F6]">
                  最近协同动态
                </span>
                <button
                  type="button"
                  onClick={() => setBellOpen(false)}
                  className="text-[#6B7280] hover:text-[#111827]"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              </div>
              <div className="max-h-48 space-y-1.5 overflow-y-auto text-[11px]">
                {logs.length === 0 ? (
                  <div className="py-4 text-center text-[#6B7280]">暂无新动态</div>
                ) : (
                  logs.slice(-6).reverse().map((l, i) => (
                    <div
                      key={`${l.ts}-${i}`}
                      className="rounded-md bg-[#F9FAFB] px-2 py-1.5 text-[#4B5563] dark:bg-[#1A1C22] dark:text-[#9CA3AF]"
                    >
                      <span className="mr-1.5 font-mono text-[10px] tabular-nums opacity-70">{l.ts}</span>
                      <span className="break-all">{l.message}</span>
                    </div>
                  ))
                )}
              </div>
            </div>
          )}
        </div>

        {/* 非 macOS 平台显示自绘窗口控制按钮；macOS 使用系统原生标题栏与交通灯（⌘W 关闭） */}
        {!isMac && (
          <>
            <div className="mx-1.5 h-4 w-px bg-[#E5E7EB] dark:bg-[#2D313A]" />
            <div className="flex items-center gap-0.5">
              <button
                type="button"
                title="最小化到任务栏"
                onClick={() => void client.windowMinimize()}
                className="flex h-8 w-8 items-center justify-center rounded-lg text-[#6B7280] transition-colors hover:bg-[#F4F5F7] hover:text-[#111827] dark:text-[#9CA3AF] dark:hover:bg-[#2A2D36] dark:hover:text-[#F3F4F6]"
              >
                <Minus className="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                title="最大化 / 还原"
                onClick={() => void client.windowToggleMaximize()}
                className="flex h-8 w-8 items-center justify-center rounded-lg text-[#6B7280] transition-colors hover:bg-[#F4F5F7] hover:text-[#111827] dark:text-[#9CA3AF] dark:hover:bg-[#2A2D36] dark:hover:text-[#F3F4F6]"
              >
                <Square className="h-3 w-3" />
              </button>
              <button
                type="button"
                title="关闭控制窗口并隐藏到托盘"
                onClick={() => void client.windowClose()}
                className="flex h-8 w-8 items-center justify-center rounded-lg text-[#6B7280] transition-colors hover:bg-[#EF4444] hover:text-white dark:text-[#9CA3AF] dark:hover:bg-[#EF4444] dark:hover:text-white"
              >
                <X className="h-4 w-4" />
              </button>
            </div>
          </>
        )}
      </div>
    </header>
  );
};
