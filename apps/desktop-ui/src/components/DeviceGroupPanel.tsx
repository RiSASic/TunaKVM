import React, { useCallback, useEffect, useState } from 'react';
import { Users, Shield, Plus, Trash2, RefreshCw, LogOut, Copy, Download } from 'lucide-react';
import { Badge, Card } from '@/components/ui';
import { client } from '@/lib/client';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';

interface GroupPermissions {
  can_invite: boolean;
  allow_input: boolean;
  allow_display: boolean;
  allow_clipboard: boolean;
  allow_audio: boolean;
  allow_files: boolean;
}

interface GroupMemberItem {
  device_id: string;
  alias: string;
  platform: string;
  role: 'admin' | 'member' | 'restricted';
  permissions: GroupPermissions;
  endpoints: string[];
  online: boolean;
  is_self: boolean;
}

interface GroupStatusReply {
  active: boolean;
  is_admin: boolean;
  group_id?: string;
  group_name?: string;
  roster_version?: number;
  admin_device_id?: string;
  members: GroupMemberItem[];
  revoked_device_ids: string[];
  roster?: Record<string, unknown>;
}

export const DeviceGroupPanel: React.FC = () => {
  const status = useTunaKvmStore((s) => s.status);
  const config = useTunaKvmStore((s) => s.configSummary);
  const switchFocus = useTunaKvmStore((s) => s.switchFocus);

  const [group, setGroup] = useState<GroupStatusReply | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [groupName, setGroupName] = useState('Home Studio');
  const [importText, setImportText] = useState('');
  const [showImport, setShowImport] = useState(false);

  const loadGroup = useCallback(async () => {
    if (!status?.listening) return;
    try {
      const res = await client.rpc<GroupStatusReply>('group.status');
      setGroup(res);
    } catch {
      // ignore while daemon starting
    }
  }, [status?.listening]);

  useEffect(() => {
    void loadGroup();
  }, [loadGroup]);

  const handleCreate = async () => {
    setBusy(true);
    setNotice(null);
    try {
      await client.rpc('group.create', { group_name: groupName.trim() || 'TunaKVM Group' });
      setNotice('已创建设备组，本机成为组管理员（私钥已通过本机安全存储封装）。');
      await loadGroup();
    } catch (e) {
      setNotice(`创建失败: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const handleImportRoster = async () => {
    if (!importText.trim()) return;
    setBusy(true);
    setNotice(null);
    try {
      const parsed = JSON.parse(importText);
      await client.rpc('group.import_roster', { roster: parsed });
      setImportText('');
      setShowImport(false);
      setNotice('已验证管理员签名并导入组成员目录，正在自动直连组内设备。');
      await loadGroup();
    } catch (e) {
      setNotice(`导入失败（签名无效或格式错误）: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const handleEnrollPairedPeer = async (fp: string, address: string) => {
    setBusy(true);
    setNotice(null);
    try {
      await client.rpc('group.invite', {
        device_id: fp,
        alias: address.split(':')[0],
        platform: 'desktop',
        endpoints: [address],
        role: 'member',
      });
      setNotice(`已签发成员凭据并同步目录给 ${address.split(':')[0]}。`);
      await loadGroup();
    } catch (e) {
      setNotice(`加入成员失败: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const handleToggleInvite = async (m: GroupMemberItem) => {
    setBusy(true);
    try {
      await client.rpc('group.set_permissions', {
        device_id: m.device_id,
        role: m.role,
        permissions: { ...m.permissions, can_invite: !m.permissions.can_invite },
      });
      await loadGroup();
    } catch (e) {
      setNotice(`更新权限失败: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const handleRemove = async (deviceId: string) => {
    setBusy(true);
    try {
      await client.rpc('group.remove_member', { device_id: deviceId });
      setNotice('已移除该成员并撤销其组内凭据。');
      await loadGroup();
    } catch (e) {
      setNotice(`移除失败: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const handleSync = async () => {
    setBusy(true);
    try {
      await client.rpc('group.sync');
      setNotice('已向所有在线组成员广播最新签名目录。');
    } catch (e) {
      setNotice(`同步失败: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const handleCopyRoster = async () => {
    if (!group?.roster) return;
    try {
      await navigator.clipboard.writeText(JSON.stringify(group.roster, null, 2));
      setNotice('已复制经签名的组成员目录 JSON（不含任何私钥）。');
    } catch {
      setNotice('复制失败，请检查剪贴板权限。');
    }
  };

  const handleLeave = async () => {
    setBusy(true);
    try {
      await client.rpc('group.leave');
      setNotice('已退出当前设备组，原有单独配对设备不受影响。');
      await loadGroup();
    } catch (e) {
      setNotice(`退出失败: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const pairedNotInGroup = (config?.trusted_peers ?? []).filter(
    (p) => !group?.members?.some((m) => m.device_id === p.fingerprint)
  );

  return (
    <Card className="p-4">
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Users className="h-4 w-4 text-[#2563EB]" />
          <h3 className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
            TunaKVM 设备组（去中心化点对点直连）
          </h3>
          {group?.active && (
            <Badge tone="blue">
              {group.group_name} · v{group.roster_version}
            </Badge>
          )}
        </div>
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            disabled={busy || !status?.listening}
            onClick={() => void loadGroup()}
            className="inline-flex items-center gap-1 rounded-lg border border-[#E5E7EB] px-2.5 py-1 text-xs text-[#6B7280] hover:text-[#111827] dark:border-[#343844]"
          >
            <RefreshCw className="h-3 w-3" />
            刷新
          </button>
          {group?.active && (
            <>
              <button
                type="button"
                disabled={busy}
                onClick={() => void handleSync()}
                className="inline-flex items-center gap-1 rounded-lg border border-[#E5E7EB] px-2.5 py-1 text-xs text-[#2563EB] hover:bg-[#EFF6FF] dark:border-[#343844]"
              >
                同步目录
              </button>
              <button
                type="button"
                onClick={() => void handleCopyRoster()}
                className="inline-flex items-center gap-1 rounded-lg border border-[#E5E7EB] px-2.5 py-1 text-xs text-[#6B7280] hover:text-[#111827] dark:border-[#343844]"
              >
                <Copy className="h-3 w-3" />
                导出目录
              </button>
              <button
                type="button"
                disabled={busy}
                onClick={() => void handleLeave()}
                className="inline-flex items-center gap-1 rounded-lg border border-red-200 px-2.5 py-1 text-xs text-[#EF4444] hover:bg-red-50 dark:border-red-500/30"
              >
                <LogOut className="h-3 w-3" />
                退出组
              </button>
            </>
          )}
        </div>
      </div>

      {notice && (
        <div className="mb-3 rounded-lg border border-blue-200 bg-blue-50 px-3 py-2 text-xs text-blue-800 dark:border-blue-500/30 dark:bg-blue-950/40 dark:text-blue-200">
          {notice}
        </div>
      )}

      {!group?.active ? (
        <div className="space-y-3">
          <p className="text-xs text-[#6B7280] dark:text-[#9CA3AF]">
            加入或创建设备组后，新设备只需与任一组成员完成一次 SPAKE2 配对并获批，即可获得全组签名目录并直接点对点连接其他成员。
          </p>
          <div className="flex flex-wrap items-center gap-2">
            <input
              value={groupName}
              onChange={(e) => setGroupName(e.target.value)}
              placeholder="输入新设备组名称，例如 Home Studio"
              className="min-w-[200px] flex-1 rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-1.5 text-xs outline-none focus:border-[#2563EB] dark:border-[#343844] dark:bg-[#1A1C22]"
            />
            <button
              type="button"
              disabled={busy || !status?.listening}
              onClick={() => void handleCreate()}
              className="inline-flex items-center gap-1 rounded-lg bg-[#2563EB] px-3.5 py-1.5 text-xs font-semibold text-white hover:bg-blue-700 disabled:opacity-50"
            >
              <Plus className="h-3.5 w-3.5" />
              创建设备组（本机管理员）
            </button>
            <button
              type="button"
              onClick={() => setShowImport((v) => !v)}
              className="inline-flex items-center gap-1 rounded-lg border border-[#E5E7EB] px-3 py-1.5 text-xs text-[#374151] hover:bg-[#F4F5F7] dark:border-[#343844] dark:text-[#D1D5DB]"
            >
              <Download className="h-3.5 w-3.5" />
              导入签名组目录
            </button>
          </div>
          {showImport && (
            <div className="space-y-2 rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] p-3 dark:border-[#343844] dark:bg-[#1A1C22]">
              <textarea
                rows={4}
                value={importText}
                onChange={(e) => setImportText(e.target.value)}
                placeholder="粘贴管理员导出的已签名 GroupRoster JSON…"
                className="w-full rounded-md border border-[#E5E7EB] bg-white p-2 font-mono text-[11px] outline-none dark:border-[#343844] dark:bg-[#1E2025]"
              />
              <button
                type="button"
                disabled={busy}
                onClick={() => void handleImportRoster()}
                className="rounded-lg bg-[#10B981] px-3 py-1.5 text-xs font-semibold text-white hover:bg-emerald-600"
              >
                校验签名并加入设备组
              </button>
            </div>
          )}
        </div>
      ) : (
        <div className="space-y-3">
          <div className="text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
            GroupID: <span className="font-mono">{group.group_id}</span> · 本机身份:{' '}
            {group.is_admin ? '组管理员（持有本地安全签发密钥）' : '组成员'} · 已撤销设备:{' '}
            {group.revoked_device_ids.length}
          </div>

          <div className="space-y-2">
            {group.members.map((m) => (
              <div
                key={m.device_id}
                className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 dark:border-[#343844] dark:bg-[#1A1C22]"
              >
                <div className="min-w-0">
                  <div className="flex items-center gap-2 text-xs font-semibold text-[#111827] dark:text-[#F3F4F6]">
                    <span
                      className={`h-2 w-2 rounded-full ${m.online ? 'bg-[#10B981]' : 'bg-[#9CA3AF]'}`}
                    />
                    <span>{m.alias}</span>
                    {m.is_self && <Badge tone="blue">本机</Badge>}
                    <Badge tone={m.role === 'admin' ? 'green' : 'neutral'}>{m.role}</Badge>
                    <span className="font-normal text-[#6B7280]">{m.platform}</span>
                  </div>
                  <div className="mt-0.5 font-mono text-[10px] text-[#6B7280]">
                    ID: {m.device_id.slice(0, 14)}… · 地址: {m.endpoints.join(', ') || '待同步'} · 权限:{' '}
                    {[
                      m.permissions.can_invite && '邀请',
                      m.permissions.allow_input && '键鼠',
                      m.permissions.allow_display && '显示',
                      m.permissions.allow_clipboard && '剪贴板',
                      m.permissions.allow_audio && '音频',
                    ]
                      .filter(Boolean)
                      .join('/')}
                  </div>
                </div>
                <div className="flex items-center gap-1.5">
                  {!m.is_self && m.online && (
                    <button
                      type="button"
                      onClick={() => void switchFocus(m.device_id)}
                      className="rounded-md bg-[#2563EB] px-2.5 py-1 text-[11px] font-medium text-white hover:bg-blue-700"
                    >
                      切换控制
                    </button>
                  )}
                  {group.is_admin && !m.is_self && (
                    <>
                      <button
                        type="button"
                        disabled={busy}
                        onClick={() => void handleToggleInvite(m)}
                        className="inline-flex items-center gap-1 rounded-md border border-[#E5E7EB] px-2 py-1 text-[11px] text-[#374151] hover:bg-white dark:border-[#343844] dark:text-[#D1D5DB]"
                      >
                        <Shield className="h-3 w-3" />
                        {m.permissions.can_invite ? '收回邀请权' : '授予邀请权'}
                      </button>
                      <button
                        type="button"
                        disabled={busy}
                        onClick={() => void handleRemove(m.device_id)}
                        className="inline-flex items-center gap-1 rounded-md border border-red-200 px-2 py-1 text-[11px] text-[#EF4444] hover:bg-red-50 dark:border-red-500/30"
                      >
                        <Trash2 className="h-3 w-3" />
                        移除
                      </button>
                    </>
                  )}
                </div>
              </div>
            ))}
          </div>

          {group.is_admin && pairedNotInGroup.length > 0 && (
            <div className="rounded-lg border border-dashed border-[#CBD5E1] p-2.5 dark:border-[#3E4350]">
              <div className="mb-1.5 text-[11px] font-medium text-[#374151] dark:text-[#D1D5DB]">
                已通过 SPAKE2 配对、可批准加入设备组的设备：
              </div>
              <div className="flex flex-wrap gap-2">
                {pairedNotInGroup.map((p) => (
                  <button
                    key={p.fingerprint}
                    type="button"
                    disabled={busy}
                    onClick={() => void handleEnrollPairedPeer(p.fingerprint, p.address)}
                    className="inline-flex items-center gap-1 rounded-md bg-emerald-600 px-2.5 py-1 text-[11px] font-medium text-white hover:bg-emerald-700"
                  >
                    <Plus className="h-3 w-3" />
                    批准加入 {p.address} ({p.fingerprint.slice(0, 8)}…)
                  </button>
                ))}
              </div>
            </div>
          )}
        </div>
      )}
    </Card>
  );
};
