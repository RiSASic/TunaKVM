import { useEffect, useState } from 'react';
import { client } from '@/lib/client';
import { Card } from './ui';

import { invoke } from '@tauri-apps/api/core';

export function PreviewWindow({peer}: {peer:string}) {
  const [frame, setFrame] = useState('');
  const [error, setError] = useState('');
  useEffect(() => {

    let cancelled = false;
    let next = 0;
    let expire = 0;
    const poll = async () => {
      try {
        const {jpeg} = await client.rpc<{jpeg: string | null}>('camera.take', {peer});
        if (cancelled) return;
        setError('');
        if (jpeg === '') setFrame('');
        if (jpeg) {
          const bytes = jpeg.replace(/../g, pair => String.fromCharCode(parseInt(pair, 16)));
          setFrame('data:image/jpeg;base64,' + btoa(bytes));
          window.clearTimeout(expire);
          expire = window.setTimeout(() => setFrame(''), 1200);
        }
        next = window.setTimeout(poll, 100);
      } catch (e) {
        if (!cancelled) {
          setError(String(e));
          next = window.setTimeout(poll, 1500);
          setFrame('');
        }
      }
    };
    void poll();
    return () => {
      cancelled = true;
      window.clearTimeout(next);
      window.clearTimeout(expire);
    };
  }, [peer]);
  return <main className="flex h-screen w-screen items-center justify-center bg-black text-gray-400">
    {frame ? <img className="h-full w-full object-contain" alt="" src={frame} /> :
      <span>{error ? '等待设备恢复连接' : '等待平板发送画面'}</span>}
  </main>;
}

export function PeerPreview({ peer, name }: {peer?: string; name: string}) {
  const [error, setError] = useState('');
  return <Card className="space-y-3 p-5">
    <div className="flex items-center justify-between gap-3">
      <h2 className="font-semibold">平板摄像头与批注 · {peer ? name : '无在线设备'}</h2>
      <button className="rounded-lg bg-blue-600 px-3 py-2 text-sm text-white disabled:opacity-40"
        disabled={!peer} onClick={() => {
          setError('');
          void invoke('open_peer_preview', {peer}).catch(e => setError(String(e)));
        }}>打开独立预览</button>
    </div>
    <p className="text-xs text-gray-500">{error ||
      '在平板点「开始发送」或「共享画布」。OBS 可用窗口采集选择 TunaKVM Preview。关闭窗口后，请在平板端停止发送。'}</p>
  </Card>;
}
