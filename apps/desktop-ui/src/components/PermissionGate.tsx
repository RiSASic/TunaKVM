import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { CheckCircle2, Circle, ShieldCheck } from 'lucide-react';
import { client, isTauriRuntime } from '@/lib/client';
import type { PermissionsStatus } from '@/types/rpc';

type Probe = PermissionsStatus & { sharing_ready?: boolean };
type Pane = 'accessibility' | 'input_monitoring';

export function canStart(p: Probe | null) {
  if (!p) return false;
  if (p.platform === 'linux') return true;
  if (p.sharing_ready !== true || p.input?.uipi_blocked !== false || p.input.emergency_latched !== false) return false;
  if (p.platform === 'windows') return true;
  return p.platform === 'macos' && p.system?.accessibility === true &&
    p.system.input_monitoring === true && p.system.input_ready === true;
}

export function PermissionGate({ children }: { children: ReactNode }) {
  const [report, setReport] = useState<Probe | null>(null);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  const epoch = useRef(0);
  const ready = canStart(report);
  const check = useCallback(async () => {
    if (pending.current) return;
    pending.current = true;
    const id = ++epoch.current;
    try {
      const result = await client.rpc<Probe>('permissions.get');
      if (epoch.current === id) { setReport(result); setError(''); }
    } catch {
      if (epoch.current === id) {
        setReport(null);
        setError('后台尚未响应，将自动重试。若持续失败，请重启后台。');
      }
    } finally {
      if (epoch.current === id) pending.current = false;
    }
  }, []);
  useEffect(() => {
    if (!isTauriRuntime()) return;
    const refresh = () => { if (!document.hidden) void check(); };
    refresh();
    window.addEventListener('focus', refresh);
    document.addEventListener('visibilitychange', refresh);
    const timer = window.setInterval(refresh, ready ? 3000 : 1000);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener('focus', refresh);
      document.removeEventListener('visibilitychange', refresh);
      ++epoch.current;
      pending.current = false;
    };
  }, [check, ready]);

  if (!isTauriRuntime() || ready) return <>{children}</>;
  const run = async (action: () => Promise<unknown>) => {
    setBusy(true);
    try { await action(); await check(); }
    catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  };
  const row = (name: string, desc: string, ok?: boolean, pane?: Pane) =>
    <div className="flex items-center gap-4 border-t border-slate-200 py-4 dark:border-slate-700">
      {ok ? <CheckCircle2 className="text-emerald-500"/> : <Circle className="text-slate-400"/>}
      <div className="flex-1"><b>{name} · {ok == null ? '待检测' : ok ? '已就绪' : '未就绪'}</b>
        <p className="mt-1 text-xs leading-5 opacity-75">{desc}</p></div>
      {pane && !ok && <button disabled={busy} className="tk-btn tk-primary"
        onClick={() => void run(() => client.openMacosPrivacySettings(pane))}>去授权</button>}
    </div>;
  return <main className="h-full overflow-auto bg-slate-50 text-sm text-slate-900 dark:bg-slate-950 dark:text-slate-100">
    <header data-tauri-drag-region className="px-6 py-4 font-bold">TunaKVM</header>
    <section className="mx-auto max-w-xl px-6 pb-8 pt-4">
      <ShieldCheck size={36} className="text-blue-500"/>
      <h1 className="mt-4 text-2xl font-bold">{report ? '完成键鼠授权' : '正在检查后台服务'}</h1>
      <p className="mb-5 mt-2 leading-6 opacity-75">全部必需项通过后自动进入工作区。你可以随时在系统设置中撤销权限。</p>
      {report?.platform === 'macos' && <>
        {row('辅助功能', '允许配对设备控制本机键盘和鼠标。', report.system?.accessibility, 'accessibility')}
        {row('输入监控', '读取跨屏移动和紧急收回快捷键。', report.system?.input_monitoring, 'input_monitoring')}
        {row('事件监听', '若系统已勾选但监听未就绪，请重启后台并复检。', report.system?.input_ready && report.sharing_ready && !report.input?.uipi_blocked)}
      </>}
      {report?.platform === 'windows' && <>
        {row('交互桌面与输入服务', '请在本机解锁桌面或完成系统安全提示，返回后会自动复检。', report.sharing_ready)}
        {row('键鼠注入', '请在本机完成管理员操作，回到普通窗口后重新检测。', report.input?.uipi_blocked === false && !report.input?.emergency_latched)}
      </>}
      {error && <p role="alert" className="my-3 text-amber-600">{error}</p>}
      <div className="mt-5 flex flex-wrap gap-2">
        <button className="tk-btn tk-primary" disabled={busy} onClick={() => void check()}>重新检测</button>
        <button className="tk-btn" disabled={busy} onClick={() => void run(() => client.restartDaemon())}>重启后台并复检</button>
        <button className="tk-btn ml-auto" onClick={() => void client.windowQuit(true)}>退出</button>
      </div>
    </section>
  </main>;
}
