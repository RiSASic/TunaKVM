import { invoke } from '@tauri-apps/api/core';
import type {
  AutostartStatus,
  ConfigSummary,
  DaemonRuntimeState,
  FavoritePeer,
  FirewallStatus,
  KeyPairOutcome,
  LocalHostInfo,
  LogEntry,
  StitchSide,
} from '@/types/rpc';

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

class TunaKvmClient {
  public async getLocalHostInfo(): Promise<LocalHostInfo> {
    if (!isTauriRuntime()) {
      return { computer_name: '本机浏览器预览', local_ip: '127.0.0.1', is_elevated: false };
    }
    return invoke<LocalHostInfo>('get_local_host_info');
  }

  public async openMacosPrivacySettings(
    pane: 'screen_recording' | 'accessibility' | 'input_monitoring' | 'microphone'
  ): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke<void>('open_macos_privacy_settings', { pane });
  }

  public async resetMacosPrivacyPermissions(): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke<void>('reset_macos_privacy_permissions');
  }

  public async setupMacosLocalSigning(): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke<void>('setup_macos_local_signing');
  }

  public async checkGithubUpdate(): Promise<{
    current_version: string;
    latest_version: string;
    tag_name: string;
    has_update: boolean;
    release_name: string;
    notes: string;
    release_url: string;
    download_url: string;
    published_at: string;
  }> {
    if (!isTauriRuntime()) {
      throw new Error('浏览器预览无法检查桌面更新');
    }
    return invoke('check_github_update');
  }

  public async openExternalUrl(url: string): Promise<void> {
    if (!isTauriRuntime()) {
      window.open(url, '_blank', 'noopener,noreferrer');
      return;
    }
    await invoke<void>('open_external_url', { url });
  }

  public async ensureDaemonRunning(): Promise<boolean> {
    if (!isTauriRuntime()) return false;
    try {
      return await invoke<boolean>('ensure_daemon_running');
    } catch {
      return false;
    }
  }

  public async rpc<T>(method: string, params: Record<string, unknown> = {}): Promise<T> {
    if (!isTauriRuntime()) {
      throw new Error('非桌面端运行环境，无法连接本地后台服务');
    }
    return invoke<T>('rpc_call', { method, params });
  }

  public async getDaemonState(): Promise<DaemonRuntimeState> {
    if (!isTauriRuntime()) {
      return {
        managed_pid: null,
        active_pid: null,
        listen_port: 24872,
        is_elevated: false,
        exe_path: '',
        config_path: '',
        data_dir: '',
        pipe_reachable: false,
        last_error: null,
      };
    }
    return invoke<DaemonRuntimeState>('get_daemon_state');
  }

  public async startDaemon(exePath?: string, configPath?: string): Promise<number> {
    if (!isTauriRuntime()) return 0;
    return invoke<number>('start_daemon', { exePath, configPath });
  }

  public async restartDaemon(exePath?: string, configPath?: string): Promise<number> {
    if (!isTauriRuntime()) return 0;
    return invoke<number>('restart_daemon', { exePath, configPath });
  }

  public async cancelPairing(): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke<void>('cancel_pairing').catch(() => {});
  }

  public async stopDaemon(): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke<void>('stop_daemon');
  }

  public async readConfigSummary(configPath: string): Promise<ConfigSummary> {
    if (!isTauriRuntime()) {
      return {
        path: configPath,
        listen: '0.0.0.0:24872',
        identity_dir: '.identity',
        mode: 'coop',
        edge: 'right',
        peer_edges: {},
        edge_dwell_ms: 150,
        edge_max_speed: 100,
        trusted_peers: [],
      };
    }
    return invoke<ConfigSummary>('read_config_summary', { configPath });
  }

  public async updateEdgeConfig(
    configPath: string,
    edge: StitchSide,
    dwellMs: number,
    maxSpeed: number
  ): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke<void>('update_edge_config', { configPath, edge, dwellMs, maxSpeed });
  }

  public async updatePeerEdgeConfig(
    configPath: string,
    peerId: string,
    edge: StitchSide
  ): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke<void>('update_peer_edge_config', { configPath, peerId, edge });
  }

  public async getFavorites(): Promise<FavoritePeer[]> {
    if (!isTauriRuntime()) return [];
    return invoke<FavoritePeer[]>('get_favorites');
  }

  public async saveFavorites(list: FavoritePeer[]): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke<void>('save_favorites', { list });
  }

  public async removeFavoritePeer(peerId: string): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke<void>('remove_favorite_peer', { peerId });
  }

  public async getUiPrefs(): Promise<Record<string, unknown>> {
    if (!isTauriRuntime()) return {};
    return invoke<Record<string, unknown>>('get_ui_prefs');
  }

  public async saveUiPrefs(prefs: Record<string, unknown>): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke<void>('save_ui_prefs', { prefs });
  }

  public async getAutostartStatus(): Promise<AutostartStatus> {
    if (!isTauriRuntime()) {
      return { supported: false, enabled: false, minimized: true, command: null };
    }
    return invoke<AutostartStatus>('get_autostart_status');
  }

  public async setAutostart(enabled: boolean, minimized: boolean): Promise<AutostartStatus> {
    if (!isTauriRuntime()) {
      return { supported: false, enabled, minimized, command: null };
    }
    return invoke<AutostartStatus>('set_autostart', { enabled, minimized });
  }

  public async checkFirewallStatus(exePath: string): Promise<FirewallStatus> {
    if (!isTauriRuntime()) {
      return { supported: false, allowed: false, rule_name: null, detail: '' };
    }
    return invoke<FirewallStatus>('check_firewall_status', { exePath });
  }

  public async allowFirewallRule(exePath: string): Promise<FirewallStatus> {
    if (!isTauriRuntime()) {
      throw new Error('仅支持 Windows 系统');
    }
    return invoke<FirewallStatus>('allow_firewall_rule', { exePath });
  }

  public async getRecentLogs(): Promise<LogEntry[]> {
    if (!isTauriRuntime()) return [];
    return invoke<LogEntry[]>('get_recent_logs');
  }

  public async pairWithCustomKey(
    targetIp: string,
    secretKey: string,
    alias?: string
  ): Promise<KeyPairOutcome> {
    if (!isTauriRuntime()) {
      throw new Error('请在 Windows 桌面端中使用连接配对功能');
    }
    return invoke<KeyPairOutcome>('pair_with_custom_key', {
      targetIp,
      secretKey,
      alias: alias?.trim() ? alias.trim() : null,
    });
  }

  private lastTrayKey = '';

  public async syncTrayState(snapshot: {
    online: boolean;
    focus_label: string;
    peer_id: string | null;
    peer_label: string;
    work_mode: string;
    send_audio: boolean;
    receive_audio: boolean;
    mute_local_on_send: boolean;
  }): Promise<void> {
    if (!isTauriRuntime()) return;
    const key = JSON.stringify(snapshot);
    if (key === this.lastTrayKey) return;
    this.lastTrayKey = key;
    try {
      await invoke<void>('sync_tray_state', { snapshot });
    } catch {
      this.lastTrayKey = '';
      // 托盘同步失败不阻塞主界面
    }
  }

  public async windowMinimize(): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke<void>('window_minimize').catch(() => {});
  }

  public async windowToggleMaximize(): Promise<boolean> {
    if (!isTauriRuntime()) return false;
    return invoke<boolean>('window_toggle_maximize').catch(() => false);
  }

  public async windowHideToTray(): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke<void>('window_hide_to_tray').catch(() => {});
  }

  public async windowClose(): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke<void>('window_close').catch(() => {});
  }

  public async windowQuit(stopDaemon = true): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke<void>('window_quit', { stopDaemon }).catch(() => {});
  }
}

export const client = new TunaKvmClient();
