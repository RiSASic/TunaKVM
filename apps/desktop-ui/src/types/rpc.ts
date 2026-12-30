// 严格 1:1 对齐新版后端契约（docs/UI_RPC_contract.md TunaKVM 2.0 冻结版）

export type StitchSide = 'left' | 'right' | 'top' | 'bottom';
export type WorkMode = 'coop' | 'extend' | 'takeover';
export type VideoCodecChoice = 'auto' | 'hevc' | 'h264' | 'lossless';
export type KeyboardMappingMode = 'raw' | 'smart';
export type DisplayRotation = 'landscape' | 'portrait' | 'landscape_flipped' | 'portrait_flipped';

export interface DisplaySpec {
  width: number;
  height: number;
  refresh_millihz: number;
  dpi: number;
  rotation: DisplayRotation;
}

export interface DisplayResource {
  display_id: string;
  virtual_display: boolean;
  spec: DisplaySpec;
  sink_peer_id: string | null;
  streaming: boolean;
  generation: number;
}

export interface DiscoveredPeer {
  node_id: string;
  address: string;
  port: number;
  capabilities?: Capabilities;
  authenticated: boolean;
}

export interface Capabilities {
  platform: string;
  roles: string[];
  features: {
    virtual_display: boolean;
    hardware_encode: boolean;
    hardware_decode: boolean;
    touch: boolean;
    stylus: boolean;
    audio_capture: boolean;
    usb_ip: boolean;
  };
  codecs: string[];
  max_displays: number;
}

export interface CapabilitiesResponse {
  local: Capabilities;
  peers: Array<{ peer_id: string; capabilities: Capabilities }>;
}

export interface PermissionsStatus {
  system?: { input_ready?: boolean; accessibility?: boolean; input_monitoring?: boolean; screen_recording?: boolean; microphone?: boolean; uinput?: "writable" | "missing" | "denied" | "unavailable" } | null;
  platform: string;
  input: DesktopStatus;
  video: VideoDriverInfo | null;
}

export interface PeerConnectionInfo {
  platform?: string;
  device_name?: string;
  input_control_ack?: boolean;
  input_sink?: boolean;
  input_focused?: boolean;
  id: string;
  address: string;
  rtt_ms: number;
  connected_ms: number;
}

export interface DesktopStatus {
  captured_keys: number;
  injected_keys: number;
  injected_buttons: number;
  injected_events: number;
  uipi_blocked: boolean;
  emergency_latched: boolean;
}

export interface VideoSpec {
  width: number;
  height: number;
  refresh_hz: number;
  edge?: StitchSide;
  display_id?: string | null;
  codec?: string;
  presentation?: 'extend' | 'takeover' | string;
}

export interface PresentAckLatency {
  samples: number;
  min: number;
  p50: number;
  p95: number;
  max: number;
  definition?: string;
}

export interface NativeVideoStatus {
  running: boolean;
  frames: number;
  overlay?: boolean;
  last_error: string | null;
  codec: string;
  hardware_encoding: boolean;
  hardware_decoding?: boolean;
  capture_backend?: string | null;
  hardware_encoder?: string | null;
  encoder_input_memory?: string | null;
  last_frame_hash?: string | null;
  encoded_bytes?: number;
  frame_work_us?: number;
  capture_to_present_ack_us?: PresentAckLatency | null;
}

export interface ModeSessionItem {
  peer_id: string;
  session: number;
  source: boolean;
  spec: VideoSpec;
  video: NativeVideoStatus | null;
}

export interface ModeStatus {
  mode: WorkMode;
  target: string | null;
  role: 'source' | 'receiver' | null;
  session: number | null;
  spec: VideoSpec | null;
  video: NativeVideoStatus | null;
  sessions?: ModeSessionItem[];
  recent_sessions?: ModeSessionItem[];
  negotiation_errors?: string[];
}

export interface SupportedDisplayMode {
  width: number;
  height: number;
  refresh_hz?: number;
  refresh_millihz?: number;
}

export interface VideoDriverInfo {
  ready: boolean;
  virtual_display?: boolean;
  controller?: string;
  encoder?: string;
  hardware_encoding?: boolean;
  hardware_encode_available?: boolean;
  hardware_decode_available?: boolean;
  codecs?: string[];
  decode_codecs?: string[];
  supported_modes?: SupportedDisplayMode[];
  max_displays?: number;
  reason: string | null;
  installation?: string;
}

export interface VideoStatusResponse {
  mode: ModeStatus;
  driver: VideoDriverInfo;
}

export interface AudioDevice {
  id: string;
  name: string;
  flow: 'render' | 'capture' | string;
  default: boolean;
}

export interface PeerAudio {
  gain: number;
  mute: boolean;
  output: string | null;
}

export type AudioRouteMode = 'mix' | 'focus' | 'local';
export type AudioCodecMode = 'pcm' | 'opus';

export interface AudioSettings {
  route: AudioRouteMode;
  capture: boolean;
  microphone: boolean;
  input: string | null;
  output: string | null;
  mute_local: boolean;
  send_enabled?: boolean;
  receive_enabled?: boolean;
  mute_local_on_send?: boolean;
  codec: AudioCodecMode;
  peers: Record<string, PeerAudio>;
}

export interface AudioStreamMetric {
  peer: string;
  buffer_frames: number;
  target_frames: number;
  ratio: number;
  lost: number;
  late: number;
  underruns: number;
}

export interface AudioStatus {
  epoch?: number;
  silence_packets?: number;
  send_enabled: boolean;
  receive_enabled: boolean;
  mute_local_on_send: boolean;
  loopback_excludes_self?: boolean;
  settings: AudioSettings;
  streams: AudioStreamMetric[];
  capture_active: boolean;
  outputs: string[];
  capture_peak: number;
  render_peak: number;
  captured_frames: number;
  rendered_frames: number;
  rebuilds: number;
  dropped_capture_packets: number;
  last_error: string;
}

export type UsbCategory =
  | 'hub'
  | 'wireless'
  | 'basic_input'
  | 'internal'
  | 'storage'
  | 'game_controller'
  | 'debug_serial'
  | 'external';

export interface UsbDevice {
  fingerprint: string;
  vid: number;
  pid: number;
  serial: string | null;
  port_path: string;
  instance_id: string;
  description: string;
  classes: string[];
  storage: boolean;
  protected_reason: string | null;
  category?: UsbCategory;
  user_connectable?: boolean | null;
}

export interface UsbLease {
  owner: string;
  bus_id: string;
  state: string;
}

export interface UsbImport {
  fingerprint: string;
  owner: string;
  port: number;
  instance_id: string;
}

export interface UsbStatus {
  authorizations: Record<string, boolean>;
  leases: Record<string, UsbLease>;
  imports: UsbImport[];
}

export interface UsbListResponse {
  devices: UsbDevice[];
  state: UsbStatus;
  environment: Record<string, unknown>;
}

export interface DisplayPolicy {
  ddc_supported: boolean;
  ddc_write_only: boolean;
}

export interface DisplayItem {
  id: string;
  description: string;
  rect: [number, number, number, number];
  policy: DisplayPolicy;
}

export interface VcpValueOrError {
  current?: number;
  maximum?: number;
  code?: number;
  zero_input_source?: boolean;
  error?: string;
}

export interface DisplayProbeReport {
  id: string;
  skipped?: string;
  capabilities?: string | { error: string };
  input?: VcpValueOrError;
  brightness?: VcpValueOrError;
  power?: VcpValueOrError;
  write_only?: boolean;
  write_test?: { code: number; value: number; accepted: boolean };
}

export interface FileEntry {
  id: number;
  path: string;
  size: number;
  modified: number;
  attributes: number;
  directory: boolean;
}

export interface FormatEntry {
  hash: string;
  id: number;
  name: string;
  size: number;
}

export interface ClipboardOffer {
  generation: string;
  files: FileEntry[];
  formats: FormatEntry[];
}

export interface ClipboardProgress {
  bytes: number;
  requests: number;
  cancelled: boolean;
}

export interface ClipboardStatus {
  offer: ClipboardOffer | null;
  source: ClipboardOffer | null;
  metadata_enqueue_rtt_ms: number | null;
  transfer: ClipboardProgress;
}

export type ControllerLimits = Record<'input'|'audio'|'clipboard'|'usb', boolean>;
export interface DaemonStatus {
  controller?: {owner: string; edge: StitchSide | ''; limits: ControllerLimits};
  node_id: string;
  listen: string;
  listening: boolean;
  controlled_by: string | null;
  online: boolean;
  peers: PeerConnectionInfo[];
  focus: string;
  mode?: ModeStatus;
  sent_keys: number;
  last_release: string;
  pending_focus?: string | null;
  secure_desktop_peers?: string[];
  last_disconnect_error: string;
  disconnect_release_us: number | null;
  last_reconnect_gap_ms: number | null;
  last_heartbeat_release_ms?: number | null;
  input: DesktopStatus;
  working_set_bytes: number;
  test_rpc: boolean;
  audio: AudioStatus | null;
  usb: UsbStatus;
  clipboard: ClipboardProgress;
}

export interface MonitorInfo {
  name: string;
  rect: [number, number, number, number];
  physical: [number, number];
  dpi: [number, number];
  primary: boolean;
  refresh_hz?: number;
}

export interface TopologyNode {
  entry_monitor?: string | null;
  node_id: string;
  edge?: StitchSide;
  monitors: MonitorInfo[];
}

export interface TopologyResponse {
  local: TopologyNode;
  peers: TopologyNode[];
}

// Tauri 壳层辅助类型
export interface DaemonRuntimeState {
  managed_pid: number | null;
  active_pid: number | null;
  listen_port: number;
  is_elevated: boolean;
  exe_path: string;
  config_path: string;
  data_dir: string;
  pipe_reachable: boolean;
  last_error: string | null;
}

export interface AutostartStatus {
  supported: boolean;
  enabled: boolean;
  minimized: boolean;
  command: string | null;
}

export interface FirewallStatus {
  supported: boolean;
  allowed: boolean;
  rule_name: string | null;
  detail: string;
}

export interface LogEntry {
  ts: string;
  level: 'info' | 'warn' | 'error' | 'debug' | string;
  message: string;
}

export interface FavoritePeer {
  id: string;
  address: string;
  alias: string;
  edge: StitchSide;
}

export interface ConfigSummary {
  path: string;
  listen: string;
  identity_dir: string;
  mode?: WorkMode;
  edge: StitchSide;
  peer_edges?: Record<string, StitchSide>;
  edge_dwell_ms: number;
  edge_max_speed: number;
  trusted_peers: Array<{
    address: string;
    fingerprint: string;
    certificate: string;
    connect?: boolean;
  }>;
  clipboard?: {
    enabled?: boolean;
    cache_fallback?: boolean;
  };
}

export interface PairingResult {
  code: string | null;
  fingerprint: string | null;
  certificate: string | null;
  output: string;
}

export interface KeyPairOutcome {
  peer_id: string;
  peer_name: string;
  peer_address: string;
  cert_path: string;
}

export interface LocalHostInfo {
  computer_name: string;
  local_ip: string;
  is_elevated: boolean;
}

export type NavTab = 'readiness' | 'all' | 'screens' | 'input' | 'files' | 'usb' | 'network' | 'scenes' | 'console' | 'device' | 'permissions' | 'media' | 'settings';
export type ThemeMode = 'system' | 'light' | 'dark';

export interface LocalPermissions {
  allowInput: boolean;
  inputBlacklist: string[];
  allowClipboard: boolean;
  clipboardBlacklist: string[];
  allowAudio: boolean;
  audioBlacklist: string[];
  allowUsb: boolean;
  usbBlacklist: string[];
}
