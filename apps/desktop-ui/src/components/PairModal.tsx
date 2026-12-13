import React, { useEffect, useState } from 'react';
import {
  CheckCircle2,
  Copy,
  KeyRound,
  Link2,
  Loader2,
  Server,
  ShieldCheck,
  Unplug,
  X,
} from 'lucide-react';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';
import { client } from '@/lib/client';

function generateOneTimeKey(): string {
  const bytes = new Uint8Array(24);
  if (typeof crypto !== 'undefined' && crypto.getRandomValues) {
    crypto.getRandomValues(bytes);
  } else {
    for (let i = 0; i < bytes.length; i++) {
      bytes[i] = Math.floor(Math.random() * 256);
    }
  }
  return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
}

export const PairModal: React.FC = () => {
  const open = useTunaKvmStore((s) => s.pairModalOpen);
  const setOpen = useTunaKvmStore((s) => s.setPairModalOpen);
  const localHost = useTunaKvmStore((s) => s.localHost);
  const pushToast = useTunaKvmStore((s) => s.pushToast);
  const refreshAll = useTunaKvmStore((s) => s.refreshAll);

  // 模式：中央服务器组网（默认持久）或 Temporary P2P（一次性直连）
  const [mode, setMode] = useState<'group' | 'p2p'>('group');

  // Group Network 表单
  const [serverAddr, setServerAddr] = useState('192.168.1.100:24880');
  const [groupKey, setGroupKey] = useState('');
  const [deviceName, setDeviceName] = useState(localHost?.computer_name || '');

  // Temporary P2P 表单
  const [targetIp, setTargetIp] = useState('');
  const [oneTimeKey, setOneTimeKey] = useState(() => generateOneTimeKey());
  const [allowDaisy, setAllowDaisy] = useState(false);
  const [busy, setBusy] = useState(false);
  const [resultMsg, setResultMsg] = useState<string | null>(null);
  const [groupConnected, setGroupConnected] = useState(false);

  useEffect(() => {
    if (!open) return;
    let active = true;
    void client
      .rpc<{ connected?: boolean; active?: boolean; server_addr?: string }>('group.server.status', {})
      .then((res) => {
        if (!active) return;
        setGroupConnected(Boolean(res?.connected || res?.active));
        if (res?.server_addr) setServerAddr(res.server_addr);
      })
      .catch(() => {
        if (active) setGroupConnected(false);
      });
    return () => {
      active = false;
    };
  }, [open]);

  if (!open) return null;

  const handleDisconnectGroup = async () => {
    setBusy(true);
    setResultMsg(null);
    try {
      await client.rpc('group.server.disconnect', {});
      setGroupConnected(false);
      setResultMsg('已断开中央组网服务器连接');
      pushToast('info', '已断开中央组网服务器');
      await refreshAll();
    } catch (err) {
      pushToast('error', err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleJoinGroup = async () => {
    if (!serverAddr.trim() || !groupKey.trim()) {
      pushToast('error', '请填写中央服务器地址和组密钥');
      return;
    }
    setBusy(true);
    setResultMsg(null);
    try {
      const res = await client.rpc('group.server.join', {
        server_addr: serverAddr.trim(),
        join_key: groupKey.trim(),
        device_name: (deviceName.trim() || localHost?.computer_name || 'Desktop').trim(),
      });
      setResultMsg(`已提交入组请求：${JSON.stringify(res)}`);
      pushToast('success', '已连接到中央组网服务器');
      await refreshAll();
    } catch (err) {
      pushToast('error', err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleTempP2p = async () => {
    if (!targetIp.trim() || oneTimeKey.trim().length < 16) {
      pushToast('error', '请输入目标 IP/域名，并使用高强度一次性会话密钥（至少 16 位）');
      return;
    }
    setBusy(true);
    setResultMsg(null);
    try {
      const outcome = await client.pairWithCustomKey(
        targetIp.trim(),
        oneTimeKey.trim(),
        `临时P2P-${targetIp.trim()}`
      );
      setResultMsg(
        `一次性 P2P 会话已建立（${outcome.peer_address}，重启或断开后自动销毁临时凭据）`
      );
      pushToast('success', '临时 P2P 直连已建立');
      await refreshAll();
    } catch (err) {
      pushToast('error', err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4 backdrop-blur-[2px]">
      <div className="w-full max-w-lg rounded-2xl border border-[#E5E7EB] bg-[#FFFFFF] shadow-2xl dark:border-[#2E323D] dark:bg-[#1E2025]">
        <div className="flex items-center justify-between border-b border-[#F0F2F5] px-5 py-4 dark:border-[#262932]">
          <div className="flex items-center gap-2">
            <ShieldCheck className="h-4 w-4 text-[#2563EB]" />
            <h3 className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
              连接设备（组网模式 / 一次性 P2P）
            </h3>
          </div>
          <button
            type="button"
            onClick={() => setOpen(false)}
            className="rounded-lg p-1 text-[#6B7280] hover:bg-[#F3F4F6] dark:hover:bg-[#2A2D36]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* 双模式切换栏：持久中央组网 / 一次性 P2P */}
        <div className="flex gap-2 border-b border-[#F0F2F5] px-5 py-3 dark:border-[#262932]">
          <button
            type="button"
            onClick={() => setMode('group')}
            className={`flex flex-1 items-center justify-center gap-1.5 rounded-lg px-3 py-2 text-xs font-semibold transition-colors ${
              mode === 'group'
                ? 'bg-[#2563EB] text-white'
                : 'bg-[#F4F5F7] text-[#4B5563] hover:bg-[#E5E7EB] dark:bg-[#262932] dark:text-[#D1D5DB]'
            }`}
          >
            <Server className="h-3.5 w-3.5" />
            Group Network（持久组网）
          </button>
          <button
            type="button"
            onClick={() => setMode('p2p')}
            className={`flex flex-1 items-center justify-center gap-1.5 rounded-lg px-3 py-2 text-xs font-semibold transition-colors ${
              mode === 'p2p'
                ? 'bg-[#2563EB] text-white'
                : 'bg-[#F4F5F7] text-[#4B5563] hover:bg-[#E5E7EB] dark:bg-[#262932] dark:text-[#D1D5DB]'
            }`}
          >
            <Link2 className="h-3.5 w-3.5" />
            Temporary P2P（一次性直连）
          </button>
        </div>

        <div className="space-y-4 p-5">
          {mode === 'group' ? (
            <>
              <p className="text-xs leading-relaxed text-[#6B7280] dark:text-[#9CA3AF]">
                默认持久组网模式：由自建中央服务器负责设备注册、成员审批、在线心跳与直连/中继协调。仅授权组成员可互相发现与连接，优先局域网直连。
              </p>
              <div className="space-y-3">
                <div>
                  <label className="mb-1 block text-xs font-medium text-[#374151] dark:text-[#D1D5DB]">
                    服务器地址
                  </label>
                  <input
                    value={serverAddr}
                    onChange={(e) => setServerAddr(e.target.value)}
                    placeholder="例如 192.168.1.100:24880"
                    className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 text-xs font-mono outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#16181D]"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-xs font-medium text-[#374151] dark:text-[#D1D5DB]">
                    组密钥（高熵入组授权密钥）
                  </label>
                  <input
                    type="password"
                    value={groupKey}
                    onChange={(e) => setGroupKey(e.target.value)}
                    placeholder="输入管理员生成的组密钥（TKGRP-...）"
                    className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 text-xs font-mono outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#16181D]"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-xs font-medium text-[#374151] dark:text-[#D1D5DB]">
                    设备名称
                  </label>
                  <input
                    value={deviceName}
                    onChange={(e) => setDeviceName(e.target.value)}
                    placeholder={localHost?.computer_name || '本机名称'}
                    className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 text-xs outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#16181D]"
                  />
                </div>
              </div>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleJoinGroup()}
                  className="flex flex-1 items-center justify-center gap-2 rounded-lg bg-[#2563EB] px-4 py-2.5 text-xs font-semibold text-white hover:bg-blue-700 disabled:opacity-50"
                >
                  {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Server className="h-3.5 w-3.5" />}
                  {groupConnected ? '更新并重连设备组' : '加入设备组'}
                </button>
                {groupConnected && (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void handleDisconnectGroup()}
                    className="inline-flex items-center gap-1.5 rounded-lg border border-red-200 bg-red-50 px-3.5 py-2.5 text-xs font-semibold text-[#EF4444] hover:bg-red-100 disabled:opacity-50 dark:border-red-500/30 dark:bg-red-500/10"
                  >
                    <Unplug className="h-3.5 w-3.5" />
                    断开
                  </button>
                )}
              </div>
            </>
          ) : (
            <>
              <p className="text-xs leading-relaxed text-[#6B7280] dark:text-[#9CA3AF]">
                一次性直连模式：使用高强度一次性会话密钥直连目标主机，不加入长期设备组、不保存持久配对关系、程序关闭或设备重启后自动失效。
              </p>
              <div className="space-y-3">
                <div>
                  <label className="mb-1 block text-xs font-medium text-[#374151] dark:text-[#D1D5DB]">
                    目标 IP 或域名
                  </label>
                  <input
                    value={targetIp}
                    onChange={(e) => setTargetIp(e.target.value)}
                    placeholder="例如 192.168.1.102"
                    className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 text-xs font-mono outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#16181D]"
                  />
                </div>
                <div>
                  <div className="mb-1 flex items-center justify-between">
                    <label className="text-xs font-medium text-[#374151] dark:text-[#D1D5DB]">
                      一次性会话密钥（高强度）
                    </label>
                    <button
                      type="button"
                      onClick={() => {
                        const k = generateOneTimeKey();
                        setOneTimeKey(k);
                        void navigator.clipboard?.writeText(k);
                        pushToast('info', '已生成并复制新的一次性会话密钥');
                      }}
                      className="inline-flex items-center gap-1 text-[11px] font-medium text-[#2563EB] hover:underline"
                    >
                      <Copy className="h-3 w-3" />
                      重新生成并复制
                    </button>
                  </div>
                  <input
                    value={oneTimeKey}
                    onChange={(e) => setOneTimeKey(e.target.value)}
                    className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 text-xs font-mono outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#16181D]"
                  />
                </div>
                <label className="flex items-center gap-2 text-xs text-[#4B5563] dark:text-[#9CA3AF]">
                  <input
                    type="checkbox"
                    checked={allowDaisy}
                    onChange={(e) => setAllowDaisy(e.target.checked)}
                    className="rounded border-[#D1D5DB]"
                  />
                  允许当前会话临时菊花链转发（最多 3 跳、含 TTL 与循环检测、重启即失效）
                </label>
              </div>
              <button
                type="button"
                disabled={busy}
                onClick={() => void handleTempP2p()}
                className="flex w-full items-center justify-center gap-2 rounded-lg bg-[#2563EB] px-4 py-2.5 text-xs font-semibold text-white hover:bg-blue-700 disabled:opacity-50"
              >
                {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <KeyRound className="h-3.5 w-3.5" />}
                建立一次性 P2P 直连
              </button>
            </>
          )}

          {resultMsg && (
            <div className="flex items-start gap-2 rounded-lg border border-emerald-200 bg-emerald-50 p-3 text-xs text-emerald-800 dark:border-emerald-500/30 dark:bg-emerald-950/30 dark:text-emerald-200">
              <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0" />
              <span className="break-all">{resultMsg}</span>
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
