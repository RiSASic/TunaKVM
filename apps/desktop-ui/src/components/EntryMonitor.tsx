import { useState } from 'react';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';
import type { TopologyNode } from '@/types/rpc';

export function EntryMonitor({ peer }: { peer: TopologyNode }) {
  const save = useTunaKvmStore(s => s.setEntryMonitor);
  const [busy, setBusy] = useState(false);
  const screens = peer.monitors;
  const saved = peer.entry_monitor;
  const current = saved ? screens.find(m => m.name === saved) : screens.find(m => m.primary) ?? screens[0];
  if (screens.length < 2 && !saved) return null;
  const left = Math.min(...screens.map(m => m.rect[0]));
  const top = Math.min(...screens.map(m => m.rect[1]));
  const width = Math.max(...screens.map(m => m.rect[2])) - left;
  const height = Math.max(...screens.map(m => m.rect[3])) - top;
  const scale = Math.min(172 / width, 94 / height);
  const choose = async (name: string) => {
    if (busy) return;
    setBusy(true);
    try { await save(peer.node_id, name || null); }
    finally { setBusy(false); }
  };
  const options = screens.map((m,i) => {
    const number = m.name.match(/DISPLAY(\d+)$/i)?.[1] ?? String(i+1);
    const [w,h] = m.physical;
    const title = number + ' · ' + (m.primary ? '主屏' : h > w ? '竖屏' : '副屏') + ' ' + w + '×' + h;
    return { m, number, title };
  });
  return <fieldset className="min-w-0 space-y-2" disabled={busy}>
    <legend className="font-medium">入口屏幕</legend>
    {width > 0 && height > 0 && <div className="relative mx-auto max-w-full"
      style={{width:width*scale, height:height*scale}}>
      {options.map(({m,number,title}) => {
        const [x,y,r,b] = m.rect;
        return <button key={m.name} title={title} aria-label={title} aria-pressed={m===current}
          className="absolute rounded-md border-2 text-sm font-semibold hover:border-blue-400 aria-pressed:border-blue-600 aria-pressed:bg-blue-600 aria-pressed:text-white"
          style={{left:(x-left)/width*100+'%',top:(y-top)/height*100+'%',width:'calc('+(r-x)/width*100+'% - 2px)',height:'calc('+(b-y)/height*100+'% - 2px)'}}
          onClick={() => void choose(m.name)}>{number}</button>;
      })}
    </div>}
    <select aria-label="入口屏幕" className="tk-btn w-full" value={saved ?? ''} onChange={e=>void choose(e.target.value)}>
      <option value="">跟随主屏</option>
      {saved && !current && <option value={saved} disabled>指定屏幕已离线</option>}
      {options.map(({m,title})=><option key={m.name} value={m.name}>{title}</option>)}
    </select>
    {current ? <small>进入 {options.find(o=>o.m===current)?.title}</small>
      : <p role="alert" className="text-xs text-amber-600">入口屏幕已离线，请重新选择后跨屏。</p>}
  </fieldset>;
}
