import React from 'react';
import {
  LayoutGrid,
  Monitor,
  Plus,
  Server,
  ShieldCheck,
  Sliders,
  Volume2,
} from 'lucide-react';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';
import { friendlyDeviceName } from '@/lib/i18n';
import { isMacOsPlatform } from '@/lib/platform';

export const Sidebar: React.FC = () => {
  const tab = useTunaKvmStore((s) => s.tab);
  const selectedDeviceId = useTunaKvmStore((s) => s.selectedDeviceId);
  const status = useTunaKvmStore((s) => s.status);
  const localHost = useTunaKvmStore((s) => s.localHost);
  const favorites = useTunaKvmStore((s) => s.favorites);
  const deviceAliases = useTunaKvmStore((s) => s.deviceAliases);
  const setTab = useTunaKvmStore((s) => s.setTab);
  const openDevice = useTunaKvmStore((s) => s.openDevice);
  const setPairModalOpen = useTunaKvmStore((s) => s.setPairModalOpen);

  const isMac = isMacOsPlatform();
  const localId = status?.node_id ?? 'local';
  const localIp = status?.listen?.split(':')[0] ?? localHost?.local_ip ?? '';
  const localName = friendlyDeviceName(
    localId,
    localIp,
    true,
    deviceAliases,
    localHost?.computer_name
  );

  const onlineMap = new Map((status?.peers ?? []).map((p) => [p.id, p]));

  const peerItems: Array<{
    id: string;
    name: string;
    ip: string;
    online: boolean;
    controlling: boolean;
  }> = [];
  const seen = new Set<string>();

  for (const fav of favorites) {
    seen.add(fav.id);
    const live = onlineMap.get(fav.id);
    const ip = (live?.address ?? fav.address).split(':')[0] ?? '';
    peerItems.push({
      id: fav.id,
      name: deviceAliases[fav.id] || fav.alias || friendlyDeviceName(fav.id, ip, false, deviceAliases),
      ip,
      online: Boolean(live),
      controlling: status?.focus === fav.id,
    });
  }
  for (const live of status?.peers ?? []) {
    if (seen.has(live.id)) continue;
    const ip = live.address.split(':')[0] ?? '';
    peerItems.push({
      id: live.id,
      name: friendlyDeviceName(live.id, ip, false, deviceAliases),
      ip,
      online: true,
      controlling: status?.focus === live.id,
    });
  }

  const navBtn = (active: boolean) =>
    `flex w-full min-w-0 items-center justify-between gap-2 rounded-lg px-2.5 py-2 text-[13px] font-medium transition-all ${
      active
        ? 'border border-[#E2E6EE] bg-[#FFFFFF] text-[#2563EB] shadow-[0_1px_2px_rgba(15,23,42,0.04)] dark:border-[#343946] dark:bg-[#232730] dark:text-[#60A5FA] dark:shadow-none'
        : 'border border-transparent text-[#4B5563] hover:bg-[#EBEEF3]/80 hover:text-[#111827] dark:text-[#9CA3AF] dark:hover:bg-[#1E2129] dark:hover:text-[#F3F4F6]'
    }`;

  return (
    <aside className="flex h-full w-[232px] shrink-0 flex-col border-r border-[#E6E8EE] bg-[#F3F5F8] select-none dark:border-[#262933] dark:bg-[#14161B]">
      {/* macOS 原生顶部交通灯节奏留白 + 无边框拖拽品牌区 */}
      <div
        data-tauri-drag-region
        className={`flex shrink-0 items-center gap-2.5 px-4 ${isMac ? 'h-14 pt-3' : 'h-12'}`}
      >
        <div
          data-tauri-drag-region
          className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-[#2563EB] text-white shadow-sm dark:bg-[#3B82F6]"
        >
          <Monitor className="pointer-events-none h-4 w-4" />
        </div>
        <div data-tauri-drag-region className="min-w-0 flex-1">
          <div
            data-tauri-drag-region
            className="truncate text-[14px] font-semibold tracking-tight text-[#111827] dark:text-[#F3F4F6]"
          >
            TunaKVM
          </div>
        </div>
      </div>

      {/* 导航分组 */}
      <div className="flex-1 space-y-5 overflow-y-auto px-3 py-2.5">
        <div className="space-y-1">
          <button
            type="button"
            onClick={() => setTab('console')}
            className={navBtn(tab === 'console')}
          >
            <span className="flex min-w-0 items-center gap-2.5">
              <LayoutGrid className="h-4 w-4 shrink-0" />
              <span className="truncate">协同总控台</span>
            </span>
          </button>

          <button
            type="button"
            onClick={() => setPairModalOpen(true)}
            className={navBtn(false)}
          >
            <span className="flex min-w-0 items-center gap-2.5">
              <Server className="h-4 w-4 shrink-0 text-[#2563EB] dark:text-[#60A5FA]" />
              <span className="truncate">中央组网 / 直连</span>
            </span>
          </button>
        </div>

        {/* 我的设备 */}
        <div className="space-y-1">
          <div className="px-2.5 pb-1 text-[11px] font-semibold tracking-wide text-[#6B7280] dark:text-[#7D8596]">
            我的设备
          </div>

          <button
            type="button"
            onClick={() => openDevice(localId)}
            className={navBtn(tab === 'device' && selectedDeviceId === localId)}
          >
            <div className="flex min-w-0 items-center gap-2">
              <span
                className={`h-2 w-2 shrink-0 rounded-full ${
                  status?.listening ? 'bg-[#10B981]' : 'bg-[#9CA3AF]'
                }`}
              />
              <div className="min-w-0 text-left">
                <div className="truncate leading-tight">{localName}</div>
                {localIp && (
                  <div className="truncate font-mono text-[10px] font-normal tabular-nums text-[#6B7280] dark:text-[#9CA3AF]">
                    {localIp}
                  </div>
                )}
              </div>
            </div>
            <span className="shrink-0 rounded-md bg-[#E5E7EB]/80 px-1.5 py-0.5 text-[10px] font-medium text-[#4B5563] dark:bg-[#2A2D36] dark:text-[#9CA3AF]">
              本机
            </span>
          </button>

          {peerItems.map((p) => (
            <button
              key={p.id}
              type="button"
              onClick={() => openDevice(p.id)}
              className={navBtn(tab === 'device' && selectedDeviceId === p.id)}
            >
              <div className="flex min-w-0 items-center gap-2">
                <span
                  className={`h-2 w-2 shrink-0 rounded-full ${
                    p.online ? 'bg-[#10B981]' : 'bg-[#9CA3AF]'
                  }`}
                />
                <div className="min-w-0 text-left">
                  <div className="truncate leading-tight">{p.name}</div>
                  {p.ip && (
                    <div className="truncate font-mono text-[10px] font-normal tabular-nums text-[#6B7280] dark:text-[#9CA3AF]">
                      {p.ip}
                    </div>
                  )}
                </div>
              </div>
              {p.controlling ? (
                <span className="shrink-0 rounded-md bg-[#EFF6FF] px-1.5 py-0.5 text-[10px] font-semibold text-[#2563EB] dark:bg-blue-500/20 dark:text-[#60A5FA]">
                  控制中
                </span>
              ) : p.online ? (
                <span className="shrink-0 rounded-md bg-emerald-50 px-1.5 py-0.5 text-[10px] font-medium text-emerald-700 dark:bg-emerald-500/15 dark:text-emerald-400">
                  在线
                </span>
              ) : (
                <span className="shrink-0 rounded-md bg-[#E5E7EB]/70 px-1.5 py-0.5 text-[10px] font-medium text-[#6B7280] dark:bg-[#2A2D36] dark:text-[#9CA3AF]">
                  离线
                </span>
              )}
            </button>
          ))}

          <button
            type="button"
            onClick={() => setPairModalOpen(true)}
            className="mt-1 flex w-full min-w-0 items-center gap-2 rounded-lg border border-dashed border-[#D1D5DB] px-2.5 py-1.5 text-xs font-medium text-[#6B7280] transition-colors hover:border-[#2563EB] hover:bg-[#EFF6FF]/60 hover:text-[#2563EB] dark:border-[#343844] dark:text-[#9CA3AF] dark:hover:border-[#3B82F6] dark:hover:bg-blue-500/10 dark:hover:text-[#60A5FA]"
          >
            <Plus className="h-3.5 w-3.5 shrink-0" />
            <span className="truncate">连接新设备</span>
          </button>
        </div>

        {/* 共享与权限 */}
        <div className="space-y-1">
          <div className="px-2.5 pb-1 text-[11px] font-semibold tracking-wide text-[#6B7280] dark:text-[#7D8596]">
            共享与权限
          </div>

          <button
            type="button"
            onClick={() => setTab('media')}
            className={navBtn(tab === 'media')}
          >
            <span className="flex min-w-0 items-center gap-2.5">
              <Volume2 className="h-4 w-4 shrink-0" />
              <span className="truncate">媒体与外设</span>
            </span>
          </button>

          <button
            type="button"
            onClick={() => setTab('permissions')}
            className={navBtn(tab === 'permissions')}
          >
            <span className="flex min-w-0 items-center gap-2.5">
              <ShieldCheck className="h-4 w-4 shrink-0" />
              <span className="truncate">本机开放权限</span>
            </span>
          </button>
        </div>
      </div>

      {/* 底部设置入口（macOS 原生 ⌘, 提示） */}
      <div className="shrink-0 border-t border-[#E6E8EE] p-3 dark:border-[#262933]">
        <button
          type="button"
          onClick={() => setTab('settings')}
          className={navBtn(tab === 'settings')}
        >
          <span className="flex min-w-0 items-center gap-2.5">
            <Sliders className="h-4 w-4 shrink-0" />
            <span className="truncate">设置</span>
          </span>
          {isMac && (
            <kbd className="rounded bg-[#E5E7EB]/70 px-1.5 py-0.5 font-sans text-[10px] font-medium text-[#6B7280] dark:bg-[#2A2D36] dark:text-[#9CA3AF]">
              ⌘,
            </kbd>
          )}
        </button>
      </div>
    </aside>
  );
};
