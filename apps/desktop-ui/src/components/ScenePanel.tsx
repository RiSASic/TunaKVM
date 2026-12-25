import { useEffect, useState } from 'react';
import { client } from '@/lib/client';
import { Card } from './ui';

export function ScenePanel() {
  const [scenes, setScenes] = useState<string[]>([]);
  const [current, setCurrent] = useState('');
  const [message, setMessage] = useState('');
  const [busy, setBusy] = useState(false);
  const refresh = async (name?: string) => {
    setBusy(true);
    setMessage('');
    try {
      if (name) await client.rpc('scene.apply', {name});
      const [list, status] = await Promise.all([
        client.rpc<Record<string, unknown>>('scene.list'),
        client.rpc<{active: string | null}>('scene.status')
      ]);
      setScenes(Object.keys(list));
      setCurrent(status.active ?? '');
    } catch (e) {
      setMessage(String(e));
    } finally {
      setBusy(false);
    }
  };
  useEffect(() => {void refresh();}, []);
  return <Card className="space-y-3 p-5">
    <div className="flex justify-between">
      <h2 className="font-semibold">场景切换</h2>
      <button className="text-sm text-blue-500" disabled={busy} onClick={() => void refresh()}>刷新</button>
    </div>
    {message && <p className="break-all text-xs text-red-500">{message}</p>}
    {!busy && !message && !scenes.length && <p className="text-sm">尚未在 config.toml 中配置场景。</p>}
    {scenes.map(name => <div key={name} className="flex justify-between text-sm">
      <span>{name}{current === name && ' · 当前场景'}</span>
      <button className="text-blue-500" disabled={busy} onClick={() => void refresh(name)}>应用</button>
    </div>)}
  </Card>;
}
