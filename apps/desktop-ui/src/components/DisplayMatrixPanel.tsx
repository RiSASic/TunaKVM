import React, { useState } from 'react';
import {
  Layers,
  Loader2,
  Monitor,
  Play,
  Plus,
  RefreshCw,
  Square,
  Trash2,
} from 'lucide-react';
import { Badge, Card } from '@/components/ui';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';
import { friendlyDeviceName } from '@/lib/i18n';
import type { DisplaySpec, VideoCodecChoice } from '@/types/rpc';

const DEFAULT_PRESETS: Array<{ label: string; width: number; height: number; refresh_hz: number }> = [
  { label: '1920×1080 @60Hz (FHD)', width: 1920, height: 1080, refresh_hz: 60 },
  { label: '2560×1440 @60Hz (2K)', width: 2560, height: 1440, refresh_hz: 60 },
  { label: '1920×1200 @60Hz (平板宽屏)', width: 1920, height: 1200, refresh_hz: 60 },
  { label: '1280×800 @60Hz (轻量扩展)', width: 1280, height: 800, refresh_hz: 60 },
];

export const DisplayMatrixPanel: React.FC = () => {
  const status = useTunaKvmStore((s) => s.status);
  const modeStatus = useTunaKvmStore((s) => s.modeStatus);
  const videoStatus = useTunaKvmStore((s) => s.videoStatus);
  const displayMatrix = useTunaKvmStore((s) => s.displayMatrix);
  const capabilities = useTunaKvmStore((s) => s.capabilities);
  const favorites = useTunaKvmStore((s) => s.favorites);
  const deviceAliases = useTunaKvmStore((s) => s.deviceAliases);

  const refreshDisplayMatrix = useTunaKvmStore((s) => s.refreshDisplayMatrix);
  const createVirtualDisplay = useTunaKvmStore((s) => s.createVirtualDisplay);
  const assignDisplay = useTunaKvmStore((s) => s.assignDisplay);
  const startDisplayStream = useTunaKvmStore((s) => s.startDisplayStream);
  const stopDisplayStream = useTunaKvmStore((s) => s.stopDisplayStream);
  const resizeDisplay = useTunaKvmStore((s) => s.resizeDisplay);
  const destroyDisplay = useTunaKvmStore((s) => s.destroyDisplay);

  const [presetIdx, setPresetIdx] = useState(0);
  const [codec, setCodec] = useState<VideoCodecChoice>('auto');
  const [qualityPreset, setQualityPreset] = useState<'low_latency' | 'balanced' | 'crisp_text'>('balanced');
  const [busyId, setBusyId] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);

  const canCreateVirtual = Boolean(
    capabilities?.local.features.virtual_display ?? videoStatus?.driver.virtual_display ?? videoStatus?.driver.ready
  );

  // 优先展示驱动真实上报的模式，否则回退通用常用预设
  const modeOptions =
    videoStatus?.driver.supported_modes && videoStatus.driver.supported_modes.length > 0
      ? videoStatus.driver.supported_modes.slice(0, 12).map((m) => {
          const hz = m.refresh_hz ?? Math.round((m.refresh_millihz ?? 60000) / 1000);
          return {
            label: `${m.width}×${m.height} @${hz}Hz`,
            width: m.width,
            height: m.height,
            refresh_hz: hz,
          };
        })
      : DEFAULT_PRESETS;

  const selectedPreset = modeOptions[Math.min(presetIdx, modeOptions.length - 1)] ?? {
    label: '1920×1080 @60Hz (FHD)',
    width: 1920,
    height: 1080,
    refresh_hz: 60,
  };

  const onlinePeers = status?.peers ?? [];
  const sinkPeers = onlinePeers.filter((p) => {
    const caps = capabilities?.peers.find((c) => c.peer_id === p.id)?.capabilities;
    return !caps || caps.roles.includes('display_sink');
  });

  const peerLabel = (peerId: string) => {
    const p = onlinePeers.find((x) => x.id === peerId);
    const fav = favorites.find((f) => f.id === peerId);
    return (
      deviceAliases[peerId] ||
      fav?.alias ||
      friendlyDeviceName(peerId, p?.address.split(':')[0], false, deviceAliases)
    );
  };

  const handleCreate = async () => {
    setCreating(true);
    const spec: DisplaySpec = {
      width: selectedPreset.width,
      height: selectedPreset.height,
      refresh_millihz: selectedPreset.refresh_hz * 1000,
      dpi: 96,
      rotation: 'landscape',
    };
    await createVirtualDisplay(spec);
    setCreating(false);
  };

  const runAction = async (id: string, fn: () => Promise<void>) => {
    setBusyId(id);
    await fn();
    setBusyId(null);
  };

  const activeSessions = modeStatus?.sessions ?? [];

  return (
    <Card className="space-y-4 p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Layers className="h-4 w-4 text-[#2563EB] dark:text-[#60A5FA]" />
          <div>
            <h2 className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
              显示器逐块分配矩阵
            </h2>
            <p className="text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
              创建虚拟扩展屏并逐块指定推送给任意在线电脑或安卓平板，互不干扰
            </p>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <select
            value={qualityPreset}
            onChange={(e) => setQualityPreset(e.target.value as 'low_latency' | 'balanced' | 'crisp_text')}
            title="画质与延迟预设"
            className="rounded-lg border border-[#E5E7EB] bg-[#FFFFFF] px-2.5 py-1.5 text-xs text-[#111827] outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#23262D] dark:text-[#F3F4F6]"
          >
            <option value="low_latency">低延迟优先 (60FPS)</option>
            <option value="balanced">均衡清晰 (推荐)</option>
            <option value="crisp_text">高清文字 / 绘图</option>
          </select>

          <select
            value={codec}
            onChange={(e) => setCodec(e.target.value as VideoCodecChoice)}
            title="视频编码偏好"
            className="rounded-lg border border-[#E5E7EB] bg-[#FFFFFF] px-2.5 py-1.5 text-xs text-[#111827] outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#23262D] dark:text-[#F3F4F6]"
          >
            <option value="auto">自动编码 (HEVC 优先)</option>
            <option value="hevc">HEVC (H.265)</option>
            <option value="h264">H.264 (兼容)</option>
          </select>

          <button
            type="button"
            onClick={() => void refreshDisplayMatrix()}
            className="inline-flex items-center gap-1 rounded-lg border border-[#E5E7EB] bg-[#FFFFFF] px-2.5 py-1.5 text-xs font-medium text-[#374151] hover:bg-[#F4F5F7] dark:border-[#343844] dark:bg-[#23262D] dark:text-[#D1D5DB]"
          >
            <RefreshCw className="h-3.5 w-3.5" />
            刷新
          </button>
        </div>
      </div>

      {/* 实时编码器与传输延迟诊断条 */}
      {videoStatus?.mode?.video && (
        <div className="flex flex-wrap items-center gap-x-4 gap-y-1 rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 text-[11px] text-[#4B5563] dark:border-[#343844] dark:bg-[#1A1C22] dark:text-[#9CA3AF]">
          <span>
            编码器:{' '}
            <strong className="font-mono text-[#111827] dark:text-[#F3F4F6]">
              {videoStatus.mode.video.hardware_encoder || videoStatus.driver?.encoder || '待推流'}
            </strong>
          </span>
          <span>
            硬件加速:{' '}
            <strong className={videoStatus.mode.video.hardware_encoding ? 'text-emerald-600 dark:text-emerald-400' : 'text-amber-600 dark:text-amber-400'}>
              {videoStatus.mode.video.running
                ? videoStatus.mode.video.hardware_encoding
                  ? '硬件编码中'
                  : '软件回退'
                : videoStatus.driver?.hardware_encode_available
                  ? '已就绪'
                  : '仅软件'}
            </strong>
          </span>
          {videoStatus.mode.video.running && (
            <>
              <span>已编码帧: <strong className="font-mono">{videoStatus.mode.video.frames ?? 0}</strong></span>
              <span>单帧耗时: <strong className="font-mono">{((videoStatus.mode.video.frame_work_us ?? 0) / 1000).toFixed(1)} ms</strong></span>
              {typeof videoStatus.mode.video.capture_to_present_ack_us === 'number' && (
                <span>端到端延迟: <strong className="font-mono">{(videoStatus.mode.video.capture_to_present_ack_us / 1000).toFixed(1)} ms</strong></span>
              )}
            </>
          )}
        </div>
      )}

      {/* 创建虚拟扩展屏工具条 */}
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[#E5E7EB] bg-[#F9FAFB] px-3.5 py-2.5 dark:border-[#343844] dark:bg-[#1A1C22]">
        <div className="flex flex-wrap items-center gap-2 text-xs">
          <span className="font-medium text-[#374151] dark:text-[#D1D5DB]">新建虚拟扩展屏：</span>
          <select
            value={presetIdx}
            onChange={(e) => setPresetIdx(Number(e.target.value))}
            disabled={!canCreateVirtual}
            className="rounded-md border border-[#E5E7EB] bg-[#FFFFFF] px-2.5 py-1 text-xs text-[#111827] outline-none focus:border-[#2563EB] disabled:opacity-50 dark:border-[#343844] dark:bg-[#23262D] dark:text-[#F3F4F6]"
          >
            {modeOptions.map((opt, idx) => (
              <option key={opt.label} value={idx}>
                {opt.label}
              </option>
            ))}
          </select>
          {!canCreateVirtual && (
            <span className="text-[11px] text-amber-600 dark:text-amber-400">
              当前平台/驱动暂不支持新建虚拟屏（仍可推送已有物理屏）
            </span>
          )}
        </div>

        <button
          type="button"
          disabled={!status?.listening || !canCreateVirtual || creating}
          onClick={() => void handleCreate()}
          className="inline-flex items-center gap-1.5 rounded-lg bg-[#2563EB] px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-700 disabled:opacity-40"
        >
          {creating ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Plus className="h-3.5 w-3.5" />}
          创建虚拟扩展屏
        </button>
      </div>

      {/* 逐块屏幕列表 */}
      <div className="space-y-2.5">
        {displayMatrix.length === 0 ? (
          <div className="rounded-xl border border-dashed border-[#E5E7EB] py-5 text-center text-xs text-[#6B7280] dark:border-[#343844]">
            暂未枚举到可分配显示器，请确认后台服务已启动后点击「刷新」
          </div>
        ) : (
          displayMatrix.map((d) => {
            const hz = Math.round(d.spec.refresh_millihz / 1000);
            const isBusy = busyId === d.display_id;
            const session = activeSessions.find((s) => s.spec.display_id === d.display_id);
            const p95Ms = session?.video?.capture_to_present_ack_us
              ? (session.video.capture_to_present_ack_us.p95 / 1000).toFixed(1)
              : null;

            return (
              <div
                key={d.display_id}
                className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-[#E5E7EB] bg-[#F9FAFB] px-3.5 py-3 dark:border-[#343844] dark:bg-[#1A1C22]"
              >
                <div className="min-w-0 flex-1 space-y-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <Monitor className="h-4 w-4 text-[#2563EB] dark:text-[#60A5FA]" />
                    <span className="font-mono text-xs font-semibold text-[#111827] dark:text-[#F3F4F6]">
                      {d.spec.width}×{d.spec.height} @{hz}Hz
                    </span>
                    <Badge tone={d.virtual_display ? 'blue' : 'neutral'}>
                      {d.virtual_display ? '虚拟扩展屏' : '本机屏幕'}
                    </Badge>
                    {d.streaming && <Badge tone="green">推流中</Badge>}
                    {session?.video?.hardware_encoding && <Badge tone="blue">硬编</Badge>}
                    {p95Ms && <Badge tone="neutral">P95 {p95Ms}ms</Badge>}
                  </div>
                  <div className="text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
                    ID: <span className="font-mono">{d.display_id}</span>
                    {session?.video ? ` · 编码 ${session.video.codec.toUpperCase()} · ${session.video.frames} 帧` : ''}
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  {/* 目标接收端选择 */}
                  <select
                    value={d.sink_peer_id ?? ''}
                    disabled={d.streaming || isBusy || sinkPeers.length === 0}
                    onChange={(e) => {
                      const val = e.target.value;
                      if (val) {
                        void runAction(d.display_id, () => assignDisplay(d.display_id, val, d.generation));
                      }
                    }}
                    className="rounded-lg border border-[#E5E7EB] bg-[#FFFFFF] px-2.5 py-1.5 text-xs text-[#111827] outline-none focus:border-[#2563EB] disabled:opacity-50 dark:border-[#343844] dark:bg-[#23262D] dark:text-[#F3F4F6]"
                  >
                    <option value="">
                      {sinkPeers.length === 0 ? '暂无在线接收端' : '选择分配给哪台设备…'}
                    </option>
                    {sinkPeers.map((p) => (
                      <option key={p.id} value={p.id}>
                        {peerLabel(p.id)}
                      </option>
                    ))}
                  </select>

                  {/* 虚拟屏快速调整分辨率 */}
                  {d.virtual_display && (
                    <select
                      value={`${d.spec.width}x${d.spec.height}`}
                      disabled={isBusy}
                      onChange={(e) => {
                        const [w, h] = e.target.value.split('x').map(Number);
                        if (w && h) {
                          void runAction(d.display_id, () =>
                            resizeDisplay(
                              d.display_id,
                              { ...d.spec, width: w, height: h },
                              d.generation
                            )
                          );
                        }
                      }}
                      className="rounded-lg border border-[#E5E7EB] bg-[#FFFFFF] px-2 py-1.5 text-xs text-[#374151] outline-none dark:border-[#343844] dark:bg-[#23262D] dark:text-[#D1D5DB]"
                    >
                      {modeOptions.map((opt) => (
                        <option key={`${opt.width}x${opt.height}`} value={`${opt.width}x${opt.height}`}>
                          {opt.width}×{opt.height}
                        </option>
                      ))}
                    </select>
                  )}

                  {/* 开始/停止推流 */}
                  {d.streaming ? (
                    <button
                      type="button"
                      disabled={isBusy}
                      onClick={() =>
                        void runAction(d.display_id, () => stopDisplayStream(d.display_id, d.generation))
                      }
                      className="inline-flex items-center gap-1 rounded-lg border border-red-200 bg-red-50 px-2.5 py-1.5 text-xs font-medium text-[#EF4444] hover:bg-red-100 disabled:opacity-40 dark:border-red-500/30 dark:bg-red-500/10"
                    >
                      <Square className="h-3 w-3" />
                      停止
                    </button>
                  ) : (
                    <button
                      type="button"
                      disabled={isBusy || !d.sink_peer_id}
                      onClick={() =>
                        void runAction(d.display_id, () =>
                          startDisplayStream(d.display_id, d.generation, 'extend', codec)
                        )
                      }
                      className="inline-flex items-center gap-1 rounded-lg bg-[#2563EB] px-2.5 py-1.5 text-xs font-medium text-white hover:bg-blue-700 disabled:opacity-40"
                    >
                      {isBusy ? <Loader2 className="h-3 w-3 animate-spin" /> : <Play className="h-3 w-3" />}
                      推送扩展屏
                    </button>
                  )}

                  {/* 销毁虚拟屏（物理屏严格禁止） */}
                  {d.virtual_display && (
                    <button
                      type="button"
                      disabled={isBusy}
                      title="销毁此虚拟扩展屏"
                      onClick={() =>
                        void runAction(d.display_id, () => destroyDisplay(d.display_id, d.generation))
                      }
                      className="rounded-lg border border-[#E5E7EB] p-1.5 text-[#6B7280] hover:border-red-300 hover:text-[#EF4444] disabled:opacity-40 dark:border-[#343844]"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  )}
                </div>
              </div>
            );
          })
        )}
      </div>

      {modeStatus?.negotiation_errors && modeStatus.negotiation_errors.length > 0 && (
        <div className="rounded-lg border border-amber-200 bg-amber-50 px-3 py-2 text-[11px] text-amber-800 dark:border-amber-500/30 dark:bg-amber-500/10 dark:text-amber-200">
          最近协商提示：{modeStatus.negotiation_errors[modeStatus.negotiation_errors.length - 1]}
        </div>
      )}
    </Card>
  );
};
