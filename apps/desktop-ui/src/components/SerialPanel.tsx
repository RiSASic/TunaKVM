import { useEffect, useState } from 'react';
import { client } from '@/lib/client';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';
import { isMacOsPlatform } from '@/lib/platform';

type Session = {state:string; peer:string; output:string};
const names:Record<string,string> = {
  waiting:'等待指定电脑接收（60 秒）', sharing:'正在共享本机串口', connecting:'正在连接',
  connected:'已连接远端串口', closed:'已断开', failed:'连接失败或已超时，请检查共享端和设备权限'
};

export function SerialPanel() {
  const peers = useTunaKvmStore(s=>s.status?.peers) ?? [];
  const setTab = useTunaKvmStore(s=>s.setTab);
  const [selected,select] = useState('');
  const [ports,setPorts] = useState<string[]>([]);
  const [port,setPort] = useState('');
  const [baud,setBaud] = useState(115200);
  const [text,setText] = useState('');
  const [session,setSession] = useState<Session>();
  const [error,setError] = useState('');
  const [busy,setBusy] = useState(false);
  const state=session?.state ?? '';
  const active=['sharing','connected','connecting','waiting'].includes(state);
  const peer=active ? session?.peer : selected;
  const unix=isMacOsPlatform() || /linux/i.test(navigator.platform);
  async function refresh() {
    const list=await client.rpc<string[]>('usb.serial.ports');
    setPorts(list); setPort(old=>list.includes(old)?old:list[0]??'');
  }
  useEffect(()=>{
    let alive=true;
    let timer:number;
    const poll=async()=>{
      try {
        const status=await client.rpc<Session>('usb.serial.status');
        if(alive) setSession(status);
      } catch(e){ if(alive){setSession(undefined);setError(String(e));} }
      if(alive) timer=window.setTimeout(poll,500);
    };
    void poll(); void refresh().catch(e=>setError(String(e)));
    return ()=>{alive=false;window.clearTimeout(timer);};
  },[]);
  async function act(fn:()=>Promise<unknown>) {
    setBusy(true);setError('');
    try{await fn();setSession(await client.rpc<Session>('usb.serial.status'));}
    catch(e){setError(String(e));} finally{setBusy(false);}
  }
  return <section className="tk-box space-y-3">
    <h2 className="font-semibold">USB 串口 · {names[state]??'未连接'}</h2>
    <p className="text-xs leading-5">在 Mac 或 Linux 上选择串口并指定一台直接配对的电脑。对端选择本机后点击「接收串口」。会话最长 30 分钟，关闭此页面不会停止共享。</p>
    <div className="flex flex-wrap gap-2">
      <select aria-label="配对电脑" className="tk-btn" disabled={active} value={peer} onChange={e=>select(e.target.value)}>
        <option value="">请选择电脑</option>
        {peers.map(p=><option key={p.id} value={p.id}>{p.device_name||p.address} · {p.id.slice(0,8)}</option>)}
      </select>
      {!active && <button disabled={busy||!peer} className="tk-btn tk-primary" onClick={()=>void act(()=>client.rpc('usb.serial.connect',{peer}))}>接收串口</button>}
      {(active||session?.output) && <button className="tk-btn" disabled={busy} onClick={()=>void act(()=>client.rpc('usb.serial.stop'))}>停止并清空</button>}
    </div>
    {unix&&!active&&<>
      <div className="flex flex-wrap gap-2">
        <select className="tk-btn" aria-label="串口" value={port} onChange={e=>setPort(e.target.value)}>
          {!ports.length&&<option value="">未检测到 USB 串口</option>}
          {ports.map(p=><option key={p}>{p}</option>)}
        </select>
        <select className="tk-btn" aria-label="波特率" value={baud} onChange={e=>setBaud(Number(e.target.value))}>
          {[9600,19200,38400,57600,115200].map(n=><option key={n} value={n}>{n} · 8N1</option>)}
        </select>
        <button className="tk-btn" onClick={()=>void act(refresh)}>刷新端口</button>
        <button className="tk-btn" disabled={busy||!peer||!port} onClick={()=>void act(()=>client.rpc('usb.serial.share',{peer,port,baud}))}>允许对方读写此串口</button>
      </div>
      <p className="text-xs">请关闭占用串口的软件。打开串口可能使开发板复位。此功能仅传输串口数据，不挂载远程磁盘。</p>
    </>}
    {(state==='connected'||session?.output)&&<pre className="max-h-52 overflow-auto whitespace-pre-wrap break-all rounded-lg bg-slate-950 p-3 text-xs text-green-300">{session?.output||'等待设备输出…'}</pre>}
    {state==='connected'&&<form className="flex gap-2" onSubmit={e=>{e.preventDefault();if(text&&!busy)void act(async()=>{await client.rpc('usb.serial.write',{peer,text:text+'\r\n'});setText('');});}}>
      <input className="tk-btn grow" aria-label="串口消息" maxLength={255} value={text} onChange={e=>setText(e.target.value)} placeholder="UTF-8 文本，发送时追加 CRLF"/>
      <button className="tk-btn" disabled={busy||!text}>发送</button>
    </form>}
    {error&&<p role="alert" className="break-all text-xs text-red-500">{error}</p>}
    {isMacOsPlatform()&&<button className="tk-btn" onClick={()=>setTab('files')}>U 盘文件 · 打开文件与剪贴板</button>}
  </section>;
}
