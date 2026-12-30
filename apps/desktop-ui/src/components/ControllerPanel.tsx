import { useState } from 'react';
import { MonitorCog, RefreshCw } from 'lucide-react';
import { Switch } from '@/components/ui';
import { client } from '@/lib/client';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';
import type { ControllerLimits } from '@/types/rpc';

const grants = [
  ['input', '键鼠与笔'], ['clipboard', '剪贴板与文件'],
  ['audio', '音频'], ['usb', 'USB 外设'],
] as const;
type Policy = {limits: ControllerLimits; effective: ControllerLimits};

export function ControllerPanel() {
  const s = useTunaKvmStore();
  const [busy, setBusy] = useState(false);
  const [target, setTarget] = useState('');
  const [policy, setPolicy] = useState<Policy | null>(null);
  const [error, setError] = useState('');
  const status = s.status;
  const role = status?.controller;
  if (!status || !role) return null;
  const local = status.node_id;
  const primary = role.owner === local;
  const following = !!role.owner && !primary;
  const peers = status.peers.filter(p => ['macos','windows','linux'].includes(p.platform ?? ''));
  const name = (id:string) => {
    const p = peers.find(p => p.id === id);
    return (s.deviceAliases[id] || p?.device_name || p?.address || '离线电脑') + ' · ' + id.slice(0,8);
  };
  const online = peers.some(p => p.id === role.owner);
  const selected = peers.some(p => p.id === target);
  async function select(owner:string) {
    setBusy(true); setError(''); setPolicy(null); setTarget('');
    try {
      await client.rpc('controller.select', {owner});
      await s.refreshAll();
    } catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  }
  async function manage(peer:string, limits?:ControllerLimits) {
    setTarget(peer); setBusy(true); setError('');
    if (!limits) setPolicy(null);
    try {
      if (peer) setPolicy(await client.rpc<Policy>('controller.manage', limits ? {peer, limits} : {peer}));
    } catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  }
  const disabled = grants.filter(([key]) => !role.limits[key]).map(([,label]) => label);
  return <section className="tk-box tk-stack" aria-label="操作主机">
    <div className="tk-row flex-wrap">
      <MonitorCog size={18}/><strong>操作主机</strong>
      <select className="tk-btn max-w-full" aria-label="选择操作主机" disabled={busy}
        value={role.owner} onChange={e => void select(e.target.value)}>
        <option value="">独立管理</option>
        <option value={local}>本机作为操作主机</option>
        {following && !online && <option value={role.owner}>{name(role.owner)}（离线）</option>}
        {peers.map(p => <option key={p.id} value={p.id}>授权并跟随 {name(p.id)}</option>)}
      </select>
      {following && <button className="tk-btn" disabled={busy || !online} onClick={() => void select(role.owner)}>
        <RefreshCw size={14}/>同步布局</button>}
      {primary && <>
        <select className="tk-btn ml-auto max-w-full" aria-label="管理其他电脑的共享权限"
          value={selected ? target : ''} disabled={busy} onChange={e => void manage(e.target.value)}>
          <option value="">管理其他电脑的权限</option>
          {peers.map(p => <option key={p.id} value={p.id}>{name(p.id)}</option>)}
        </select>
        {selected && <button className="tk-btn" disabled={busy} onClick={() => void manage(target)}>刷新权限</button>}
      </>}
    </div>
    <small>{primary ? '在「设备布局」拖动设备安排布局。其他电脑选择跟随本机后，即可管理它的共享权限。'
      : following ? (online ? '自动跟随主机布局。' : '主机离线，保留上次布局。') +
        '选择独立管理可撤销授权。' + (disabled.length ? ' 主机已关闭 ' + disabled.join('、') : '')
      : '在主力电脑上选择本机作为操作主机。选择跟随其他电脑，即授权它安排布局并管理本机四项共享权限。'}</small>
    {primary && selected && policy && <>
      <div className="tk-row flex-wrap justify-between">
        {grants.map(([key,label]) => <div className="tk-row" key={key}>
          {label}<Switch checked={policy.limits[key]} disabled={busy} ariaLabel={'管理'+label}
            onChange={v => void manage(target,{...policy.limits,[key]:v})}/>
          {policy.limits[key] && !policy.effective[key] && <small>对端限制</small>}
        </div>)}
      </div>
      <small>开关影响所选电脑与所有设备的共享。对端本地限制和系统授权始终有效。</small>
    </>}
    {busy && <small role="status">正在同步…</small>}
    {error && <p className="text-amber-600 break-words" role="alert">{error}</p>}
  </section>;
}
