import {isMacOsPlatform} from '@/lib/platform';
import { PeerPreview } from '@/components/PeerPreview';
import React, { useState } from 'react';
import {
  ArrowDownLeft,
  ArrowUpRight,
  Loader2,
  Mic,
  RefreshCw,
  Usb,
  Volume2,
  VolumeX,
  Waves,
} from 'lucide-react';
import { Badge, Card, SegmentedControl, Switch } from '@/components/ui';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';
import { friendlyDeviceName } from '@/lib/i18n';
import type { AudioSettings, UsbCategory } from '@/types/rpc';

function friendlyUsbCategory(cat?: UsbCategory, storage?: boolean): string {
  switch (cat) {
    case 'storage':
      return 'U盘 / 移动硬盘';
    case 'game_controller':
      return '游戏手柄';
    case 'debug_serial':
      return '开发板 / 串口设备';
    default:
      return storage ? 'U盘 / 移动硬盘' : '外接设备';
  }
}

export const MediaView: React.FC = () => {
  const status = useTunaKvmStore((s) => s.status);
  const localHost = useTunaKvmStore((s) => s.localHost);
  const favorites = useTunaKvmStore((s) => s.favorites);
  const audioDevices = useTunaKvmStore((s) => s.audioDevices);
  const usbList = useTunaKvmStore((s) => s.usbList);
  const deviceAliases = useTunaKvmStore((s) => s.deviceAliases);

  const setAudioTransceiver = useTunaKvmStore((s) => s.setAudioTransceiver);
  const setPeerAudio = useTunaKvmStore((s) => s.setPeerAudio);
  const configureAudio = useTunaKvmStore((s) => s.configureAudio);
  const refreshUsb = useTunaKvmStore((s) => s.refreshUsb);
  const authorizeUsb = useTunaKvmStore((s) => s.authorizeUsb);
  const assignUsb = useTunaKvmStore((s) => s.assignUsb);

  const [busyFp, setBusyFp] = useState<string | null>(null);

  const audio = status?.audio;
  const sendEnabled = Boolean(audio?.send_enabled);
  const receiveEnabled = Boolean(audio?.receive_enabled);
  const muteLocalOnSend = Boolean(audio?.mute_local_on_send);

  const settings: AudioSettings = audio?.settings ?? {
    route: receiveEnabled ? 'mix' : 'local',
    capture: sendEnabled,
    microphone: false,
    input: null,
    output: null,
    mute_local: muteLocalOnSend,
    send_enabled: sendEnabled,
    receive_enabled: receiveEnabled,
    mute_local_on_send: muteLocalOnSend,
    codec: 'pcm',
    peers: {},
  };

  const renderDevices = isMacOsPlatform() ? [] : audioDevices.filter((dev) => dev.flow === 'render');
  const captureDevices = audioDevices.filter((dev) => dev.flow === 'capture');
  const selectedPeerId = useTunaKvmStore((s) => s.selectedPeerId);
  const usbOnly = useTunaKvmStore(s => s.tab === 'usb');
  const {setSelectedPeerId, setTab} = useTunaKvmStore();
  const peer0 = selectedPeerId ? status?.peers.find(p=>p.id===selectedPeerId) : status?.peers[0];
  const localIp = status?.listen?.split(':')[0] ?? localHost?.local_ip;
  const localName = friendlyDeviceName(
    status?.node_id ?? 'local',
    localIp,
    true,
    deviceAliases,
    localHost?.computer_name
  );
  const fav0 = peer0 ? favorites.find((f) => f.id === peer0.id) : undefined;
  const peer0Name = peer0
    ? deviceAliases[peer0.id] ||
      fav0?.alias ||
      friendlyDeviceName(peer0.id, peer0.address.split(':')[0], false, deviceAliases)
    : '对方电脑';

  const patchOutputDevice = (output: string | null) => {
    void configureAudio({
      ...settings,
      output,
      send_enabled: sendEnabled,
      receive_enabled: receiveEnabled,
      mute_local_on_send: muteLocalOnSend,
    });
  };

  const handleAssignUsb = async (fp: string, target: string) => {
    setBusyFp(fp);
    await assignUsb(fp, target);
    setBusyFp(null);
  };

  // 默认仅展示新版后端过滤后的可共享外接设备（已屏蔽主板集线器、板载蓝牙/Wi-Fi、系统键鼠）
  const shareableDevices = (usbList?.devices ?? []).filter((d) => !d.protected_reason);

  return (
    <div className="space-y-5">
      <h1 className="text-lg font-semibold text-[#111827] dark:text-[#F3F4F6]"><span className="tk-row">{usbOnly?'USB 与外设':'摄像头与声音'}
        <select className="tk-btn ml-auto" aria-label="目标设备" value={peer0?.id ?? ''} onChange={e=>setSelectedPeerId(e.target.value)}>
          <option value="" disabled>请选择在线设备</option>
          {status?.peers.map(p=><option key={p.id} value={p.id}>{deviceAliases[p.id] || p.device_name || p.id}</option>)}
        </select>
        <button className="tk-btn" onClick={()=>setTab('readiness')}>环境检查</button>
      </span></h1>
      {!usbOnly && isMacOsPlatform() && <div className="tk-box">使用系统默认输入和输出。系统声音共享需要屏幕录制权限，首次共享麦克风请先在「环境检查」授权。接收的摄像头画面可通过 OBS 窗口采集提供给会议软件。</div>}
      {!usbOnly && <>
      <PeerPreview key={peer0?.id} peer={peer0?.id} name={peer0Name} />

      {/* 上半部分：极简声音收发模型（独立「收 / 发」大开关） */}
      <Card className="space-y-4 p-5">
        <div className="flex items-center gap-2">
          <Waves className="h-4 w-4 text-[#2563EB]" />
          <h2 className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
            跨机声音收发
          </h2>
          <SegmentedControl<'mix' | 'focus' | 'local'>
            value={settings.route}
            options={[
              {value: 'mix', label: '多机混音'},
              {value: 'focus', label: '跟随焦点'},
              {value: 'local', label: '关闭接收'}
            ]}
            onChange={route => void configureAudio({...settings, route, receive_enabled: route !== 'local'})}
          />
        </div>

        {/* 两个直观的独立大开关 */}
        <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
          {/* 1. 发送本机声音 */}
          <div className="rounded-xl border border-[#E5E7EB] bg-[#F9FAFB] p-4 dark:border-[#343844] dark:bg-[#1A1C22]">
            <div className="flex items-center justify-between gap-3">
              <div className="flex items-center gap-2.5">
                <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-[#EFF6FF] text-[#2563EB] dark:bg-blue-500/20 dark:text-[#60A5FA]">
                  <ArrowUpRight className="h-4 w-4" />
                </div>
                <div>
                  <div className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
                    发送本机声音
                  </div>
                  <div className="text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
                    将本机播放的声音实时传给已连接的常用电脑
                  </div>
                </div>
              </div>
              <Switch
                checked={sendEnabled}
                disabled={!status?.listening}
                onChange={(v) => void setAudioTransceiver({ send_enabled: v })}
              />
            </div>

            <div className="mt-3 flex items-center justify-between border-t border-[#E5E7EB] pt-3 dark:border-[#2D313A]">
              <span className="text-xs text-[#4B5563] dark:text-[#9CA3AF]">
                发送时自动静音本机扬声器
              </span>
              <Switch
                checked={muteLocalOnSend}
                disabled={!status?.listening}
                onChange={(v) => void setAudioTransceiver({ mute_local_on_send: v })}
              />
            </div>
          </div>

          {/* 2. 接收对方声音 */}
          <div className="flex flex-col justify-between rounded-xl border border-[#E5E7EB] bg-[#F9FAFB] p-4 dark:border-[#343844] dark:bg-[#1A1C22]">
            <div className="flex items-center justify-between gap-3">
              <div className="flex items-center gap-2.5">
                <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-emerald-50 text-[#10B981] dark:bg-emerald-500/15 dark:text-emerald-400">
                  <ArrowDownLeft className="h-4 w-4" />
                </div>
                <div>
                  <div className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
                    接收对方声音
                  </div>
                  <div className="text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
                    接收对方电脑传来的声音并从本机耳机/音箱播放
                  </div>
                </div>
              </div>
              <Switch
                checked={receiveEnabled}
                disabled={!status?.listening}
                onChange={(v) => void setAudioTransceiver({ receive_enabled: v })}
              />
            </div>

            <div className="mt-3 flex items-center justify-between gap-2 border-t border-[#E5E7EB] pt-3 dark:border-[#2D313A]">
              <span className="shrink-0 text-xs text-[#4B5563] dark:text-[#9CA3AF]">
                播放声音的设备
              </span>
              <select
                value={settings.output ?? ''}
                onChange={(e) => patchOutputDevice(e.target.value || null)}
                className="min-w-0 max-w-[210px] truncate rounded-md border border-[#E5E7EB] bg-[#FFFFFF] px-2.5 py-1 text-xs text-[#111827] outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#23262D] dark:text-[#F3F4F6]"
              >
                <option value="">跟随系统默认</option>
                {renderDevices.map((dev) => (
                  <option key={dev.id} value={dev.id}>
                    {dev.name}
                  </option>
                ))}
              </select>
            </div>
          </div>
        </div>

        {/* 3. 麦克风与移动端媒体桥接状态 */}
        <div className="rounded-xl border border-[#E5E7EB] bg-[#F9FAFB] p-4 dark:border-[#343844] dark:bg-[#1A1C22]">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-2.5">
              <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-violet-50 text-violet-600 dark:bg-violet-500/15 dark:text-violet-300">
                <Mic className="h-4 w-4" />
              </div>
              <div>
                <div className="flex items-center gap-2 text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
                  <span id="麦克风共享">麦克风与移动端媒体桥接</span>
                  <Badge tone={settings.microphone ? 'green' : 'neutral'}>
                    {settings.microphone ? (audio?.capture_active ? '采集中' : '等待录音设备') : '待机'}
                  </Badge>
                </div>
                <div className="text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
                  开启即改发本机麦克风，关闭后停止发送。采集帧 {audio?.captured_frames ?? 0} · 播放帧{' '}
                  {audio?.rendered_frames ?? 0}
                </div>
              </div>
            </div>
            <div className="flex items-center gap-3">
              {settings.microphone && !isMacOsPlatform() && captureDevices.length > 0 && (
                <select
                  value={settings.input ?? ''}
                  onChange={(e) =>
                    void configureAudio({
                      ...settings,
                      input: e.target.value || null,
                      send_enabled: sendEnabled,
                      receive_enabled: receiveEnabled,
                      mute_local_on_send: muteLocalOnSend,
                    })
                  }
                  className="min-w-0 max-w-[180px] truncate rounded-md border border-[#E5E7EB] bg-[#FFFFFF] px-2.5 py-1 text-xs text-[#111827] outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#23262D] dark:text-[#F3F4F6]"
                >
                  <option value="">默认麦克风</option>
                  {captureDevices.map((dev) => (
                    <option key={dev.id} value={dev.id}>
                      {dev.name}
                    </option>
                  ))}
                </select>
              )}
              <Switch
                checked={Boolean(settings.microphone)}
                disabled={!status?.listening}
                onChange={(v) =>
                  void configureAudio({
                    ...settings,
                    microphone: v,
                    input: v ? settings.input : null,
                    send_enabled: v,
                    receive_enabled: receiveEnabled,
                    mute_local_on_send: muteLocalOnSend,
                  })
                }
              />
            </div>
          </div>
        </div>

        {/* 各常用电脑独立音量滑块（0%～200%） */}
        <div className="space-y-2.5">
          {(status?.peers ?? []).length === 0 ? (
            <div className="rounded-xl border border-dashed border-[#E5E7EB] py-5 text-center text-xs text-[#6B7280] dark:border-[#343844]">
              当前暂无在线的常用电脑可调节独立音量
            </div>
          ) : (
            (status?.peers ?? []).map((p) => {
              const fav = favorites.find((f) => f.id === p.id);
              const pName =
                deviceAliases[p.id] ||
                fav?.alias ||
                friendlyDeviceName(p.id, p.address.split(':')[0], false, deviceAliases);
              const peerCfg = settings.peers[p.id] ?? { gain: 1, mute: false, output: null };
              const pct = Math.round(peerCfg.gain * 100);
              const stream = audio?.streams?.find(s => s.peer === p.id);

              return (
                <div
                  key={p.id}
                  className="rounded-xl border border-[#E5E7EB] bg-[#F9FAFB] p-3.5 dark:border-[#343844] dark:bg-[#1A1C22]"
                >
                  <div className="flex items-center gap-3">
                    <button
                      type="button"
                      onClick={() => void setPeerAudio(p.id, { mute: !peerCfg.mute })}
                      className={`flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border transition-colors ${
                        peerCfg.mute
                          ? 'border-red-200 bg-red-50 text-[#EF4444] dark:border-red-500/30 dark:bg-red-500/10'
                          : 'border-[#E5E7EB] bg-[#FFFFFF] text-[#111827] hover:bg-[#F4F5F7] dark:border-[#343844] dark:bg-[#23262D] dark:text-[#F3F4F6]'
                      }`}
                    >
                      {peerCfg.mute ? (
                        <VolumeX className="h-4 w-4" />
                      ) : (
                        <Volume2 className="h-4 w-4" />
                      )}
                    </button>

                    <div className="min-w-0 flex-1">
                      <div className="mb-1.5 flex items-center justify-between">
                        <span className="text-xs font-semibold text-[#111827] dark:text-[#F3F4F6]">
                          {pName}
                        </span>
                        <Badge
                          tone={peerCfg.mute ? 'red' : 'blue'}
                          className="font-mono tabular-nums"
                        >
                          {peerCfg.mute ? '已静音' : `${pct}%`}
                        </Badge>
                      </div>

                      <input
                        type="range"
                        min={0}
                        max={200}
                        step={5}
                        value={pct}
                        disabled={peerCfg.mute}
                        onChange={(e) =>
                          void setPeerAudio(p.id, { gain: Number(e.target.value) / 100 })
                        }
                        className="flat-slider w-full"
                      />

                      <div className="mt-2 text-xs tabular-nums text-gray-500">
                        {stream ? `缓冲 ${stream.buffer_frames}/${stream.target_frames} 帧 · 丢包 ${stream.lost} · 迟到 ${stream.late} · 欠载 ${stream.underruns}` : '暂无接收流'}
                      </div>
                    </div>
                  </div>
                </div>
              );
            })
          )}
        </div>
      </Card>

      {audio && <Card className="space-y-2 p-5 text-xs">
        <strong>音频诊断</strong>
        <p>流代次 {audio.epoch ?? '—'} · 静音包 {audio.silence_packets ?? '—'} · 重建 {audio.rebuilds ?? '—'} · 采集丢包 {audio.dropped_capture_packets ?? '—'}</p>
        {audio.last_error && <p className="break-all text-red-500">{audio.last_error}</p>}
      </Card>}

      </>}
      {usbOnly && isMacOsPlatform() && <div className="tk-box">当前版本的 USB/IP 外设借用需要两台 Windows 电脑。在两端打开「环境检查」确认导入和导出驱动。Mac 可通过「文件与剪贴板」共享文件。</div>}
      {usbOnly && !isMacOsPlatform() && <>
      {/* 下半部分：纯净外设共享（仅展示 U盘、移动硬盘、手柄、串口等真实外接设备） */}
      <Card className="space-y-3.5 p-5">
        <div className="flex items-center justify-between">
          <div>
            <div className="flex items-center gap-2">
              <Usb className="h-4 w-4 text-[#2563EB]" />
              <h2 className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
                外设共享（U盘 / 移动硬盘 / 手柄 / 开发板）
              </h2>
            </div>
            <p className="mt-0.5 text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
              已自动隐藏主板接口、蓝牙网卡与系统键鼠，仅展示可安全借还的外接设备
            </p>
          </div>

          <button
            type="button"
            onClick={() => void refreshUsb(false)}
            className="inline-flex items-center gap-1.5 rounded-lg border border-[#E5E7EB] bg-[#FFFFFF] px-3 py-1.5 text-xs font-medium text-[#374151] hover:bg-[#F4F5F7] dark:border-[#343844] dark:bg-[#23262D] dark:text-[#D1D5DB]"
          >
            <RefreshCw className="h-3.5 w-3.5" />
            刷新外设
          </button>
        </div>

        <div className="space-y-2.5">
          {shareableDevices.length === 0 ? (
            <div className="rounded-xl border border-dashed border-[#E5E7EB] py-6 text-center text-xs text-[#6B7280] dark:border-[#343844]">
              当前未插入可借用的外接设备（插入 U盘、移动硬盘或手柄后点击「刷新外设」）
            </div>
          ) : (
            shareableDevices.map((dev) => {
              const isAuthorized = Boolean(usbList?.state.authorizations[dev.fingerprint]);
              const lease = usbList?.state.leases[dev.fingerprint];
              const holder = lease && (deviceAliases[lease.owner] ||
                favorites.find(f => f.id === lease.owner)?.alias || lease.owner.slice(0, 12));
              const isWorking = busyFp === dev.fingerprint;

              return (
                <div
                  key={dev.fingerprint}
                  className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-[#E5E7EB] bg-[#F9FAFB] px-3.5 py-3 dark:border-[#343844] dark:bg-[#1A1C22]"
                >
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-xs font-semibold text-[#111827] dark:text-[#F3F4F6]">
                      {dev.description}
                    </div>
                    <div className="mt-1 flex flex-wrap items-center gap-2">
                      <Badge tone="blue">
                        {friendlyUsbCategory(dev.category, dev.storage)}
                      </Badge>
                      <Badge tone={isAuthorized ? 'green' : 'neutral'}>
                        {isAuthorized ? '允许借用' : '未开启借用'}
                      </Badge>
                    </div>
                  </div>

                  <div className="flex shrink-0 items-center gap-3">
                    <div className="flex items-center gap-2">
                      <span className="text-xs text-[#6B7280] dark:text-[#9CA3AF]">允许借用</span>
                      <Switch
                        checked={isAuthorized}
                        disabled={isWorking}
                        onChange={(allow) => void authorizeUsb(dev.fingerprint, allow)}
                      />
                    </div>

                    {isWorking ? (
                      <div className="inline-flex items-center gap-1.5 rounded-lg border border-blue-200 bg-[#EFF6FF] px-3 py-1.5 text-xs font-medium text-[#2563EB]">
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        正在安全弹出并交接…
                      </div>
                    ) : (
                      lease ? (
                        <button className="text-xs text-blue-500"
                          onClick={() => void handleAssignUsb(dev.fingerprint, 'local')}>
                          {holder} · {lease.state === 'active' ? '借用中' : '交接中'}，归还到 {localName}
                        </button>
                      ) : (
                        <button className="text-xs text-blue-500 disabled:opacity-50"
                          disabled={!isAuthorized || !peer0}
                          onClick={() => peer0 && void handleAssignUsb(dev.fingerprint, peer0.id)}>
                          {peer0 ? `借给 ${peer0Name}` : '等待设备上线'}
                        </button>
                      )
                    )}
                  </div>
                </div>
              );
            })
          )}
        </div>
      </Card></>}
    </div>
  );
};
