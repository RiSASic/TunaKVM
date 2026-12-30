import { ControllerPanel } from '@/components/ControllerPanel';
import React, { useEffect, useState } from 'react';
import {
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Copy,
  Link2,
  Shield,
  ShieldAlert,
  Terminal,
  Trash2,
} from 'lucide-react';
import { Badge, Card, SegmentedControl, Switch } from '@/components/ui';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';
import { client } from '@/lib/client';
import { UpdateCheckCard } from '@/components/UpdateCheckCard';
import { shortFp } from '@/lib/i18n';
import { isMacOsPlatform } from '@/lib/platform';
import type { KeyboardMappingMode, ThemeMode } from '@/types/rpc';

export const SettingsView: React.FC = () => {
  const theme = useTunaKvmStore((s) => s.theme);
  const setTheme = useTunaKvmStore((s) => s.setTheme);
  const status = useTunaKvmStore((s) => s.status);
  const modeStatus = useTunaKvmStore((s) => s.modeStatus);
  const videoStatus = useTunaKvmStore((s) => s.videoStatus);
  const permissionsStatus = useTunaKvmStore((s) => s.permissionsStatus);
  const keyboardMapping = useTunaKvmStore((s) => s.keyboardMapping);
  const setKeyboardMapping = useTunaKvmStore((s) => s.setKeyboardMapping);
  const favorites = useTunaKvmStore((s) => s.favorites);
  const deviceAliases = useTunaKvmStore((s) => s.deviceAliases);
  const daemonRuntime = useTunaKvmStore((s) => s.daemonRuntime);
  const autostart = useTunaKvmStore((s) => s.autostart);
  const firewall = useTunaKvmStore((s) => s.firewall);
  const logs = useTunaKvmStore((s) => s.logs);

  const setPairModalOpen = useTunaKvmStore((s) => s.setPairModalOpen);
  const removeFavoritePeer = useTunaKvmStore((s) => s.removeFavoritePeer);
  const refreshAll = useTunaKvmStore((s) => s.refreshAll);
  const refreshLogs = useTunaKvmStore((s) => s.refreshLogs);
  const startDaemon = useTunaKvmStore((s) => s.startDaemon);
  const restartDaemon = useTunaKvmStore((s) => s.restartDaemon);
  const stopDaemon = useTunaKvmStore((s) => s.stopDaemon);
  const daemonBusy = useTunaKvmStore((s) => s.daemonBusy);
  const pushToast = useTunaKvmStore((s) => s.pushToast);

  const [advOpen, setAdvOpen] = useState(false);
  const [logLevel, setLogLevel] = useState<'all' | 'info' | 'warn' | 'error'>('all');
  const [exePath, setExePath] = useState(daemonRuntime?.exe_path ?? '');
  const [cfgPath, setCfgPath] = useState(daemonRuntime?.config_path ?? '');

  useEffect(() => {
    if (daemonRuntime?.exe_path) setExePath(daemonRuntime.exe_path);
    if (daemonRuntime?.config_path) setCfgPath(daemonRuntime.config_path);
  }, [daemonRuntime?.exe_path, daemonRuntime?.config_path]);

  const handleAutostart = async (enabled: boolean, minimized: boolean) => {
    try {
      await client.setAutostart(enabled, minimized);
      await refreshAll();
      pushToast('success', enabled ? '已开启开机静默自启' : '已关闭开机自启');
    } catch (e) {
      pushToast('error', '修改开机自启失败', String(e));
    }
  };

  const handleAllowFirewall = async () => {
    try {
      const res = await client.allowFirewallRule(exePath);
      await refreshAll();
      pushToast(
        res.allowed ? 'success' : 'warn',
        res.allowed ? '防火墙放行规则已生效' : res.detail
      );
    } catch (e) {
      pushToast('error', '防火墙放行失败', String(e));
    }
  };

  const toggleAdvanced = async () => {
    const next = !advOpen;
    setAdvOpen(next);
    if (next) await refreshLogs();
  };

  const copyDiagnostics = () => {
    const diag = JSON.stringify(
      {
        node_id: status?.node_id,
        listen: status?.listen,
        mode: modeStatus,
        video: videoStatus,
        peers: status?.peers,
        working_set_bytes: status?.working_set_bytes,
        data_dir: daemonRuntime?.data_dir,
        config_path: daemonRuntime?.config_path,
        firewall,
        autostart,
        recent_logs: logs.slice(-25),
      },
      null,
      2
    );
    void navigator.clipboard.writeText(diag);
    pushToast('success', '诊断信息已复制到剪贴板');
  };

  const filteredLogs = logs.filter((l) => logLevel === 'all' || l.level === logLevel);

  return (
    <div className="space-y-4">
      <h1 className="text-lg font-semibold text-[#111827] dark:text-[#F3F4F6]">设置</h1>


      <ControllerPanel/>
      {/* 基础设置 */}
      <Card className="space-y-4 p-5">
        <h2 className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">基础设置</h2>

        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <div className="text-xs font-medium text-[#111827] dark:text-[#F3F4F6]">外观主题</div>
            <div className="mt-0.5 text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
              {isMacOsPlatform()
                ? '默认自动跟随 macOS 系统深浅色（快捷键 ⌘, 打开设置 · ⌘W 隐藏窗口）'
                : '默认自动跟随系统深浅色'}
            </div>
          </div>
          <SegmentedControl<ThemeMode>
            value={theme}
            onChange={setTheme}
            options={[
              { value: 'system', label: '跟随系统' },
              { value: 'light', label: '浅色' },
              { value: 'dark', label: '深色' },
            ]}
          />
        </div>

        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[#E5E7EB] pt-3.5 dark:border-[#2D313A]">
          <div>
            <div className="text-xs font-medium text-[#111827] dark:text-[#F3F4F6]">
              跨平台键盘映射 (Command / Control)
            </div>
            <div className="mt-0.5 text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
              智能映射会在 Windows 与 macOS 间自动互换 Ctrl/Cmd 常用快捷键；原始模式则原样直传键码
            </div>
          </div>
          <SegmentedControl<KeyboardMappingMode>
            value={keyboardMapping}
            onChange={(m) => void setKeyboardMapping(m)}
            options={[
              { value: 'smart', label: '智能映射' },
              { value: 'raw', label: '原始键位' },
            ]}
          />
        </div>

        <div className="flex items-center justify-between border-t border-[#E5E7EB] pt-3.5 dark:border-[#2D313A]">
          <div>
            <div className="text-xs font-medium text-[#111827] dark:text-[#F3F4F6]">
              开机自动静默运行
            </div>
            <div className="mt-0.5 text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
              {autostart?.supported
                ? autostart.command ?? '登录后以普通用户身份启动托盘'
                : '此平台暂不支持在应用内设置自启'}
            </div>
          </div>
          <Switch
            disabled={!autostart?.supported}
            checked={Boolean(autostart?.enabled)}
            onChange={(enabled) => void handleAutostart(enabled, autostart?.minimized ?? true)}
          />
        </div>

        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[#E5E7EB] pt-3.5 dark:border-[#2D313A]">
          <div className="min-w-0">
            <div className="text-xs font-medium text-[#111827] dark:text-[#F3F4F6]">
              后台协同服务状态
            </div>
            <div className="mt-0.5 text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
              {status?.listening ? (
                <>
                  监听 {status.listen} · 内存{' '}
                  {status.working_set_bytes
                    ? `${(status.working_set_bytes / 1024 / 1024).toFixed(1)} MiB`
                    : '—'}
                  {daemonRuntime?.is_elevated ? ' · 管理员已提权' : ''}
                </>
              ) : daemonRuntime?.last_error ? (
                <span className="text-[#EF4444]">{daemonRuntime.last_error}</span>
              ) : (
                '关闭本窗口时服务保持后台运行，点击右下角托盘图标可随时唤出'
              )}
            </div>
          </div>
          <div className="flex items-center gap-2">
            <Badge tone={status?.listening ? 'green' : 'neutral'}>
              {status?.listening
                ? daemonRuntime?.active_pid ?? daemonRuntime?.managed_pid
                  ? `后台服务运行中 (PID: ${daemonRuntime?.active_pid ?? daemonRuntime?.managed_pid})`
                  : '后台服务运行中'
                : '服务未运行'}
            </Badge>
            {status?.listening ? (
              <>
                <button
                  type="button"
                  disabled={daemonBusy}
                  onClick={() => void restartDaemon(exePath || undefined, cfgPath || undefined)}
                  className="rounded-lg border border-[#E5E7EB] px-3 py-1.5 text-xs font-medium text-[#374151] hover:bg-[#F4F5F7] disabled:opacity-50 dark:border-[#343844] dark:text-[#D1D5DB]"
                >
                  重启服务
                </button>
                <button
                  type="button"
                  disabled={daemonBusy}
                  onClick={() => void stopDaemon()}
                  className="rounded-lg border border-[#E5E7EB] px-3 py-1.5 text-xs font-medium text-[#374151] hover:bg-[#F4F5F7] disabled:opacity-50 dark:border-[#343844] dark:text-[#D1D5DB]"
                >
                  停止服务
                </button>
              </>
            ) : (
              <button
                type="button"
                disabled={daemonBusy}
                onClick={() => void startDaemon(exePath || undefined, cfgPath || undefined)}
                className="rounded-lg bg-[#2563EB] px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-700 disabled:opacity-50"
              >
                {daemonBusy ? '启动中…' : '立即重启服务'}
              </button>
            )}
          </div>
        </div>
      </Card>

      {/* macOS TCC 三项系统权限检测与一键跳转向导（仅 macOS 平台展示） */}
      {permissionsStatus?.platform === 'macos' && (
        <Card className="space-y-3 p-5">
          <div className="flex items-center justify-between">
            <div>
              <div className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
                macOS 系统权限向导（TCC）
              </div>
              <div className="mt-0.5 text-xs text-[#6B7280] dark:text-[#9CA3AF]">
                请在「系统设置 → 隐私与安全性」中按系统提示为 <strong className="font-semibold text-[#111827] dark:text-[#F3F4F6]">TunaKVM.app</strong> 或对应的桥接进程启用所需权限
              </div>
            </div>
            <button
              type="button"
              onClick={() => void refreshAll()}
              className="rounded-lg border border-[#E5E7EB] bg-[#FFFFFF] px-3 py-1.5 text-xs font-medium text-[#374151] hover:bg-[#F4F5F7] dark:border-[#343844] dark:bg-[#23262D] dark:text-[#D1D5DB]"
            >
              刷新权限状态
            </button>
          </div>
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
            {[
              { key: 'screen_recording' as const, label: '屏幕录制', desc: '用于扩展屏与全屏接管画面捕获' },
              { key: 'accessibility' as const, label: '辅助功能', desc: '用于接收远程键鼠注入' },
              { key: 'input_monitoring' as const, label: '输入监控', desc: '用于跨屏捕获键盘与快捷键' },
            ].map((item) => (
              <div
                key={item.key}
                className="flex flex-col justify-between gap-2 rounded-xl border border-[#E5E7EB] bg-[#F9FAFB] p-3 dark:border-[#343844] dark:bg-[#1A1C22]"
              >
                <div>
                  <div className="text-xs font-semibold text-[#111827] dark:text-[#F3F4F6]">
                    {item.label}
                  </div>
                  <div className="mt-0.5 text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
                    {item.desc}
                  </div>
                </div>
                <button
                  type="button"
                  onClick={() => void client.openMacosPrivacySettings(item.key)}
                  className="rounded-lg border border-blue-200 bg-[#EFF6FF] px-2.5 py-1.5 text-xs font-medium text-[#2563EB] hover:bg-blue-100 dark:border-blue-500/30 dark:bg-blue-500/15 dark:text-[#60A5FA]"
                >
                  前往系统设置授权
                </button>
              </div>
            ))}
          </div>
        </Card>
      )}

      {/* 版本与 GitHub 自动更新 */}
      <UpdateCheckCard />

      {/* Windows 防火墙检查 */}
      {firewall?.supported && (
      <Card className="flex flex-wrap items-center justify-between gap-4 p-5">
        <div className="flex items-start gap-3">
          {firewall?.allowed ? (
            <CheckCircle2 className="mt-0.5 h-5 w-5 shrink-0 text-[#10B981]" />
          ) : (
            <ShieldAlert className="mt-0.5 h-5 w-5 shrink-0 text-[#F59E0B]" />
          )}
          <div>
            <div className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
              Windows 防火墙检查
            </div>
            <div className="mt-0.5 text-xs text-[#6B7280] dark:text-[#9CA3AF]">
              {firewall?.allowed
                ? '已放行局域网通信，两台电脑可正常直连与密钥互信配对'
                : '未确认当前服务的专用和域网络入站规则'}
            </div>
          </div>
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => void refreshAll()}
            className="rounded-lg border border-[#E5E7EB] bg-[#FFFFFF] px-3 py-1.5 text-xs font-medium text-[#374151] hover:bg-[#F4F5F7] dark:border-[#343844] dark:bg-[#23262D] dark:text-[#D1D5DB]"
          >
            重新检测
          </button>
          {!firewall?.allowed && (
            <button
              type="button"
              onClick={() => void handleAllowFirewall()}
              className="inline-flex items-center gap-1.5 rounded-lg bg-[#10B981] px-3.5 py-1.5 text-xs font-semibold text-white hover:bg-emerald-600"
            >
              <Shield className="h-3.5 w-3.5" />
              授权专用和域网络（UAC）
            </button>
          )}
        </div>
      </Card>
      )}

      {/* 已保存的常用电脑 */}
      <Card className="space-y-3 p-5">
        <div className="flex items-center justify-between">
          <div>
            <h2 className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
              已保存的常用电脑
            </h2>
            <p className="mt-0.5 text-[11px] text-[#6B7280] dark:text-[#9CA3AF]">
              每次启动软件时自动加密直连并保持断线重连
            </p>
          </div>
          <button
            type="button"
            onClick={() => setPairModalOpen(true)}
            className="inline-flex items-center gap-1.5 rounded-lg border border-[#2563EB] bg-[#EFF6FF] px-3 py-1.5 text-xs font-medium text-[#2563EB] hover:bg-blue-100 dark:bg-blue-500/15 dark:text-[#60A5FA]"
          >
            <Link2 className="h-3.5 w-3.5" />
            添加常用电脑
          </button>
        </div>

        <div className="space-y-2">
          {favorites.length === 0 ? (
            <div className="rounded-lg border border-dashed border-[#E5E7EB] py-5 text-center text-xs text-[#6B7280] dark:border-[#343844]">
              暂未保存常用电脑
            </div>
          ) : (
            favorites.map((p) => {
              const online = (status?.peers ?? []).some((live) => live.id === p.id);
              return (
                <div
                  key={p.id}
                  className="flex items-center justify-between rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-3 py-2 text-xs dark:border-[#343844] dark:bg-[#1A1C22]"
                >
                  <div className="flex items-center gap-2.5">
                    <span
                      className={`h-2 w-2 rounded-full ${online ? 'bg-[#10B981]' : 'bg-[#9CA3AF]'}`}
                    />
                    <span className="font-medium text-[#111827] dark:text-[#F3F4F6]">
                      {deviceAliases[p.id] || p.alias}
                    </span>
                    <span className="font-mono text-[11px] text-[#6B7280]">
                      {p.address.split(':')[0]}
                    </span>
                  </div>
                  <div className="flex items-center gap-2">
                    <Badge tone={online ? 'green' : 'neutral'}>
                      {online ? '在线' : '离线'}
                    </Badge>
                    <button
                      type="button"
                      title="移出常用电脑"
                      onClick={() => void removeFavoritePeer(p.id)}
                      className="rounded-md p-1 text-[#6B7280] hover:bg-red-50 hover:text-[#EF4444] dark:hover:bg-red-500/10"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>
              );
            })
          )}
        </div>
      </Card>

      {/* 折叠面板：高级与运行诊断（所有工程参数与日志统一收敛于此） */}
      <Card className="overflow-hidden">
        <button
          type="button"
          onClick={() => void toggleAdvanced()}
          className="flex w-full items-center justify-between px-5 py-3.5 text-left hover:bg-[#F9FAFB] dark:hover:bg-[#2A2D36]"
        >
          <div className="flex items-center gap-2 text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
            <Terminal className="h-4 w-4 text-[#6B7280]" />
            高级与运行诊断
          </div>
          {advOpen ? (
            <ChevronUp className="h-4 w-4 text-[#6B7280]" />
          ) : (
            <ChevronDown className="h-4 w-4 text-[#6B7280]" />
          )}
        </button>

        {advOpen && (
          <div className="space-y-4 border-t border-[#E5E7EB] p-5 text-xs dark:border-[#2D313A]">
            <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
              <div className="rounded-lg bg-[#F9FAFB] p-2.5 dark:bg-[#1A1C22]">
                <div className="text-[10px] text-[#6B7280]">当前模式 / 通道</div>
                <div className="mt-0.5 font-mono font-semibold text-[#111827] dark:text-[#F3F4F6]">
                  {modeStatus?.mode ?? 'coop'} · IPC
                </div>
              </div>
              <div className="rounded-lg bg-[#F9FAFB] p-2.5 dark:bg-[#1A1C22]">
                <div className="text-[10px] text-[#6B7280]">QUIC RTT</div>
                <div className="mt-0.5 font-mono font-semibold tabular-nums text-[#111827] dark:text-[#F3F4F6]">
                  {status?.peers.length
                    ? status.peers.map((p) => `${p.address.split(':')[0]}: ${p.rtt_ms.toFixed(2)}ms`).join(' · ')
                    : '—'}
                </div>
              </div>
              <div className="rounded-lg bg-[#F9FAFB] p-2.5 dark:bg-[#1A1C22]">
                <div className="text-[10px] text-[#6B7280]">后端内存</div>
                <div className="mt-0.5 font-mono font-semibold tabular-nums text-[#111827] dark:text-[#F3F4F6]">
                  {status?.working_set_bytes
                    ? `${(status.working_set_bytes / 1024 / 1024).toFixed(1)} MiB`
                    : '—'}
                </div>
              </div>
              <div className="rounded-lg bg-[#F9FAFB] p-2.5 dark:bg-[#1A1C22]">
                <div className="text-[10px] text-[#6B7280]">扩展屏驱动</div>
                <div className="mt-0.5 truncate font-mono font-semibold text-[#111827] dark:text-[#F3F4F6]">
                  {videoStatus?.driver
                    ? videoStatus.driver.ready
                      ? '就绪'
                      : '未就绪'
                    : '—'}
                </div>
              </div>
            </div>

            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
              <div>
                <label className="mb-1 block text-[11px] text-[#6B7280]">后台服务路径</label>
                <input
                  value={exePath}
                  onChange={(e) => setExePath(e.target.value)}
                  className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-2.5 py-1.5 font-mono text-[11px] dark:border-[#343844] dark:bg-[#1A1C22]"
                />
              </div>
              <div>
                <label className="mb-1 block text-[11px] text-[#6B7280]">
                  用户配置文件（%APPDATA%\TunaKVM）
                </label>
                <input
                  value={cfgPath}
                  onChange={(e) => setCfgPath(e.target.value)}
                  className="w-full rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] px-2.5 py-1.5 font-mono text-[11px] dark:border-[#343844] dark:bg-[#1A1C22]"
                />
              </div>
            </div>

            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-1">
                {(['all', 'info', 'warn', 'error'] as const).map((lvl) => (
                  <button
                    key={lvl}
                    type="button"
                    onClick={() => setLogLevel(lvl)}
                    className={`rounded-md px-2 py-0.5 font-mono text-[11px] uppercase ${
                      logLevel === lvl
                        ? 'bg-[#2563EB] text-white'
                        : 'text-[#6B7280] hover:bg-[#F4F5F7] dark:hover:bg-[#2A2D36]'
                    }`}
                  >
                    {lvl}
                  </button>
                ))}
              </div>
              <div className="flex items-center gap-2">
                <span className="font-mono text-[10px] text-[#6B7280]">
                  指纹: {shortFp(status?.node_id ?? '', 12)}
                </span>
                <button
                  type="button"
                  onClick={copyDiagnostics}
                  className="inline-flex items-center gap-1 rounded-md border border-[#E5E7EB] px-2.5 py-1 text-[11px] text-[#6B7280] hover:text-[#111827] dark:border-[#343844]"
                >
                  <Copy className="h-3 w-3" />
                  复制诊断信息
                </button>
              </div>
            </div>

            <div className="max-h-44 overflow-y-auto rounded-lg border border-[#E5E7EB] bg-[#F9FAFB] p-2.5 font-mono text-[11px] leading-relaxed dark:border-[#343844] dark:bg-[#1A1C22]">
              {filteredLogs.length === 0 ? (
                <div className="py-3 text-center text-[#6B7280]">暂无运行日志</div>
              ) : (
                filteredLogs.map((entry, idx) => (
                  <div key={`${entry.ts}-${idx}`} className="flex gap-2">
                    <span className="shrink-0 tabular-nums text-[#6B7280]">{entry.ts}</span>
                    <span
                      className={`w-11 shrink-0 uppercase ${
                        entry.level === 'error'
                          ? 'text-[#EF4444]'
                          : entry.level === 'warn'
                            ? 'text-[#F59E0B]'
                            : 'text-[#10B981]'
                      }`}
                    >
                      {entry.level}
                    </span>
                    <span className="break-all text-[#111827] dark:text-[#F3F4F6]">
                      {entry.message}
                    </span>
                  </div>
                ))
              )}
            </div>
          </div>
        )}
      </Card>
    </div>
  );
};
