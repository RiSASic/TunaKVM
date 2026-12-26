import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ChevronDown, ExternalLink, RefreshCw } from 'lucide-react';
import { client, isTauriRuntime } from '@/lib/client';

type Flag = boolean | null | undefined;
type Pane = 'accessibility' | 'input_monitoring' | 'screen_recording' | 'microphone';
interface Report {
  platform: string;
  connected: boolean;
  elevated: boolean;
  blocked: Flag;
  system?: (Partial<Record<Pane, boolean>> & { uinput?: string; input_ready?: boolean }) | null;
  video?: { ready: Flag; reason?: string | null } | null;
  audio?: { render: number; capture: number } | null;
  windows?: Record<'obs' | 'camera' | 'exportDriver' | 'importDriver' | 'exportExe' | 'audioService', Flag> | null;
  signing?: { stable: boolean; adhoc: boolean; authority: string; helper_ready: boolean; bundle_path: string } | null;
  autostart?: { supported: boolean; enabled: boolean; minimized: boolean; command?: string | null } | null;
  exportTool: Flag;
  importTool: Flag;
}
interface Item {
  name: string;
  ok: Flag;
  detail: string;
  steps: string;
  repo?: string;
  pane?: Pane;
  setupSigning?: boolean;
  enableAutostart?: boolean;
}

function status(flag: Flag, yes = '已检出', no = '未检出') {
  return flag == null ? '未确认' : flag ? yes : no;
}

function all(...flags: Flag[]): Flag {
  return flags.includes(false) ? false : flags.every(Boolean) ? true : null;
}

function checks(data: Report): Item[] {
  const rows: Item[] = [{
    name: '后台服务', ok: data.connected,
    detail: status(data.connected, '权限查询成功', '后台服务没有响应'),
    steps: '在服务控制中启动本机后台，确认程序版本一致后复检。若服务正在启动，请稍候再试。',
  }];
  if (data.platform === 'windows') {
    const w = data.windows;
    const busy = data.video?.reason?.includes('no unoccupied');
    const blocked = data.blocked;
    rows.push({
      name: '键鼠控制权限', ok: all(data.elevated, blocked == null ? null : !blocked),
      detail: status(data.elevated, '控制台已提权', '控制台未提权') + ' · ' + status(blocked, '输入受限', '未报告输入受限'),
      steps: '退出后以管理员身份启动 TunaKVM，确认后台也已提权。遇到安全桌面请先在本机解锁或确认系统提示，再重新切入。',
    }, {
      name: '无线扩展屏', ok: data.video?.ready,
      detail: status(data.video?.ready, 'MttVDD 有空闲输出', busy ? 'MttVDD 输出已占用' : '未检出兼容的虚拟屏'),
      steps: busy ? '若正在扩展，当前占用是正常现象。结束扩展后复检。如仍占用，请在显示设置中断开闲置的虚拟屏。'
        : '在提供扩展画面的电脑安装适配本机系统的已签名 Virtual Display Driver。重启后在设备管理器的显示适配器中确认驱动无警告，并留出一个未连接的虚拟输出。',
      repo: 'VirtualDrivers/Virtual-Display-Driver',
    }, {
      name: 'USB 共享 · 导出端', ok: all(data.exportTool, w?.exportExe, w?.exportDriver),
      detail: 'usbipd ' + status(data.exportTool) + ' · 默认路径 ' + status(w?.exportExe) + ' · VBoxUSBMon ' + status(w?.exportDriver),
      steps: '在插着外设的电脑将 usbipd-win 安装到默认目录。按安装器提示重启，复检后在 USB 页面授权并分配一台非关键外设，确认接收端能使用和归还。',
      repo: 'dorssel/usbipd-win',
    }, {
      name: 'USB 共享 · 接收端', ok: all(data.importTool, w?.importDriver),
      detail: 'usbip ' + status(data.importTool) + ' · usbip2_ude ' + status(w?.importDriver),
      steps: '在使用外设的电脑安装带正式签名的 usbip-win2，选择虚拟控制器组件。重启后复检，再实际挂载与归还测试设备。请勿使用唯一的键盘或鼠标做测试。',
      repo: 'vadimgrn/usbip-win2',
    }, {
      name: '摄像头共享 · 会议软件', ok: w?.camera,
      detail: 'OBS 默认路径 ' + status(w?.obs) + ' · 虚拟摄像头注册 ' + status(w?.camera),
      steps: '仅在会议软件需要摄像头时安装 OBS Studio 及 Virtual Camera。打开 TunaKVM 摄像头预览，用 OBS 窗口采集选中预览，启动虚拟摄像头。在会议软件中选择 OBS Virtual Camera 并检查画面。便携安装可能不在默认路径。',
      repo: 'obsproject/obs-studio',
    }, {
      name: 'Windows Audio', ok: w?.audioService,
      detail: status(w?.audioService, '服务运行中', '服务未运行'),
      steps: '在系统“服务”中找到 Windows Audio，启动服务并检查其依赖服务。回到系统声音设置确认本机可以正常播放。',
    });
  } else if (data.platform === 'macos') {
    const sig = data.signing;
    if (sig) {
      rows.push({
        name: '本地永久签名',
        ok: sig.stable,
        setupSigning: !sig.stable && sig.helper_ready,
        detail: sig.stable
          ? `已签名：${sig.authority}`
          : '当前为临时签名（升级后将失效并需重授权限）',
        steps: sig.stable
          ? '已检出代码签名。升级后请核对下方的系统权限和跨屏监听状态。'
          : '点击下方按钮并通过系统管理员密码或触控 ID 确认，应用将自动安装本地代码签名证书、重签自身并自动重启，之后请核对各项系统权限。',
      });
    }
    if (data.autostart?.supported) {
      const enabled = data.autostart.enabled;
      rows.push({
        name: '后台登录自启（LaunchAgent）',
        ok: enabled,
        enableAutostart: !enabled,
        detail: enabled ? '已注册当前 Mac 用户后台登录自启' : '未启用后台登录自启',
        steps: enabled
          ? '已通过用户级 LaunchAgent 注册，开机登录自动静默运行，异常退出自动拉起。'
          : '点击下方按钮即可一键注册当前用户级 LaunchAgent（无需管理员密码）。',
      });
    }
    const live = data.system?.input_ready;
    rows.push({
      name: '跨屏键鼠监听', ok: live,
      detail: status(live, '后台已接收系统事件监听心跳', '跨屏暂不可用'),
      steps: '请开启辅助功能和输入监控。两项均已开启仍未就绪时，点击“重启后台并复检”。屏幕录制和麦克风不影响键鼠跨屏。',
    });
    for (const [pane, name] of [['accessibility', '辅助功能'], ['input_monitoring', '输入监控'], ['screen_recording', '屏幕录制'], ['microphone', '麦克风']] as const) {
      const ok = data.system?.[pane];
      const steps = pane === 'microphone'
        ? '点击下方按钮触发系统麦克风授权弹窗并点“允许”；若此前曾拒绝，系统设置将自动打开，开启后点击右上角“重启后台并复检”。'
        : '点击下方按钮并在系统设置中开启 TunaKVM。开启后点击右上角“重启后台并复检”即可立即生效；若此前安装过旧版导致已勾选仍显示未授权，请先点击“重置旧权限记录”再重新勾选。';
      rows.push({ name, ok, pane, detail: status(ok, '已授权', '未授权'), steps });
    }
  } else if (data.platform === 'linux') {
    const state = data.system?.uinput;
    rows.push({ name: '虚拟输入设备', ok: state == null ? null : state === 'writable',
      detail: state === 'missing' ? '缺少 /dev/uinput' : state === 'denied' ? '无写入权限' : state === 'writable' ? '可写入' : '未确认',
      steps: '请管理员确认 uinput 模块已加载，并通过系统设备规则为当前用户授予访问权限。重新登录后复检。' });
  }
  for (const [flow, name, steps] of [
    ['render', '声音播放与系统回环', '连接扬声器或耳机并设为默认播放设备，播放测试音，再到音频页面核对路由。'],
    ['capture', '录音设备', '仅在需要录音时连接并启用麦克风，检查系统麦克风隐私权限，录音测试后复检。'],
  ] as const) {
    const n = data.audio?.[flow];
    rows.push({ name, steps, ok: n == null ? null : n > 0, detail: n == null ? '设备枚举未返回' : n + ' 个活动端点' });
  }
  return rows;
}

export function ReadinessPanel() {
  const [report, setReport] = useState<Report>();
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [pending, setPending] = useState(false);
  const active = useRef(false);
  async function refresh() {
    if (active.current) return;
    if (!isTauriRuntime()) {
      setError('请在 TunaKVM 桌面应用中检测本机驱动与权限。');
      return;
    }
    active.current = true;
    setPending(true);
    setError('');
    try {
      setReport(await invoke<Report>('get_host_readiness'));
    } catch (e) {
      setReport(undefined);
      setError('检测未完成，请确认桌面应用版本。' + String(e));
    } finally {
      active.current = false;
      setPending(false);
    }
  }
  async function restartAndRefresh() {
    if (active.current) return;
    active.current = true;
    setPending(true);
    setError('');
    setNotice('');
    try {
      await client.restartDaemon();
      setReport(await invoke<Report>('get_host_readiness'));
      setNotice('已重启后台服务并刷新系统权限状态。');
    } catch (e) {
      setError('重启后台服务失败：' + String(e));
    } finally {
      active.current = false;
      setPending(false);
    }
  }
  async function resetMacosPermissions() {
    if (active.current || !window.confirm('将清除 TunaKVM 的全部隐私授权，键鼠、录屏和麦克风需要重新授权。确定继续？')) return;
    active.current = true;
    setPending(true);
    setError('');
    setNotice('');
    try {
      await client.resetMacosPrivacyPermissions();
      await client.restartDaemon();
      setReport(await invoke<Report>('get_host_readiness'));
      setNotice('已清除旧签名权限记录，请逐项重新点击“打开系统设置”并允许。');
    } catch (e) {
      setError('重置权限记录失败：' + String(e));
    } finally {
      active.current = false;
      setPending(false);
    }
  }
  async function setupMacosSigning() {
    if (active.current) return;
    active.current = true;
    setPending(true);
    setError('');
    setNotice('请在弹出的系统管理员窗口中输入密码或使用触控 ID，完成后应用将自动重启…');
    try {
      await client.setupMacosLocalSigning();
      setNotice('配置完成，正在自动重启 TunaKVM…');
    } catch (e) {
      setNotice('');
      setError(String(e));
    } finally {
      active.current = false;
      setPending(false);
    }
  }
  async function enableMacosAutostart() {
    if (active.current) return;
    active.current = true;
    setPending(true);
    setError('');
    setNotice('');
    try {
      await client.setAutostart(true, true);
      setReport(await invoke<Report>('get_host_readiness'));
      setNotice('已注册当前用户后台登录自启（LaunchAgent）。');
    } catch (e) {
      setError('启用后台登录自启失败：' + String(e));
    } finally {
      active.current = false;
      setPending(false);
    }
  }
  useEffect(() => {
    void refresh();
    const onFocus = () => { void refresh(); };
    window.addEventListener('focus', onFocus);
    return () => window.removeEventListener('focus', onFocus);
  }, []);
  const items = report ? checks(report) : [];
  const macMissing = report?.platform === 'macos' && (report.system?.input_ready !== true || (['accessibility', 'input_monitoring', 'screen_recording', 'microphone'] as const).some(k => report.system?.[k] === false));
  return (
    <section className="space-y-4 text-ink-primary dark:text-ink-darkPrimary" aria-busy={pending}>
      <header className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-lg font-semibold">驱动与环境检查</h2>
          <p className="mt-1 text-xs leading-5 text-ink-secondary dark:text-ink-darkSecondary">只需满足所用功能的条件。检测不会自动安装驱动，也不会更改安全设置。</p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {macMissing && (
            <>
              <button type="button" disabled={pending} onClick={restartAndRefresh} className="shrink-0 rounded-lg border border-line px-3 py-2 text-xs font-medium hover:bg-subtle-light disabled:opacity-60 dark:border-line-dark dark:hover:bg-subtle-dark">
                重启后台并复检
              </button>
              <button type="button" disabled={pending} onClick={resetMacosPermissions} className="shrink-0 rounded-lg border border-amber-500/40 px-3 py-2 text-xs font-medium text-amber-700 hover:bg-amber-500/10 disabled:opacity-60 dark:text-amber-300">
                重置旧权限记录
              </button>
            </>
          )}
          <button type="button" disabled={pending} onClick={refresh} className="flex shrink-0 items-center gap-2 rounded-lg bg-accent px-3 py-2 text-sm text-white disabled:opacity-60">
            <RefreshCw size={15} className={pending ? 'animate-spin' : ''}/>{pending ? '检测中' : '重新检测'}
          </button>
        </div>
      </header>
      {notice && <p role="status" className="text-xs text-emerald-700 dark:text-emerald-400">{notice}</p>}
      {error && <p role="alert" className="text-sm text-red-600 dark:text-red-400">{error}</p>}
      {report && <div key={JSON.stringify(report)} className="divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface-light dark:divide-line-dark dark:border-line-dark dark:bg-surface-dark">
        {items.map(({ name, detail, steps, ok, repo, pane, setupSigning, enableAutostart }) => (
          <details key={name} className="group" open={ok === false}>
            <summary className="flex cursor-pointer list-none items-center gap-3 px-4 py-3 hover:bg-subtle-light dark:hover:bg-subtle-dark">
              <div className="min-w-0 flex-1">
                <h3 className="text-sm font-medium">{name}</h3>
                <p className="mt-1 text-xs text-ink-secondary dark:text-ink-darkSecondary">{detail}</p>
              </div>
              <span className={'text-xs font-medium ' + (ok == null ? 'text-ink-secondary dark:text-ink-darkSecondary' : ok ? 'text-emerald-700 dark:text-emerald-400' : 'text-amber-700 dark:text-amber-400')}>{status(ok, '已检出', '需检查')}</span>
              <ChevronDown size={14} className="group-open:rotate-180"/>
            </summary>
            <div className="px-4 pb-4 text-xs leading-5 text-ink-secondary dark:text-ink-darkSecondary">
              {ok == null && <p>检查未返回结果。请检查后台服务或系统访问权限后复检，再决定是否需要安装。</p>}
              <p>{steps}</p>
              {setupSigning && (
                <button type="button" disabled={pending} onClick={setupMacosSigning} className="mt-2 inline-flex items-center gap-1.5 rounded-lg bg-accent px-3 py-1.5 text-xs font-medium text-white disabled:opacity-60">
                  一键配置本地永久签名（需系统管理员授权）
                </button>
              )}
              {enableAutostart && (
                <button type="button" disabled={pending} onClick={enableMacosAutostart} className="mt-2 inline-flex items-center gap-1.5 rounded-lg bg-accent px-3 py-1.5 text-xs font-medium text-white disabled:opacity-60">
                  一键启用后台登录自启
                </button>
              )}
              {(repo || pane) && <button type="button" className="mt-2 inline-flex items-center gap-1 text-accent dark:text-blue-400" onClick={() => {
                const action = pane ? client.openMacosPrivacySettings(pane) : client.openExternalUrl('https://github.com/' + repo + '/releases');
                void action.catch(e => setError('打开失败。' + String(e)));
              }}>{pane === 'microphone' ? '申请麦克风权限' : pane ? '打开系统设置' : '项目发布页 · ' + repo}<ExternalLink size={13}/></button>}
            </div>
          </details>
        ))}
      </div>}
      <p className="text-xs leading-5 text-ink-secondary dark:text-ink-darkSecondary">展开项目查看步骤。检出组件后，请用实际设备验证功能。仅安装来源可信、签名有效的驱动，保持安全启动与签名验证开启。</p>
    </section>
  );
}
