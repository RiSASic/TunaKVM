import React, { useEffect, useState } from 'react';
import { Download, RefreshCw, CheckCircle2 } from 'lucide-react';
import { Card } from '@/components/ui';
import { client } from '@/lib/client';

export const UpdateCheckCard: React.FC = () => {
  const [checking, setChecking] = useState(false);
  const [lastChecked, setLastChecked] = useState<string>('尚未检查');
  const [statusText, setStatusText] = useState<string>('每 6 小时自动从 GitHub Releases 拉取最新版本信息');
  const [downloadUrl, setDownloadUrl] = useState<string | null>(null);
  const [hasUpdate, setHasUpdate] = useState(false);

  const checkNow = async () => {
    setChecking(true);
    try {
      const info = await client.checkGithubUpdate();
      setLastChecked(new Date().toLocaleTimeString());
      setHasUpdate(info.has_update);
      if (info.has_update) {
        setDownloadUrl(info.download_url || info.release_url);
        setStatusText(`发现新版本 ${info.tag_name}（当前 v${info.current_version}），可一键下载更新`);
      } else {
        setDownloadUrl(null);
        setStatusText(`当前已是最新版本 v${info.current_version}（GitHub 最新：${info.tag_name || 'v' + info.latest_version}）`);
      }
    } catch (e) {
      setStatusText(`检查更新失败（离线或网络受限）：${String(e)}`);
    } finally {
      setChecking(false);
    }
  };

  useEffect(() => {
    void checkNow();
  }, []);

  return (
    <Card className="flex flex-wrap items-center justify-between gap-4 p-5">
      <div className="flex items-start gap-3">
        {hasUpdate ? (
          <Download className="mt-0.5 h-5 w-5 shrink-0 text-[#2563EB]" />
        ) : (
          <CheckCircle2 className="mt-0.5 h-5 w-5 shrink-0 text-[#10B981]" />
        )}
        <div>
          <div className="text-sm font-semibold text-[#111827] dark:text-[#F3F4F6]">
            软件更新（GitHub Releases 定时刷新）
          </div>
          <div className="mt-0.5 text-xs text-[#6B7280] dark:text-[#9CA3AF]">
            {statusText} · 上次检查：{lastChecked}
          </div>
        </div>
      </div>

      <div className="flex items-center gap-2">
        <button
          type="button"
          disabled={checking}
          onClick={() => void checkNow()}
          className="inline-flex items-center gap-1.5 rounded-lg border border-[#E5E7EB] bg-[#FFFFFF] px-3 py-1.5 text-xs font-medium text-[#374151] hover:bg-[#F4F5F7] disabled:opacity-50 dark:border-[#343844] dark:bg-[#23262D] dark:text-[#D1D5DB]"
        >
          <RefreshCw className={`h-3.5 w-3.5 ${checking ? 'animate-spin' : ''}`} />
          立即检查更新
        </button>
        {hasUpdate && downloadUrl && (
          <button
            type="button"
            onClick={() => void client.openExternalUrl(downloadUrl)}
            className="inline-flex items-center gap-1.5 rounded-lg bg-[#2563EB] px-3 py-1.5 text-xs font-semibold text-white hover:bg-blue-700"
          >
            <Download className="h-3.5 w-3.5" />
            下载新版本
          </button>
        )}
      </div>
    </Card>
  );
};
