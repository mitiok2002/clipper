// Network types
export type NetworkStatus = 'Disconnected' | 'Connecting' | 'Connected' | { Error: string };

export interface DiscoveredPeer {
  peer_id: string;
  device_name: string | null;
  addresses: string[];
  discovered_at: string;
  is_paired: boolean;
}

export interface PairedPeer {
  peer_id: string;
  device_name: string;
  paired_at: string;
  last_seen: string | null;
}

export interface ConnectedPeer {
  peer_id: string;
  device_name: string;
  connected_at: string;
}

export type PeerConnectionType = 'lan' | 'p2p' | 'relay';

export interface OnlinePeer {
  peerId: string;
  deviceName: string;
  connectionType?: PeerConnectionType | null;
}

export interface LegacyPeersMigratedPayload {
  count: number;
}

export interface FileRecipientPickerPayload {
  paths: string[];
  peers: OnlinePeer[];
}

// Clipboard types
export interface ClipboardEntry {
  id: string;
  content: string;
  content_hash: string;
  timestamp: string;
  origin_device_id: string;
  origin_device_name: string;
  is_local: boolean;
  /** MIME type for images; `content` then holds a short description */
  content_type?: string;
  /** Base64 data URL for a small thumbnail preview of an image entry */
  thumbnail?: string;
}

export interface HistoryImagePreview {
  data_url: string;
  is_full_res: boolean;
}

// Pairing types
export type PairingState =
  | 'Initiated'
  | 'AwaitingPinConfirmation'
  | 'AwaitingPeerConfirmation'
  | 'Completed'
  | { Failed: string };

export interface PairingSession {
  session_id: string;
  peer_id: string;
  peer_name: string | null;
  pin: string | null;
  state: PairingState;
  is_initiator: boolean;
  created_at: string;
}

// Vault types
export type VaultStatus = 'NotSetup' | 'Locked' | 'Unlocked';
export type AuthMethod = 'pin' | 'secure_storage' | 'secure_storage_with_pin' | 'device';
export type ScreenLockMode = 'off' | 'pin' | 'biometric';

export interface ScreenLockInfo {
  mode: ScreenLockMode;
  biometric_available: boolean;
}

// Secure storage types (from tauri-plugin-clipper-secret)
export type SecretStorageMethod =
  | 'androidBiometric'
  | 'iOSBiometric'
  | 'macOSKeychain'
  | 'windowsCredentialManager'
  | 'linuxSecretService';

export interface SecretStorageStatus {
  available: boolean;
  method: SecretStorageMethod | null;
  unavailableReason: string | null;
}

// Settings types
/** Interface language setting ('system' follows OS locale). */
export type AppLanguage = 'system' | 'en' | 'ru';

/** Interface color theme setting ('system' follows OS color scheme). */
export type AppTheme = 'system' | 'light' | 'dark';

/** How much images are shrunk before sending. */
export type ImageCompression = 'off' | 'balanced' | 'strong';

/** Where newly captured Android screenshots are sent. */
export type ScreenshotTarget = 'clipboard' | 'file' | 'both';

/** Where the floating file drop window appears on desktop. */
export type DropWindowPosition = 'left' | 'edge' | 'right';

export interface DropzoneStatePayload {
  position: DropWindowPosition;
  platform: 'macos' | 'windows' | 'linux';
  theme: AppTheme;
  language: AppLanguage;
  connectedPeers: string[];
  pairedCount: number;
  vaultUnlocked: boolean;
  preview: boolean;
  manual: boolean;
}

export interface DropzoneReceivedFilePayload {
  name: string;
  path: string;
  from: string;
  size: number;
  platform: 'macos' | 'windows' | 'linux';
  theme: AppTheme;
  language: AppLanguage;
}

export interface AppSettings {
  language: AppLanguage;
  theme: AppTheme;
  device_name: string;
  auto_sync_enabled: boolean;
  clipboard_history_limit: number;
  /** Whether to persist clipboard history across app restarts */
  keep_history: boolean;
  /** Whether to persist full-size images in encrypted history on disk */
  keep_history_images: boolean;
  clipboard_poll_interval_ms: number;
  /** Authentication method for vault access ('pin', 'secure_storage', or 'secure_storage_with_pin') */
  auth_method: AuthMethod | null;
  /** Optional screen lock mode ('off', 'pin', or 'biometric') */
  screen_lock_mode: ScreenLockMode;
  /** Whether to hide clipboard content in the UI (privacy mode) */
  hide_clipboard_content: boolean;
  /** Auto-lock timeout in minutes. 0 means never auto-lock */
  auto_lock_minutes: number;
  remember_unlock: boolean;
  autostart_initialized: boolean;
  /** Send a copy only after it stays on the clipboard this long (ms) */
  clipboard_settle_ms: number;
  /** Skip content other apps mark as concealed or transient (passwords) */
  skip_sensitive_content: boolean;
  /** Clear the clipboard on paired devices when it is cleared here */
  sync_clipboard_clear: boolean;
  /** Sync images (screenshots, copied pictures), not just text */
  sync_images: boolean;
  image_compression: ImageCompression;
  /** Android: send each new screenshot to paired devices. */
  send_new_screenshots: boolean;
  /** Android: where new screenshots are delivered ('clipboard', 'file', or 'both'). */
  screenshot_target: ScreenshotTarget;
  /** Android: watched photo folder, e.g. "Pictures/Screenshots/". */
  screenshots_folder: string;
  /** Save files that paired devices send. */
  accept_files: boolean;
  /** Desktop: folder path, empty means the Desktop. Android: folder inside Downloads, empty means "Clipper". */
  received_files_dir: string;
  /** Bundle identifiers of apps whose copies are never synced (macOS) */
  ignored_apps: string[];
  /** Global keyboard shortcut to show or hide the window (desktop) */
  global_shortcut: string;
  /** Whether the floating file drop window is enabled (desktop) */
  drop_window_enabled: boolean;
  /** Where the floating file drop window appears (desktop) */
  drop_window_position: DropWindowPosition;
  /** Disable internet relay and sync only within the same Wi-Fi network */
  lan_only: boolean;
}

// Device info
export interface DeviceInfo {
  device_id: string;
  peer_id: string | null;
  liveUpdatesSupported?: boolean;
}

// Event payloads
export interface PairingRequestPayload {
  sessionId: string;
  peerId: string;
  deviceName: string;
}

export interface PairingPinPayload {
  sessionId: string;
  pin: string;
  peerDeviceName: string;
}

export interface PairingCompletePayload {
  sessionId: string;
  peerId: string;
  deviceName: string;
}

export interface PairingFailedPayload {
  sessionId: string;
  error: string;
}

export interface ClipboardBroadcastPayload {
  id: string;
  peerCount: number;
}

export interface ClipboardSendFailedPayload {
  id: string;
  reason: string;
}

export interface PeerNameUpdatedPayload {
  peerId: string;
  deviceName: string;
}

export interface AccessibilityStatus {
  applicable: boolean;
  enabled: boolean;
  sideloaded: boolean;
}

export interface TransferProgress {
  id: string;
  name: string;
  device: string;
  direction: 'send' | 'receive';
  bytes: number;
  total: number;
  status: 'active' | 'waiting' | 'done' | 'failed' | 'cancelled';
}

// App update types
export interface UpdateInfo {
  version: string;
  notes: string | null;
  pubDate: string | null;
}

export interface UpdateProgressPayload {
  phase: 'downloading' | 'verifying' | 'installing';
  downloadedBytes: number;
  totalBytes: number | null;
}

export interface InstallUpdateResult {
  started: boolean;
  needsInstallPermission: boolean;
  message: string | null;
}
