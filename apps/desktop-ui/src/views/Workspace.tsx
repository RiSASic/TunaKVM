import { ControllerPanel } from '@/components/ControllerPanel';
import {EntryMonitor} from '@/components/EntryMonitor';
import {isMacOsPlatform,platformShortcut} from '@/lib/platform';
import {useState} from 'react';
import {Camera,Mic,MonitorSmartphone,Maximize,Files,Usb,Plus,ArrowRight,RefreshCw} from 'lucide-react';
import {catalog} from '@/lib/catalog';
import {icons} from '@/components/Sidebar';
import {ScenePanel} from '@/components/ScenePanel';
import {DeviceGroupPanel} from '@/components/DeviceGroupPanel';
import {GroupServerPanel} from '@/components/GroupServerPanel';
import {Switch} from '@/components/ui';
import {useTunaKvmStore as useStore} from '@/store/useTunaKvmStore';
import type {StitchSide, NavTab} from '@/types/rpc';

const quick = [['摄像头共享',Camera,'media'],['麦克风共享',Mic,'media'],['虚拟扩展屏',MonitorSmartphone,'screens'],['全屏接管',Maximize,'screens'],['文件传输',Files,'files'],['USB 外设',Usb,'usb']] as const;
const sides: StitchSide[]=['left','top','right','bottom'];
const labels=['左侧','上方','右侧','下方'];
function useTools(){
 const s=useStore();
 return (tab:NavTab,name:string)=>{
   if(name==='配对新设备') return s.setPairModalOpen(true);
   if(name==='Windows 权限') return s.setTab('readiness');
   if(name==='显示器矩阵') return s.openDevice(s.status?.node_id??'local');
   s.setTab(tab);
   requestAnimationFrame(()=>document.getElementById(name)?.scrollIntoView({block:'start'}));
 }
}
function Library(){
 const [query,set]=useState('');
 const go=useTools();
 const hits=catalog.map(g=>g.tools.filter(t=>[g.label,...t].join(' ').toLowerCase().includes(query.trim().toLowerCase())));
 return <section className="tk-stack">
  <div className="tk-row"><h1>全部工具</h1><input id="tool-search" type="search" className="tk-btn grow" autoFocus placeholder="搜索工具或关键词，例如 摄像头、压感、USB" value={query} onChange={e=>set(e.target.value)}/>{hits.flat().length} 项</div>
  {!hits.flat().length && <p>没有找到匹配工具，请尝试其他关键词。</p>}
  {catalog.map((g,i)=>{
    const Icon=icons[i]!;
    return hits[i]?.length ? <div key={g.tab}><h2 className="tk-row mb-2"><Icon size={17}/>{g.label}</h2><div className="tk-tools">
    {hits[i]?.map(([name,description,keys])=><button key={name} title={keys} onClick={()=>go(g.tab,name)}><b>{name}</b><small>{description}</small></button>)}
    </div></div>:null
  })}
 </section>
}
function Sharing(){
 const s=useStore();
 return <div className="tk-box tk-row flex-wrap">
  {([['allowInput','键鼠共享'],['allowClipboard','剪贴板'],['allowAudio','音频共享']] as const).map(([key,label])=>
    <div className="tk-row" key={key}>{label}<Switch ariaLabel={label} checked={s.permissions[key]} onChange={v=>void s.updatePermissions({[key]:v})}/></div>)}
  <button className="tk-btn ml-auto" onClick={()=>void s.emergencyRelease()}>收回控制　{platformShortcut('⌃ + ⌥ + F12','Ctrl + Alt + F12')}</button>
 </div>
}
function Devices({list=false}:{list?:boolean}){
 const s=useStore(), status=s.status, peers=status?.peers??[], local=status?.node_id??'local';
 const controller=status?.controller;
 const locked=!!controller?.owner && controller.owner!==local;
 const ids=[...new Set([...peers.map(p=>p.id),...s.favorites.map(f=>f.id)])].filter(id=>id!==local);
 const name=(id:string)=>s.deviceAliases[id]||(id===local?s.localHost?.computer_name:s.favorites.find(f=>f.id===id)?.alias||peers.find(p=>p.id===id)?.device_name)||id;
 const topo=(id:string)=>id===local?s.topology?.local:s.topology?.peers.find(t=>t.node_id===id);
 const edge=(id:string)=>(locked && controller?.owner===id && controller.edge || topo(id)?.edge)??s.configSummary?.peer_edges?.[id]??s.favorites.find(f=>f.id===id)?.edge??s.configSummary?.edge??'right';
 const [home,setHome]=useState(false);
 const selected=home||!s.selectedPeerId||!ids.includes(s.selectedPeerId)?local:s.selectedPeerId;
 const active=peers.find(p=>p.id===selected);
 const focus=status?.focus==='local'?local:status?.focus;
 const choose=(id:string)=>{setHome(id===local);if(id!==local)s.setSelectedPeerId(id)};
 const place=(id:string,side:StitchSide)=>{if(!locked && ids.includes(id)){choose(id);void s.setPeerEdge(id,side)}};
 const node=(id:string)=>{
   const online=id===local?status?.listening:peers.some(p=>p.id===id);
   return <button className="tk-node" key={id} aria-pressed={selected===id} data-local={id===local} title={name(id)}
    draggable={!locked && id!==local} onDragStart={e=>e.dataTransfer.setData('text/plain',id)} onClick={()=>choose(id)}>
    <b className="truncate">{name(id)}</b>
    <small><i className={online?'tk-up':''}/>{controller?.owner===id?'操作主机':id===local?'本机':online?'在线':'离线'}{id===focus?' · 焦点':''}</small>
   </button>
 };
 const target=s.topology?.peers.find(p=>p.node_id===selected);
 const missing=target?.entry_monitor && !target.monitors.some(m=>m.name===target.entry_monitor);
 const denied=s.permissions.inputBlacklist.includes(selected);
 const secure=status?.secure_desktop_peers?.includes(selected);
 const blocked=isMacOsPlatform() && status?.input?.uipi_blocked;
 return <div className="tk-layout">
  {list?<div className="tk-box flex gap-2 flex-wrap content-start">{[local,...ids].map(node)}</div>:
  <div className="tk-map">
   {sides.map((side,i)=>{
     const items=ids.filter(id=>edge(id)===side);
     return <div className="tk-slot" key={side} style={{gridArea:side}} onDragOver={e=>e.preventDefault()} onDrop={e=>{e.preventDefault();place(e.dataTransfer.getData('text/plain'),side)}}>
       {items.length?items.map(node):<small>{labels[i]}</small>}
     </div>
   })}
   <div className="tk-slot" style={{gridArea:'center'}}>{node(local)}</div>
  </div>}
  <aside className="tk-box tk-stack">
   {secure && <p role="status" className="text-amber-600">对端刚进入安全桌面，请在对端解锁后重试。</p>}
   {blocked && <button className="tk-btn" onClick={()=>s.setTab('readiness')}>跨屏未就绪 · 检查辅助功能和输入监控</button>}
   <h2 className="truncate" title={name(selected)}>{name(selected)}</h2>
   {selected===local?<p>{isMacOsPlatform()?'macOS 用户会话':s.localHost?.is_elevated?'管理员运行':'普通用户'} · {status?.controlled_by?'正在被控':'本地桌面'}</p>:
    <><p>{active?Math.round(active.rtt_ms)+' ms · '+(focus===selected?'正在控制':active.input_control_ack?'支持焦点确认':'等待能力确认'):'设备离线'}</p>
    <div className="tk-row">允许键鼠<Switch checked={!denied&&s.permissions.allowInput} disabled={!s.permissions.allowInput} onChange={()=>s.toggleBlacklist('inputBlacklist',selected)}/></div>
    <select disabled={locked} className="tk-btn" value={edge(selected)} onChange={e=>place(selected,e.target.value as StitchSide)}>{sides.map((side,i)=><option key={side} value={side}>位于本机{labels[i]}</option>)}</select>
    {active && target && <EntryMonitor key={selected} peer={target}/>}
    <button className="tk-btn tk-primary" disabled={secure||!!missing||blocked||!active||denied||!s.permissions.allowInput} onClick={()=>void s.switchFocus(selected)}>切换焦点</button></>}
   {(!target || target.monitors.length < 2) && topo(selected)?.monitors.map((m,i)=><small key={i}>屏幕 {i+1}　{m.physical.join(' × ')}</small>)}
   <button className="tk-btn mt-auto" onClick={()=>s.openDevice(selected)}>设备详情 <ArrowRight size={14}/></button>
  </aside>
 </div>
}
export function Workspace(){
 const s=useStore(),go=useTools(), transfer=s.clipboardStatus?.transfer;
 const pair=<button className="tk-btn tk-primary" onClick={()=>s.setPairModalOpen(true)}><Plus size={15}/>配对新设备</button>;
 const check=<button className="tk-btn" onClick={()=>s.setTab('readiness')}>环境检查与驱动指引</button>;
 switch(s.tab){
 case 'all': return <Library/>;
 case 'console':return <section className="tk-stack grow">
  <div className="tk-row"><h1>设备布局</h1><small>{s.status?.peers.length??0} 台对端在线</small><button className="tk-btn ml-auto" aria-label="刷新" onClick={()=>void s.refreshAll()}><RefreshCw size={15}/></button>{pair}</div>
  <div className="tk-quick">{quick.map(([label,Icon,tab])=><button key={label} onClick={()=>go(tab,label)}><Icon size={21}/>{label}</button>)}</div>
  <ControllerPanel/><Sharing/><Devices/>
  <div className="tk-row"><small>{s.status?.controller?.owner && s.status.controller.owner!==s.status.node_id?'跨屏方向由操作主机统一设置':'拖动对端设备到本机四周可调整跨屏方向'}</small><span className="ml-auto"/>{check}</div>
 </section>;
 case 'network':return <section className="tk-stack"><div className="tk-row"><h1 className="mr-auto">配对与组网</h1>{pair}</div><Devices list/><DeviceGroupPanel/><GroupServerPanel/><button className="tk-btn" onClick={()=>s.setTab('screens')}>局域网发现与连接管理</button></section>;
 case 'input':return <section className="tk-stack"><h1>键鼠与手写</h1><Sharing/>
  <div className="tk-row tk-box">鼠标自动跨屏<Switch checked={s.autoEdgeSwitch} onChange={s.setAutoEdgeSwitch}/><span className="ml-auto">键位映射</span><select className="tk-btn" value={s.keyboardMapping} onChange={e=>void s.setKeyboardMapping(e.target.value==='smart'?'smart':'raw')}><option value="smart">智能映射</option><option value="raw">原始按键</option></select></div>
  <div className="tk-stack tk-box"><h2>在平板上使用</h2>{catalog[1].tools.slice(1,-1).map(([n,d])=><p key={n}><b>{n}</b>　{d}</p>)}<p>平板上线后从工具页选择模式。压感和倾斜需要兼容的手写笔。</p></div>{check}
 </section>;
 case 'files':return <section className="tk-stack"><h1>文件与剪贴板</h1><Sharing/><div className="tk-box tk-stack"><h2>文件传输</h2><p>在来源电脑复制文件，在目标电脑粘贴。平板可通过系统文件选择器发送文件，也可在平板前台发送文本。</p>
  <p>{transfer?('已传输 '+transfer.bytes+' B · '+transfer.requests+' 次请求'+(transfer.cancelled?' · 已取消':'')):'等待传输状态'}</p>
  <div className="tk-row flex-wrap"><button className="tk-btn tk-primary" onClick={()=>s.setTransferPopoverOpen(true)}>查看传输</button>
  <button className="tk-btn" disabled={!transfer} onClick={()=>void (transfer?.cancelled?s.resumeClipboard():s.cancelClipboard())}>{transfer?.cancelled?'恢复':'取消'}传输</button>
  <button className="tk-btn" onClick={()=>void s.clearClipboardCache()}>清理缓存</button></div></div></section>;
 case 'scenes':return <section className="tk-stack"><h1>场景与快捷键</h1><ScenePanel/><Sharing/><p>右键系统托盘图标可快速操作。按 {platformShortcut('⌃ + ⌥ + F12','Ctrl + Alt + F12')} 紧急收回本地控制。</p></section>;
 default:return null;
 }
}
