import { useEffect } from 'react';
import { PanelsTopLeft, MousePointer2, Camera, Files, Usb, Network, Layers, ShieldCheck, Settings2, LayoutGrid, MonitorCheck, Search, PanelsLeftBottom } from 'lucide-react';
import { catalog } from '@/lib/catalog';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';
import type { NavTab } from '@/types/rpc';

export const icons = [PanelsTopLeft,MousePointer2,Camera,Files,Usb,Network,Layers,ShieldCheck,Settings2];
export function Sidebar(){
 const {tab,setTab}=useTunaKvmStore();
 useEffect(()=>{
   const search=(e:KeyboardEvent)=>{
     if(e.key!=='/'||e.ctrlKey||e.altKey||e.metaKey||document.querySelector('[role=dialog]')||
       (e.target instanceof HTMLElement && (e.target.isContentEditable||e.target.matches('input,textarea,select')))) return;
     e.preventDefault();setTab('all');requestAnimationFrame(()=>document.getElementById('tool-search')?.focus());
   };
   window.addEventListener('keydown',search);
   return ()=>window.removeEventListener('keydown',search);
 },[setTab]);
 function item(id:NavTab,label:string,Icon:typeof Camera){
   return <button key={id} aria-current={id===tab?'page':undefined} onClick={()=>setTab(id)}><Icon size={17}/>{label}</button>
 }
 return <nav className="tk-nav">
   <strong data-tauri-drag-region><PanelsLeftBottom color="#2563eb" size={24}/>TunaKVM</strong>
   <button className="tk-search" onClick={()=>setTab('all')}><Search size={15}/>搜索工具<kbd>/</kbd></button>
   {item('console','设备布局',LayoutGrid)}
   {item('all','全部工具',PanelsTopLeft)}
   <small>协作</small>
   {catalog.slice(0,7).map((g,i)=>item(g.tab,g.label,icons[i]!))}
   <small>系统</small>
   {item('readiness','环境检查',MonitorCheck)}
   {item('permissions','权限与安全',ShieldCheck)}
   {item('settings','设置与诊断',Settings2)}
 </nav>
}
