import type {
  AccessibilityStatus,
  AppSettings,
  AuthMethod,
  ClipboardEntry,
  DeviceInfo,
  DiscoveredPeer,
  NetworkStatus,
  PairedPeer,
  PairingSession,
  PeerConnectionType,
  SecretStorageStatus,
  TransferProgress,
  VaultStatus,
} from '../api/types';

export type View = 'dashboard' | 'peers' | 'settings';
export type OnboardingStep = 'device-name' | 'auth-choice' | 'pin-setup' | null;
export type UpdateStatus =
  | 'idle'
  | 'checking'
  | 'upToDate'
  | 'available'
  | 'downloading'
  | 'installing'
  | 'permissionRequired'
  | 'error';

export interface UpdateState {
  status: UpdateStatus;
  availableVersion: string | null;
  notes: string | null;
  pubDate: string | null;
  downloadedBytes: number;
  totalBytes: number | null;
  error: string | null;
  dismissedVersion: string | null;
}

export interface Toast {
  id: string;
  message: string;
  type: 'success' | 'error' | 'info';
  duration?: number;
}

export interface AppState {
  // Network
  networkStatus: NetworkStatus;

  // Peers
  discoveredPeers: DiscoveredPeer[];
  pairedPeers: PairedPeer[];
  onlinePeerIds: string[];
  onlinePeerTypes: Record<string, PeerConnectionType>;

  // Clipboard
  clipboardHistory: ClipboardEntry[];

  // Pairing
  activePairingSession: PairingSession | null;

  // UI
  currentView: View;
  toasts: Toast[];
  showPairingModal: boolean;
  pairingModalMode: 'initiate' | 'respond' | 'confirm' | null;

  // Settings & Device
  settings: AppSettings;
  deviceInfo: DeviceInfo | null;

  // Loading states
  isLoading: boolean;

  // Window state
  isWindowVisible: boolean;
  isMinimizedToTray: boolean; // True only when explicitly minimized to system tray

  // Vault state
  vaultStatus: VaultStatus;
  secretStorageStatus: SecretStorageStatus | null;
  vaultAuthMethod: AuthMethod | null;
  biometricAvailable: boolean;

  // Onboarding state
  onboardingStep: OnboardingStep;
  onboardingDeviceName: string;

  // Reset confirmation state
  showResetConfirmation: boolean;

  // Clear history confirmation state
  showClearHistoryConfirm: boolean;

  // App version (fetched from Tauri)
  appVersion: string;

  // Share intent state (Android "share with" functionality)
  // Stores content received from share intent while vault is locked
  pendingShare: string | null;

  // Android Accessibility Service status
  accessibilityStatus: AccessibilityStatus;

  // Active file transfers
  transfers: TransferProgress[];

  // In-app updates
  updateState: UpdateState;
}

type StateListener<K extends keyof AppState> = (value: AppState[K]) => void;

class Store {
  private state: AppState;
  private listeners: Map<keyof AppState, Set<StateListener<any>>> = new Map();
  private toastTimers: Map<string, ReturnType<typeof setTimeout>> = new Map();
  private transferTimers: Map<string, ReturnType<typeof setTimeout>> = new Map();

  constructor() {
    this.state = {
      networkStatus: 'Disconnected',
      discoveredPeers: [],
      pairedPeers: [],
      onlinePeerIds: [],
      onlinePeerTypes: {},
      clipboardHistory: [],
      activePairingSession: null,
      currentView: 'dashboard',
      toasts: [],
      showPairingModal: false,
      pairingModalMode: null,
      settings: {
        language: 'system',
        theme: 'system',
        device_name: 'My Device',
        auto_sync_enabled: true,
        clipboard_history_limit: 50,
        keep_history: true,
        keep_history_images: false,
        clipboard_poll_interval_ms: 500,
        auth_method: null,
        screen_lock_mode: 'off',
        hide_clipboard_content: false,
        auto_lock_minutes: 0,
        remember_unlock: true,
        autostart_initialized: false,
        clipboard_settle_ms: 1000,
        skip_sensitive_content: true,
        sync_clipboard_clear: true,
        sync_images: true,
        image_compression: 'balanced',
        send_new_screenshots: false,
        screenshot_target: 'clipboard',
        screenshots_folder: 'Pictures/Screenshots/',
        accept_files: true,
        received_files_dir: '',
        ignored_apps: [],
        global_shortcut: 'CommandOrControl+Shift+D',
        drop_window_enabled: true,
        drop_window_position: 'edge',
        lan_only: false,
      },
      deviceInfo: null,
      isLoading: true,
      isWindowVisible: true,
      isMinimizedToTray: false,
      // Vault state
      vaultStatus: 'NotSetup',
      secretStorageStatus: null,
      vaultAuthMethod: null,
      biometricAvailable: false,
      // Onboarding state
      onboardingStep: null,
      onboardingDeviceName: '',
      // Reset confirmation state
      showResetConfirmation: false,
      // Clear history confirmation state
      showClearHistoryConfirm: false,
      // App version (fetched from Tauri on init)
      appVersion: '',
      // Share intent state (Android)
      pendingShare: null,
      // Android Accessibility Service status
      accessibilityStatus: {
        applicable: false,
        enabled: true,
        sideloaded: false,
      },
      // Active file transfers
      transfers: [],
      // In-app updates
      updateState: {
        status: 'idle',
        availableVersion: null,
        notes: null,
        pubDate: null,
        downloadedBytes: 0,
        totalBytes: null,
        error: null,
        dismissedVersion: null,
      },
    };
  }

  getState(): AppState {
    return { ...this.state };
  }

  get<K extends keyof AppState>(key: K): AppState[K] {
    return this.state[key];
  }

  set<K extends keyof AppState>(key: K, value: AppState[K]): void {
    this.state[key] = value;
    this.notify(key);
  }

  update<K extends keyof AppState>(key: K, updater: (value: AppState[K]) => AppState[K]): void {
    this.state[key] = updater(this.state[key]);
    this.notify(key);
  }

  subscribe<K extends keyof AppState>(key: K, listener: StateListener<K>): () => void {
    if (!this.listeners.has(key)) {
      this.listeners.set(key, new Set());
    }
    this.listeners.get(key)!.add(listener);

    // Return unsubscribe function
    return () => {
      this.listeners.get(key)?.delete(listener);
    };
  }

  private notify<K extends keyof AppState>(key: K): void {
    const listeners = this.listeners.get(key);
    if (listeners) {
      listeners.forEach((listener) => listener(this.state[key]));
    }
  }

  // Helper methods
  addToast(message: string, type: Toast['type'] = 'info', duration = 3000): void {
    const id = Math.random().toString(36).slice(2);
    const toast: Toast = { id, message, type, duration };

    this.update('toasts', (toasts) => [...toasts, toast]);

    if (duration > 0) {
      const timerId = setTimeout(() => {
        this.removeToast(id);
      }, duration);
      this.toastTimers.set(id, timerId);
    }
  }

  removeToast(id: string): void {
    // Clear any pending timer for this toast
    const timerId = this.toastTimers.get(id);
    if (timerId) {
      clearTimeout(timerId);
      this.toastTimers.delete(id);
    }
    this.update('toasts', (toasts) => toasts.filter((t) => t.id !== id));
  }

  /**
   * Clears all toasts and their associated timers.
   * Useful for cleanup when the app unmounts.
   */
  clearAllToasts(): void {
    // Clear all pending timers
    for (const timerId of this.toastTimers.values()) {
      clearTimeout(timerId);
    }
    this.toastTimers.clear();
    this.set('toasts', []);
  }

  addClipboardEntry(entry: ClipboardEntry): void {
    this.update('clipboardHistory', (history) => {
      // Remove existing entry with same content hash (if any)
      // This allows "re-sharing" same content to be reinserted at correct position
      const filtered = history.filter((e) => e.content_hash !== entry.content_hash);

      // Insert at correct chronological position by timestamp (newest first).
      // This is important for sync: synced messages may have older timestamps
      // and should appear in the correct position in history.
      const entryTime = new Date(entry.timestamp).getTime();
      const insertIndex = filtered.findIndex((e) => new Date(e.timestamp).getTime() < entryTime);
      const position = insertIndex === -1 ? filtered.length : insertIndex;

      const result = [...filtered.slice(0, position), entry, ...filtered.slice(position)];

      // Limit to settings limit
      const limit = this.state.settings.clipboard_history_limit;
      return result.slice(0, limit);
    });
  }

  addDiscoveredPeer(peer: DiscoveredPeer): void {
    this.update('discoveredPeers', (peers) => {
      const existing = peers.findIndex((p) => p.peer_id === peer.peer_id);
      if (existing >= 0) {
        const updated = [...peers];
        updated[existing] = peer;
        return updated;
      }
      return [...peers, peer];
    });
  }

  removeDiscoveredPeer(peerId: string): void {
    this.update('discoveredPeers', (peers) => peers.filter((p) => p.peer_id !== peerId));
  }

  addPairedPeer(peer: PairedPeer): void {
    this.update('pairedPeers', (peers) => {
      if (peers.some((p) => p.peer_id === peer.peer_id)) {
        return peers;
      }
      return [...peers, peer];
    });
  }

  removePairedPeer(peerId: string): void {
    this.update('pairedPeers', (peers) => peers.filter((p) => p.peer_id !== peerId));
    this.update('onlinePeerIds', (ids) => ids.filter((id) => id !== peerId));
    this.update('onlinePeerTypes', (types) => {
      if (!(peerId in types)) return types;
      const next = { ...types };
      delete next[peerId];
      return next;
    });
  }

  updatePeerName(peerId: string, deviceName: string): void {
    // Update in discovered peers
    this.update('discoveredPeers', (peers) =>
      peers.map((p) => (p.peer_id === peerId ? { ...p, device_name: deviceName } : p)),
    );

    // Update in paired peers
    this.update('pairedPeers', (peers) =>
      peers.map((p) => (p.peer_id === peerId ? { ...p, device_name: deviceName } : p)),
    );
  }

  private transferKey(t: Pick<TransferProgress, 'id' | 'device'>): string {
    return `${t.id}:${t.device}`;
  }

  private scheduleTransferRemoval(key: string, status: TransferProgress['status']): void {
    if (status !== 'done' && status !== 'failed') return;
    const delay = status === 'done' ? 3000 : 5000;
    const timerId = setTimeout(() => {
      this.transferTimers.delete(key);
      this.update('transfers', (list) => list.filter((t) => this.transferKey(t) !== key));
    }, delay);
    this.transferTimers.set(key, timerId);
  }

  upsertTransfer(p: TransferProgress): void {
    const key = this.transferKey(p);
    const existingTimer = this.transferTimers.get(key);
    if (existingTimer) {
      clearTimeout(existingTimer);
      this.transferTimers.delete(key);
    }

    if (p.status === 'cancelled') {
      this.update('transfers', (list) => list.filter((t) => this.transferKey(t) !== key));
      return;
    }

    this.update('transfers', (list) => {
      const idx = list.findIndex((t) => this.transferKey(t) === key);
      if (idx >= 0) {
        const updated = [...list];
        updated[idx] = p;
        return updated;
      }
      return [...list, p];
    });

    this.scheduleTransferRemoval(key, p.status);
  }

  setActiveTransfers(list: TransferProgress[]): void {
    for (const timerId of this.transferTimers.values()) {
      clearTimeout(timerId);
    }
    this.transferTimers.clear();

    const active = list.filter((t) => t.status !== 'cancelled');
    const activeKeys = new Set(active.map((t) => this.transferKey(t)));
    const recentFinished = this.state.transfers.filter(
      (t) => (t.status === 'done' || t.status === 'failed') && !activeKeys.has(this.transferKey(t)),
    );
    const next = [...active, ...recentFinished];
    this.set('transfers', next);

    for (const item of next) {
      this.scheduleTransferRemoval(this.transferKey(item), item.status);
    }
  }
}

export const store = new Store();
