import React, { useState } from 'react';
import { Copy, KeyRound, Link2, Loader2, Radar, X } from 'lucide-react';
import { Card } from '@/components/ui';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';
import { client } from '@/lib/client';

export const PairModal: React.FC = () => {
  const open = useTunaKvmStore((s) => s.pairModalOpen);
  const setOpen = useTunaKvmStore((s) => s.setPairModalOpen);
  const localHost = useTunaKvmStore((s) => s.localHost);
  const status = useTunaKvmStore((s) => s.status);
  const discoveredPeers = useTunaKvmStore((s) => s.discoveredPeers);
  const discovering = useTunaKvmStore((s) => s.discovering);
  const discoverPeers = useTunaKvmStore((s) => s.discoverPeers);
  const pairWithCustomKey = useTunaKvmStore((s) => s.pairWithCustomKey);
  const refreshAll = useTunaKvmStore((s) => s.refreshAll);
  const pushToast = useTunaKvmStore((s) => s.pushToast);

  const [tab, setTab] = useState<'key' | 'code'>('key');
  const [targetIp, setTargetIp] = useState('');
  const [secretKey, setSecretKey] = useState('');
  const [alias, setAlias] = useState('');

  const [codeMode, setCodeMode] = useState<'listen' | 'connect'>('listen');
  const [codeAddress, setCodeAddress] = useState('');
  const [codeValue, setCodeValue] = useState('');

  const [result, setResult] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  if (!open) return null;

  const localIp = status?.listen?.split(':')[0] || localHost?.local_ip || '';
  const localName = localHost?.computer_name || '本机';

  const copyLocalIp = () => {
    if (!localIp) return;
    void navigator.clipboard.writeText(localIp);
    pushToast('success', '已复制本机局域网 IP', localIp);
  };

  const handleClose = () => {
    if (busy) {
      void client.cancelPairing();
      setBusy(false);
    }
    setOpen(false);
  };

  const handleKeyPair = async () => {
    if (!targetIp.trim()) {
      pushToast('warn', '请填写对方电脑的局域网 IP');
      return;
    }
    if (!secretKey.trim()) {
      pushToast('warn', '请填写双方约定的自定义连接密钥');
      return;
    }
    setBusy(true);
    setResult(
      '正在每 1 秒自动探测对方电脑（最长等待 120 秒）… 请在另一台电脑输入相同自定义密钥并点击「立即连接并保存」，双方确认后 3 秒内自动完成连接。'
    );
    const ok = await pairWithCustomKey(targetIp.trim(), secretKey.trim(), alias.trim() || undefined);
    setBusy(false);
    if (ok) {
      setTargetIp('');
      setSecretKey('');
      setAlias('');
      setResult(null);
      setOpen(false);
    } else {
      setResult('连接未完成，请确认双方 IP 正确、自定义密钥完全一致，且均已点击「立即连接并保存」。');
    }
  };

  const handleCodePair = async () => {
    const addr = codeAddress.trim() || (localIp ? `${localIp}:24872` : '');
    if (!addr) {
      pushToast('warn', '请填写局域网地址');
      return;
    }
    setBusy(true);
    setResult(null);
    try {
      const res = await client.startPairing(
        codeMode,
        addr.includes(':') ? addr : `${addr}:24872`,
        codeMode === 'connect' ? codeValue : undefined,
        alias.trim() || undefined
      );
      setResult(
        res.code
          ? `本机 6 位配对码：${res.code}\n请在另一台电脑输入这 6 位数字`
          : '配对成功，已保存至常用电脑并自动连接'
      );
      await refreshAll();
      pushToast('success', '6 位配对码流程完成');
    } catch (e) {
      setResult(String(e));
      pushToast('error', '配对未完成', String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4">
      <Card className="w-full max-w-md p-5 shadow-xl">
        <div className="flex items-center justify-between border-b border-[#E5E7EB] pb-3 dark:border-[#2D313A]">
          <div className="flex items-center gap-2">
            <Link2 className="h-4 w-4 text-[#2563EB]" />
            <h3 className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
              添加常用电脑并连接
            </h3>
          </div>
          <button
            type="button"
            onClick={handleClose}
            className="text-[#6B7280] hover:text-[#111827] dark:text-[#9CA3AF]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* 本机信息栏（一键复制 IP） */}
        <div className="mt-3 flex items-center justify-between rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 text-xs dark:border-[#343844] dark:bg-[#1A1C22]">
          <div className="min-w-0">
            <span className="text-[#6B7280] dark:text-[#9CA3AF]">本机：</span>
            <span className="font-semibold text-[#111827] dark:text-[#F3F4F6]">{localName}</span>
            {localIp && (
              <span className="ml-2 font-mono text-[#2563EB] dark:text-[#60A5FA]">{localIp}</span>
            )}
          </div>
          {localIp && (
            <button
              type="button"
              onClick={copyLocalIp}
              className="inline-flex shrink-0 items-center gap-1 rounded-md border border-[#E5E7EB] bg-[#FFFFFF] px-2 py-1 text-[11px] font-medium text-[#374151] hover:border-[#2563EB] hover:text-[#2563EB] dark:border-[#343844] dark:bg-[#23262D] dark:text-[#D1D5DB]"
            >
              <Copy className="h-3 w-3" />
              复制 IP
            </button>
          )}
        </div>

        {/* 方式切换 */}
        <div className="mt-3 grid grid-cols-2 gap-1.5 rounded-lg bg-[#F4F5F7] p-1 text-xs dark:bg-[#16181D]">
          <button
            type="button"
            onClick={() => {
              setTab('key');
              setResult(null);
            }}
            className={`rounded-md py-1.5 font-medium transition-colors ${
              tab === 'key'
                ? 'bg-[#FFFFFF] text-[#2563EB] shadow-sm dark:bg-[#23262D] dark:text-[#60A5FA]'
                : 'text-[#6B7280] dark:text-[#9CA3AF]'
            }`}
          >
            IP + 自定义密钥（推荐）
          </button>
          <button
            type="button"
            onClick={() => {
              setTab('code');
              setResult(null);
            }}
            className={`rounded-md py-1.5 font-medium transition-colors ${
              tab === 'code'
                ? 'bg-[#FFFFFF] text-[#2563EB] shadow-sm dark:bg-[#23262D] dark:text-[#60A5FA]'
                : 'text-[#6B7280] dark:text-[#9CA3AF]'
            }`}
          >
            6 位配对码（兼容）
          </button>
        </div>

        {tab === 'key' ? (
          <div className="mt-3.5 space-y-3 text-xs">
            {/* 局域网自动发现列表（点击即填 IP） */}
            <div className="rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] p-2.5 dark:border-[#343844] dark:bg-[#1A1C22]">
              <div className="flex items-center justify-between">
                <span className="font-medium text-[#374151] dark:text-[#D1D5DB]">
                  局域网发现的 TunaKVM 设备
                </span>
                <button
                  type="button"
                  disabled={discovering}
                  onClick={() => void discoverPeers()}
                  className="inline-flex items-center gap-1 rounded-md border border-[#E5E7EB] bg-[#FFFFFF] px-2 py-0.5 text-[11px] font-medium text-[#2563EB] hover:bg-[#EFF6FF] disabled:opacity-50 dark:border-[#343844] dark:bg-[#23262D] dark:text-[#60A5FA]"
                >
                  {discovering ? (
                    <Loader2 className="h-3 w-3 animate-spin" />
                  ) : (
                    <Radar className="h-3 w-3" />
                  )}
                  扫描局域网
                </button>
              </div>
              {discoveredPeers.length > 0 ? (
                <div className="mt-2 flex flex-wrap gap-1.5">
                  {discoveredPeers.map((d) => {
                    const ipOnly = d.address.split(':')[0] ?? d.address;
                    return (
                      <button
                        key={`${d.node_id}-${d.address}`}
                        type="button"
                        onClick={() => {
                          setTargetIp(ipOnly);
                          pushToast('info', `已填入设备 IP：${ipOnly}`, '请输入双方一致的自定义密钥后连接');
                        }}
                        className="inline-flex items-center gap-1.5 rounded-md border border-blue-200 bg-[#EFF6FF] px-2.5 py-1 font-mono text-[11px] text-[#1D4ED8] hover:bg-blue-100 dark:border-blue-500/30 dark:bg-blue-500/15 dark:text-blue-200"
                      >
                        <span>{ipOnly}</span>
                        {d.capabilities?.platform && (
                          <span className="font-sans text-[10px] opacity-75">
                            ({d.capabilities.platform})
                          </span>
                        )}
                      </button>
                    );
                  })}
                </div>
              ) : (
                <div className="mt-1 text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
                  点击「扫描局域网」自动发现同网段在线设备，或直接在下方输入对方 IP。
                </div>
              )}
            </div>

            <div>
              <label className="mb-1 block font-medium text-[#374151] dark:text-[#D1D5DB]">
                对方电脑局域网 IP <span className="text-[#EF4444]">*</span>
              </label>
              <input
                value={targetIp}
                onChange={(e) => setTargetIp(e.target.value)}
                placeholder="例如 192.168.1.20"
                className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 font-mono text-xs text-[#111827] outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#1A1C22] dark:text-[#F3F4F6]"
              />
            </div>

            <div>
              <label className="mb-1 block font-medium text-[#374151] dark:text-[#D1D5DB]">
                自定义连接密钥 <span className="text-[#EF4444]">*</span>
              </label>
              <input
                type="password"
                value={secretKey}
                onChange={(e) => setSecretKey(e.target.value)}
                placeholder="两台电脑输入同一串自定义密钥即可双向互信"
                className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 text-xs text-[#111827] outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#1A1C22] dark:text-[#F3F4F6]"
              />
            </div>

            <div>
              <label className="mb-1 block font-medium text-[#374151] dark:text-[#D1D5DB]">
                电脑备注名（选填）
              </label>
              <input
                value={alias}
                onChange={(e) => setAlias(e.target.value)}
                placeholder="留空则自动获取对方计算机名"
                className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 text-xs text-[#111827] outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#1A1C22] dark:text-[#F3F4F6]"
              />
            </div>
          </div>
        ) : (
          <div className="mt-3.5 space-y-3 text-xs">
            <div className="grid grid-cols-2 gap-2">
              <button
                type="button"
                onClick={() => setCodeMode('listen')}
                className={`rounded-lg border py-1.5 font-medium ${
                  codeMode === 'listen'
                    ? 'border-[#2563EB] bg-[#EFF6FF] text-[#2563EB] dark:bg-blue-500/15 dark:text-[#60A5FA]'
                    : 'border-[#E5E7EB] text-[#6B7280] dark:border-[#343844]'
                }`}
              >
                生成 6 位配对码
              </button>
              <button
                type="button"
                onClick={() => setCodeMode('connect')}
                className={`rounded-lg border py-1.5 font-medium ${
                  codeMode === 'connect'
                    ? 'border-[#2563EB] bg-[#EFF6FF] text-[#2563EB] dark:bg-blue-500/15 dark:text-[#60A5FA]'
                    : 'border-[#E5E7EB] text-[#6B7280] dark:border-[#343844]'
                }`}
              >
                输入对方配对码
              </button>
            </div>

            <div>
              <label className="mb-1 block text-[#6B7280] dark:text-[#9CA3AF]">
                {codeMode === 'listen' ? '本机监听地址（留空使用本机 IP）' : '对方局域网 IP'}
              </label>
              <input
                value={codeAddress}
                onChange={(e) => setCodeAddress(e.target.value)}
                placeholder={localIp ? `${localIp}:24872` : '192.168.1.20:24872'}
                className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 font-mono text-xs text-[#111827] outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#1A1C22] dark:text-[#F3F4F6]"
              />
            </div>

            {codeMode === 'connect' && (
              <div>
                <label className="mb-1 block text-[#6B7280] dark:text-[#9CA3AF]">
                  输入另一台电脑显示的 6 位数字
                </label>
                <input
                  value={codeValue}
                  maxLength={6}
                  onChange={(e) => setCodeValue(e.target.value.replace(/\D/g, ''))}
                  placeholder="000000"
                  className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 text-center font-mono text-lg tracking-[0.4em] text-[#111827] outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#1A1C22] dark:text-[#F3F4F6]"
                />
              </div>
            )}
          </div>
        )}

        {result && (
          <div className="mt-3 whitespace-pre-wrap rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] p-2.5 text-xs leading-relaxed text-[#374151] dark:border-[#343844] dark:bg-[#1A1C22] dark:text-[#D1D5DB]">
            {result}
          </div>
        )}

        <div className="mt-5 flex justify-end gap-2">
          <button
            type="button"
            onClick={handleClose}
            className="rounded-lg border border-[#E5E7EB] px-3.5 py-1.5 text-xs font-medium text-[#6B7280] hover:bg-[#F4F5F7] dark:border-[#343844] dark:text-[#9CA3AF]"
          >
            取消
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={() => void (tab === 'key' ? handleKeyPair() : handleCodePair())}
            className="inline-flex items-center gap-1.5 rounded-lg bg-[#2563EB] px-4 py-1.5 text-xs font-medium text-white hover:bg-blue-700 disabled:opacity-50"
          >
            {busy ? (
              <>
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
                正在连接校验…
              </>
            ) : tab === 'key' ? (
              '立即连接并保存'
            ) : (
              <>
                <KeyRound className="h-3.5 w-3.5" />
                {codeMode === 'listen' ? '生成配对码' : '确认配对'}
              </>
            )}
          </button>
        </div>
      </Card>
    </div>
  );
};
