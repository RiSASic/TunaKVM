export const FRIENDLY_INPUT_SOURCES: Array<{ code: number; name: string; short: string }> = [
  { code: 0x0f, name: 'DP1 接口', short: 'DP1' },
  { code: 0x10, name: 'DP2 接口', short: 'DP2' },
  { code: 0x11, name: 'HDMI1 接口', short: 'HDMI1' },
  { code: 0x12, name: 'HDMI2 接口', short: 'HDMI2' },
  { code: 0x1b, name: 'USB-C 接口', short: 'USB-C' },
];

export function friendlyInputName(code?: number | null, customAliases?: Record<number, string>): string {
  if (code === undefined || code === null || code === 0) return '盲切模式';
  if (customAliases?.[code]) return customAliases[code];
  const found = FRIENDLY_INPUT_SOURCES.find((s) => s.code === code);
  return found ? found.short : `信号 ${code}`;
}

export function friendlySceneTitle(id: string): string {
  const map: Record<string, string> = {
    'daily-collab': '日常双机协作',
    'focus-secondary': '专注副机办公',
    'privacy-local': '隐私隔离模式',
    'usb-share-primary': '副机 U盘借给主力机',
    'usb-busy-rollback': 'U盘占用保护演练',
  };
  return map[id] ?? id;
}

export function friendlyDeviceName(
  nodeId: string,
  ip: string | undefined,
  isLocal: boolean,
  customNames: Record<string, string>,
  localComputerName?: string
): string {
  if (customNames[nodeId]) return customNames[nodeId];
  if (isLocal) {
    if (localComputerName && localComputerName.trim()) return localComputerName.trim();
    const last = ip?.split('.').pop();
    return last ? `本机 (${last})` : '本机';
  }
  const cleanIp = ip?.split(':')[0];
  if (cleanIp) return `电脑 ${cleanIp}`;
  return '对端电脑';
}

export function connectionQualityLabel(rttMs?: number): string {
  if (rttMs === undefined || rttMs === null) return '等待连接';
  if (rttMs < 5) return '连接极佳';
  if (rttMs < 20) return '连接流畅';
  return '连接一般';
}

export function formatBytes(bytes: number): string {
  if (bytes <= 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  const i = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const val = bytes / Math.pow(1024, i);
  return `${val.toFixed(i === 0 ? 0 : val >= 100 ? 1 : 2)} ${units[i]}`;
}

export function shortFp(fp: string, len = 10): string {
  if (!fp) return '—';
  return fp.length <= len ? fp : `${fp.slice(0, len)}…`;
}
