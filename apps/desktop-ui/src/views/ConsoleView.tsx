import React, { useRef, useState } from 'react';
import {
  AlertOctagon,
  ArrowDown,
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  Clipboard,
  Copy,
  Edit3,
  GripVertical,
  KeyRound,
  Layers,
  Link2,
  Loader2,
  Maximize2,
  Monitor,
  MonitorSmartphone,
  Play,
  Radar,
  ShieldAlert,
  Usb,
  Volume2,
  VolumeX,
  X,
} from 'lucide-react';
import { Badge, Card, Switch } from '@/components/ui';
import { DisplayMatrixPanel } from '@/components/DisplayMatrixPanel';
import { DeviceGroupPanel } from '@/components/DeviceGroupPanel';
import { GroupServerPanel } from '@/components/GroupServerPanel';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';
import { connectionQualityLabel, friendlyDeviceName } from '@/lib/i18n';
import { platformShortcut } from '@/lib/platform';
import type { MonitorInfo, StitchSide } from '@/types/rpc';

const EDGE_BUTTONS: Array<{ side: StitchSide; label: string; icon: React.ComponentType<{ className?: string }> }> = [
  { side: 'left', label: '副机在左', icon: ArrowLeft },
  { side: 'right', label: '副机在右', icon: ArrowRight },
  { side: 'top', label: '副机在上', icon: ArrowUp },
  { side: 'bottom', label: '副机在下', icon: ArrowDown },
];

export const ConsoleView: React.FC = () => {
  const status = useTunaKvmStore((s) => s.status);
  const modeStatus = useTunaKvmStore((s) => s.modeStatus);
  const topology = useTunaKvmStore((s) => s.topology);
  const localHost = useTunaKvmStore((s) => s.localHost);
  const favorites = useTunaKvmStore((s) => s.favorites);
  const deviceAliases = useTunaKvmStore((s) => s.deviceAliases);
  const stitchSide = useTunaKvmStore((s) => s.stitchSide);
  const autoEdgeSwitch = useTunaKvmStore((s) => s.autoEdgeSwitch);
  const permissions = useTunaKvmStore((s) => s.permissions);
  const discoveredPeers = useTunaKvmStore((s) => s.discoveredPeers);
  const discovering = useTunaKvmStore((s) => s.discovering);

  const setPeerEdge = useTunaKvmStore((s) => s.setPeerEdge);
  const setAutoEdgeSwitch = useTunaKvmStore((s) => s.setAutoEdgeSwitch);
  const setWorkMode = useTunaKvmStore((s) => s.setWorkMode);
  const discoverPeers = useTunaKvmStore((s) => s.discoverPeers);
  const refreshDisplayMatrix = useTunaKvmStore((s) => s.refreshDisplayMatrix);
  const updatePermissions = useTunaKvmStore((s) => s.updatePermissions);
  const switchFocus = useTunaKvmStore((s) => s.switchFocus);
  const emergencyRelease = useTunaKvmStore((s) => s.emergencyRelease);
  const setAudioTransceiver = useTunaKvmStore((s) => s.setAudioTransceiver);
  const setPeerAudio = useTunaKvmStore((s) => s.setPeerAudio);
  const renameDevice = useTunaKvmStore((s) => s.renameDevice);
  const pairWithCustomKey = useTunaKvmStore((s) => s.pairWithCustomKey);
  const startDaemon = useTunaKvmStore((s) => s.startDaemon);
  const setPairModalOpen = useTunaKvmStore((s) => s.setPairModalOpen);
  const pushToast = useTunaKvmStore((s) => s.pushToast);

  // 拖拽状态
  const localBoxRef = useRef<HTMLDivElement>(null);
  const dragStartRef = useRef<{ x: number; y: number } | null>(null);
  const dragMovedRef = useRef(false);
  const [draggingPeer, setDraggingPeer] = useState(false);
  const [hoverSide, setHoverSide] = useState<StitchSide | null>(null);

  // 首次空状态引导表单
  const [firstIp, setFirstIp] = useState('');
  const [firstKey, setFirstKey] = useState('');
  const [firstAlias, setFirstAlias] = useState('');
  const [firstBusy, setFirstBusy] = useState(false);

  // 接管确认弹窗 & 扩展屏矩阵面板展开状态
  const [takeoverModalOpen, setTakeoverModalOpen] = useState(false);
  const [takeoverTarget, setTakeoverTarget] = useState('');
  const [switchingMode, setSwitchingMode] = useState(false);
  const [showMatrixView, setShowMatrixView] = useState(false);

  const running = Boolean(status?.listening);
  const localId = status?.node_id ?? 'local';
  const localIp = status?.listen?.split(':')[0] || localHost?.local_ip || '';
  const localName = friendlyDeviceName(
    localId,
    localIp,
    true,
    deviceAliases,
    localHost?.computer_name
  );

  const selectedPeerId = useTunaKvmStore((s) => s.selectedPeerId);
  const setSelectedPeerId = useTunaKvmStore((s) => s.setSelectedPeerId);

  const peers = status?.peers ?? [];
  const peer0 =
    (selectedPeerId ? peers.find((p) => p.id === selectedPeerId) : undefined) ??
    peers[0] ??
    null;
  const fav0 = peer0
    ? favorites.find((f) => f.id === peer0.id)
    : favorites[0] ?? null;
  const peer0Ip = peer0?.address.split(':')[0] ?? fav0?.address.split(':')[0];
  const peer0Name = peer0
    ? deviceAliases[peer0.id] || fav0?.alias || friendlyDeviceName(peer0.id, peer0Ip, false, deviceAliases)
    : fav0
      ? deviceAliases[fav0.id] || fav0.alias
      : null;

  const isEmptyOnboarding = favorites.length === 0 && peers.length === 0;
  const workMode = modeStatus?.mode ?? status?.mode?.mode ?? 'coop';
  const isTakeover = workMode === 'takeover';
  const isExtend = workMode === 'extend' || showMatrixView;
  const focusIsLocal = !status || status.focus === 'local';
  const selectedTopoPeer =
    (peer0 ? topology?.peers.find((p) => p.node_id === peer0.id) : undefined) ?? topology?.peers[0];
  const effectiveSide: StitchSide = hoverSide ?? selectedTopoPeer?.edge ?? stitchSide;

  const localMonitors: MonitorInfo[] = topology?.local.monitors ?? [];
  const peerMonitors: MonitorInfo[] = selectedTopoPeer?.monitors ?? [];

  const copyLocalIp = () => {
    if (!localIp) return;
    void navigator.clipboard.writeText(localIp);
    pushToast('success', '已复制本机局域网 IP', localIp);
  };

  const handleRenameLocal = () => {
    const next = window.prompt('修改本机显示昵称：', localName);
    if (next !== null) {
      renameDevice(localId, next);
      pushToast('success', '已更新本机昵称');
    }
  };

  const handleFirstConnect = async () => {
    if (!firstIp.trim()) {
      pushToast('warn', '请输入对方电脑局域网 IP');
      return;
    }
    if (!firstKey.trim()) {
      pushToast('warn', '请输入自定义连接密钥');
      return;
    }
    setFirstBusy(true);
    const ok = await pairWithCustomKey(
      firstIp.trim(),
      firstKey.trim(),
      firstAlias.trim() || undefined
    );
    setFirstBusy(false);
    if (ok) {
      setFirstIp('');
      setFirstKey('');
      setFirstAlias('');
    }
  };

  const handleOpenTakeover = () => {
    const targetPeer = peer0 ?? peers[0];
    if (!targetPeer) {
      pushToast('warn', '暂无在线副机可接管', '请先确认目标电脑已开机并在线');
      return;
    }
    setTakeoverTarget(targetPeer.id);
    setTakeoverModalOpen(true);
  };

  const handleConfirmTakeover = async () => {
    if (!takeoverTarget) return;
    setSwitchingMode(true);
    setTakeoverModalOpen(false);
    await setWorkMode('takeover', takeoverTarget);
    setSwitchingMode(false);
  };

  const handleSwitchCoop = async () => {
    setShowMatrixView(false);
    setSwitchingMode(true);
    await setWorkMode('coop');
    setSwitchingMode(false);
  };

  const handleOpenExtendMatrix = async () => {
    setShowMatrixView(true);
    await refreshDisplayMatrix();
  };

  // 真四向拖拽落点计算（以本机卡片中心为原点，准确判定左/右/上/下四个方向）
  const handlePeerPointerDown = (e: React.PointerEvent) => {
    if (!peer0 || isTakeover) return;
    e.stopPropagation();
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    dragStartRef.current = { x: e.clientX, y: e.clientY };
    dragMovedRef.current = false;
    setDraggingPeer(true);
    setHoverSide(effectiveSide);
  };

  const handlePeerPointerMove = (e: React.PointerEvent) => {
    if (!draggingPeer || !localBoxRef.current) return;
    if (dragStartRef.current) {
      const dist = Math.hypot(
        e.clientX - dragStartRef.current.x,
        e.clientY - dragStartRef.current.y
      );
      if (dist > 6) dragMovedRef.current = true;
    }
    const rect = localBoxRef.current.getBoundingClientRect();
    const cx = rect.left + rect.width / 2;
    const cy = rect.top + rect.height / 2;
    const dx = e.clientX - cx;
    const dy = e.clientY - cy;
    // 适度放宽左右判定，避免横向拖动误判上下
    if (Math.abs(dx) * 0.85 >= Math.abs(dy)) {
      setHoverSide(dx < 0 ? 'left' : 'right');
    } else {
      setHoverSide(dy < 0 ? 'top' : 'bottom');
    }
  };

  const handlePeerPointerUp = (e: React.PointerEvent) => {
    if (!draggingPeer) return;
    (e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId);
    const moved = dragMovedRef.current;
    const nextSide = hoverSide;
    setDraggingPeer(false);
    setHoverSide(null);
    dragStartRef.current = null;
    if (moved && nextSide && nextSide !== stitchSide) {
      void setPeerEdge(peer0?.id ?? null, nextSide);
    } else if (!moved && peer0) {
      void switchFocus(peer0.id);
    }
  };

  const renderScreenBox = (m: MonitorInfo, isPeer: boolean, idx: number) => {
    const isPortrait = m.physical[1] > m.physical[0];
    const sizeCls = isPortrait
      ? 'w-[72px] h-[116px]'
      : isPeer
        ? 'w-[122px] h-[74px]'
        : 'w-[136px] h-[82px]';
    const label = isPortrait ? '竖屏' : m.primary ? '主屏' : `副屏 ${idx + 1}`;

    return (
      <div
        key={`${m.name}-${idx}`}
        className={`flex shrink-0 flex-col items-center justify-center overflow-hidden rounded-lg border px-1.5 text-center ${sizeCls} ${
          isPeer
            ? 'border-emerald-300 bg-emerald-50/80 text-emerald-800 dark:border-emerald-500/50 dark:bg-emerald-500/15 dark:text-emerald-200'
            : m.primary
              ? 'border-[#2563EB] bg-[#EFF6FF] text-[#1D4ED8] dark:border-[#3B82F6] dark:bg-blue-500/20 dark:text-blue-200'
              : 'border-[#CBD5E1] bg-[#FFFFFF] text-[#374151] dark:border-[#3E4350] dark:bg-[#2A2D36] dark:text-[#D1D5DB]'
        }`}
      >
        <span className="max-w-full truncate text-[11px] font-semibold leading-tight">
          {label}
        </span>
        <span className="mt-0.5 max-w-full truncate font-mono text-[10px] leading-tight opacity-80 tabular-nums">
          {m.physical[0]}×{m.physical[1]}
        </span>
      </div>
    );
  };

  const renderDropHint = (side: StitchSide, label: string) => {
    const active = hoverSide === side;
    return (
      <div
        className={`flex items-center justify-center rounded-xl border-2 border-dashed px-4 py-2 text-xs font-medium transition-colors ${
          active
            ? 'border-[#2563EB] bg-[#EFF6FF] text-[#2563EB] dark:border-[#60A5FA] dark:bg-blue-500/20 dark:text-[#60A5FA]'
            : 'border-[#CBD5E1] bg-[#FFFFFF]/70 text-[#9CA3AF] dark:border-[#3E4350] dark:bg-[#1E2025]/70'
        }`}
      >
        松手放置到{label}
      </div>
    );
  };

  const localGroup = (
    <div
      ref={localBoxRef}
      onClick={() => running && !isTakeover && void switchFocus('local')}
      className={`relative rounded-xl border-2 p-3 transition-colors ${
        running && !isTakeover ? 'cursor-pointer' : ''
      } ${
        running && focusIsLocal
          ? 'border-[#2563EB] bg-[#EFF6FF]/45 dark:border-[#3B82F6] dark:bg-blue-500/10'
          : 'border-[#E5E7EB] bg-[#FFFFFF] dark:border-[#343844] dark:bg-[#1E2025]'
      }`}
    >
      <div className="mb-2 flex items-center justify-between gap-2">
        <span className="flex items-center gap-1.5 text-xs font-semibold text-[#111827] dark:text-[#F3F4F6]">
          <span
            className={`h-2 w-2 rounded-full ${running ? 'bg-[#10B981]' : 'bg-[#9CA3AF]'}`}
          />
          {localName}
          {localIp && (
            <span className="font-mono text-[10px] font-normal text-[#6B7280] dark:text-[#9CA3AF]">
              ({localIp})
            </span>
          )}
        </span>
        {running && focusIsLocal && <Badge tone="blue">本机控制中</Badge>}
      </div>
      {localMonitors.length > 0 ? (
        <div className="flex items-center justify-center gap-2">
          {[...localMonitors]
            .sort((a, b) => a.rect[0] - b.rect[0])
            .map((m, idx) => renderScreenBox(m, false, idx))}
        </div>
      ) : (
        <div className="flex h-[82px] w-[156px] flex-col items-center justify-center rounded-lg border border-dashed border-[#D1D5DB] bg-[#F9FAFB] text-center text-[11px] text-[#6B7280] dark:border-[#3E4350] dark:bg-[#1A1C22]">
          <Monitor className="mb-1 h-4 w-4 opacity-60" />
          <span>{running ? '正在读取本机屏幕…' : '开启服务后读取屏幕'}</span>
        </div>
      )}
    </div>
  );

  const peerGroup =
    peer0 && peer0Name ? (
      <div
        onPointerDown={handlePeerPointerDown}
        onPointerMove={handlePeerPointerMove}
        onPointerUp={handlePeerPointerUp}
        title={
          isTakeover
            ? '全屏接管模式运行中'
            : '按住可拖动到本机的左、右、上、下四个方向；单击可切换控制权'
        }
        className={`relative rounded-xl border-2 p-3 transition-colors select-none ${
          isTakeover
            ? 'border-[#2563EB] bg-[#EFF6FF]/60 dark:border-[#3B82F6] dark:bg-blue-500/15'
            : draggingPeer
              ? 'cursor-grabbing border-[#2563EB] bg-[#EFF6FF] shadow-md dark:bg-blue-500/20'
              : !focusIsLocal
                ? 'cursor-grab border-[#10B981] bg-emerald-50/45 dark:border-emerald-500 dark:bg-emerald-500/10'
                : 'cursor-grab border-emerald-200 bg-[#FFFFFF] hover:border-emerald-400 dark:border-emerald-500/35 dark:bg-[#1E2025]'
        }`}
      >
        <div className="mb-2 flex items-center justify-between gap-2">
          <span className="flex items-center gap-1 text-xs font-semibold text-[#111827] dark:text-[#F3F4F6]">
            {!isTakeover && <GripVertical className="h-3.5 w-3.5 text-[#9CA3AF]" />}
            {peer0Name}
          </span>
          {isTakeover ? (
            <Badge tone="blue">已被接管扩展</Badge>
          ) : !focusIsLocal ? (
            <Badge tone="green">正在控制</Badge>
          ) : (
            <span className="text-[10px] text-[#6B7280] dark:text-[#9CA3AF]">可拖动换位</span>
          )}
        </div>
        <div className="flex items-center justify-center gap-2">
          {peerMonitors.length > 0 ? (
            peerMonitors.map((m, idx) => renderScreenBox(m, true, idx))
          ) : (
            <div className="flex h-[74px] w-[122px] flex-col items-center justify-center rounded-lg border border-emerald-200 bg-emerald-50/50 text-[11px] text-emerald-700 dark:border-emerald-500/30 dark:bg-emerald-500/10 dark:text-emerald-300">
              <Monitor className="mb-1 h-4 w-4" />
              <span>已连接屏幕</span>
            </div>
          )}
        </div>
      </div>
    ) : (
      <div className="flex max-w-[260px] flex-col items-center justify-center rounded-xl border border-dashed border-[#CBD5E1] bg-[#FFFFFF] px-5 py-6 text-center dark:border-[#3E4350] dark:bg-[#1E2025]">
        <div className="text-xs font-semibold text-[#111827] dark:text-[#F3F4F6]">
          {fav0 ? `正在等待「${peer0Name}」上线…` : '尚未连接其他电脑'}
        </div>
        <p className="mt-1.5 text-[11px] leading-relaxed text-[#6B7280] dark:text-[#9CA3AF]">
          {fav0
            ? '对方电脑打开 TunaKVM 后，后台服务将在数秒内自动加密直连，无需重新输入密钥'
            : '添加常用电脑后即可在此拖拽排列屏幕方向'}
        </p>
      </div>
    );

  const seamLineHorizontal = (
    <div className="flex flex-col items-center gap-1 px-1">
      <div className="h-20 w-1 rounded-full bg-[#2563EB] dark:bg-[#3B82F6]" />
      <span className="whitespace-nowrap rounded bg-[#EFF6FF] px-1.5 py-0.5 text-[10px] font-medium text-[#2563EB] dark:bg-blue-500/20 dark:text-[#60A5FA]">
        穿越蓝线控制
      </span>
    </div>
  );

  const seamLineVertical = (
    <div className="flex items-center gap-2 py-0.5">
      <div className="h-1 w-28 rounded-full bg-[#2563EB] dark:bg-[#3B82F6]" />
      <span className="whitespace-nowrap rounded bg-[#EFF6FF] px-1.5 py-0.5 text-[10px] font-medium text-[#2563EB] dark:bg-blue-500/20 dark:text-[#60A5FA]">
        穿越蓝线控制
      </span>
    </div>
  );

  const sendAudio = Boolean(status?.audio?.send_enabled);
  const receiveAudio = Boolean(status?.audio?.receive_enabled);
  const peer0Audio = peer0
    ? status?.audio?.settings?.peers?.[peer0.id] ?? { gain: 1, mute: false, output: null }
    : null;
  const peer0VolPct = peer0Audio ? Math.round(peer0Audio.gain * 100) : 100;

  return (
    <div className="flex flex-1 flex-col gap-4">
      {/* 顶部标题与本机状态栏 */}
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-2">
          <h1 className="text-lg font-semibold text-[#111827] dark:text-[#F3F4F6]">
            {localName}
          </h1>
          <button
            type="button"
            onClick={handleRenameLocal}
            title="修改本机显示昵称"
            className="flex h-6 w-6 items-center justify-center rounded-md text-[#6B7280] hover:bg-[#F4F5F7] hover:text-[#111827] dark:text-[#9CA3AF] dark:hover:bg-[#2A2D36]"
          >
            <Edit3 className="h-3.5 w-3.5" />
          </button>
          {running ? (
            <>
              <Badge tone="green">
                <span className="h-1.5 w-1.5 rounded-full bg-[#10B981]" />
                服务已开启
              </Badge>
              {peer0 ? (
                <Badge tone="blue">{connectionQualityLabel(peer0.rtt_ms)}</Badge>
              ) : (
                <Badge tone="neutral">等待常用电脑上线</Badge>
              )}
            </>
          ) : (
            <>
              <Badge tone="neutral">服务未启动</Badge>
              <button
                type="button"
                onClick={() => void startDaemon()}
                className="inline-flex items-center gap-1.5 rounded-lg bg-[#2563EB] px-3 py-1 text-xs font-medium text-white hover:bg-blue-700"
              >
                <Play className="h-3.5 w-3.5" />
                一键开启服务
              </button>
            </>
          )}
        </div>

        <button
          type="button"
          disabled={!running}
          onClick={() => void emergencyRelease()}
          className="inline-flex items-center gap-1.5 rounded-lg border border-red-300/90 bg-red-50/75 px-3 py-1.5 text-xs font-medium text-[#EF4444] whitespace-nowrap transition-colors hover:bg-[#EF4444] hover:text-white disabled:opacity-40 dark:border-red-500/40 dark:bg-red-500/10 dark:hover:bg-[#EF4444]"
        >
          <AlertOctagon className="h-3.5 w-3.5" />
          {isTakeover
            ? `退出接管 (${platformShortcut('⌃⌥F12', 'Ctrl+Alt+F12')})`
            : `紧急收回控制 (${platformShortcut('⌃⌥F12', 'Ctrl+Alt+F12')})`}
        </button>
      </div>

      {/* 中央组网服务器管理面板 */}
      <GroupServerPanel />

      {/* 管理员窗口提示横幅 */}
      {status?.input.uipi_blocked && (
        <div className="flex shrink-0 items-center gap-2.5 rounded-xl border border-amber-200 bg-amber-50 px-4 py-2.5 text-xs text-amber-800 dark:border-amber-500/35 dark:bg-amber-500/15 dark:text-amber-200">
          <ShieldAlert className="h-4 w-4 shrink-0 text-[#F59E0B]" />
          <span>对方正在操作管理员窗口，暂无法直接点击，请以管理员身份运行本程序</span>
        </div>
      )}

      {/* 单机全屏接管模式醒目横幅 */}
      {isTakeover && (
        <div className="flex shrink-0 flex-wrap items-center justify-between gap-3 rounded-xl border border-[#2563EB] bg-[#EFF6FF] px-4 py-3 dark:border-[#3B82F6] dark:bg-blue-500/20">
          <div className="flex items-center gap-2.5">
            <Maximize2 className="h-5 w-5 shrink-0 text-[#2563EB] dark:text-[#60A5FA]" />
            <div>
              <div className="text-sm font-semibold text-[#1E3A8A] dark:text-blue-100">
                单机全屏接管模式运行中
              </div>
              <div className="text-xs text-[#2563EB] dark:text-blue-200">
                {modeStatus?.spec
                  ? `已接入副机屏幕作为扩展屏（${modeStatus.spec.width}×${modeStatus.spec.height}），副机原桌面已暂停显示`
                  : '副机屏幕已作为主机扩展屏接入，随时可一键退出并恢复副机画面'}
              </div>
            </div>
          </div>
          <button
            type="button"
            disabled={switchingMode}
            onClick={() => void handleSwitchCoop()}
            className="rounded-lg bg-[#2563EB] px-3.5 py-1.5 text-xs font-semibold text-white hover:bg-blue-700 disabled:opacity-50"
          >
            退出接管并恢复副机画面 (Ctrl+Alt+F12)
          </button>
        </div>
      )}

      {/* 首次打开空状态引导卡片（零配置文件门槛） */}
      {isEmptyOnboarding ? (
        <Card className="flex flex-1 flex-col justify-center p-6">
          <div className="mx-auto w-full max-w-lg space-y-5">
            <div className="text-center">
              <div className="mx-auto mb-3 flex h-11 w-11 items-center justify-center rounded-xl bg-[#EFF6FF] text-[#2563EB] dark:bg-blue-500/20 dark:text-[#60A5FA]">
                <Link2 className="h-5 w-5" />
              </div>
              <h2 className="text-base font-semibold text-[#111827] dark:text-[#F3F4F6]">
                添加常用电脑并连接
              </h2>
              <p className="mt-1 text-xs text-[#6B7280] dark:text-[#9CA3AF]">
                在两台电脑上输入对方的局域网 IP 和同一串自定义密钥即可完成加密互信，保存后以后每次打开自动直连。
              </p>
            </div>

            {/* 本机身份信息 + 一键复制 IP */}
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-blue-200/80 bg-[#EFF6FF]/60 px-4 py-3 text-xs dark:border-blue-500/30 dark:bg-blue-500/10">
              <div className="space-y-0.5">
                <div className="text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">本机名称与局域网 IP</div>
                <div className="flex items-center gap-2 font-semibold text-[#111827] dark:text-[#F3F4F6]">
                  <span>{localName}</span>
                  <span className="font-mono text-[#2563EB] dark:text-[#60A5FA]">
                    {localIp || '正在识别…'}
                  </span>
                </div>
              </div>
              {localIp && (
                <button
                  type="button"
                  onClick={copyLocalIp}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-blue-200 bg-[#FFFFFF] px-3 py-1.5 text-xs font-medium text-[#2563EB] hover:bg-blue-50 dark:border-blue-500/30 dark:bg-[#23262D] dark:text-[#60A5FA]"
                >
                  <Copy className="h-3.5 w-3.5" />
                  一键复制本机 IP
                </button>
              )}
            </div>

            {/* 局域网自动发现列表 */}
            <div className="rounded-xl border border-[#E5E7EB] bg-[#F9FAFB] px-4 py-3 text-xs dark:border-[#343844] dark:bg-[#1A1C22]">
              <div className="flex items-center justify-between gap-2">
                <span className="font-medium text-[#374151] dark:text-[#D1D5DB]">
                  局域网自动发现（点击设备直接填入 IP）
                </span>
                <button
                  type="button"
                  disabled={discovering || !running}
                  onClick={() => void discoverPeers()}
                  className="inline-flex items-center gap-1 rounded-lg border border-[#E5E7EB] bg-[#FFFFFF] px-2.5 py-1 text-[11px] font-medium text-[#2563EB] hover:bg-[#EFF6FF] disabled:opacity-40 dark:border-[#343844] dark:bg-[#23262D] dark:text-[#60A5FA]"
                >
                  {discovering ? (
                    <Loader2 className="h-3 w-3 animate-spin" />
                  ) : (
                    <Radar className="h-3 w-3" />
                  )}
                  扫描局域网设备
                </button>
              </div>
              {discoveredPeers.length > 0 && (
                <div className="mt-2 flex flex-wrap gap-1.5">
                  {discoveredPeers.map((d) => {
                    const ipOnly = d.address.split(':')[0] ?? d.address;
                    return (
                      <button
                        key={`${d.node_id}-${d.address}`}
                        type="button"
                        onClick={() => setFirstIp(ipOnly)}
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
              )}
            </div>

            {/* 表单 */}
            <div className="space-y-3 text-xs">
              <div>
                <label className="mb-1 block font-medium text-[#374151] dark:text-[#D1D5DB]">
                  对方电脑局域网 IP <span className="text-[#EF4444]">*</span>
                </label>
                <input
                  value={firstIp}
                  onChange={(e) => setFirstIp(e.target.value)}
                  placeholder="例如 192.168.1.20"
                  className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3.5 py-2.5 font-mono text-xs text-[#111827] outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#1A1C22] dark:text-[#F3F4F6]"
                />
              </div>

              <div>
                <label className="mb-1 block font-medium text-[#374151] dark:text-[#D1D5DB]">
                  自定义连接密钥 <span className="text-[#EF4444]">*</span>
                </label>
                <input
                  type="password"
                  value={firstKey}
                  onChange={(e) => setFirstKey(e.target.value)}
                  placeholder="两台电脑约定输入同一串密钥即可完成双向互信"
                  className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3.5 py-2.5 text-xs text-[#111827] outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#1A1C22] dark:text-[#F3F4F6]"
                />
              </div>

              <div>
                <label className="mb-1 block font-medium text-[#374151] dark:text-[#D1D5DB]">
                  电脑备注名（选填）
                </label>
                <input
                  value={firstAlias}
                  onChange={(e) => setFirstAlias(e.target.value)}
                  placeholder="留空则自动获取对方计算机名"
                  className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3.5 py-2.5 text-xs text-[#111827] outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#1A1C22] dark:text-[#F3F4F6]"
                />
              </div>
            </div>

            <div className="flex flex-wrap items-center justify-between gap-3 pt-1">
              <button
                type="button"
                onClick={() => setPairModalOpen(true)}
                className="inline-flex items-center gap-1.5 text-xs font-medium text-[#6B7280] hover:text-[#2563EB] dark:text-[#9CA3AF]"
              >
                <KeyRound className="h-3.5 w-3.5" />
                组网服务器 / 临时 P2P 直连
              </button>

              <button
                type="button"
                disabled={firstBusy}
                onClick={() => void handleFirstConnect()}
                className="inline-flex items-center gap-2 rounded-lg bg-[#2563EB] px-5 py-2.5 text-xs font-semibold text-white hover:bg-blue-700 disabled:opacity-50"
              >
                {firstBusy ? (
                  <>
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    正在连接并保存…
                  </>
                ) : (
                  '立即连接并保存'
                )}
              </button>
            </div>
          </div>
        </Card>
      ) : (
        <>
          {/* 三大核心工作模式切换（双机协同 / 扩展屏矩阵 / 全屏接管） */}
          <div className="grid shrink-0 grid-cols-1 gap-3 md:grid-cols-3">
            <button
              type="button"
              disabled={switchingMode}
              onClick={() => void handleSwitchCoop()}
              className={`rounded-xl border p-3.5 text-left transition-all ${
                !isTakeover && !isExtend
                  ? 'border-[#2563EB] bg-[#EFF6FF]/65 ring-1 ring-[#2563EB]/20 dark:border-[#3B82F6] dark:bg-blue-500/15'
                  : 'border-[#E6E8EE] bg-[#FFFFFF] hover:border-[#CBD5E1] dark:border-[#2C303A] dark:bg-[#20232A]'
              }`}
            >
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <MonitorSmartphone className="h-4 w-4 text-[#2563EB] dark:text-[#60A5FA]" />
                  <span className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
                    双机协同
                  </span>
                </div>
                {!isTakeover && !isExtend && <Badge tone="blue">当前</Badge>}
              </div>
              <p className="mt-1.5 text-[11px] leading-relaxed text-[#6B7280] dark:text-[#9CA3AF]">
                各自独立显示画面，鼠标滑过蓝色边界自由穿梭控制，跨机剪贴板与外设互通。
              </p>
            </button>

            <button
              type="button"
              disabled={switchingMode}
              onClick={() => void handleOpenExtendMatrix()}
              className={`rounded-xl border p-3.5 text-left transition-all ${
                isExtend && !isTakeover
                  ? 'border-[#2563EB] bg-[#EFF6FF]/65 ring-1 ring-[#2563EB]/20 dark:border-[#3B82F6] dark:bg-blue-500/15'
                  : 'border-[#E6E8EE] bg-[#FFFFFF] hover:border-[#CBD5E1] dark:border-[#2C303A] dark:bg-[#20232A]'
              }`}
            >
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <Layers className="h-4 w-4 text-[#2563EB] dark:text-[#60A5FA]" />
                  <span className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
                    扩展屏矩阵
                  </span>
                </div>
                {workMode === 'extend' ? (
                  <Badge tone="green">推流中</Badge>
                ) : isExtend ? (
                  <Badge tone="blue">配置中</Badge>
                ) : (
                  <Badge tone="neutral">多屏分配</Badge>
                )}
              </div>
              <p className="mt-1.5 text-[11px] leading-relaxed text-[#6B7280] dark:text-[#9CA3AF]">
                创建虚拟扩展屏并逐块分配给在线电脑或安卓平板，支持独立分辨率与硬编推流。
              </p>
            </button>

            <button
              type="button"
              disabled={switchingMode}
              onClick={() => !isTakeover && handleOpenTakeover()}
              className={`rounded-xl border p-3.5 text-left transition-all ${
                isTakeover
                  ? 'border-[#2563EB] bg-[#EFF6FF]/65 ring-1 ring-[#2563EB]/20 dark:border-[#3B82F6] dark:bg-blue-500/15'
                  : 'border-[#E6E8EE] bg-[#FFFFFF] hover:border-[#CBD5E1] dark:border-[#2C303A] dark:bg-[#20232A]'
              }`}
            >
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <Maximize2 className="h-4 w-4 text-[#2563EB] dark:text-[#60A5FA]" />
                  <span className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
                    全屏接管
                  </span>
                </div>
                {isTakeover ? (
                  <Badge tone="blue">接管中</Badge>
                ) : (
                  <Badge tone="neutral">{platformShortcut('⌃⌥F12', 'Ctrl+Alt+F12')} 退出</Badge>
                )}
              </div>
              <p className="mt-1.5 text-[11px] leading-relaxed text-[#6B7280] dark:text-[#9CA3AF]">
                一键全屏接管目标主机画面与键鼠，随时按 {platformShortcut('⌃⌥F12', 'Ctrl+Alt+F12')} 紧急退出并恢复。
              </p>
            </button>
          </div>

          {/* 多设备选择与一键控制切换栏（支持 2~10+ 台任意数量设备，彻底消除跳动与单机限制） */}
          {peers.length > 0 && (
            <Card className="p-3.5">
              <div className="mb-2.5 flex items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <span className="text-xs font-semibold text-[#111827] dark:text-[#F3F4F6]">
                    在线设备列表（共 {peers.length} 台，点击选择当前配置/接管目标）
                  </span>
                  {!focusIsLocal && (
                    <button
                      type="button"
                      onClick={() => void switchFocus('local')}
                      className="rounded-md bg-amber-500/15 px-2 py-0.5 text-[11px] font-semibold text-amber-700 hover:bg-amber-500/25 dark:text-amber-300"
                    >
                      收回本机控制
                    </button>
                  )}
                </div>
                <span className="text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
                  支持多台主机并行在线，独立设置每台方位与焦点
                </span>
              </div>
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-3">
                {peers.map((p) => {
                  const pIp = p.address.split(':')[0];
                  const pFav = favorites.find((f) => f.id === p.id);
                  const pName =
                    deviceAliases[p.id] ||
                    pFav?.alias ||
                    friendlyDeviceName(p.id, pIp, false, deviceAliases);
                  const isSel = peer0?.id === p.id;
                  const isFocused = status?.focus === p.id;
                  const pEdge = topology?.peers.find((t) => t.node_id === p.id)?.edge;
                  const edgeLabel: Record<string, string> = {
                    left: '左侧',
                    right: '右侧',
                    top: '上方',
                    bottom: '下方',
                  };
                  return (
                    <div
                      key={p.id}
                      onClick={() => setSelectedPeerId(p.id)}
                      className={`flex cursor-pointer items-center justify-between gap-2 rounded-xl border px-3 py-2.5 transition-all ${
                        isSel
                          ? 'border-[#2563EB] bg-[#EFF6FF]/75 ring-1 ring-[#2563EB]/25 dark:border-[#3B82F6] dark:bg-blue-500/15'
                          : 'border-[#E6E8EE] bg-[#F9FAFB] hover:border-[#CBD5E1] dark:border-[#2C303A] dark:bg-[#191C22]'
                      }`}
                    >
                      <div className="min-w-0">
                        <div className="flex items-center gap-1.5">
                          <span className="h-2 w-2 shrink-0 rounded-full bg-emerald-500" />
                          <span className="truncate text-xs font-semibold text-[#111827] dark:text-[#F3F4F6]">
                            {pName}
                          </span>
                          {pEdge && (
                            <span className="rounded bg-black/5 px-1.5 py-0.5 text-[10px] text-[#4B5563] dark:bg-white/10 dark:text-[#D1D5DB]">
                              {edgeLabel[pEdge] ?? pEdge}
                            </span>
                          )}
                        </div>
                        <div className="mt-0.5 flex items-center gap-2 font-mono text-[10px] text-[#6B7280] tabular-nums dark:text-[#9CA3AF]">
                          <span>{pIp}</span>
                          <span>{p.rtt_ms.toFixed(1)} ms</span>
                        </div>
                      </div>
                      <button
                        type="button"
                        onClick={(e) => {
                          e.stopPropagation();
                          setSelectedPeerId(p.id);
                          void switchFocus(isFocused ? 'local' : p.id);
                        }}
                        className={`shrink-0 rounded-lg px-2.5 py-1.5 text-[11px] font-semibold transition-colors ${
                          isFocused
                            ? 'bg-emerald-600 text-white hover:bg-emerald-700'
                            : 'bg-[#2563EB] text-white hover:bg-blue-700'
                        }`}
                      >
                        {isFocused ? '控制中·收回' : '切换控制'}
                      </button>
                    </div>
                  );
                })}
              </div>
            </Card>
          )}

          {isExtend && !isTakeover && <DisplayMatrixPanel />}

          {/* 四向多屏拼接与拖拽放置画布（flex-1 自适应全屏高度，彻底消除最大化留白） */}
          <Card className="flex min-h-[260px] flex-1 flex-col p-4">
            <div className="mb-3 flex shrink-0 flex-wrap items-center justify-between gap-2">
              <div>
                <h2 className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
                  多屏位置排列与鼠标跨屏
                </h2>
                <p className="mt-0.5 text-xs text-[#6B7280] dark:text-[#9CA3AF]">
                  {peer0Name
                    ? `按住「${peer0Name}」拖动到本机左/右/上/下，或点击下方一键方位按钮实时生效`
                    : '等待常用电脑上线后，可拖拽或一键调整它的屏幕位置'}
                </p>
              </div>

              <div className="inline-flex rounded-lg border border-[#E5E7EB] bg-[#F4F5F7] p-0.5 dark:border-[#343844] dark:bg-[#16181D]">
                <button
                  type="button"
                  onClick={() => setAutoEdgeSwitch(true)}
                  className={`rounded-md px-2.5 py-1 text-xs font-medium whitespace-nowrap transition-colors ${
                    autoEdgeSwitch
                      ? 'border border-[#E5E7EB] bg-[#FFFFFF] text-[#111827] dark:border-[#3E4350] dark:bg-[#2A2D36] dark:text-[#F3F4F6]'
                      : 'border border-transparent text-[#6B7280] hover:text-[#111827] dark:text-[#9CA3AF]'
                  }`}
                >
                  鼠标滑过边缘自动切换
                </button>
                <button
                  type="button"
                  onClick={() => setAutoEdgeSwitch(false)}
                  className={`rounded-md px-2.5 py-1 text-xs font-medium whitespace-nowrap transition-colors ${
                    !autoEdgeSwitch
                      ? 'border border-[#E5E7EB] bg-[#FFFFFF] text-[#111827] dark:border-[#3E4350] dark:bg-[#2A2D36] dark:text-[#F3F4F6]'
                      : 'border border-transparent text-[#6B7280] hover:text-[#111827] dark:text-[#9CA3AF]'
                  }`}
                >
                  仅用快捷键切换 (Ctrl+Alt+F11)
                </button>
              </div>
            </div>

            {/* 交互式画布 */}
            <div className="relative flex flex-1 flex-col items-center justify-center rounded-xl border border-dashed border-[#D1D5DB] bg-[#F9FAFB] p-4 dark:border-[#343844] dark:bg-[#16181D]">
              {draggingPeer && (
                <div className="mb-2">{renderDropHint('top', '上方')}</div>
              )}

              <div className="flex items-center justify-center gap-2">
                {draggingPeer && renderDropHint('left', '左侧')}

                {peer0 ? (
                  effectiveSide === 'top' ? (
                    <div className="flex flex-col items-center gap-1.5">
                      {peerGroup}
                      {autoEdgeSwitch && !isTakeover && seamLineVertical}
                      {localGroup}
                    </div>
                  ) : effectiveSide === 'bottom' ? (
                    <div className="flex flex-col items-center gap-1.5">
                      {localGroup}
                      {autoEdgeSwitch && !isTakeover && seamLineVertical}
                      {peerGroup}
                    </div>
                  ) : effectiveSide === 'left' ? (
                    <div className="flex flex-wrap items-center justify-center gap-2">
                      {peerGroup}
                      {autoEdgeSwitch && !isTakeover && seamLineHorizontal}
                      {localGroup}
                    </div>
                  ) : (
                    <div className="flex flex-wrap items-center justify-center gap-2">
                      {localGroup}
                      {autoEdgeSwitch && !isTakeover && seamLineHorizontal}
                      {peerGroup}
                    </div>
                  )
                ) : (
                  <div className="flex flex-wrap items-center justify-center gap-5">
                    {localGroup}
                    {peerGroup}
                  </div>
                )}

                {draggingPeer && renderDropHint('right', '右侧')}
              </div>

              {draggingPeer && (
                <div className="mt-2">{renderDropHint('bottom', '下方')}</div>
              )}
            </div>

            {/* 一键四向方位快捷按钮 */}
            <div className="mt-3 flex shrink-0 flex-wrap items-center justify-between gap-2">
              <span className="text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
                快捷调整副机方位（实时生效，无需重启）：
              </span>
              <div className="inline-flex flex-wrap items-center gap-1.5">
                {EDGE_BUTTONS.map(({ side, label, icon: Icon }) => {
                  const active = effectiveSide === side;
                  return (
                    <button
                      key={side}
                      type="button"
                      disabled={isTakeover}
                      onClick={() => void setPeerEdge(peer0?.id ?? null, side)}
                      className={`inline-flex items-center gap-1 rounded-lg border px-2.5 py-1 text-xs font-medium transition-colors disabled:opacity-45 ${
                        active
                          ? 'border-[#2563EB] bg-[#EFF6FF] text-[#2563EB] dark:border-[#3B82F6] dark:bg-blue-500/20 dark:text-[#60A5FA]'
                          : 'border-[#E5E7EB] bg-[#FFFFFF] text-[#4B5563] hover:border-[#CBD5E1] hover:text-[#111827] dark:border-[#343844] dark:bg-[#23262D] dark:text-[#D1D5DB]'
                      }`}
                    >
                      <Icon className="h-3.5 w-3.5" />
                      {label}
                    </button>
                  );
                })}
              </div>
            </div>
          </Card>

          {/* 底部极简控制栏（独立音频收/发 + 剪贴板 + 外设 + 音量） */}
          <div className="grid shrink-0 grid-cols-1 gap-3 lg:grid-cols-12">
            <Card className="grid grid-cols-2 gap-2.5 p-3 sm:grid-cols-4 lg:col-span-7">
              <div className="flex flex-col justify-between gap-2 rounded-lg bg-[#F9FAFB] p-2.5 dark:bg-[#1A1C22]">
                <div className="flex items-center justify-between gap-1">
                  <Volume2 className="h-4 w-4 text-[#2563EB]" />
                  <Switch
                    checked={sendAudio}
                    disabled={!running}
                    onChange={(v) => void setAudioTransceiver({ send_enabled: v })}
                  />
                </div>
                <span className="truncate text-xs font-medium text-[#111827] dark:text-[#F3F4F6]">
                  发送本机声音
                </span>
              </div>

              <div className="flex flex-col justify-between gap-2 rounded-lg bg-[#F9FAFB] p-2.5 dark:bg-[#1A1C22]">
                <div className="flex items-center justify-between gap-1">
                  <Volume2 className="h-4 w-4 text-[#10B981]" />
                  <Switch
                    checked={receiveAudio}
                    disabled={!running}
                    onChange={(v) => void setAudioTransceiver({ receive_enabled: v })}
                  />
                </div>
                <span className="truncate text-xs font-medium text-[#111827] dark:text-[#F3F4F6]">
                  接收对方声音
                </span>
              </div>

              <div className="flex flex-col justify-between gap-2 rounded-lg bg-[#F9FAFB] p-2.5 dark:bg-[#1A1C22]">
                <div className="flex items-center justify-between gap-1">
                  <Clipboard className="h-4 w-4 text-[#2563EB]" />
                  <Switch
                    checked={permissions.allowClipboard}
                    onChange={(v) => void updatePermissions({ allowClipboard: v })}
                  />
                </div>
                <span className="truncate text-xs font-medium text-[#111827] dark:text-[#F3F4F6]">
                  跨机复制粘贴
                </span>
              </div>

              <div className="flex flex-col justify-between gap-2 rounded-lg bg-[#F9FAFB] p-2.5 dark:bg-[#1A1C22]">
                <div className="flex items-center justify-between gap-1">
                  <Usb className="h-4 w-4 text-[#2563EB]" />
                  <Switch
                    checked={permissions.allowUsb}
                    onChange={(v) => void updatePermissions({ allowUsb: v })}
                  />
                </div>
                <span className="truncate text-xs font-medium text-[#111827] dark:text-[#F3F4F6]">
                  外设共享
                </span>
              </div>
            </Card>

            <Card className="flex flex-col justify-center p-3.5 lg:col-span-5">
              <div className="mb-2 flex items-center justify-between">
                <span className="text-xs font-semibold text-[#111827] dark:text-[#F3F4F6]">
                  {peer0Name ? `${peer0Name} 音量调节` : '对方电脑音量'}
                </span>
                {peer0 && peer0Audio && (
                  <span className="font-mono text-xs tabular-nums text-[#2563EB] dark:text-[#60A5FA]">
                    {peer0Audio.mute ? '已静音' : `${peer0VolPct}%`}
                  </span>
                )}
              </div>
              {peer0 && peer0Audio ? (
                <div className="flex items-center gap-2.5">
                  <button
                    type="button"
                    onClick={() => void setPeerAudio(peer0.id, { mute: !peer0Audio.mute })}
                    className={`flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border transition-colors ${
                      peer0Audio.mute
                        ? 'border-red-200 bg-red-50 text-[#EF4444] dark:border-red-500/30 dark:bg-red-500/10'
                        : 'border-[#E5E7EB] bg-[#F9FAFB] text-[#4B5563] hover:text-[#111827] dark:border-[#343844] dark:bg-[#1A1C22] dark:text-[#9CA3AF]'
                    }`}
                  >
                    {peer0Audio.mute ? (
                      <VolumeX className="h-4 w-4" />
                    ) : (
                      <Volume2 className="h-4 w-4" />
                    )}
                  </button>
                  <input
                    type="range"
                    min={0}
                    max={200}
                    step={5}
                    value={peer0VolPct}
                    disabled={peer0Audio.mute}
                    onChange={(e) =>
                      void setPeerAudio(peer0.id, { gain: Number(e.target.value) / 100 })
                    }
                    className="flat-slider flex-1"
                  />
                </div>
              ) : (
                <div className="text-xs text-[#6B7280] dark:text-[#9CA3AF]">
                  等待对方电脑上线后即可独立调节音量
                </div>
              )}
            </Card>
          </div>
        </>
      )}

      {/* 启用单机全屏接管模式确认弹窗 */}
      <DeviceGroupPanel />
      {takeoverModalOpen && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4">
          <Card className="w-full max-w-md p-5 shadow-xl">
            <div className="flex items-center justify-between border-b border-[#E5E7EB] pb-3 dark:border-[#2D313A]">
              <h3 className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
                确认启用「单机全屏接管模式」
              </h3>
              <button
                type="button"
                onClick={() => setTakeoverModalOpen(false)}
                className="text-[#6B7280] hover:text-[#111827]"
              >
                <X className="h-4 w-4" />
              </button>
            </div>
            <div className="mt-3.5 space-y-3 text-xs">
              <p className="leading-relaxed text-[#6B7280] dark:text-[#9CA3AF]">
                选择要接管的在线副机。启用后，主机将把该副机屏幕作为虚拟扩展屏接管显示，副机原桌面暂时隐藏；按{' '}
                <strong className="text-[#111827] dark:text-[#F3F4F6]">Ctrl+Alt+F12</strong>{' '}
                或点击顶部蓝色按钮可随时恢复。
              </p>
              <div>
                <label className="mb-1 block font-medium text-[#374151] dark:text-[#D1D5DB]">
                  选择目标副机
                </label>
                <select
                  value={takeoverTarget}
                  onChange={(e) => setTakeoverTarget(e.target.value)}
                  className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 text-xs text-[#111827] outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#1A1C22] dark:text-[#F3F4F6]"
                >
                  {peers.map((p) => {
                    const fav = favorites.find((f) => f.id === p.id);
                    const label =
                      deviceAliases[p.id] ||
                      fav?.alias ||
                      friendlyDeviceName(p.id, p.address.split(':')[0], false, deviceAliases);
                    return (
                      <option key={p.id} value={p.id}>
                        {label} ({p.address.split(':')[0]})
                      </option>
                    );
                  })}
                </select>
              </div>
            </div>
            <div className="mt-5 flex justify-end gap-2">
              <button
                type="button"
                onClick={() => setTakeoverModalOpen(false)}
                className="rounded-lg border border-[#E5E7EB] px-3.5 py-1.5 text-xs font-medium text-[#6B7280] hover:bg-[#F4F5F7] dark:border-[#343844]"
              >
                取消
              </button>
              <button
                type="button"
                onClick={() => void handleConfirmTakeover()}
                className="rounded-lg bg-[#2563EB] px-4 py-1.5 text-xs font-semibold text-white hover:bg-blue-700"
              >
                确认接管屏幕
              </button>
            </div>
          </Card>
        </div>
      )}
    </div>
  );
};
