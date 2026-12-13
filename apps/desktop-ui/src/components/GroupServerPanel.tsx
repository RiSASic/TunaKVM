import React, { useCallback, useEffect, useState } from 'react';
import {
  CheckCircle2,
  Link2,
  Loader2,
  RefreshCw,
  Server,
  Unplug,
  Wifi,
} from 'lucide-react';
import { Badge, Card } from '@/components/ui';
import { client } from '@/lib/client';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';

export interface GroupServerStatusReply {
  connected?: boolean;
  active?: boolean;
  server_addr?: string;
  server_url?: string;
  group_id?: string;
  group_name?: string;
  device_name?: string;
  online_members?: number;
  member_count?: number;
  path?: string;
  transport?: string;
  last_error?: string | null;
}

export const GroupServerPanel: React.FC = () => {
  const localHost = useTunaKvmStore((s) => s.localHost);
  const pushToast = useTunaKvmStore((s) => s.pushToast);
  const setPairModalOpen = useTunaKvmStore((s) => s.setPairModalOpen);
  const refreshAll = useTunaKvmStore((s) => s.refreshAll);
  const serverStatus = useTunaKvmStore((s) => s.groupServerStatus);
  const refreshGroupServerStatus = useTunaKvmStore((s) => s.refreshGroupServerStatus);

  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [expanded, setExpanded] = useState(false);

  const [serverAddr, setServerAddr] = useState('192.168.1.100:24880');
  const [joinKey, setJoinKey] = useState('');
  const [deviceName, setDeviceName] = useState('');

  useEffect(() => {
    if (!deviceName && localHost?.computer_name) {
      setDeviceName(localHost.computer_name);
    }
  }, [localHost?.computer_name, deviceName]);

  useEffect(() => {
    if (serverStatus?.server_addr) {
      setServerAddr(serverStatus.server_addr);
    }
  }, [serverStatus?.server_addr]);

  const fetchStatus = useCallback(async () => {
    setLoading(true);
    try {
      await refreshGroupServerStatus();
    } finally {
      setLoading(false);
    }
  }, [refreshGroupServerStatus]);

  useEffect(() => {
    void fetchStatus();
  }, [fetchStatus]);

  const isConnected = Boolean(serverStatus?.connected || serverStatus?.active);
  const activeAddr = serverStatus?.server_addr || serverStatus?.server_url || '';
  const memberCount =
    serverStatus?.online_count ??
    serverStatus?.online_members ??
    serverStatus?.member_count ??
    null;

  const handleJoin = async () => {
    if (!serverAddr.trim() || !joinKey.trim()) {
      pushToast('warn', '请填写中央服务器地址与高熵组密钥');
      return;
    }
    setBusy(true);
    try {
      await client.rpc('group.server.join', {
        server_addr: serverAddr.trim(),
        join_key: joinKey.trim(),
        device_name: (deviceName.trim() || localHost?.computer_name || 'Desktop').trim(),
      });
      pushToast('success', '已连接中央组网服务器', serverAddr.trim());
      setJoinKey('');
      setExpanded(false);
      await fetchStatus();
      await refreshAll();
    } catch (err) {
      pushToast('error', '加入中央组网失败', err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleDisconnect = async () => {
    setBusy(true);
    try {
      await client.rpc('group.server.disconnect', {});
      pushToast('info', '已断开中央组网服务器');
      await fetchStatus();
      await refreshAll();
    } catch (err) {
      pushToast('error', '断开中央组网失败', err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Card className="p-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex min-w-0 items-center gap-3">
          <div
            className={`flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border ${
              isConnected
                ? 'border-emerald-200/80 bg-emerald-50 text-emerald-600 dark:border-emerald-500/30 dark:bg-emerald-500/15 dark:text-emerald-400'
                : 'border-[#E5E7EB] bg-[#F4F5F7] text-[#4B5563] dark:border-[#343844] dark:bg-[#1A1C22] dark:text-[#9CA3AF]'
            }`}
          >
            <Server className="h-4 w-4" />
          </div>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="text-sm font-semibold tracking-tight text-[#111827] dark:text-[#F3F4F6]">
                中央组网服务器
              </h2>
              <Badge tone={isConnected ? 'green' : 'neutral'}>
                <span
                  className={`h-1.5 w-1.5 rounded-full ${
                    isConnected ? 'bg-[#10B981]' : 'bg-[#9CA3AF]'
                  }`}
                />
                {isConnected ? '已接入持久组网' : '未接入'}
              </Badge>
              {isConnected && memberCount !== null && (
                <Badge tone="blue" className="tabular-nums">
                  {memberCount} 台在线成员
                </Badge>
              )}
            </div>
            <p className="mt-0.5 truncate text-xs text-[#6B7280] dark:text-[#9CA3AF]">
              {isConnected
                ? `服务器 ${activeAddr || serverAddr} · ${
                    serverStatus?.group_name || serverStatus?.group_id || '默认设备组'
                  }（优先局域网直连，跨网自动协调）`
                : '使用自建中央服务器与高熵组密钥进行设备注册与成员审批，也支持 Temporary P2P 一次性直连'}
            </p>
          </div>
        </div>

        <div className="flex shrink-0 items-center gap-2">
          <button
            type="button"
            disabled={loading}
            onClick={() => void fetchStatus()}
            title="刷新中央服务器状态"
            className="inline-flex h-8 w-8 items-center justify-center rounded-lg border border-[#E5E7EB] bg-[#FFFFFF] text-[#6B7280] transition-colors hover:bg-[#F4F5F7] hover:text-[#111827] disabled:opacity-50 dark:border-[#343844] dark:bg-[#23262D] dark:text-[#9CA3AF] dark:hover:bg-[#2A2D36]"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${loading ? 'animate-spin' : ''}`} />
          </button>

          <button
            type="button"
            onClick={() => setPairModalOpen(true)}
            className="inline-flex items-center gap-1.5 rounded-lg border border-[#E5E7EB] bg-[#FFFFFF] px-3 py-1.5 text-xs font-medium text-[#374151] transition-colors hover:border-[#CBD5E1] hover:bg-[#F9FAFB] dark:border-[#343844] dark:bg-[#23262D] dark:text-[#D1D5DB] dark:hover:bg-[#2A2D36]"
          >
            <Link2 className="h-3.5 w-3.5 text-[#2563EB]" />
            Temporary P2P
          </button>

          {isConnected ? (
            <button
              type="button"
              disabled={busy}
              onClick={() => void handleDisconnect()}
              className="inline-flex items-center gap-1.5 rounded-lg border border-red-200 bg-red-50/80 px-3 py-1.5 text-xs font-medium text-[#EF4444] transition-colors hover:bg-red-100 disabled:opacity-50 dark:border-red-500/30 dark:bg-red-500/10 dark:hover:bg-red-500/20"
            >
              {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Unplug className="h-3.5 w-3.5" />}
              断开组网
            </button>
          ) : (
            <button
              type="button"
              onClick={() => setExpanded((v) => !v)}
              className="inline-flex items-center gap-1.5 rounded-lg bg-[#2563EB] px-3 py-1.5 text-xs font-semibold text-white transition-colors hover:bg-blue-700"
            >
              <Wifi className="h-3.5 w-3.5" />
              {expanded ? '收起配置' : '配置并加入'}
            </button>
          )}
        </div>
      </div>

      {expanded && !isConnected && (
        <div className="mt-4 grid grid-cols-1 gap-3 border-t border-[#F0F2F5] pt-4 sm:grid-cols-3 dark:border-[#2C303A]">
          <div>
            <label className="mb-1 block text-[11px] font-medium text-[#4B5563] dark:text-[#9CA3AF]">
              服务器地址
            </label>
            <input
              value={serverAddr}
              onChange={(e) => setServerAddr(e.target.value)}
              placeholder="192.168.1.100:24880"
              className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 font-mono text-xs text-[#111827] outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#16181D] dark:text-[#F3F4F6]"
            />
          </div>
          <div>
            <label className="mb-1 block text-[11px] font-medium text-[#4B5563] dark:text-[#9CA3AF]">
              高熵组密钥
            </label>
            <input
              type="password"
              value={joinKey}
              onChange={(e) => setJoinKey(e.target.value)}
              placeholder="输入管理员颁发的组密钥"
              className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 font-mono text-xs text-[#111827] outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#16181D] dark:text-[#F3F4F6]"
            />
          </div>
          <div>
            <label className="mb-1 block text-[11px] font-medium text-[#4B5563] dark:text-[#9CA3AF]">
              设备名
            </label>
            <div className="flex gap-2">
              <input
                value={deviceName}
                onChange={(e) => setDeviceName(e.target.value)}
                placeholder={localHost?.computer_name || '本机名称'}
                className="min-w-0 flex-1 rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 text-xs text-[#111827] outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#16181D] dark:text-[#F3F4F6]"
              />
              <button
                type="button"
                disabled={busy}
                onClick={() => void handleJoin()}
                className="inline-flex shrink-0 items-center gap-1.5 rounded-lg bg-[#2563EB] px-3.5 py-2 text-xs font-semibold text-white hover:bg-blue-700 disabled:opacity-50"
              >
                {busy ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <CheckCircle2 className="h-3.5 w-3.5" />
                )}
                加入
              </button>
            </div>
          </div>
        </div>
      )}
    </Card>
  );
};
