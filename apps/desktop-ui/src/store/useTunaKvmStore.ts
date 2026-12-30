import { create } from 'zustand';
import { client } from '@/lib/client';
import { friendlyDeviceName } from '@/lib/i18n';
import type {
  AudioDevice,
  AudioSettings,
  AudioStatus,
  AutostartStatus,
  CapabilitiesResponse,
  ClipboardStatus,
  ConfigSummary,
  DaemonRuntimeState,
  DaemonStatus,
  DiscoveredPeer,
  DisplayItem,
  DisplayProbeReport,
  DisplayResource,
  DisplaySpec,
  FavoritePeer,
  FirewallStatus,
  KeyboardMappingMode,
  LocalHostInfo,
  LocalPermissions,
  LogEntry,
  ModeStatus,
  NavTab,
  PermissionsStatus,
  StitchSide,
  ThemeMode,
  TopologyResponse,
  UsbListResponse,
  VideoCodecChoice,
  VideoStatusResponse,
  WorkMode,
} from '@/types/rpc';

export interface ToastItem {
  id: number;
  kind: 'info' | 'success' | 'warn' | 'error';
  title: string;
  detail?: string;
}

let pendingSharing = Promise.resolve();
function enqueueSharing(task: () => Promise<void>) {
  pendingSharing = pendingSharing.then(task, task);
  return pendingSharing;
}

const DEFAULT_PERMS: LocalPermissions = {
  allowInput: true,
  inputBlacklist: [],
  allowClipboard: true,
  clipboardBlacklist: [],
  allowAudio: true,
  audioBlacklist: [],
  allowUsb: true,
  usbBlacklist: [],
};

function loadJson<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw ? (JSON.parse(raw) as T) : fallback;
  } catch {
    return fallback;
  }
}

function saveJson(key: string, val: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(val));
  } catch {
    // 忽略浏览器存储异常
  }
}

interface TunaKvmStore {
  tab: NavTab;
  selectedDeviceId: string | null;
  theme: ThemeMode;
  initializing: boolean;
  daemonBusy: boolean;
  transferPopoverOpen: boolean;
  pairModalOpen: boolean;

  stitchSide: StitchSide;
  selectedPeerId: string | null;
  autoEdgeSwitch: boolean;
  permissions: LocalPermissions;
  deviceAliases: Record<string, string>;
  inputAliases: Record<number, string>;
  favorites: FavoritePeer[];

  status: DaemonStatus | null;
  modeStatus: ModeStatus | null;
  videoStatus: VideoStatusResponse | null;
  topology: TopologyResponse | null;
  audioDevices: AudioDevice[];
  usbList: UsbListResponse | null;
  displays: DisplayItem[];
  displayProbes: Record<string, DisplayProbeReport>;
  displayMatrix: DisplayResource[];
  discoveredPeers: DiscoveredPeer[];
  discovering: boolean;
  capabilities: CapabilitiesResponse | null;
  permissionsStatus: PermissionsStatus | null;
  keyboardMapping: KeyboardMappingMode;
  clipboardStatus: ClipboardStatus | null;
  groupServerStatus: {
    connected?: boolean;
    active?: boolean;
    server_addr?: string;
    server_url?: string;
    group_id?: string;
    group_name?: string;
    device_name?: string;
    online_count?: number;
    online_members?: number;
    member_count?: number;
    path?: string;
    transport?: string;
    last_error?: string | null;
  } | null;

  daemonRuntime: DaemonRuntimeState | null;
  localHost: LocalHostInfo | null;
  configSummary: ConfigSummary | null;
  autostart: AutostartStatus | null;
  firewall: FirewallStatus | null;
  logs: LogEntry[];
  toasts: ToastItem[];

  setTab: (tab: NavTab) => void;
  openDevice: (nodeId: string) => void;
  setTheme: (theme: ThemeMode) => void;
  setTransferPopoverOpen: (open: boolean) => void;
  setPairModalOpen: (open: boolean) => void;
  setSelectedPeerId: (id: string | null) => void;

  setEntryMonitor: (peerId: string, monitor: string | null) => Promise<void>;
  setPeerEdge: (peerId: string | null, side: StitchSide) => Promise<void>;
  setAutoEdgeSwitch: (auto: boolean) => void;
  updatePermissions: (patch: Partial<LocalPermissions> | ((p: LocalPermissions) => Partial<LocalPermissions>)) => Promise<void>;
  toggleBlacklist: (
    field: 'inputBlacklist' | 'clipboardBlacklist' | 'audioBlacklist' | 'usbBlacklist',
    nodeId: string
  ) => void;
  renameDevice: (nodeId: string, name: string) => void;
  setInputAlias: (code: number, alias: string) => void;

  pushToast: (kind: ToastItem['kind'], title: string, detail?: string) => void;
  dismissToast: (id: number) => void;

  bootstrap: () => Promise<void>;
  pollFast: () => Promise<void>;
  refreshGroupServerStatus: () => Promise<void>;
  refreshAll: () => Promise<void>;
  refreshDisplays: (runProbe?: boolean) => Promise<void>;
  refreshDisplayMatrix: () => Promise<void>;
  discoverPeers: () => Promise<DiscoveredPeer[]>;
  setKeyboardMapping: (mode: KeyboardMappingMode) => Promise<void>;
  createVirtualDisplay: (spec: DisplaySpec) => Promise<DisplayResource | null>;
  assignDisplay: (displayId: string, sinkPeerId: string, generation: number) => Promise<void>;
  startDisplayStream: (
    displayId: string,
    generation: number,
    mode?: 'extend' | 'takeover',
    codec?: VideoCodecChoice
  ) => Promise<void>;
  stopDisplayStream: (displayId: string, generation: number) => Promise<void>;
  resizeDisplay: (displayId: string, spec: DisplaySpec, generation: number) => Promise<void>;
  destroyDisplay: (displayId: string, generation: number) => Promise<void>;
  refreshUsb: (includeSystem?: boolean) => Promise<void>;
  refreshLogs: () => Promise<void>;

  setWorkMode: (
    mode: WorkMode,
    target?: string,
    displayId?: string,
    codec?: VideoCodecChoice
  ) => Promise<void>;
  switchFocus: (target: string) => Promise<void>;
  emergencyRelease: () => Promise<void>;
  setAudioTransceiver: (patch: {
    send_enabled?: boolean;
    receive_enabled?: boolean;
    mute_local_on_send?: boolean;
  }) => Promise<void>;
  setPeerAudio: (peer: string, patch: { gain?: number; mute?: boolean; output?: string }) => Promise<void>;
  configureAudio: (settings: AudioSettings) => Promise<void>;
  authorizeUsb: (fingerprint: string, allow: boolean) => Promise<void>;
  assignUsb: (fingerprint: string, target: string) => Promise<void>;
  setDisplayInput: (monitor: string, value: number) => Promise<void>;
  setDisplayBrightness: (monitor: string, value: number) => Promise<void>;
  cancelClipboard: () => Promise<void>;
  resumeClipboard: () => Promise<void>;
  clearClipboardCache: () => Promise<void>;
  pairWithCustomKey: (targetIp: string, secretKey: string, alias?: string) => Promise<boolean>;
  removeFavoritePeer: (peerId: string) => Promise<void>;
  startDaemon: (exePath?: string, configPath?: string) => Promise<void>;
  restartDaemon: (exePath?: string, configPath?: string) => Promise<void>;
  stopDaemon: () => Promise<void>;
}

let toastSeq = 1;

function friendlyUsbError(raw: string): string {
  if (raw.includes('0x80070005') || raw.toLowerCase().includes('safe eject')) {
    return 'U盘中有文件正在被其他程序占用，为防止数据损坏已取消借出，请关闭相关窗口后重试。';
  }
  return raw;
}

function persistPrefsToDisk(get: () => TunaKvmStore) {
  const s = get();
  void client
    .saveUiPrefs({
      theme: s.theme,
      autoEdgeSwitch: s.autoEdgeSwitch,
      permissions: s.permissions,
      deviceAliases: s.deviceAliases,
      inputAliases: s.inputAliases,
    })
    .catch(() => {});
}

export const useTunaKvmStore = create<TunaKvmStore>((set, get) => ({
  tab: 'console',
  selectedDeviceId: null,
  theme: loadJson<ThemeMode>('tunakvm_theme', 'system'),
  initializing: true,
  daemonBusy: false,
  transferPopoverOpen: false,
  pairModalOpen: false,

  stitchSide: loadJson<StitchSide>('tunakvm_stitch_side', 'right'),
  selectedPeerId: loadJson<string | null>('tunakvm_selected_peer', null),
  autoEdgeSwitch: loadJson<boolean>('tunakvm_auto_edge', true),
  permissions: loadJson<LocalPermissions>('tunakvm_permissions', DEFAULT_PERMS),
  deviceAliases: loadJson<Record<string, string>>('tunakvm_device_aliases', {}),
  inputAliases: loadJson<Record<number, string>>('tunakvm_input_aliases', {}),
  favorites: [],

  status: null,
  modeStatus: null,
  videoStatus: null,
  topology: null,
  audioDevices: [],
  usbList: null,
  displays: [],
  displayProbes: {},
  displayMatrix: [],
  discoveredPeers: [],
  discovering: false,
  capabilities: null,
  permissionsStatus: null,
  keyboardMapping: 'smart',
  clipboardStatus: null,
  groupServerStatus: null,

  daemonRuntime: null,
  localHost: null,
  configSummary: null,
  autostart: null,
  firewall: null,
  logs: [],
  toasts: [],

  setTab: (tab) => set({ tab }),
  openDevice: (nodeId) => set({ tab: 'device', selectedDeviceId: nodeId }),

  setTheme: (theme) => {
    saveJson('tunakvm_theme', theme);
    set({ theme });
    persistPrefsToDisk(get);
  },

  setTransferPopoverOpen: (open) => set({ transferPopoverOpen: open }),
  setPairModalOpen: (open) => set({ pairModalOpen: open }),
  setSelectedPeerId: (id) => {
    saveJson('tunakvm_selected_peer', id);
    const topo = get().topology;
    const edge = id ? topo?.peers.find((p) => p.node_id === id)?.edge : undefined;
    set(edge ? { selectedPeerId: id, stitchSide: edge } : { selectedPeerId: id });
  },

  setEntryMonitor: async (peerId, monitor) => {
    try {
      const topology = await client.rpc<TopologyResponse>('topology.set_entry_monitor', {peer_id:peerId, monitor});
      set({topology});
      get().pushToast('success', monitor ? '入口屏幕已保存' : '入口将跟随主屏');
    } catch (error) {
      get().pushToast('error', '无法保存入口屏幕', String(error));
    }
  },

  setPeerEdge: async (peerId, side) => {
    const status = get().status;
    if (status?.controller?.owner && status.controller.owner !== status.node_id) {
      get().pushToast('info', '请在操作主机上调整布局');
      return;
    }
    const curMode = get().modeStatus?.mode ?? get().status?.mode?.mode ?? 'coop';
    if (curMode === 'takeover') {
      get().pushToast('warn', '接管期间无法调整屏幕方位', '请先切回「双机协同模式」后再调整位置');
      return;
    }



    const sideLabelMap: Record<StitchSide, string> = {
      left: '左侧',
      right: '右侧',
      top: '上方',
      bottom: '下方',
    };

    const targetPeerId = peerId ?? get().selectedPeerId ?? get().status?.peers[0]?.id ?? null;
    let remoteConflict = false;
    let pendingSync = false;
    let swapped: { peer_id: string; edge: StitchSide } | null = null;
    if (targetPeerId) {
      try {
        const res = (await client.rpc('topology.set_peer_edge', {
          peer_id: targetPeerId,
          edge: side,
        })) as { remote_synced?: boolean; remote_conflict?: boolean; swapped?: { peer_id: string; edge: StitchSide } | null } | null;
        remoteConflict = Boolean(res?.remote_conflict);
        pendingSync = status?.controller?.owner === status?.node_id && res?.remote_synced === false;
        swapped = res?.swapped ?? null;
      } catch (e) {
        get().pushToast('error', '实时更新屏幕方位失败', String(e));
        return;
      }
    }

    if (!targetPeerId || get().selectedPeerId === targetPeerId) {
      saveJson('tunakvm_stitch_side', side);
      set({ stitchSide: side });
    }
    const cfgPath = get().daemonRuntime?.config_path ?? get().configSummary?.path;
    if (cfgPath) {
      if (targetPeerId) {
        if (swapped?.peer_id && swapped?.edge) {
          await client.updatePeerEdgeConfig(cfgPath, swapped.peer_id, swapped.edge).catch(e => get().pushToast('warn','交换设备的方位未保存',String(e)));
        }
        await client.updatePeerEdgeConfig(cfgPath, targetPeerId, side).catch(e => get().pushToast('warn','方位仅本次生效，保存失败',String(e)));
      } else {
        await client
          .updateEdgeConfig(
            cfgPath,
            side,
            get().configSummary?.edge_dwell_ms ?? 150,
            get().configSummary?.edge_max_speed ?? 100
          )
          .catch(() => {});
      }
    }

    // 立即刷新拓扑以确保界面与后端完全同步
    const topology = await client.rpc<TopologyResponse>('topology').catch(() => get().topology);
    set({ topology });
    get().pushToast(
      remoteConflict || pendingSync ? 'info' : 'success',
      `已将副机放置到本机${sideLabelMap[side]}`,
      pendingSync ? '本机布局已更新。对端电脑需在线并选择跟随本机才能同步。' : remoteConflict
        ? '对端反向边缘已被占用，请核对对端的返回方向'
        : '键鼠共享就绪后，将鼠标移到对应边缘并稍作停留'
    );
  },

  setAutoEdgeSwitch: (auto) => enqueueSharing(async () => {
    try {
      await client.rpc('input.set_auto_edge', {enabled: auto});
      saveJson('tunakvm_auto_edge', auto);
      set({autoEdgeSwitch: auto});
      persistPrefsToDisk(get);
      get().pushToast('info', auto ? '已开启鼠标滑过边缘自动切换' : '已关闭边缘自动切换');
    } catch (e) {
      get().pushToast('error', '切换方式未保存', String(e));
    }
  }),

  updatePermissions: (patch) => enqueueSharing(async () => {
    try {
      const current = get().permissions;
      const rules = {...current, ...(typeof patch === "function" ? patch(current) : patch)};
      const next = await client.rpc<LocalPermissions>('sharing.set', {...rules});
      saveJson('tunakvm_permissions', next);
      set({permissions: next});
      persistPrefsToDisk(get);
    } catch (e) {
      get().pushToast('error', '权限未保存', String(e));
    }
  }),

  toggleBlacklist: (field, nodeId) => {
    void get().updatePermissions(current => {
      const list = current[field];
      const ids = list.includes(nodeId) ? list.filter(id => id !== nodeId) : [...list, nodeId];
      return {[field]: ids};
    });
  },

  renameDevice: (nodeId, name) => {
    const trimmed = name.trim();
    const next = { ...get().deviceAliases };
    if (trimmed) next[nodeId] = trimmed;
    else delete next[nodeId];
    saveJson('tunakvm_device_aliases', next);

    const nextFavs = get().favorites.map((f) =>
      f.id === nodeId ? { ...f, alias: trimmed || f.alias } : f
    );
    set({ deviceAliases: next, favorites: nextFavs });
    void client.saveFavorites(nextFavs).catch(() => {});
    persistPrefsToDisk(get);
  },

  setInputAlias: (code, alias) => {
    const next = { ...get().inputAliases };
    if (alias.trim()) next[code] = alias.trim();
    else delete next[code];
    saveJson('tunakvm_input_aliases', next);
    set({ inputAliases: next });
    persistPrefsToDisk(get);
  },

  pushToast: (kind, title, detail) => {
    const id = toastSeq++;
    set((s) => ({ toasts: [...s.toasts.slice(-3), { id, kind, title, detail }] }));
    setTimeout(() => {
      get().dismissToast(id);
    }, kind === 'error' ? 6000 : 3500);
  },

  dismissToast: (id) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),

  bootstrap: async () => {
    const [localHost, rawPrefs, favorites] = await Promise.all([
      client.getLocalHostInfo().catch(() => ({ computer_name: '本机', local_ip: '', is_elevated: false })),
      client.getUiPrefs().catch(() => ({} as Record<string, unknown>)),
      client.getFavorites().catch(() => []),
    ]);
    const prefs = rawPrefs as Record<string, unknown>;

    const patch: Partial<TunaKvmStore> = { localHost, favorites };
    if (prefs.theme === 'system' || prefs.theme === 'light' || prefs.theme === 'dark') {
      patch.theme = prefs.theme;
    }
    if (typeof prefs.autoEdgeSwitch === 'boolean') {
      patch.autoEdgeSwitch = prefs.autoEdgeSwitch;
    }
    if (prefs.permissions && typeof prefs.permissions === 'object') {
      patch.permissions = { ...DEFAULT_PERMS, ...(prefs.permissions as Partial<LocalPermissions>) };
    }
    if (prefs.deviceAliases && typeof prefs.deviceAliases === 'object') {
      patch.deviceAliases = prefs.deviceAliases as Record<string, string>;
    }
    if (prefs.inputAliases && typeof prefs.inputAliases === 'object') {
      patch.inputAliases = prefs.inputAliases as Record<number, string>;
    }
    set(patch);

    // 启动时自动确保同目录 tunakvm-daemon.exe 已无黑框拉起
    await client.ensureDaemonRunning();
    try {
      const permissions = await client.rpc<LocalPermissions>('sharing.init', {...get().permissions});
      set({permissions});
      await client.rpc("input.set_auto_edge", {enabled:get().autoEdgeSwitch});
    } catch (e) {
      get().pushToast('error', '后台未确认共享权限', String(e));
    }
    await get().refreshAll();
    set({ initializing: false });
  },

  pollFast: async () => {
    try {
      const [status, clipboardStatus] = await Promise.all([
        client.rpc<DaemonStatus>('status'),
        client.rpc<ClipboardStatus>('clipboard.status').catch(() => get().clipboardStatus),
      ]);
      const previouslyBlocked = get().status?.secure_desktop_peers ?? [];
      for (const id of status.secure_desktop_peers ?? []) {
        if (!previouslyBlocked.includes(id)) {
          const name = status.peers.find(p => p.id === id)?.device_name || '对端';
          get().pushToast('warn', name + ' 切到了 Windows 安全桌面', '键鼠已收回。请在对端完成登录或确认系统提示，再重新跨屏。');
        }
      }
      const aliases = get().deviceAliases;
      const localHost = get().localHost;
      const localIp = status.listen?.split(':')[0] ?? localHost?.local_ip;
      const curSelected = get().selectedPeerId;
      const peer0 =
        (curSelected ? status.peers.find((p) => p.id === curSelected) : undefined) ??
        (status.focus !== 'local' ? status.peers.find((p) => p.id === status.focus) : undefined) ??
        status.peers[0];
      const prev = get().status?.peers ?? [];
      if (get().status?.controller?.edge !== status.controller?.edge || prev.length !== status.peers.length || status.peers.some(p=>!prev.some(q=>q.id===p.id))) {
        void Promise.all([client.rpc<TopologyResponse>('topology'), client.rpc<CapabilitiesResponse>('capabilities.get')])
          .then(([topology,capabilities])=>{ if(get().status?.peers.every(p=>status.peers.some(q=>q.id===p.id))) set({topology,capabilities}); })
          .catch(()=>{});
      }
      if (peer0 && !curSelected) {
        saveJson('tunakvm_selected_peer', peer0.id);
        set({ selectedPeerId: peer0.id });
      }
      const peer0Ip = peer0?.address.split(':')[0];
      const localName = friendlyDeviceName(
        status.node_id,
        localIp,
        true,
        aliases,
        localHost?.computer_name
      );
      const fav0 = peer0 ? get().favorites.find((f) => f.id === peer0.id) : undefined;
      const peerName = peer0
        ? aliases[peer0.id] || fav0?.alias || friendlyDeviceName(peer0.id, peer0Ip, false, aliases)
        : '对端电脑';
      const focusLabel = status.focus === 'local' ? localName : peerName;

      // 复制大文件开始按需拉取时，自动弹出顶部简洁传输浮层
      const prevBytes = get().clipboardStatus?.transfer.bytes ?? 0;
      const curBytes = clipboardStatus?.transfer.bytes ?? 0;
      if (curBytes > 0 && prevBytes === 0 && !clipboardStatus?.transfer.cancelled) {
        set({ transferPopoverOpen: true });
      }

      const nextMode = status.mode ?? get().modeStatus;
      set({ status, modeStatus: nextMode, clipboardStatus });

      void client.syncTrayState({
        online: status.online,
        focus_label: focusLabel,
        peer_id: peer0?.id ?? null,
        peer_label: peerName,
        work_mode: nextMode?.mode ?? 'coop',
        send_audio: Boolean(status.audio?.send_enabled),
        receive_audio: Boolean(status.audio?.receive_enabled),
        mute_local_on_send: Boolean(status.audio?.mute_local_on_send),
      });
    } catch {
      const runtime = await client.getDaemonState().catch(() => null);
      set({
        status: null,
        modeStatus: null,
        topology: null,
        permissionsStatus: null,
        groupServerStatus: null,
        daemonRuntime: runtime,
      });
    }
  },

  refreshGroupServerStatus: async () => {
    try {
      const res = await client.rpc<TunaKvmStore['groupServerStatus']>('group.server.status', {});
      set({ groupServerStatus: res });
    } catch {
      set({ groupServerStatus: null });
    }
  },

  refreshAll: async () => {
    const [runtime, autostart, favorites] = await Promise.all([
      client.getDaemonState().catch(() => null),
      client.getAutostartStatus().catch(() => null),
      client.getFavorites().catch(() => get().favorites),
    ]);
    const firewall = runtime
      ? await client.checkFirewallStatus(runtime.exe_path).catch(() => null)
      : null;
    const configSummary = runtime
      ? await client.readConfigSummary(runtime.config_path).catch(() => null)
      : null;

    // 合并 config.toml 中已互信但尚未写入 favorites.json 的电脑（如已有配置的老环境）
    let mergedFavorites = [...favorites];
    if (configSummary?.trusted_peers?.length) {
      let changed = false;
      for (const tp of configSummary.trusted_peers) {
        if (!mergedFavorites.some((f) => f.id === tp.fingerprint)) {
          const ip = tp.address.split(':')[0];
          const edge = configSummary.peer_edges?.[tp.fingerprint] ?? configSummary.edge ?? 'right';
          mergedFavorites.push({
            id: tp.fingerprint,
            address: tp.address,
            alias: get().deviceAliases[tp.fingerprint] || `电脑 ${ip}`,
            edge,
          });
          changed = true;
        }
      }
      if (changed) {
        void client.saveFavorites(mergedFavorites).catch(() => {});
      }
    }

    set({
      daemonRuntime: runtime,
      autostart,
      firewall,
      configSummary,
      favorites: mergedFavorites,
      ...(configSummary?.edge ? { stitchSide: configSummary.edge } : {}),
    });

    try {
      const [
        status,
        modeStatus,
        topology,
        audioDevices,
        usbList,
        displays,
        clipboardStatus,
        videoStatus,
        displayMatrix,
        capabilities,
        permissionsStatus,
        kbMappingRes,
        groupServerStatus,
      ] = await Promise.all([
        client.rpc<DaemonStatus>('status'),
        client.rpc<ModeStatus>('mode.get').catch(() => null),
        client.rpc<TopologyResponse>('topology'),
        client.rpc<AudioDevice[]>('audio.list-devices').catch(() => []),
        client.rpc<UsbListResponse>('usb.list', { include_system: false }).catch(() => null),
        client.rpc<DisplayItem[]>('display.list').catch(() => []),
        client.rpc<ClipboardStatus>('clipboard.status').catch(() => null),
        client.rpc<VideoStatusResponse>('video.status').catch(() => null),
        client.rpc<DisplayResource[]>('display.enumerate').catch(() => []),
        client.rpc<CapabilitiesResponse>('capabilities.get').catch(() => null),
        client.rpc<PermissionsStatus>('permissions.get').catch(() => null),
        client.rpc<{ mode: KeyboardMappingMode }>('keyboard.mapping.get').catch(() => null),
        client.rpc<TunaKvmStore['groupServerStatus']>('group.server.status', {}).catch(() => null),
      ]);

      const curSel = get().selectedPeerId;
      const activeTopoPeer =
        (curSel ? topology.peers.find((p: { node_id: string }) => p.node_id === curSel) : undefined) ?? topology.peers[0];
      const peerEdge = activeTopoPeer?.edge;
      set({
        status,
        modeStatus: modeStatus ?? status.mode ?? null,
        videoStatus,
        topology,
        audioDevices,
        usbList,
        displays,
        displayMatrix,
        capabilities,
        permissionsStatus,
        keyboardMapping: kbMappingRes?.mode ?? get().keyboardMapping,
        clipboardStatus,
        groupServerStatus,
        ...(peerEdge ? { stitchSide: peerEdge } : {}),
      });
      await get().refreshDisplays(false);
    } catch {
      set({
        status: null,
        modeStatus: null,
        topology: null,
        permissionsStatus: null,
        groupServerStatus: null,
      });
    }
  },

  refreshDisplays: async (runProbe = false) => {
    try {
      const displays = await client.rpc<DisplayItem[]>('display.list');
      set({ displays });
      if (runProbe || Object.keys(get().displayProbes).length === 0) {
        const reports = await client.rpc<DisplayProbeReport[]>('display.probe', {
          write_test: false,
        });
        const map: Record<string, DisplayProbeReport> = {};
        for (const r of reports) map[r.id] = r;
        set({ displayProbes: map });
      }
    } catch (e) {
      if (runProbe) get().pushToast('error', '重新检测屏幕信号失败', String(e));
    }
  },

  refreshDisplayMatrix: async () => {
    try {
      const displayMatrix = await client.rpc<DisplayResource[]>('display.enumerate');
      set({ displayMatrix });
    } catch (e) {
      get().pushToast('error', '读取显示器矩阵失败', String(e));
    }
  },

  discoverPeers: async () => {
    set({ discovering: true });
    try {
      const list = await client.rpc<DiscoveredPeer[]>('discovery.list', {
        timeout_ms: 1200,
      });
      const localId = get().status?.node_id;
      const filtered = list.filter((d) => !localId || d.node_id !== localId);
      set({ discoveredPeers: filtered });
      return filtered;
    } catch (e) {
      get().pushToast('warn', '扫描局域网设备未完成', String(e));
      return [];
    } finally {
      set({ discovering: false });
    }
  },

  setKeyboardMapping: async (mode) => {
    try {
      const res = await client.rpc<{ mode: KeyboardMappingMode }>('keyboard.mapping.set', { mode });
      set({ keyboardMapping: res.mode });
      get().pushToast(
        'success',
        res.mode === 'smart'
          ? '已开启 Command/Control 智能跨平台键位映射'
          : '已切换为原始键位直传模式'
      );
    } catch (e) {
      get().pushToast('error', '切换键位映射失败', String(e));
    }
  },

  createVirtualDisplay: async (spec) => {
    try {
      const created = await client.rpc<DisplayResource>('display.create', { spec });
      await get().refreshDisplayMatrix();
      get().pushToast(
        'success',
        '已创建虚拟扩展屏',
        `实际规格：${created.spec.width}×${created.spec.height}@${Math.round(created.spec.refresh_millihz / 1000)}Hz`
      );
      return created;
    } catch (e) {
      get().pushToast('error', '创建虚拟扩展屏失败', String(e));
      return null;
    }
  },

  assignDisplay: async (displayId, sinkPeerId, generation) => {
    try {
      const displayMatrix = await client.rpc<DisplayResource[]>('display.assign', {
        display_id: displayId,
        sink_peer_id: sinkPeerId,
        generation,
      });
      set({ displayMatrix });
      get().pushToast('success', '已更新显示器分配目标');
    } catch (e) {
      get().pushToast('error', '分配显示器失败', String(e));
    }
  },

  startDisplayStream: async (displayId, generation, mode = 'extend', codec = 'auto') => {
    try {
      const displayMatrix = await client.rpc<DisplayResource[]>('display.stream.start', {
        display_id: displayId,
        generation,
        mode,
        codec,
      });
      set({ displayMatrix });
      await get().pollFast();
      get().pushToast('success', mode === 'takeover' ? '已启动全屏接管推流' : '已启动扩展屏推流');
    } catch (e) {
      get().pushToast('error', '启动画面推流失败', String(e));
    }
  },

  stopDisplayStream: async (displayId, generation) => {
    try {
      const displayMatrix = await client.rpc<DisplayResource[]>('display.stream.stop', {
        display_id: displayId,
        generation,
      });
      set({ displayMatrix });
      await get().pollFast();
      get().pushToast('info', '已停止该屏幕推流');
    } catch (e) {
      await get().refreshDisplayMatrix().catch(() => {});
      get().pushToast('error', '停止屏幕推流失败', String(e));
    }
  },

  resizeDisplay: async (displayId, spec, generation) => {
    try {
      const displayMatrix = await client.rpc<DisplayResource[]>('display.resize', {
        display_id: displayId,
        spec,
        generation,
      });
      set({ displayMatrix });
      get().pushToast('success', `已调整分辨率为 ${spec.width}×${spec.height}`);
    } catch (e) {
      get().pushToast('error', '调整分辨率失败', String(e));
    }
  },

  destroyDisplay: async (displayId, generation) => {
    try {
      const displayMatrix = await client.rpc<DisplayResource[]>('display.destroy', {
        display_id: displayId,
        generation,
      });
      set({ displayMatrix });
      await get().pollFast();
      get().pushToast('info', '已销毁虚拟扩展屏');
    } catch (e) {
      get().pushToast('error', '销毁虚拟扩展屏失败', String(e));
    }
  },

  refreshUsb: async (includeSystem = false) => {
    try {
      const usbList = await client.rpc<UsbListResponse>('usb.list', {
        include_system: includeSystem,
      });
      set({ usbList });
    } catch (e) {
      get().pushToast('error', '刷新外设列表失败', String(e));
    }
  },

  refreshLogs: async () => {
    const logs = await client.getRecentLogs().catch(() => []);
    set({ logs });
  },

  setWorkMode: async (mode, target, displayId, codec = 'auto') => {
    try {
      const params: Record<string, unknown> =
        mode === 'coop'
          ? { mode: 'coop' }
          : {
              mode,
              target,
              ...(displayId ? { display_id: displayId } : {}),
              codec,
            };
      const res = await client.rpc<ModeStatus>('mode.set', params);
      set({ modeStatus: res });
      await get().refreshAll();
      if (mode === 'takeover') {
        get().pushToast(
          'success',
          '已进入「全屏接管模式」',
          '目标电脑画面已全屏接入并同步键鼠，随时按 Ctrl+Alt+F12 可紧急退出'
        );
      } else if (mode === 'extend') {
        get().pushToast(
          'success',
          '已进入「扩展屏模式」',
          '可在下方「显示器分配矩阵」中创建并逐块分配扩展屏'
        );
      } else {
        get().pushToast('success', '已切回「双机协同模式」', '所有扩展与接管画面已回收');
      }
    } catch (e) {
      get().pushToast('error', '切换工作模式失败', String(e));
    }
  },

  switchFocus: async (target) => {
    const perms = get().permissions;
    if (target !== 'local') {
      if (!perms.allowInput) {
        get().pushToast('warn', '已关闭键鼠控制权限', '请在「本机开放权限」中重新开启');
        return;
      }
      if (perms.inputBlacklist.includes(target)) {
        get().pushToast('warn', '该电脑在键鼠排除名单中', '请先从黑名单移除后再控制');
        return;
      }
    }
    try {
      const status = await client.rpc<DaemonStatus>('switch', { target });
      set({ status });
      if (status.focus === target) {
        get().pushToast('success', target === 'local' ? '已收回键鼠控制权' : '对端已确认键鼠控制');
      } else if (status.pending_focus === target) {
        get().pushToast('info', '等待对端确认', '确认前键鼠仍在本机');
      } else {
        get().pushToast('warn', '对端未接收控制，键鼠留在本机');
      }
    } catch (e) {
      get().pushToast('error', '切换控制失败', String(e));
    }
  },

  emergencyRelease: async () => {
    try {
      const status = await client.rpc<DaemonStatus>('release');
      set({ status, modeStatus: status.mode ?? { mode: 'coop', target: null, role: null, session: null, spec: null, video: null } });
      get().pushToast('warn', '已紧急收回控制并恢复副机画面');
    } catch (e) {
      get().pushToast('error', '收回控制失败', String(e));
    }
  },

  setAudioTransceiver: async (patch) => {
    const cur = get().status?.audio;
    const send_enabled = patch.send_enabled ?? cur?.send_enabled ?? false;
    const receive_enabled = patch.receive_enabled ?? cur?.receive_enabled ?? false;
    const mute_local_on_send = patch.mute_local_on_send ?? cur?.mute_local_on_send ?? false;
    try {
      const audio = await client.rpc<AudioStatus>('audio.set_transceiver', {
        send_enabled,
        receive_enabled,
        mute_local_on_send,
      });
      set((s) => (s.status ? { status: { ...s.status, audio } } : s));
      await get().pollFast();
    } catch (e) {
      get().pushToast('error', '更新声音收发开关失败', String(e));
    }
  },

  setPeerAudio: async (peer, patch) => {
    try {
      await client.rpc('audio.set-peer', { peer, ...patch });
      await get().pollFast();
    } catch (e) {
      get().pushToast('error', '调节音量失败', String(e));
    }
  },

  configureAudio: async (settings) => {
    try {
      await client.rpc('audio.configure', settings as unknown as Record<string, unknown>);
      await get().pollFast();
      get().pushToast('success', '声音输出设置已更新');
    } catch (e) {
      get().pushToast('error', '更新声音设置失败', String(e));
    }
  },

  authorizeUsb: async (fingerprint, allow) => {
    try {
      await client.rpc('usb.authorize', { fingerprint, allow });
      await get().refreshUsb();
      get().pushToast('success', allow ? '已允许借用该外设' : '已关闭该外设借用权限');
    } catch (e) {
      get().pushToast('error', '操作未允许', String(e));
    }
  },

  assignUsb: async (fingerprint, target) => {
    const perms = get().permissions;
    if (target !== 'local') {
      if (!perms.allowUsb) {
        get().pushToast('warn', '已关闭外设共享总开关', '请在「本机开放权限」中开启');
        return;
      }
      if (perms.usbBlacklist.includes(target)) {
        get().pushToast('warn', '该电脑在外设排除名单中', '请先从黑名单移除后再借出');
        return;
      }
    }
    try {
      await client.rpc('usb.assign', { fingerprint, target });
      await get().refreshUsb();
      await get().pollFast();
      get().pushToast(
        'success',
        target === 'local' ? '外设已安全归还到本机' : '外设已安全借出到对方电脑'
      );
    } catch (e) {
      get().pushToast('error', '外设切换已取消', friendlyUsbError(String(e)));
    }
  },

  setDisplayInput: async (monitor, value) => {
    try {
      await client.rpc('display.set-input', { monitor, value });
      await get().refreshDisplays(true);
      get().pushToast('success', '屏幕信号已切换');
    } catch (e) {
      get().pushToast('error', '切换屏幕信号失败', String(e));
    }
  },

  setDisplayBrightness: async (monitor, value) => {
    try {
      await client.rpc('display.set-brightness', { monitor, value });
      set((s) => {
        const cur = s.displayProbes[monitor];
        if (!cur) return s;
        return {
          displayProbes: {
            ...s.displayProbes,
            [monitor]: {
              ...cur,
              brightness: { ...(cur.brightness ?? { maximum: 100, code: 0x10 }), current: value },
            },
          },
        };
      });
    } catch (e) {
      get().pushToast('error', '调节屏幕亮度失败', String(e));
    }
  },

  cancelClipboard: async () => {
    try {
      await client.rpc('clipboard.cancel');
      await get().pollFast();
      get().pushToast('warn', '已取消文件传输');
    } catch (e) {
      get().pushToast('error', '取消传输失败', String(e));
    }
  },

  resumeClipboard: async () => {
    try {
      await client.rpc('clipboard.resume');
      await get().pollFast();
    } catch (e) {
      get().pushToast('error', '恢复就绪失败', String(e));
    }
  },

  clearClipboardCache: async () => {
    try {
      await client.rpc('clipboard.clear-cache');
      await get().pollFast();
      get().pushToast('success', '临时缓存已清理');
    } catch (e) {
      get().pushToast('error', '清理缓存失败', String(e));
    }
  },

  pairWithCustomKey: async (targetIp, secretKey, alias) => {
    try {
      const outcome = await client.pairWithCustomKey(targetIp, secretKey, alias);
      if (outcome.peer_name) {
        get().renameDevice(outcome.peer_id, outcome.peer_name);
      }
      await get().refreshAll();
      get().pushToast(
        'success',
        `已成功连接并保存「${outcome.peer_name}」`,
        '以后每次打开 TunaKVM 将自动建立加密连接'
      );
      return true;
    } catch (e) {
      get().pushToast('error', '连接配对未成功', String(e));
      return false;
    }
  },

  removeFavoritePeer: async (peerId) => {
    try {
      await client.removeFavoritePeer(peerId);
      await get().refreshAll();
      get().pushToast('info', '已从常用电脑列表移除');
    } catch (e) {
      get().pushToast('error', '移除常用电脑失败', String(e));
    }
  },

  startDaemon: async (exePath, configPath) => {
    set({ daemonBusy: true });
    try {
      const pid = await client.startDaemon(exePath, configPath);
      await client.rpc("input.set_auto_edge", {enabled:get().autoEdgeSwitch});
      await get().refreshAll();
      get().pushToast('success', `后台协同服务已启动 (PID: ${pid})`);
    } catch (e) {
      await get().refreshAll();
      get().pushToast('error', '开启后台服务失败', String(e));
    } finally {
      set({ daemonBusy: false });
    }
  },

  restartDaemon: async (exePath, configPath) => {
    set({ daemonBusy: true });
    try {
      const pid = await client.restartDaemon(exePath, configPath);
      await client.rpc("input.set_auto_edge", {enabled:get().autoEdgeSwitch});
      await get().refreshAll();
      get().pushToast('success', `后台服务已重启 (PID: ${pid})`);
    } catch (e) {
      await get().refreshAll();
      get().pushToast('error', '重启后台服务失败', String(e));
    } finally {
      set({ daemonBusy: false });
    }
  },

  stopDaemon: async () => {
    set({ daemonBusy: true });
    try {
      await client.stopDaemon();
      await get().refreshAll();
      get().pushToast('info', '后台协同服务已暂停');
    } catch (e) {
      get().pushToast('error', '停止服务失败', String(e));
    } finally {
      set({ daemonBusy: false });
    }
  },
}));
