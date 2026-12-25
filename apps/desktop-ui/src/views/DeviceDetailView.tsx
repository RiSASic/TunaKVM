import React, { useState } from 'react';
import {
  ArrowRightCircle,
  Clipboard,
  Maximize2,
  Monitor,
  MoreHorizontal,
  ShieldOff,
  Trash2,
  Usb,
  Volume2,
  VolumeX,
} from 'lucide-react';
import { Badge, Card, Switch } from '@/components/ui';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';
import {
  connectionQualityLabel,
  FRIENDLY_INPUT_SOURCES,
  friendlyDeviceName,
  friendlyInputName,
  shortFp,
} from '@/lib/i18n';

export const DeviceDetailView: React.FC = () => {
  const selectedDeviceId = useTunaKvmStore((s) => s.selectedDeviceId);
  const status = useTunaKvmStore((s) => s.status);
  const modeStatus = useTunaKvmStore((s) => s.modeStatus);
  const topology = useTunaKvmStore((s) => s.topology);
  const localHost = useTunaKvmStore((s) => s.localHost);
  const favorites = useTunaKvmStore((s) => s.favorites);
  const usbList = useTunaKvmStore((s) => s.usbList);
  const displays = useTunaKvmStore((s) => s.displays);
  const displayProbes = useTunaKvmStore((s) => s.displayProbes);
  const permissions = useTunaKvmStore((s) => s.permissions);
  const deviceAliases = useTunaKvmStore((s) => s.deviceAliases);
  const inputAliases = useTunaKvmStore((s) => s.inputAliases);

  const switchFocus = useTunaKvmStore((s) => s.switchFocus);
  const emergencyRelease = useTunaKvmStore((s) => s.emergencyRelease);
  const setWorkMode = useTunaKvmStore((s) => s.setWorkMode);
  const setAudioTransceiver = useTunaKvmStore((s) => s.setAudioTransceiver);
  const setPeerAudio = useTunaKvmStore((s) => s.setPeerAudio);
  const assignUsb = useTunaKvmStore((s) => s.assignUsb);
  const setDisplayInput = useTunaKvmStore((s) => s.setDisplayInput);
  const toggleBlacklist = useTunaKvmStore((s) => s.toggleBlacklist);
  const renameDevice = useTunaKvmStore((s) => s.renameDevice);
  const removeFavoritePeer = useTunaKvmStore((s) => s.removeFavoritePeer);
  const setTab = useTunaKvmStore((s) => s.setTab);
  const pushToast = useTunaKvmStore((s) => s.pushToast);

  const [menuOpen, setMenuOpen] = useState(false);
  const [signalOpen, setSignalOpen] = useState(false);

  const localId = status?.node_id ?? 'local';
  const isLocal = !selectedDeviceId || selectedDeviceId === localId;
  const peer = isLocal
    ? null
    : status?.peers.find((p) => p.id === selectedDeviceId) ?? null;
  const fav = isLocal
    ? null
    : favorites.find((f) => f.id === selectedDeviceId) ?? null;

  const nodeId = isLocal ? localId : selectedDeviceId ?? localId;
  const isOnline = isLocal ? Boolean(status?.listening) : Boolean(peer);
  const ip = isLocal
    ? status?.listen?.split(':')[0] || localHost?.local_ip
    : (peer?.address ?? fav?.address)?.split(':')[0];
  const name = isLocal
    ? friendlyDeviceName(nodeId, ip, true, deviceAliases, localHost?.computer_name)
    : deviceAliases[nodeId] ||
      fav?.alias ||
      friendlyDeviceName(nodeId, ip, false, deviceAliases);

  const isControlling = isLocal ? status?.focus === 'local' : status?.focus === nodeId;
  const isTakeoverTarget =
    !isLocal && modeStatus?.mode === 'takeover' && modeStatus?.target === nodeId;
  const monitors = isLocal
    ? topology?.local.monitors ?? []
    : topology?.peers.find((p) => p.node_id === nodeId)?.monitors ?? [];

  const peerAudio = !isLocal
    ? status?.audio?.settings?.peers?.[nodeId] ?? { gain: 1, mute: false, output: null }
    : null;
  const volPct = peerAudio ? Math.round(peerAudio.gain * 100) : 100;

  const shareableUsb = usbList?.devices.find((d) => !d.protected_reason);
  const usbLease = shareableUsb ? usbList?.state.leases[shareableUsb.fingerprint] : undefined;
  const usbLentHere = Boolean(usbLease && usbLease.owner === nodeId && usbLease.state === 'active');

  const primaryDisplay = displays.find(d => d.policy?.ddc_supported !== false);
  const primaryProbe = primaryDisplay ? displayProbes[primaryDisplay.id] : undefined;
  const clipboardBlocked = !isLocal && permissions.clipboardBlacklist.includes(nodeId);

  const handleRename = () => {
    setMenuOpen(false);
    const next = window.prompt('输入这台电脑的新备注名：', name);
    if (next !== null) {
      renameDevice(nodeId, next);
      pushToast('success', '已更新电脑备注名');
    }
  };

  const handleRemove = async () => {
    setMenuOpen(false);
    if (!window.confirm(`确定要从「常用电脑」中移除「${name}」吗？移除后将不再自动连接。`)) {
      return;
    }
    await removeFavoritePeer(nodeId);
    setTab('console');
  };

  return (
    <div className="space-y-4">
      {/* 顶部栏 */}
      <div className="flex items-center justify-between">
        <div className="flex flex-wrap items-center gap-2.5">
          <span
            className={`h-2.5 w-2.5 rounded-full ${isOnline ? 'bg-[#10B981]' : 'bg-[#9CA3AF]'}`}
          />
          <h1 className="text-lg font-semibold text-[#111827] dark:text-[#F3F4F6]">{name}</h1>
          {ip && <span className="font-mono text-xs text-[#6B7280] dark:text-[#9CA3AF]">{ip}</span>}
          <Badge tone={isOnline ? 'green' : 'neutral'}>{isOnline ? '在线' : '离线'}</Badge>
          {peer && <Badge tone="blue">{connectionQualityLabel(peer.rtt_ms)}</Badge>}
        </div>

        <div className="relative">
          <button
            type="button"
            onClick={() => setMenuOpen(!menuOpen)}
            className="flex h-8 w-8 items-center justify-center rounded-lg border border-[#E5E7EB] bg-[#FFFFFF] text-[#6B7280] hover:bg-[#F4F5F7] hover:text-[#111827] dark:border-[#343844] dark:bg-[#23262D] dark:text-[#9CA3AF]"
          >
            <MoreHorizontal className="h-4 w-4" />
          </button>
          {menuOpen && (
            <div className="absolute right-0 top-10 z-30 w-44 rounded-xl border border-[#E5E7EB] bg-[#FFFFFF] p-1.5 text-xs shadow-lg dark:border-[#343844] dark:bg-[#23262D]">
              <button
                type="button"
                onClick={handleRename}
                className="flex w-full rounded-lg px-2.5 py-2 text-left text-[#111827] hover:bg-[#F4F5F7] dark:text-[#F3F4F6] dark:hover:bg-[#2A2D36]"
              >
                修改电脑备注名
              </button>
              <button
                type="button"
                onClick={() => {
                  setMenuOpen(false);
                  pushToast('info', '设备身份标识', shortFp(nodeId, 24));
                }}
                className="flex w-full rounded-lg px-2.5 py-2 text-left text-[#111827] hover:bg-[#F4F5F7] dark:text-[#F3F4F6] dark:hover:bg-[#2A2D36]"
              >
                查看设备指纹
              </button>
              {!isLocal && (
                <button
                  type="button"
                  onClick={() => void handleRemove()}
                  className="flex w-full items-center gap-1.5 rounded-lg px-2.5 py-2 text-left text-[#EF4444] hover:bg-red-50 dark:hover:bg-red-500/10"
                >
                  <Trash2 className="h-3.5 w-3.5" />
                  移出常用电脑
                </button>
              )}
            </div>
          )}
        </div>
      </div>

      {/* 状态横幅 */}
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-blue-200 bg-[#EFF6FF] px-4 py-3.5 dark:border-blue-500/30 dark:bg-blue-500/15">
        <div className="flex items-center gap-2.5">
          <ArrowRightCircle className="h-5 w-5 shrink-0 text-[#2563EB] dark:text-[#60A5FA]" />
          <div>
            <div className="text-sm font-semibold text-[#1E3A8A] dark:text-blue-100">
              {!isOnline
                ? '这台常用电脑当前离线'
                : isTakeoverTarget
                  ? '正在全屏接管这台电脑的屏幕'
                  : isControlling
                    ? isLocal
                      ? '键鼠当前正控制本机'
                      : '键鼠正在控制这台电脑'
                    : '已加密直连，随时可切过去控制'}
            </div>
            <div className="text-xs text-[#3B82F6] dark:text-blue-300">
              {!isOnline
                ? '对方开机并打开 TunaKVM 后将自动重连，无需重新配对'
                : isTakeoverTarget
                  ? '按 Ctrl+Alt+F12 或点击右侧按钮可立即恢复副机原画面'
                  : isControlling
                    ? '随时可按 Ctrl+Alt+F12 瞬间收回控制权'
                    : '点击右侧按钮或将鼠标滑过蓝线即可切过去'}
            </div>
          </div>
        </div>

        {isOnline &&
          (isTakeoverTarget ? (
            <button
              type="button"
              onClick={() => void setWorkMode('coop')}
              className="rounded-lg bg-[#2563EB] px-3.5 py-1.5 text-xs font-semibold text-white hover:bg-blue-700"
            >
              退出接管并恢复画面
            </button>
          ) : isControlling && !isLocal ? (
            <button
              type="button"
              onClick={() => void emergencyRelease()}
              className="rounded-lg border border-[#EF4444] bg-[#FFFFFF] px-3.5 py-1.5 text-xs font-semibold text-[#EF4444] hover:bg-[#EF4444] hover:text-white dark:bg-[#1E2025]"
            >
              收回控制权 (Ctrl+Alt+F12)
            </button>
          ) : !isControlling ? (
            <button
              type="button"
              onClick={() => void switchFocus(isLocal ? 'local' : nodeId)}
              className="rounded-lg bg-[#2563EB] px-4 py-1.5 text-xs font-semibold text-white hover:bg-blue-700"
            >
              立即切过去控制
            </button>
          ) : null)}
      </div>

      {/* 屏幕缩略图与四联快捷栏 */}
      <Card className="overflow-hidden">
        <div className="flex flex-wrap items-center justify-between gap-4 p-5">
          <div className="flex items-center gap-3">
            {monitors.length > 0 ? (
              monitors.map((m, idx) => {
                const isPortrait = m.physical[1] > m.physical[0];
                return (
                  <div
                    key={`${m.name}-${idx}`}
                    className={`flex flex-col items-center justify-center rounded-lg border border-[#CBD5E1] bg-[#F9FAFB] px-2 text-center dark:border-[#3E4350] dark:bg-[#1A1C22] ${
                      isPortrait ? 'h-24 w-14' : 'h-20 w-32'
                    }`}
                  >
                    <Monitor className="mb-1 h-4 w-4 text-[#2563EB]" />
                    <span className="truncate text-[10px] font-medium text-[#111827] dark:text-[#F3F4F6]">
                      {isPortrait ? '竖屏' : m.primary ? '主屏' : '副屏'}
                    </span>
                    <span className="font-mono text-[9px] text-[#6B7280] tabular-nums">
                      {m.physical[0]}×{m.physical[1]}
                    </span>
                  </div>
                );
              })
            ) : (
              <div className="flex h-20 w-36 flex-col items-center justify-center rounded-lg border border-dashed border-[#CBD5E1] bg-[#F9FAFB] text-xs text-[#6B7280] dark:border-[#3E4350] dark:bg-[#1A1C22]">
                <Monitor className="mb-1 h-4 w-4 opacity-50" />
                {isOnline ? '已连接屏幕' : '离线未读取'}
              </div>
            )}
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <Badge tone={status?.audio?.receive_enabled ? 'green' : 'neutral'}>
              <Volume2 className="h-3 w-3" />
              {status?.audio?.receive_enabled ? '正在接收对方声音' : '未接收对方声音'}
            </Badge>
            <Badge tone={usbLentHere ? 'blue' : 'neutral'}>
              <Usb className="h-3 w-3" />
              {usbLentHere ? '正借用 U盘' : '未借用 U盘'}
            </Badge>
            <Badge tone={clipboardBlocked ? 'amber' : 'green'}>
              <Clipboard className="h-3 w-3" />
              {clipboardBlocked ? '已屏蔽复制粘贴' : '复制粘贴互通'}
            </Badge>
          </div>
        </div>

        <div className="grid grid-cols-2 divide-x divide-[#E5E7EB] border-t border-[#E5E7EB] bg-[#F9FAFB] sm:grid-cols-4 dark:divide-[#2D313A] dark:border-[#2D313A] dark:bg-[#1A1C22]">
          <button
            type="button"
            disabled={!isOnline}
            onClick={() => void switchFocus(isLocal ? 'local' : nodeId)}
            className="flex items-center justify-center gap-1.5 py-3 text-xs font-medium text-[#111827] transition-colors hover:bg-[#EFF6FF] hover:text-[#2563EB] disabled:opacity-45 dark:text-[#F3F4F6] dark:hover:bg-blue-500/10"
          >
            切过去控制
          </button>
          {!isLocal ? (
            <button
              type="button"
              disabled={!isOnline}
              onClick={() =>
                void (isTakeoverTarget
                  ? setWorkMode('coop')
                  : setWorkMode('takeover', nodeId))
              }
              className="flex items-center justify-center gap-1.5 py-3 text-xs font-medium text-[#111827] transition-colors hover:bg-[#EFF6FF] hover:text-[#2563EB] disabled:opacity-45 dark:text-[#F3F4F6] dark:hover:bg-blue-500/10"
            >
              <Maximize2 className="h-3.5 w-3.5" />
              {isTakeoverTarget ? '退出全屏接管' : '全屏接管屏幕'}
            </button>
          ) : (
            <button
              type="button"
              disabled={!isOnline}
              onClick={() => void setAudioTransceiver({ receive_enabled: !status?.audio?.receive_enabled })}
              className="flex items-center justify-center gap-1.5 py-3 text-xs font-medium text-[#111827] transition-colors hover:bg-[#EFF6FF] hover:text-[#2563EB] disabled:opacity-45 dark:text-[#F3F4F6] dark:hover:bg-blue-500/10"
            >
              {status?.audio?.receive_enabled ? '关闭接收声音' : '开启接收声音'}
            </button>
          )}
          <button
            type="button"
            disabled={!isOnline || !shareableUsb}
            onClick={() =>
              shareableUsb &&
              void assignUsb(shareableUsb.fingerprint, usbLentHere ? 'local' : nodeId)
            }
            className="flex items-center justify-center gap-1.5 py-3 text-xs font-medium text-[#111827] transition-colors hover:bg-[#EFF6FF] hover:text-[#2563EB] disabled:opacity-45 dark:text-[#F3F4F6] dark:hover:bg-blue-500/10"
          >
            {usbLentHere ? '收回 U盘' : '把U盘借给它'}
          </button>
          <button
            type="button"
            disabled={!primaryDisplay}
            onClick={() => setSignalOpen(!signalOpen)}
            className="flex items-center justify-center gap-1.5 py-3 text-xs font-medium text-[#111827] transition-colors hover:bg-[#EFF6FF] hover:text-[#2563EB] disabled:opacity-45 dark:text-[#F3F4F6] dark:hover:bg-blue-500/10"
          >
            切换屏幕信号
          </button>
        </div>

        {signalOpen && primaryDisplay && (
          <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[#E5E7EB] bg-[#FFFFFF] px-4 py-3 text-xs dark:border-[#2D313A] dark:bg-[#23262D]">
            <span className="text-[#6B7280] dark:text-[#9CA3AF]">
              当前信号源：
              <strong className="ml-1 text-[#111827] dark:text-[#F3F4F6]">
                {friendlyInputName(primaryProbe?.input?.current, inputAliases)}
              </strong>
            </span>
            <div className="flex flex-wrap items-center gap-1.5">
              {FRIENDLY_INPUT_SOURCES.map((src) => (
                <button
                  key={src.code}
                  type="button"
                  onClick={() => void setDisplayInput(primaryDisplay.id, src.code)}
                  className="rounded-md border border-[#E5E7EB] bg-[#F9FAFB] px-2.5 py-1 text-xs font-medium text-[#111827] hover:border-[#2563EB] hover:bg-[#EFF6FF] hover:text-[#2563EB] dark:border-[#343844] dark:bg-[#1A1C22] dark:text-[#F3F4F6]"
                >
                  {inputAliases[src.code] ?? src.short}
                </button>
              ))}
            </div>
          </div>
        )}
      </Card>

      {/* 单机独立音量与剪贴板屏蔽 */}
      {!isLocal && peerAudio && (
        <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
          <Card className="p-4">
            <div className="mb-3 flex items-center justify-between">
              <span className="text-xs font-semibold text-[#111827] dark:text-[#F3F4F6]">
                这台电脑的独立音量
              </span>
              <span className="font-mono text-xs tabular-nums text-[#2563EB]">
                {peerAudio.mute ? '已静音' : `${volPct}%`}
              </span>
            </div>
            <div className="flex items-center gap-3">
              <button
                type="button"
                disabled={!isOnline}
                onClick={() => void setPeerAudio(nodeId, { mute: !peerAudio.mute })}
                className={`flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border disabled:opacity-45 ${
                  peerAudio.mute
                    ? 'border-red-200 bg-red-50 text-[#EF4444]'
                    : 'border-[#E5E7EB] bg-[#F9FAFB] text-[#4B5563] dark:border-[#343844] dark:bg-[#1A1C22]'
                }`}
              >
                {peerAudio.mute ? <VolumeX className="h-4 w-4" /> : <Volume2 className="h-4 w-4" />}
              </button>
              <input
                type="range"
                min={0}
                max={200}
                step={5}
                value={volPct}
                disabled={!isOnline || peerAudio.mute}
                onChange={(e) =>
                  void setPeerAudio(nodeId, { gain: Number(e.target.value) / 100 })
                }
                className="flat-slider flex-1"
              />
            </div>
          </Card>

          <Card className="flex items-center justify-between p-4">
            <div className="min-w-0 pr-3">
              <div className="flex items-center gap-1.5 text-xs font-semibold text-[#111827] dark:text-[#F3F4F6]">
                <ShieldOff className="h-3.5 w-3.5 text-[#F59E0B]" />
                临时屏蔽与它的复制粘贴
              </div>
              <p className="mt-1 text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
                开启后将它加入剪贴板排除名单，不再互相发送文字和截图
              </p>
            </div>
            <Switch
              checked={clipboardBlocked}
              onChange={() => {
                toggleBlacklist('clipboardBlacklist', nodeId);
                pushToast(
                  'info',
                  clipboardBlocked
                    ? `已恢复与「${name}」的复制粘贴互通`
                    : `已临时屏蔽与「${name}」的复制粘贴`
                );
              }}
            />
          </Card>
        </div>
      )}
    </div>
  );
};
