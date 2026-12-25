import { listen, UnlistenFn } from '@tauri-apps/api/event';
import type {
  AccessibilityStatus,
  ClipboardBroadcastPayload,
  ClipboardEntry,
  ClipboardSendFailedPayload,
  DiscoveredPeer,
  FileRecipientPickerPayload,
  LegacyPeersMigratedPayload,
  NetworkStatus,
  OnlinePeer,
  PairingCompletePayload,
  PairingFailedPayload,
  PairingPinPayload,
  PairingRequestPayload,
  PeerNameUpdatedPayload,
  TransferProgress,
  UpdateProgressPayload,
  VaultStatus,
} from './types';

/** Payload for clipboard synced while app was in background (Android) */
export interface ClipboardSyncedFromBackgroundPayload {
  content: string;
  fromDevice: string;
}

/** A file from a peer (e.g. a phone screenshot) was saved on this device */
export interface FileReceivedPayload {
  name: string | null;
  path: string;
  from: string;
}

/** Payload for settings changed from system tray */
export interface FileOfferPayload {
  id: string;
  name: string;
  size: number;
  from_device: string;
}

export interface SettingsChangedPayload {
  auto_sync_enabled?: boolean;
}

export type EventHandler<T> = (payload: T) => void;

interface EventListeners {
  networkStatus: EventHandler<NetworkStatus>[];
  peerDiscovered: EventHandler<DiscoveredPeer>[];
  peerLost: EventHandler<string>[];
  peerNameUpdated: EventHandler<PeerNameUpdatedPayload>[];
  onlinePeersChanged: EventHandler<OnlinePeer[]>[];
  pairingRequest: EventHandler<PairingRequestPayload>[];
  pairingPin: EventHandler<PairingPinPayload>[];
  pairingComplete: EventHandler<PairingCompletePayload>[];
  pairingFailed: EventHandler<PairingFailedPayload>[];
  clipboardReceived: EventHandler<ClipboardEntry>[];
  clipboardSent: EventHandler<ClipboardEntry>[];
  clipboardBroadcast: EventHandler<ClipboardBroadcastPayload>[];
  clipboardSendFailed: EventHandler<ClipboardSendFailedPayload>[];
  clipboardSyncedFromBackground: EventHandler<ClipboardSyncedFromBackgroundPayload>[];
  networkError: EventHandler<string>[];
  appMinimizedToTray: EventHandler<void>[];
  vaultStatus: EventHandler<VaultStatus>[];
  settingsChanged: EventHandler<SettingsChangedPayload>[];
  fileReceived: EventHandler<FileReceivedPayload>[];
  fileOffer: EventHandler<FileOfferPayload>[];
  pickFileRecipients: EventHandler<FileRecipientPickerPayload>[];
  fileSendError: EventHandler<string>[];
  transferProgress: EventHandler<TransferProgress>[];
  updateProgress: EventHandler<UpdateProgressPayload>[];
}

class EventManager {
  private listeners: EventListeners = {
    networkStatus: [],
    peerDiscovered: [],
    peerLost: [],
    peerNameUpdated: [],
    onlinePeersChanged: [],
    pairingRequest: [],
    pairingPin: [],
    pairingComplete: [],
    pairingFailed: [],
    clipboardReceived: [],
    clipboardSent: [],
    clipboardBroadcast: [],
    clipboardSendFailed: [],
    clipboardSyncedFromBackground: [],
    networkError: [],
    appMinimizedToTray: [],
    vaultStatus: [],
    settingsChanged: [],
    fileReceived: [],
    fileOffer: [],
    pickFileRecipients: [],
    fileSendError: [],
    transferProgress: [],
    updateProgress: [],
  };

  private unlistenFns: UnlistenFn[] = [];

  async setup(): Promise<void> {
    this.unlistenFns = await Promise.all([
      listen<NetworkStatus>('network-status', (e) => {
        this.listeners.networkStatus.forEach((fn) => fn(e.payload));
      }),
      listen<DiscoveredPeer>('peer-discovered', (e) => {
        this.listeners.peerDiscovered.forEach((fn) => fn(e.payload));
      }),
      listen<string>('peer-lost', (e) => {
        this.listeners.peerLost.forEach((fn) => fn(e.payload));
      }),
      listen<PeerNameUpdatedPayload>('peer-name-updated', (e) => {
        this.listeners.peerNameUpdated.forEach((fn) => fn(e.payload));
      }),
      listen<OnlinePeer[]>('online-peers-changed', (e) => {
        this.listeners.onlinePeersChanged.forEach((fn) => fn(e.payload));
      }),
      listen<PairingRequestPayload>('pairing-request', (e) => {
        this.listeners.pairingRequest.forEach((fn) => fn(e.payload));
      }),
      listen<PairingPinPayload>('pairing-pin', (e) => {
        this.listeners.pairingPin.forEach((fn) => fn(e.payload));
      }),
      listen<PairingCompletePayload>('pairing-complete', (e) => {
        this.listeners.pairingComplete.forEach((fn) => fn(e.payload));
      }),
      listen<PairingFailedPayload>('pairing-failed', (e) => {
        this.listeners.pairingFailed.forEach((fn) => fn(e.payload));
      }),
      listen<ClipboardEntry>('clipboard-received', (e) => {
        this.listeners.clipboardReceived.forEach((fn) => fn(e.payload));
      }),
      listen<ClipboardEntry>('clipboard-sent', (e) => {
        this.listeners.clipboardSent.forEach((fn) => fn(e.payload));
      }),
      listen<ClipboardBroadcastPayload>('clipboard-broadcast', (e) => {
        this.listeners.clipboardBroadcast.forEach((fn) => fn(e.payload));
      }),
      listen<ClipboardSendFailedPayload>('clipboard-send-failed', (e) => {
        this.listeners.clipboardSendFailed.forEach((fn) => fn(e.payload));
      }),
      listen<ClipboardSyncedFromBackgroundPayload>('clipboard-synced-from-background', (e) => {
        this.listeners.clipboardSyncedFromBackground.forEach((fn) => fn(e.payload));
      }),
      listen<string>('network-error', (e) => {
        this.listeners.networkError.forEach((fn) => fn(e.payload));
      }),
      listen('app-minimized-to-tray', () => {
        this.listeners.appMinimizedToTray.forEach((fn) => fn());
      }),
      listen<VaultStatus>('vault-status', (e) => {
        this.listeners.vaultStatus.forEach((fn) => fn(e.payload));
      }),
      listen<SettingsChangedPayload>('settings-changed', (e) => {
        this.listeners.settingsChanged.forEach((fn) => fn(e.payload));
      }),
      listen<FileReceivedPayload>('file-received', (e) => {
        this.listeners.fileReceived.forEach((fn) => fn(e.payload));
      }),
      listen<FileOfferPayload>('file-offer', (e) => {
        this.listeners.fileOffer.forEach((fn) => fn(e.payload));
      }),
      listen<FileRecipientPickerPayload>('pick-file-recipients', (e) => {
        this.listeners.pickFileRecipients.forEach((fn) => fn(e.payload));
      }),
      listen<string>('file-send-error', (e) => {
        this.listeners.fileSendError.forEach((fn) => fn(e.payload));
      }),
      listen<TransferProgress>('transfer-progress', (e) => {
        this.listeners.transferProgress.forEach((fn) => fn(e.payload));
      }),
      listen<UpdateProgressPayload>('update-progress', (e) => {
        this.listeners.updateProgress.forEach((fn) => fn(e.payload));
      }),
    ]);
  }

  cleanup(): void {
    this.unlistenFns.forEach((fn) => fn());
    this.unlistenFns = [];
  }

  on<K extends keyof EventListeners>(event: K, handler: EventListeners[K][number]): () => void {
    (this.listeners[event] as any[]).push(handler);
    return () => {
      const index = (this.listeners[event] as any[]).indexOf(handler);
      if (index > -1) {
        (this.listeners[event] as any[]).splice(index, 1);
      }
    };
  }

  onUpdateProgress(handler: EventHandler<UpdateProgressPayload>): () => void {
    return this.on('updateProgress', handler);
  }
}

export const eventManager = new EventManager();

export function onUpdateProgress(handler: EventHandler<UpdateProgressPayload>): () => void {
  return eventManager.onUpdateProgress(handler);
}

export function onNavigate(callback: (view: string) => void): Promise<UnlistenFn> {
  return listen<string>('navigate', (e) => callback(e.payload));
}

export function onAccessibilityStatus(callback: (status: AccessibilityStatus) => void): Promise<UnlistenFn> {
  return listen<AccessibilityStatus>('accessibility-status', (e) => callback(e.payload));
}

export function onLegacyPeersMigrated(
  callback: (payload: LegacyPeersMigratedPayload) => void,
): Promise<UnlistenFn> {
  return listen<LegacyPeersMigratedPayload>('legacy-peers-migrated', (e) => callback(e.payload));
}
