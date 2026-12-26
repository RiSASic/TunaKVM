import React, { useState } from 'react';
import {
  Clipboard,
  ExternalLink,
  Keyboard,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  Usb,
  Volume2,
  X,
} from 'lucide-react';
import { Badge, Card, Switch } from '@/components/ui';
import { client } from '@/lib/client';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';
import { friendlyDeviceName } from '@/lib/i18n';
import type { FirewallStatus, LocalPermissions, PermissionsStatus } from '@/types/rpc';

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

function SystemPermissions({
  status,
  firewall,
  onRefresh,
  onAllowFirewall,
}: {
  status: PermissionsStatus | null;
  firewall: FirewallStatus | null;
  onRefresh: () => void;
  onAllowFirewall: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [actionMsg, setActionMsg] = useState<string | null>(null);
  const plat = status?.platform?.toLowerCase() ?? '';
  const sys = status?.system;
  const inp = status?.input;
  const vid = status?.video;
  const na = '暂不可用';
  const fmt = (v: boolean | null | undefined, t: string, f: string) => (v == null ? na : v ? t : f);

  const openMacPane = async (pane: 'accessibility' | 'input_monitoring' | 'screen_recording' | 'microphone') => {
    setBusy(true);
    setActionMsg(null);
    try {
      await client.openMacosPrivacySettings(pane);
      setActionMsg('请完成系统授权后点击「重新检测」。若监听仍未就绪，请按系统提示退出并重新打开 TunaKVM。');
    } catch (e) {
      setActionMsg(`无法打开系统设置: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const Row = ({
    k,
    v,
    warn,
    action,
  }: {
    k: string;
    v: string;
    warn?: boolean;
    action?: React.ReactNode;
  }) => (
    <div className="flex items-center justify-between gap-4 border-b border-zinc-100 py-1.5 text-sm last:border-0 dark:border-zinc-800">
      <span className="text-zinc-500 dark:text-zinc-400">{k}</span>
      <div className="flex items-center gap-2">
        <span className={warn ? 'font-medium text-amber-600 dark:text-amber-400' : 'font-medium'}>
          {v}
        </span>
        {action}
      </div>
    </div>
  );

  return (
    <section className="rounded-xl border border-zinc-200 bg-white p-4 text-zinc-900 shadow-sm dark:border-zinc-800 dark:bg-zinc-900 dark:text-zinc-100">
      <div className="mb-2 flex items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <ShieldAlert className="h-4 w-4 text-[#2563EB]" />
          <h3 className="text-sm font-semibold">系统权限中心</h3>
          <span className="rounded bg-zinc-100 px-1.5 py-0.5 text-[11px] text-zinc-600 dark:bg-zinc-800 dark:text-zinc-300">
            {status?.platform || na}
          </span>
        </div>
        <button
          type="button"
          disabled={busy}
          onClick={onRefresh}
          className="inline-flex items-center gap-1 rounded-lg border border-zinc-200 px-2.5 py-1 text-xs text-zinc-600 hover:bg-zinc-50 dark:border-zinc-700 dark:text-zinc-300 dark:hover:bg-zinc-800"
        >
          <RefreshCw className="h-3 w-3" />
          重新检测
        </button>
      </div>
      {actionMsg && (
        <div className="mb-2 rounded-lg border border-blue-200 bg-blue-50 px-3 py-1.5 text-xs text-blue-700 dark:border-blue-500/30 dark:bg-blue-950/40 dark:text-blue-200">
          {actionMsg}
        </div>
      )}
      {plat === 'linux' && (
        <Row
          k="uinput 设备文件（键鼠/数位笔注入）"
          v={
            sys?.uinput === 'writable'
              ? '可写（已就绪）'
              : sys?.uinput === 'missing'
                ? '未找到 /dev/uinput'
                : sys?.uinput === 'denied'
                  ? '缺少写入权限（请将用户加入 input 组或配置 udev）'
                  : na
          }
          warn={sys?.uinput !== 'writable'}
        />
      )}
      {plat === 'macos' && (
        <>
          <div className="mb-2 rounded-lg border border-[#E6E8EE] bg-[#F8F9FB] px-3 py-2 text-xs text-[#4B5563] dark:border-[#2C303A] dark:bg-[#17191E] dark:text-[#9CA3AF]">
            请在 macOS「系统设置 → 隐私与安全性」中为 <strong className="font-semibold text-[#111827] dark:text-[#F3F4F6]">TunaKVM.app</strong> 开启辅助功能和输入监控。共享屏幕时还需开启屏幕录制。
          </div>
          <Row k="后台跨屏监听" v={fmt(sys?.input_ready, '已就绪', '未就绪，请检查权限并重启后台')} warn={sys?.input_ready !== true} />
          <Row
            k="辅助功能授权（远程键鼠注入）"
            v={fmt(sys?.accessibility, '已授权', '未授权')}
            warn={sys?.accessibility === false}
            action={
              sys?.accessibility === false && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void openMacPane('accessibility')}
                  className="inline-flex items-center gap-1 rounded-md bg-[#2563EB] px-2 py-0.5 text-[11px] font-medium text-white hover:bg-blue-700"
                >
                  去授权 <ExternalLink className="h-3 w-3" />
                </button>
              )
            }
          />
          <Row
            k="输入监控授权（跨屏键鼠捕获）"
            v={fmt(sys?.input_monitoring, '已授权', '未授权')}
            warn={sys?.input_monitoring === false}
            action={
              sys?.input_monitoring === false && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void openMacPane('input_monitoring')}
                  className="inline-flex items-center gap-1 rounded-md bg-[#2563EB] px-2 py-0.5 text-[11px] font-medium text-white hover:bg-blue-700"
                >
                  去授权 <ExternalLink className="h-3 w-3" />
                </button>
              )
            }
          />
          <Row
            k="屏幕录制授权（画面采集与推流）"
            v={fmt(sys?.screen_recording, '已授权', '未授权')}
            warn={sys?.screen_recording === false}
            action={
              sys?.screen_recording === false && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void openMacPane('screen_recording')}
                  className="inline-flex items-center gap-1 rounded-md bg-[#2563EB] px-2 py-0.5 text-[11px] font-medium text-white hover:bg-blue-700"
                >
                  去授权 <ExternalLink className="h-3 w-3" />
                </button>
              )
            }
          />
          <Row
            k="麦克风授权（语音采集）"
            v={fmt(sys?.microphone, '已授权', '未授权')}
            warn={sys?.microphone === false}
            action={
              sys?.microphone === false && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void openMacPane('microphone')}
                  className="inline-flex items-center gap-1 rounded-md bg-[#2563EB] px-2 py-0.5 text-[11px] font-medium text-white hover:bg-blue-700"
                >
                  去授权 <ExternalLink className="h-3 w-3" />
                </button>
              )
            }
          />
        </>
      )}
      {plat === 'windows' && (
        <>
          <Row
            k="Windows 防火墙规则（UDP 24872/24874）"
            v={firewall ? (firewall.allowed ? '已放行' : '未放行') : na}
            warn={firewall?.allowed === false}
            action={
              firewall?.allowed === false && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={onAllowFirewall}
                  className="inline-flex items-center gap-1 rounded-md bg-[#2563EB] px-2 py-0.5 text-[11px] font-medium text-white hover:bg-blue-700"
                >
                  UAC 放行
                </button>
              )
            }
          />
          <Row
            k="输入受阻（UIPI 高权限窗口）"
            v={fmt(inp?.uipi_blocked, '已受阻（前台为管理员窗口）', '未观察到阻止')}
            warn={inp?.uipi_blocked === true}
          />
          <Row
            k="虚拟扩展屏状态"
            v={fmt(vid?.ready, '就绪', '未就绪')}
            warn={vid?.ready === false}
          />
          {(vid?.ready === false || vid?.reason) && (
            <Row k="扩展屏诊断" v={vid?.reason || na} warn />
          )}
        </>
      )}
      <Row
        k="紧急锁定"
        v={fmt(inp?.emergency_latched, '已锁定', '未锁定')}
        warn={inp?.emergency_latched === true}
      />
    </section>
  );
}

export const PermissionsView: React.FC = () => {
  const system = useTunaKvmStore((s) => s.permissionsStatus);
  const firewall = useTunaKvmStore((s) => s.firewall);
  const daemonRuntime = useTunaKvmStore((s) => s.daemonRuntime);
  const status = useTunaKvmStore((s) => s.status);
  const favorites = useTunaKvmStore((s) => s.favorites);
  const permissions = useTunaKvmStore((s) => s.permissions);
  const deviceAliases = useTunaKvmStore((s) => s.deviceAliases);
  const updatePermissions = useTunaKvmStore((s) => s.updatePermissions);
  const toggleBlacklist = useTunaKvmStore((s) => s.toggleBlacklist);
  const refreshAll = useTunaKvmStore((s) => s.refreshAll);

  const handleAllowFirewall = async () => {
    if (!daemonRuntime?.exe_path) return;
    try {
      await client.allowFirewallRule(daemonRuntime.exe_path);
      await refreshAll();
    } catch {
      await refreshAll();
    }
  };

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
          本机共享策略
        </h1>
        <p className="mt-1 text-xs text-[#6B7280] dark:text-[#9CA3AF]">
          开启后，局域网组内其他开启对应功能的电脑即可自动互通；如需对特定电脑保密，可将其加入排除名单。
        </p>
      </div>

      <SystemPermissions
        status={system}
        firewall={firewall}
        onRefresh={() => void refreshAll()}
        onAllowFirewall={() => void handleAllowFirewall()}
      />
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
