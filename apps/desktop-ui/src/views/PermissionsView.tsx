import React, { useState } from 'react';
import { Clipboard, Keyboard, ShieldCheck, Usb, Volume2, X } from 'lucide-react';
import { Badge, Card, Switch } from '@/components/ui';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';
import { friendlyDeviceName } from '@/lib/i18n';
import type { LocalPermissions } from '@/types/rpc';

type BlacklistField = 'inputBlacklist' | 'clipboardBlacklist' | 'audioBlacklist' | 'usbBlacklist';

interface PermCardDef {
  title: string;
  desc: string;
  toggleKey: 'allowInput' | 'allowClipboard' | 'allowAudio' | 'allowUsb';
  blacklistKey: BlacklistField;
  icon: React.ComponentType<{ className?: string }>;
}

const PERM_CARDS: PermCardDef[] = [
  {
    title: '允许组内电脑控制我的键鼠',
    desc: '开启后，同组其他电脑可将鼠标移入本机屏幕进行操作',
    toggleKey: 'allowInput',
    blacklistKey: 'inputBlacklist',
    icon: Keyboard,
  },
  {
    title: '加入组内剪贴板互通（文字、截图、任意大小文件）',
    desc: '在一台电脑复制，直接到另一台粘贴，大文件仅在粘贴时按需高速传输',
    toggleKey: 'allowClipboard',
    blacklistKey: 'clipboardBlacklist',
    icon: Clipboard,
  },
  {
    title: '共享我的系统声音给组内电脑',
    desc: '可将本机播放的音乐、会议或提示音汇聚到主力机耳机一起听',
    toggleKey: 'allowAudio',
    blacklistKey: 'audioBlacklist',
    icon: Volume2,
  },
  {
    title: '允许组内借用我的外设（U盘等）',
    desc: '已授权的 U盘或外设可一键安全借给同组电脑使用，核心键鼠与网卡受系统保护',
    toggleKey: 'allowUsb',
    blacklistKey: 'usbBlacklist',
    icon: Usb,
  },
];

export const PermissionsView: React.FC = () => {
  const status = useTunaKvmStore((s) => s.status);
  const favorites = useTunaKvmStore((s) => s.favorites);
  const permissions = useTunaKvmStore((s) => s.permissions);
  const deviceAliases = useTunaKvmStore((s) => s.deviceAliases);
  const updatePermissions = useTunaKvmStore((s) => s.updatePermissions);
  const toggleBlacklist = useTunaKvmStore((s) => s.toggleBlacklist);

  const [editingField, setEditingField] = useState<{
    key: BlacklistField;
    title: string;
  } | null>(null);

  const peersMap = new Map<string, { id: string; address: string; alias?: string }>();
  for (const f of favorites) {
    peersMap.set(f.id, { id: f.id, address: f.address, alias: f.alias });
  }
  for (const p of status?.peers ?? []) {
    if (!peersMap.has(p.id)) {
      peersMap.set(p.id, { id: p.id, address: p.address });
    }
  }
  const peers = Array.from(peersMap.values());

  return (
    <div className="space-y-4">
      <div>
        <h1 className="text-lg font-semibold text-[#111827] dark:text-[#F3F4F6]">
          本机开放权限
        </h1>
        <p className="mt-1 text-xs text-[#6B7280] dark:text-[#9CA3AF]">
          开启后，局域网组内其他开启对应功能的电脑即可自动互通；如需对特定电脑保密，可将其加入排除名单。
        </p>
      </div>

      <div className="space-y-3">
        {PERM_CARDS.map((item) => {
          const Icon = item.icon;
          const enabled = permissions[item.toggleKey];
          const blocked = permissions[item.blacklistKey];

          return (
            <Card
              key={item.toggleKey}
              className="flex flex-wrap items-center justify-between gap-4 p-4"
            >
              <div className="flex min-w-0 flex-1 items-start gap-3">
                <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-[#EFF6FF] text-[#2563EB] dark:bg-blue-500/15 dark:text-[#60A5FA]">
                  <Icon className="h-4 w-4" />
                </div>
                <div className="min-w-0">
                  <div className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
                    {item.title}
                  </div>
                  <p className="mt-0.5 text-xs text-[#6B7280] dark:text-[#9CA3AF]">
                    {item.desc}
                  </p>
                </div>
              </div>

              <div className="flex shrink-0 items-center gap-3">
                <button
                  type="button"
                  onClick={() => setEditingField({ key: item.blacklistKey, title: item.title })}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-1.5 text-xs font-medium text-[#374151] transition-colors hover:border-[#2563EB] hover:bg-[#EFF6FF] hover:text-[#2563EB] dark:border-[#343844] dark:bg-[#1A1C22] dark:text-[#D1D5DB]"
                >
                  <ShieldCheck className="h-3.5 w-3.5" />
                  {blocked.length === 0 ? '对全组开放' : `已排除 ${blocked.length} 台`}
                </button>

                <Switch
                  checked={enabled}
                  onChange={(next) =>
                    void updatePermissions({ [item.toggleKey]: next } as Partial<LocalPermissions>)
                  }
                />
              </div>
            </Card>
          );
        })}
      </div>

      {/* Blacklist Modal */}
      {editingField && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/35 p-4">
          <Card className="w-full max-w-md p-5">
            <div className="flex items-center justify-between border-b border-[#E5E7EB] pb-3 dark:border-[#2D313A]">
              <div>
                <h3 className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
                  排除名单（黑名单）
                </h3>
                <p className="mt-0.5 text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
                  勾选的电脑将无法与本机进行此项互通
                </p>
              </div>
              <button
                type="button"
                onClick={() => setEditingField(null)}
                className="text-[#6B7280] hover:text-[#111827]"
              >
                <X className="h-4 w-4" />
              </button>
            </div>

            <div className="mt-4 space-y-2">
              {peers.length === 0 ? (
                <div className="py-6 text-center text-xs text-[#6B7280]">
                  当前组内暂无其他在线电脑
                </div>
              ) : (
                peers.map((p) => {
                  const ip = p.address.split(':')[0];
                  const name =
                    deviceAliases[p.id] ||
                    p.alias ||
                    friendlyDeviceName(p.id, ip, false, deviceAliases);
                  const isBlocked = permissions[editingField.key].includes(p.id);
                  return (
                    <label
                      key={p.id}
                      className="flex cursor-pointer items-center justify-between rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2.5 dark:border-[#343844] dark:bg-[#1A1C22]"
                    >
                      <div className="flex items-center gap-2.5">
                        <input
                          type="checkbox"
                          checked={isBlocked}
                          onChange={() => toggleBlacklist(editingField.key, p.id)}
                          className="h-4 w-4 rounded border-[#D1D5DB] text-[#2563EB]"
                        />
                        <span className="text-xs font-medium text-[#111827] dark:text-[#F3F4F6]">
                          {name}
                        </span>
                      </div>
                      <Badge tone={isBlocked ? 'amber' : 'green'}>
                        {isBlocked ? '已排除' : '允许互通'}
                      </Badge>
                    </label>
                  );
                })
              )}
            </div>

            <div className="mt-5 flex justify-end">
              <button
                type="button"
                onClick={() => setEditingField(null)}
                className="rounded-lg bg-[#2563EB] px-4 py-1.5 text-xs font-medium text-white hover:bg-blue-700"
              >
                完成
              </button>
            </div>
          </Card>
        </div>
      )}
    </div>
  );
};
