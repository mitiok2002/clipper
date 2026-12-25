import { store, type Toast, type UpdateState, type View } from './state/store';
import {
  eventManager,
  onAccessibilityStatus,
  onLegacyPeersMigrated,
  onNavigate,
  onUpdateProgress,
  type FileOfferPayload,
} from './api/events';
import * as commands from './api/commands';
import { getVersion } from '@tauri-apps/api/app';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { openUrl } from '@tauri-apps/plugin-opener';
import { icon, type IconName } from './components/icons';
import { $, escapeHtml, formatTime, truncate } from './utils/dom';
import { getErrorMessage } from './utils/error';
import {
  buildGitHubReleaseUrl,
  formatInlineMarkdown,
  formatReleaseDate,
  parseReleaseNotes,
  type ReleaseNoteCategory,
  type ReleaseNoteItem,
} from './utils/releaseNotes';
import {
  formatChangeUnit,
  formatDeviceUnit,
  formatFileGenUnit,
  formatFileUnit,
  formatItemUnit,
  formatMinuteUnit,
  formatPairedUnit,
  getLocale,
  setLanguage,
  t,
} from './i18n';
import { isAndroid, isDesktop, isIOS, isMac, isWindows } from './utils/platform';
import type {
  AppLanguage,
  AppTheme,
  ClipboardEntry,
  DiscoveredPeer,
  DropWindowPosition,
  ImageCompression,
  OnlinePeer,
  PairedPeer,
  PeerConnectionType,
  ScreenLockMode,
  ScreenshotTarget,
  SecretStorageMethod,
  TransferProgress,
  UpdateProgressPayload,
} from './api/types';
import { applyTheme } from './theme';
// ?url suffix prevents race condition where Tauri webview loads before Vite is ready,
// causing "image/svg+xml is not a valid JavaScript MIME type" error on first load
import logoDark from './assets/logo_dark.svg?url';

const DEFAULT_GLOBAL_SHORTCUT = 'CommandOrControl+Shift+D';
const UPDATE_CHECK_STORAGE_KEY = 'clipper_last_update_check';
const UPDATE_CHECK_INTERVAL_MS = 12 * 60 * 60 * 1000;

const MODIFIER_CODES = new Set([
  'MetaLeft',
  'MetaRight',
  'ControlLeft',
  'ControlRight',
  'AltLeft',
  'AltRight',
  'ShiftLeft',
  'ShiftRight',
  'CapsLock',
]);

const CODE_TO_KEY: Record<string, string> = {
  Space: 'Space',
  Backquote: 'Backquote',
  Minus: 'Minus',
  Equal: 'Equal',
  BracketLeft: 'BracketLeft',
  BracketRight: 'BracketRight',
  Semicolon: 'Semicolon',
  Quote: 'Quote',
  Comma: 'Comma',
  Period: 'Period',
  Slash: 'Slash',
  Backslash: 'Backslash',
};

const KEY_DISPLAY_LABELS: Record<string, string> = {
  backquote: '`',
  minus: '-',
  equal: '=',
  bracketleft: '[',
  bracketright: ']',
  semicolon: ';',
  quote: "'",
  comma: ',',
  period: '.',
  slash: '/',
  backslash: '\\',
  space: 'Space',
};

function isSafeImageDataUrl(url?: string): url is string {
  return typeof url === 'string' && /^data:image\/(jpeg|png|webp);base64,[A-Za-z0-9+/=]+$/.test(url);
}

class App {
  private root: HTMLElement;
  private pairingInProgress: boolean = false; // Guard against duplicate pairing operations
  private modalRenderPending: boolean = false; // Debounce modal renders
  private autoLockTimer: ReturnType<typeof setTimeout> | null = null; // Auto-lock timer
  private lastActivityAt: number = Date.now();
  private autoLockInFlight = false;
  private pairingTimeout: ReturnType<typeof setTimeout> | null = null; // Pairing timeout
  private shortcutRecordingCleanup: (() => void) | null = null;
  private lightboxCleanup: (() => void) | null = null;
  private fileRecipientPickerCleanup: (() => void) | null = null;
  private unpairConfirmCleanup: (() => void) | null = null;
  private releaseNotesModalCleanup: (() => void) | null = null;
  private inviteCreateModalCleanup: (() => void) | null = null;
  private inviteJoinModalCleanup: (() => void) | null = null;
  private addDeviceModalCleanup: (() => void) | null = null;
  private copyResetTimers = new WeakMap<HTMLElement, number>();
  private pendingCopyPromote: { oldId: string; contentHash: string; oldTop: number | null; at: number } | null = null;
  private pairingModalCloseTimer: number | null = null;
  private clearHistoryModalCloseTimer: number | null = null;
  private resetModalCloseTimer: number | null = null;
  private resolvedReceivedFilesDir = '';
  private resolvedForRaw: string | null = null;
  private updatePhase: UpdateProgressPayload['phase'] | null = null;

  constructor(rootElement: HTMLElement) {
    this.root = rootElement;
  }

  /**
   * Get user-friendly label for secure storage method.
   */
  private getSecureStorageLabel(method: SecretStorageMethod | null): string {
    switch (method) {
      case 'androidBiometric':
        return t('security.biometric');
      case 'iOSBiometric':
        return t('security.iosBiometric');
      case 'macOSKeychain':
        return t('security.macosKeychain');
      case 'windowsCredentialManager':
        return t('security.windowsHello');
      case 'linuxSecretService':
        return t('security.linuxKeyring');
      default:
        return t('security.secureStorage');
    }
  }

  private hasWindowLock(): boolean {
    return (store.get('settings').screen_lock_mode ?? 'off') !== 'off' || store.get('vaultAuthMethod') !== 'device';
  }

  private getLockScreenMethodLabel(): string {
    const screenLockMode = store.get('settings').screen_lock_mode || 'off';
    const authMethod = store.get('vaultAuthMethod');
    const secretStorageStatus = store.get('secretStorageStatus');

    if (screenLockMode === 'biometric') {
      if (isMac()) return t('security.touchId');
      if (isWindows()) return t('security.windowsHello');
      if (isAndroid()) return t('security.biometric');
      return this.getSecureStorageLabel(secretStorageStatus?.method ?? null);
    }
    if (authMethod === 'device') {
      return t('security.deviceKey');
    }
    return this.getSecureStorageLabel(secretStorageStatus?.method ?? null);
  }

  private async refreshScreenLockInfo(): Promise<void> {
    try {
      const info = await commands.getScreenLockInfo();
      const prevBiometric = store.get('biometricAvailable');
      const prevMode = store.get('settings').screen_lock_mode;
      if (prevBiometric !== info.biometric_available) {
        store.set('biometricAvailable', info.biometric_available);
      }
      if (prevMode !== info.mode) {
        store.update('settings', (s) => ({ ...s, screen_lock_mode: info.mode }));
      }
      if (
        (prevBiometric !== info.biometric_available || prevMode !== info.mode) &&
        store.get('currentView') === 'settings'
      ) {
        this.render();
      }
    } catch {
      // Ignore if command is unavailable
    }
  }

  private resetScreenLockPinPanel(revertSelect: boolean = false): void {
    const panel = document.getElementById('screen-lock-pin-panel');
    const currentWrap = document.getElementById('screen-lock-current-pin-wrap');
    const newWrap = document.getElementById('screen-lock-new-pin-wrap');
    const currentPinInput = document.getElementById('screen-lock-current-pin') as HTMLInputElement | null;
    const newPinInput = document.getElementById('screen-lock-new-pin') as HTMLInputElement | null;
    const confirmPinInput = document.getElementById('screen-lock-confirm-pin') as HTMLInputElement | null;
    const errorEl = document.getElementById('screen-lock-error');

    panel?.classList.add('hidden');
    currentWrap?.classList.add('hidden');
    newWrap?.classList.add('hidden');
    if (currentPinInput) currentPinInput.value = '';
    if (newPinInput) newPinInput.value = '';
    if (confirmPinInput) confirmPinInput.value = '';
    if (errorEl) {
      errorEl.textContent = '';
      errorEl.classList.add('hidden');
    }
    if (revertSelect) {
      const select = document.getElementById('screen-lock-mode-select') as HTMLSelectElement | null;
      if (select) {
        select.value = store.get('settings').screen_lock_mode || 'off';
      }
    }
  }

  async init(): Promise<void> {
    // Fetch app version from Tauri
    try {
      const version = await getVersion();
      store.set('appVersion', version);
    } catch (error) {
      console.error('Failed to get app version:', error);
      store.set('appVersion', 'unknown');
    }

    // Setup event listeners from backend
    await eventManager.setup();
    this.setupEventHandlers();
    if (isDesktop()) {
      await this.setupFileDrop();
    }

    // Check vault status first - determines what data to load
    try {
      const vaultStatus = await commands.getVaultStatus();
      store.set('vaultStatus', vaultStatus);

      // Always load settings (stored in plain JSON, not encrypted vault)
      // This ensures device name is available for the lock screen
      try {
        const settings = await commands.getSettings();
        const normalizedSettings = {
          ...store.get('settings'),
          ...settings,
          language: settings.language || 'system',
          theme: settings.theme || 'system',
          global_shortcut: settings.global_shortcut ?? DEFAULT_GLOBAL_SHORTCUT,
          drop_window_enabled: settings.drop_window_enabled ?? true,
          drop_window_position: settings.drop_window_position || 'edge',
          lan_only: settings.lan_only ?? false,
        };
        store.set('settings', normalizedSettings);
        setLanguage(normalizedSettings.language);
        applyTheme(normalizedSettings.theme);
      } catch (settingsError) {
        console.error('Failed to load settings:', settingsError);
      }

      const screenLockInfo = await commands.getScreenLockInfo().catch(() => null);
      if (screenLockInfo) {
        store.set('biometricAvailable', screenLockInfo.biometric_available);
        store.update('settings', (s) => ({
          ...s,
          screen_lock_mode: screenLockInfo.mode,
        }));
      }

      await this.refreshResolvedReceivedFilesDir();

      // Only load full app data if vault is unlocked
      if (vaultStatus === 'Unlocked') {
        await this.loadInitialData();
      } else {
        // For NotSetup/Locked states, check secure storage availability
        // This determines what auth options to show
        try {
          const secretStorageStatus = await commands.checkSecretStorageAvailability();
          store.set('secretStorageStatus', secretStorageStatus);
        } catch (ssError) {
          console.error('Failed to check secure storage:', ssError);
          // Continue with PIN-only fallback
          store.set('secretStorageStatus', { available: false, method: null, unavailableReason: 'Check failed' });
        }

        // For locked vault, also get the stored auth method for unlock UI
        if (vaultStatus === 'Locked') {
          try {
            const authMethod = await commands.getVaultAuthMethod();
            store.set('vaultAuthMethod', authMethod);
          } catch (authError) {
            console.error('Failed to get vault auth method:', authError);
          }
        }

        // Data will be loaded after unlock/setup via loadDataAfterUnlock()
        store.set('isLoading', false);
      }
    } catch (error) {
      console.error('Failed to check vault status:', error);
      // Fallback: assume not setup if we can't check
      store.set('vaultStatus', 'NotSetup');
      store.set('isLoading', false);
    }

    // Refresh Android accessibility service status before initial render
    await this.refreshAccessibilityStatus();

    // Render UI
    this.render();

    // Setup delegated event listeners (once, on root)
    this.setupDelegatedListeners();

    // Subscribe to state changes
    this.setupStateSubscriptions();

    // Setup auto-lock activity tracking
    this.setupActivityTracking();

    // Silent startup update check after initial load
    this.scheduleStartupUpdateCheck();
  }

  /**
   * Setup event delegation on root element to prevent listener accumulation.
   * This is called once during init, not on every re-render.
   */
  private setupDelegatedListeners(): void {
    // Handle Escape key for declarative modals (Clear History, Reset App, Pairing PIN)
    document.addEventListener('keydown', (e) => {
      if (e.key !== 'Escape') return;
      if (this.shortcutRecordingCleanup) return;
      if (
        document.getElementById('image-preview-lightbox') ||
        document.getElementById('file-recipient-picker-modal') ||
        document.getElementById('unpair-confirm-modal') ||
        document.getElementById('release-notes-modal') ||
        document.getElementById('invite-create-modal') ||
        document.getElementById('invite-join-modal') ||
        document.getElementById('add-device-modal')
      ) {
        return;
      }

      if (store.get('showClearHistoryConfirm')) {
        e.preventDefault();
        store.set('showClearHistoryConfirm', false);
        return;
      }

      if (store.get('showResetConfirmation')) {
        e.preventDefault();
        this.closeResetConfirmation();
        return;
      }

      if (store.get('showPairingModal')) {
        const cancelBtn = document.getElementById('btn-cancel-pairing') as HTMLButtonElement | null;
        const rejectBtn = document.getElementById('btn-reject-pairing') as HTMLButtonElement | null;
        const actionBtn = cancelBtn ?? rejectBtn;
        if (actionBtn && !actionBtn.disabled) {
          e.preventDefault();
          actionBtn.click();
        }
      }
    });

    // Handle all click events via delegation
    this.root.addEventListener('click', async (e) => {
      const target = e.target as HTMLElement;

      // Backdrop click dismiss for declarative modals
      if (target.classList.contains('modal-overlay')) {
        if (target.closest('#clear-history-modal')) {
          store.set('showClearHistoryConfirm', false);
          return;
        }
        if (target.id === 'reset-confirmation-modal') {
          this.closeResetConfirmation();
          return;
        }
      }

      // Navigation
      const navEl = target.closest('[data-nav]');
      if (navEl) {
        const view = navEl.getAttribute('data-nav') as View;
        store.set('currentView', view);
        return;
      }

      // Theme switcher buttons
      const themeBtn = target.closest('[data-theme-mode]') as HTMLButtonElement | null;
      if (themeBtn) {
        const mode = themeBtn.getAttribute('data-theme-mode') as AppTheme | null;
        if (mode === 'system' || mode === 'dark' || mode === 'light') {
          const oldSettings = store.get('settings');
          const previousTheme = oldSettings.theme || 'system';
          applyTheme(mode);
          this.syncThemeSwitcherButtons(mode);
          const settings = { ...oldSettings, theme: mode };
          try {
            await commands.updateSettings(settings);
            store.set('settings', settings);
          } catch (error) {
            applyTheme(previousTheme);
            this.syncThemeSwitcherButtons(previousTheme);
            store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
          }
        }
        return;
      }

      // Sync toggle on Dashboard
      if (target.closest('#dashboard-sync-toggle')) {
        const currentSettings = store.get('settings');
        const newEnabled = !currentSettings.auto_sync_enabled;
        const settings = { ...currentSettings, auto_sync_enabled: newEnabled };
        try {
          await commands.updateSettings(settings);
          store.set('settings', settings);
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
        }
        return;
      }

      // Image thumbnail preview
      const previewEl = target.closest('[data-preview-image]');
      if (previewEl) {
        if (store.get('settings').hide_clipboard_content) {
          return;
        }
        const id = previewEl.getAttribute('data-preview-image');
        const item = store.get('clipboardHistory').find((h) => h.id === id);
        if (item) {
          void this.openImagePreviewModal(item);
        }
        return;
      }

      // Copy buttons with visual feedback animation
      const copyEl = target.closest('[data-copy]');
      if (copyEl) {
        const id = copyEl.getAttribute('data-copy');
        const history = store.get('clipboardHistory');
        const item = history.find((h) => h.id === id);
        if (item) {
          const cardEl = copyEl.closest('.clipboard-item') as HTMLElement | null;
          this.pendingCopyPromote = {
            oldId: item.id,
            contentHash: item.content_hash,
            oldTop: cardEl ? cardEl.getBoundingClientRect().top : null,
            at: Date.now(),
          };
          try {
            await commands.copyHistoryEntry(item.id);
          } catch (error) {
            this.pendingCopyPromote = null;
            store.addToast(getErrorMessage(error), 'error');
            return;
          }

          // Visual feedback: change to checkmark with green tint
          // (if renderClipboardHistory already replaced this card with a promoted copy, skip the detached node)
          const button = copyEl as HTMLElement;
          if (button.isConnected) {
            const existingTimer = this.copyResetTimers.get(button);
            if (existingTimer !== undefined) {
              window.clearTimeout(existingTimer);
            }
            button.innerHTML = icon('check', 16);
            button.classList.add('copied');

            // Revert after 800ms
            const timer = window.setTimeout(() => {
              this.copyResetTimers.delete(button);
              button.innerHTML = icon('copy', 16);
              button.classList.remove('copied');
            }, 800);
            this.copyResetTimers.set(button, timer);
          }
        }
        return;
      }

      // Pair buttons
      const pairEl = target.closest('[data-pair]');
      if (pairEl) {
        const peerId = pairEl.getAttribute('data-pair');
        if (peerId) {
          const peers = store.get('discoveredPeers');
          const peer = peers.find((p) => p.peer_id === peerId);

          store.set('showPairingModal', true);
          store.set('pairingModalMode', 'initiate');
          store.set('activePairingSession', {
            session_id: '',
            peer_id: peerId,
            peer_name: peer?.device_name || null,
            pin: null,
            state: 'Initiated',
            is_initiator: true,
            created_at: new Date().toISOString(),
          });

          try {
            const sessionId = await commands.initiatePairing(peerId);
            store.update('activePairingSession', (s) => (s ? { ...s, session_id: sessionId } : null));
            // Start a 90s timeout — matching backend PAIR_REPLY_TIMEOUT
            if (this.pairingTimeout) clearTimeout(this.pairingTimeout);
            this.pairingTimeout = setTimeout(() => {
              const session = store.get('activePairingSession');
              if (session && session.state === 'Initiated') {
                store.addToast(t('toast.pairingTimeout'), 'error');
                store.set('showPairingModal', false);
                store.set('activePairingSession', null);
                commands.cancelPairing(session.session_id).catch(() => {});
              }
            }, 90000);
          } catch (error) {
            store.addToast(this.formatPairingError(error, 'toast.pairingInitFailed'), 'error');
            store.set('showPairingModal', false);
            store.set('activePairingSession', null);
          }
        }
        return;
      }

      // Add device bottom sheet
      if (target.closest('#btn-add-device')) {
        this.showAddDeviceSheet();
        return;
      }

      // Remote invite pairing buttons
      if (target.closest('#btn-create-invite')) {
        void this.showCreateInviteModal();
        return;
      }

      if (target.closest('#btn-enter-invite')) {
        this.showJoinInviteModal();
        return;
      }

      // Unpair buttons
      const unpairEl = target.closest('[data-unpair]');
      if (unpairEl) {
        const peerId = unpairEl.getAttribute('data-unpair');
        if (peerId) {
          const peer = store.get('pairedPeers').find((p) => p.peer_id === peerId);
          if (peer) {
            this.showUnpairConfirmation(peer, store.get('onlinePeerIds').includes(peerId));
          }
        }
        return;
      }

      // Dismiss toasts
      const dismissEl = target.closest('[data-dismiss-toast]');
      if (dismissEl) {
        const id = dismissEl.getAttribute('data-dismiss-toast');
        if (id) store.removeToast(id);
        return;
      }

      // Cancel active file transfer
      const cancelTransferEl = target.closest('[data-cancel-transfer]') as HTMLButtonElement | null;
      if (cancelTransferEl) {
        const id = cancelTransferEl.getAttribute('data-cancel-transfer');
        if (id) {
          cancelTransferEl.disabled = true;
          try {
            const cancelled = await commands.cancelTransfer(id);
            if (cancelled) {
              for (const existing of store.get('transfers').filter((tr) => tr.id === id)) {
                store.upsertTransfer({ ...existing, status: 'cancelled' });
              }
            } else {
              cancelTransferEl.disabled = false;
            }
          } catch (error) {
            cancelTransferEl.disabled = false;
            store.addToast(getErrorMessage(error), 'error');
          }
        }
        return;
      }

      // Refresh peers button - syncs discovered devices from backend and reconnects paired peers
      if (target.closest('#btn-refresh-peers')) {
        const btn = target.closest('#btn-refresh-peers') as HTMLElement;
        btn.innerHTML = `${icon('loader', 13, 'animate-spin')}<span>${escapeHtml(t('peers.search'))}</span>`;
        btn.classList.add('pointer-events-none');
        try {
          const result = await commands.refreshDiscovery();

          // Atomically replace discovered peers with backend's current state
          store.set('discoveredPeers', result.discovered_peers);
          await this.refreshOnlinePeers();

          if (result.discovered_peers.length > 0) {
            const count = result.discovered_peers.length;
            store.addToast(t('toast.devicesFound', { count, unit: formatDeviceUnit(count) }), 'success');
          } else if (result.paired_count > 0 && result.connections_healthy) {
            store.addToast(t('toast.noNewDevicesConnected', { count: result.paired_count }), 'info');
          } else {
            store.addToast(t('toast.noDevicesFound'), 'info');
          }
        } catch (error) {
          store.addToast(t('toast.refreshFailed', { error: getErrorMessage(error) }), 'error');
        } finally {
          if (btn.isConnected) {
            btn.innerHTML = `${icon('refreshCw', 13)}<span>${escapeHtml(t('peers.search'))}</span>`;
            btn.classList.remove('pointer-events-none');
          }
        }
        return;
      }

      // Clear history buttons - show confirmation modal
      if (target.closest('#btn-clear-history') || target.closest('#btn-clear-all-history')) {
        const historyCount = store.get('clipboardHistory').length;
        if (historyCount === 0) {
          store.addToast(t('toast.historyAlreadyEmpty'), 'info');
          return;
        }
        store.set('showClearHistoryConfirm', true);
        return;
      }

      // Clear history confirmation - confirm button
      if (target.closest('#btn-confirm-clear-history')) {
        try {
          await commands.clearClipboardHistory();
          store.set('clipboardHistory', []);
          store.set('showClearHistoryConfirm', false);
          store.addToast(t('toast.historyCleared'), 'success');
        } catch (error) {
          store.addToast(t('toast.clearHistoryFailed', { error: getErrorMessage(error) }), 'error');
        }
        return;
      }

      // Clear history confirmation - cancel button
      if (target.closest('#btn-cancel-clear-history')) {
        store.set('showClearHistoryConfirm', false);
        return;
      }

      // Toggle clipboard content visibility
      if (target.closest('#btn-toggle-visibility')) {
        const currentSetting = store.get('settings').hide_clipboard_content;
        const settings = { ...store.get('settings'), hide_clipboard_content: !currentSetting };
        try {
          await commands.updateSettings(settings);
          store.set('settings', settings);
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
        }
        return;
      }

      // Pick folder for received files
      if (target.closest('#btn-pick-received-files-dir')) {
        try {
          const picked = await commands.pickReceivedFilesDir();
          if (picked !== null) {
            const oldSettings = store.get('settings');
            const settings = { ...oldSettings, received_files_dir: picked };
            await commands.updateSettings(settings);
            this.resolvedReceivedFilesDir = '';
            this.resolvedForRaw = null;
            store.set('settings', settings);
            await this.refreshResolvedReceivedFilesDir();
            const display = document.getElementById('received-files-display');
            if (display) display.textContent = this.formatReceivedFilesDir(picked);
          }
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
        }
        return;
      }

      // Global shortcut recorder & reset (desktop only)
      if (target.closest('#btn-record-shortcut')) {
        if (this.shortcutRecordingCleanup) {
          this.stopShortcutRecording();
        } else {
          this.startShortcutRecording();
        }
        return;
      }

      if (target.closest('#btn-reset-shortcut')) {
        this.stopShortcutRecording(false);
        await this.saveGlobalShortcut(DEFAULT_GLOBAL_SHORTCUT);
        return;
      }

      // Android Accessibility Settings / App Info buttons
      if (target.closest('#btn-open-accessibility')) {
        try {
          await commands.openAccessibilitySettings();
        } catch (error) {
          store.addToast(getErrorMessage(error), 'error');
        }
        return;
      }

      if (target.closest('#btn-open-app-info')) {
        try {
          await commands.openAppInfoSettings();
        } catch (error) {
          store.addToast(getErrorMessage(error), 'error');
        }
        return;
      }

      // In-app updates
      if (target.closest('#btn-check-update')) {
        void this.runUpdateCheck(false);
        return;
      }

      if (target.closest('#btn-install-update')) {
        void this.runInstallUpdate();
        return;
      }

      if (target.closest('#btn-open-release-notes')) {
        this.showReleaseNotesModal();
        return;
      }

      if (target.closest('#btn-dismiss-update')) {
        store.update('updateState', (s) => ({
          ...s,
          dismissedVersion: s.availableVersion,
        }));
        return;
      }

      // Screen lock PIN panel: Cancel button
      if (target.closest('#btn-screen-lock-cancel')) {
        this.resetScreenLockPinPanel(true);
        return;
      }

      // Screen lock PIN panel: Apply button
      const screenLockApplyBtn = target.closest('#btn-screen-lock-apply') as HTMLButtonElement | null;
      if (screenLockApplyBtn) {
        const select = document.getElementById('screen-lock-mode-select') as HTMLSelectElement | null;
        const oldMode: ScreenLockMode = store.get('settings').screen_lock_mode || 'off';
        const nextMode = (select?.value || oldMode) as ScreenLockMode;
        const currentPinInput = document.getElementById('screen-lock-current-pin') as HTMLInputElement | null;
        const newPinInput = document.getElementById('screen-lock-new-pin') as HTMLInputElement | null;
        const confirmPinInput = document.getElementById('screen-lock-confirm-pin') as HTMLInputElement | null;
        const errorEl = document.getElementById('screen-lock-error');

        const showError = (msg: string, focusEl?: HTMLInputElement | null) => {
          if (errorEl) {
            errorEl.textContent = msg;
            errorEl.classList.remove('hidden');
          }
          focusEl?.focus();
        };

        let currentPin: string | undefined;
        if (oldMode === 'pin') {
          currentPin = currentPinInput?.value || '';
          if (currentPin.length < 4) {
            showError(t('lock.pinMinLength'), currentPinInput);
            return;
          }
          if (currentPin.length > 8) {
            showError(t('onboarding.pinLengthError'), currentPinInput);
            return;
          }
          if (!/^\d+$/.test(currentPin)) {
            showError(t('onboarding.pinDigitsError'), currentPinInput);
            return;
          }
        }

        let newPin: string | undefined;
        if (nextMode === 'pin') {
          newPin = newPinInput?.value || '';
          const confirmPin = confirmPinInput?.value || '';
          if (newPin.length < 4 || newPin.length > 8) {
            showError(t('onboarding.pinLengthError'), newPinInput);
            return;
          }
          if (!/^\d+$/.test(newPin)) {
            showError(t('onboarding.pinDigitsError'), newPinInput);
            return;
          }
          if (newPin !== confirmPin) {
            showError(t('onboarding.pinMismatchError'), confirmPinInput);
            return;
          }
        }

        if (errorEl) {
          errorEl.textContent = '';
          errorEl.classList.add('hidden');
        }

        screenLockApplyBtn.disabled = true;
        if (select) select.disabled = true;
        try {
          const info = await commands.configureScreenLock(nextMode, currentPin, newPin);
          store.set('biometricAvailable', info.biometric_available);
          store.update('settings', (s) => ({ ...s, screen_lock_mode: info.mode }));
          store.addToast(t('settings.screenLock.saved'), 'success');
          this.render();
        } catch (error) {
          screenLockApplyBtn.disabled = false;
          if (select) select.disabled = false;
          showError(getErrorMessage(error), oldMode === 'pin' ? currentPinInput : newPinInput);
        }
        return;
      }

      // Lock vault button (header)
      const lockVaultBtn = target.closest('#btn-lock-vault') as HTMLButtonElement | null;
      if (lockVaultBtn) {
        lockVaultBtn.disabled = true;
        lockVaultBtn.innerHTML = icon('loader', 16, 'animate-spin');
        try {
          await commands.lockVault();
          // vaultStatus will be updated via event, triggering re-render to lock screen
        } catch (error) {
          store.addToast(t('toast.lockVaultFailed', { error: getErrorMessage(error) }), 'error');
          lockVaultBtn.disabled = false;
          lockVaultBtn.innerHTML = icon('lock', 16);
        }
        return;
      }

      // Pairing modal buttons
      const acceptBtn = target.closest('#btn-accept-pairing') as HTMLButtonElement | null;
      if (acceptBtn) {
        const session = store.get('activePairingSession');
        if (session && !acceptBtn.disabled && !this.pairingInProgress) {
          acceptBtn.disabled = true;
          this.pairingInProgress = true;
          acceptBtn.textContent = t('common.accepting');
          try {
            const pin = await commands.respondToPairing(session.session_id, true);
            if (pin) {
              store.update('activePairingSession', (s) => (s ? { ...s, pin, state: 'AwaitingPinConfirmation' } : null));
              store.set('pairingModalMode', 'confirm');
            }
          } catch (error) {
            store.addToast(this.formatPairingError(error, 'toast.acceptPairingFailed'), 'error');
            acceptBtn.disabled = false;
            acceptBtn.textContent = t('common.accept');
          } finally {
            this.pairingInProgress = false;
          }
        }
        return;
      }

      const rejectBtn = target.closest('#btn-reject-pairing') as HTMLButtonElement | null;
      if (rejectBtn) {
        const session = store.get('activePairingSession');
        if (session && !rejectBtn.disabled) {
          rejectBtn.disabled = true;
          try {
            await commands.respondToPairing(session.session_id, false);
          } catch (error) {
            store.addToast(this.formatPairingError(error, 'toast.rejectPairingFailed'), 'error');
          } finally {
            store.set('showPairingModal', false);
            store.set('activePairingSession', null);
          }
        }
        return;
      }

      const confirmBtn = target.closest('#btn-confirm-pin') as HTMLButtonElement | null;
      if (confirmBtn) {
        const session = store.get('activePairingSession');
        if (session && session.pin && !confirmBtn.disabled) {
          confirmBtn.disabled = true;
          confirmBtn.textContent = t('common.confirming');
          try {
            const success = await commands.confirmPairing(session.session_id, session.pin);
            if (!success) {
              store.addToast(t('toast.pinVerifyFailed'), 'error');
              confirmBtn.disabled = false;
              confirmBtn.textContent = t('common.confirm');
            }
          } catch (error) {
            store.addToast(this.formatPairingError(error, 'toast.confirmPairingFailed'), 'error');
            confirmBtn.disabled = false;
            confirmBtn.textContent = t('common.confirm');
          }
        }
        return;
      }

      const cancelBtn = target.closest('#btn-cancel-pairing') as HTMLButtonElement | null;
      if (cancelBtn) {
        if (this.pairingTimeout) clearTimeout(this.pairingTimeout);
        const session = store.get('activePairingSession');
        if (session && !cancelBtn.disabled) {
          cancelBtn.disabled = true;
          await commands.cancelPairing(session.session_id);
        }
        store.set('showPairingModal', false);
        store.set('activePairingSession', null);
        return;
      }

      // Lock screen: Unlock button
      const unlockBtn = target.closest('#btn-unlock') as HTMLButtonElement | null;
      if (unlockBtn) {
        const pinInput = document.getElementById('lock-pin-input') as HTMLInputElement | null;
        const errorEl = document.getElementById('lock-error');
        const pin = pinInput?.value || '';

        if (pin.length < 4) {
          if (errorEl) {
            errorEl.textContent = t('lock.pinMinLength');
            errorEl.classList.remove('hidden');
          }
          return;
        }

        unlockBtn.disabled = true;
        unlockBtn.innerHTML = `${icon('loader', 18, 'animate-spin')}<span>${t('lock.unlocking')}</span>`;

        try {
          await commands.unlockVault(pin);
          // Status will be updated via vault-status event
        } catch (error) {
          if (errorEl) {
            errorEl.textContent = getErrorMessage(error);
            errorEl.classList.remove('hidden');
          }
          unlockBtn.disabled = false;
          unlockBtn.innerHTML = `${icon('unlock', 18)}<span>${t('lock.unlock')}</span>`;
          if (pinInput) {
            pinInput.value = '';
            pinInput.focus();
          }
        }
        return;
      }

      // Lock screen: Unlock with Secure Storage button
      const unlockSecureBtn = target.closest('#btn-unlock-secure') as HTMLButtonElement | null;
      if (unlockSecureBtn) {
        const errorEl = document.getElementById('lock-error');
        const methodLabel = this.getLockScreenMethodLabel();

        unlockSecureBtn.disabled = true;
        unlockSecureBtn.innerHTML = `${icon('loader', 18, 'animate-spin')}<span>${t('lock.unlocking')}</span>`;

        try {
          // unlockVault() auto-detects auth method - no PIN needed for secure storage
          await commands.unlockVault();
          // Vault status will be updated via event, triggering re-render to main app
        } catch (error) {
          const errorMessage = getErrorMessage(error);

          // Map backend errors to user-friendly messages
          let displayMessage = errorMessage;
          if (errorMessage.toLowerCase().includes('cancel')) {
            displayMessage = t('lock.authCancelled');
          } else if (errorMessage.toLowerCase().includes('not found')) {
            displayMessage = t('lock.keyNotFound');
          }

          if (errorEl) {
            errorEl.textContent = displayMessage;
            errorEl.classList.remove('hidden');
          }
          unlockSecureBtn.disabled = false;
          unlockSecureBtn.innerHTML = `${icon('shield', 18)}<span>${t('lock.unlockWith', { method: escapeHtml(methodLabel) })}</span>`;
        }
        return;
      }

      // Lock screen: Forgot PIN button - show reset confirmation
      if (target.closest('#btn-forgot-pin')) {
        store.set('showResetConfirmation', true);
        return;
      }

      // Migration screen: Reset & Upgrade button
      const migrationResetBtn = target.closest('#btn-migration-reset') as HTMLButtonElement | null;
      if (migrationResetBtn) {
        migrationResetBtn.disabled = true;
        migrationResetBtn.innerHTML = `${icon('loader', 18, 'animate-spin')}<span>${t('migration.resetting')}</span>`;

        try {
          await commands.resetVault();
          // Vault status becomes NotSetup, triggering re-render to onboarding
          store.addToast(t('toast.vaultReset'), 'info');
        } catch (error) {
          store.addToast(t('toast.resetVaultFailed', { error: getErrorMessage(error) }), 'error');
          migrationResetBtn.disabled = false;
          migrationResetBtn.innerHTML = `${icon('refreshCw', 18)}<span>${t('migration.resetAndUpgrade')}</span>`;
        }
        return;
      }

      // Reset confirmation: Cancel button
      if (target.closest('#btn-reset-cancel')) {
        this.closeResetConfirmation();
        return;
      }

      // Reset confirmation: Confirm button
      const resetConfirmBtn = target.closest('#btn-reset-confirm') as HTMLButtonElement | null;
      if (resetConfirmBtn) {
        const resetInput = document.getElementById('reset-confirmation-input') as HTMLInputElement | null;
        const errorEl = document.getElementById('reset-error');
        const inputValue = resetInput?.value.trim() || '';

        if (inputValue.toUpperCase() !== 'RESET') {
          if (errorEl) {
            errorEl.textContent = t('reset.errorRequired');
            errorEl.classList.remove('hidden');
          }
          return;
        }

        // Disable button and show loading
        resetConfirmBtn.disabled = true;
        resetConfirmBtn.innerHTML = `${icon('loader', 18, 'animate-spin')}<span>${t('migration.resetting')}</span>`;

        try {
          await commands.resetVault();
          store.set('showResetConfirmation', false);
          store.set('vaultStatus', 'NotSetup');
          store.set('onboardingStep', 'device-name');
          store.addToast(t('toast.vaultReset'), 'info');
        } catch (error) {
          if (errorEl) {
            errorEl.textContent = getErrorMessage(error);
            errorEl.classList.remove('hidden');
          }
          resetConfirmBtn.disabled = false;
          resetConfirmBtn.innerHTML = `${icon('trash', 18)}<span>${t('reset.confirm')}</span>`;
        }
        return;
      }

      // Onboarding: Step 1 - Continue from device name
      const step1ContinueBtn = target.closest('#btn-onboarding-step1-continue') as HTMLButtonElement | null;
      if (step1ContinueBtn) {
        const deviceNameInput = document.getElementById('onboarding-device-name') as HTMLInputElement | null;
        const errorEl = document.getElementById('onboarding-step1-error');
        const deviceName = deviceNameInput?.value.trim() || '';

        if (deviceName.length < 1) {
          if (errorEl) {
            errorEl.textContent = t('onboarding.deviceNameRequired');
            errorEl.classList.remove('hidden');
          }
          return;
        }

        store.set('onboardingDeviceName', deviceName);

        // No PIN: the key goes to the system keychain / Android Keystore and the
        // device's own lock protects it. A PIN is only the fallback when that fails.
        step1ContinueBtn.disabled = true;
        try {
          await commands.setupVaultWithDeviceKey(deviceName);
          store.set('vaultAuthMethod', 'device');
          store.set('onboardingStep', null);
          store.set('onboardingDeviceName', '');
          return;
        } catch (error) {
          console.error('Setup without PIN failed, falling back to a PIN:', error);
          step1ContinueBtn.disabled = false;
        }

        // Determine next step based on platform and secure storage availability
        const secretStorageStatus = store.get('secretStorageStatus');
        if (isDesktop()) {
          // Desktop: always go to PIN setup (SecureStorageWithPin or PIN-only)
          // No auth choice on desktop - we always want the PIN requirement
          store.set('onboardingStep', 'pin-setup');
        } else if (secretStorageStatus?.available) {
          // Mobile with biometrics: show auth choice
          store.set('onboardingStep', 'auth-choice');
        } else {
          // Mobile without biometrics: go to PIN setup
          store.set('onboardingStep', 'pin-setup');
        }
        this.render();
        return;
      }

      // Onboarding: Auth Choice - Secure Storage selected
      const authSecureBtn = target.closest('#btn-auth-secure-storage') as HTMLButtonElement | null;
      if (authSecureBtn) {
        const deviceName = store.get('onboardingDeviceName');
        const errorEl = document.getElementById('onboarding-auth-error');

        // Disable button and show loading
        authSecureBtn.disabled = true;
        authSecureBtn.style.opacity = '0.5';

        try {
          await commands.setupVaultWithSecureStorage(deviceName);

          // Set auth method so lock screen knows what to show
          store.set('vaultAuthMethod', 'secure_storage');

          // Reset onboarding state
          store.set('onboardingStep', null);
          store.set('onboardingDeviceName', '');
          store.addToast(t('toast.vaultCreated'), 'success');
          // Vault status will be updated via event
        } catch (error) {
          if (errorEl) {
            errorEl.textContent = getErrorMessage(error);
            errorEl.classList.remove('hidden');
          }
          authSecureBtn.disabled = false;
          authSecureBtn.style.opacity = '1';
        }
        return;
      }

      // Onboarding: Auth Choice - PIN selected
      if (target.closest('#btn-auth-pin')) {
        store.set('onboardingStep', 'pin-setup');
        this.render();
        return;
      }

      // Onboarding: Auth Choice - Back button
      if (target.closest('#btn-onboarding-auth-back')) {
        store.set('onboardingStep', 'device-name');
        this.render();
        return;
      }

      // Onboarding: PIN Setup - Back button
      if (target.closest('#btn-onboarding-step2-back')) {
        const secretStorageStatus = store.get('secretStorageStatus');
        if (secretStorageStatus?.available) {
          store.set('onboardingStep', 'auth-choice');
        } else {
          store.set('onboardingStep', 'device-name');
        }
        this.render();
        return;
      }

      // Onboarding: Step 2 - Complete setup
      const completeSetupBtn = target.closest('#btn-onboarding-complete') as HTMLButtonElement | null;
      if (completeSetupBtn) {
        const pinInput = document.getElementById('onboarding-pin') as HTMLInputElement | null;
        const confirmInput = document.getElementById('onboarding-pin-confirm') as HTMLInputElement | null;
        const errorEl = document.getElementById('onboarding-step3-error');

        const pin = pinInput?.value || '';
        const confirmPin = confirmInput?.value || '';

        // Validate PIN length
        if (pin.length < 4 || pin.length > 8) {
          if (errorEl) {
            errorEl.textContent = t('onboarding.pinLengthError');
            errorEl.classList.remove('hidden');
          }
          return;
        }

        // Validate PIN is numeric
        if (!/^\d+$/.test(pin)) {
          if (errorEl) {
            errorEl.textContent = t('onboarding.pinDigitsError');
            errorEl.classList.remove('hidden');
          }
          return;
        }

        // Validate PIN confirmation matches
        if (pin !== confirmPin) {
          if (errorEl) {
            errorEl.textContent = t('onboarding.pinMismatchError');
            errorEl.classList.remove('hidden');
          }
          return;
        }

        // Disable button and show loading
        completeSetupBtn.disabled = true;
        completeSetupBtn.innerHTML = `${icon('loader', 18, 'animate-spin')}<span>${t('onboarding.settingUp')}</span>`;

        try {
          const deviceName = store.get('onboardingDeviceName');
          const secretStorageStatus = store.get('secretStorageStatus');

          // Desktop with keychain: use SecureStorageWithPin for true 2FA
          // Mobile or no keychain: use PIN-only
          if (isDesktop() && secretStorageStatus?.available) {
            await commands.setupVaultWithSecureStorageAndPin(deviceName, pin);
            store.set('vaultAuthMethod', 'secure_storage_with_pin');
          } else {
            await commands.setupVaultWithPin(deviceName, pin);
            store.set('vaultAuthMethod', 'pin');
          }

          // Reset onboarding state
          store.set('onboardingStep', null);
          store.set('onboardingDeviceName', '');

          // Vault status will be updated via event, triggering re-render
          store.addToast(t('toast.vaultCreated'), 'success');
        } catch (error) {
          if (errorEl) {
            errorEl.textContent = getErrorMessage(error);
            errorEl.classList.remove('hidden');
          }
          completeSetupBtn.disabled = false;
          completeSetupBtn.innerHTML = `${icon('check', 18)}<span>${t('onboarding.completeSetup')}</span>`;
        }
        return;
      }
    });

    // Handle keydown events for PIN input (Enter to submit)
    this.root.addEventListener('keydown', (e) => {
      const target = e.target as HTMLElement;
      if (target.id === 'lock-pin-input' && e.key === 'Enter') {
        e.preventDefault();
        const unlockBtn = document.getElementById('btn-unlock') as HTMLButtonElement | null;
        unlockBtn?.click();
      }
      if (
        (target.id === 'screen-lock-current-pin' ||
          target.id === 'screen-lock-new-pin' ||
          target.id === 'screen-lock-confirm-pin') &&
        e.key === 'Enter'
      ) {
        e.preventDefault();
        const applyBtn = document.getElementById('btn-screen-lock-apply') as HTMLButtonElement | null;
        applyBtn?.click();
      }
    });

    // Handle change events for settings (needs separate listener due to event type)
    this.root.addEventListener('change', async (e) => {
      const target = e.target as HTMLInputElement | HTMLSelectElement;

      // Interface language select
      if (target.id === 'language-select') {
        const value = (target as HTMLSelectElement).value as AppLanguage;
        const oldSettings = store.get('settings');
        const settings = { ...oldSettings, language: value };
        try {
          await commands.updateSettings(settings);
          setLanguage(value);
          store.set('settings', settings);
          this.render();
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
          (target as HTMLSelectElement).value = oldSettings.language || 'system';
        }
        return;
      }

      // Screen lock mode select
      if (target.id === 'screen-lock-mode-select') {
        const select = target as HTMLSelectElement;
        const oldMode: ScreenLockMode = store.get('settings').screen_lock_mode || 'off';
        const nextMode = select.value as ScreenLockMode;

        this.resetScreenLockPinPanel(false);

        if (nextMode === oldMode) {
          return;
        }

        if (oldMode !== 'pin' && nextMode !== 'pin') {
          select.disabled = true;
          try {
            const info = await commands.configureScreenLock(nextMode);
            store.set('biometricAvailable', info.biometric_available);
            store.update('settings', (s) => ({ ...s, screen_lock_mode: info.mode }));
            store.addToast(t('settings.screenLock.saved'), 'success');
            this.render();
          } catch (error) {
            select.value = oldMode;
            select.disabled = false;
            store.addToast(getErrorMessage(error), 'error');
          }
          return;
        }

        const panel = document.getElementById('screen-lock-pin-panel');
        const currentWrap = document.getElementById('screen-lock-current-pin-wrap');
        const newWrap = document.getElementById('screen-lock-new-pin-wrap');
        const currentPinInput = document.getElementById('screen-lock-current-pin') as HTMLInputElement | null;
        const newPinInput = document.getElementById('screen-lock-new-pin') as HTMLInputElement | null;

        panel?.classList.remove('hidden');
        currentWrap?.classList.toggle('hidden', oldMode !== 'pin');
        newWrap?.classList.toggle('hidden', nextMode !== 'pin');

        if (oldMode === 'pin') {
          currentPinInput?.focus();
        } else {
          newPinInput?.focus();
        }
        return;
      }

      // Auto-lock timer select
      if (target.id === 'auto-lock-select') {
        const value = parseInt((target as HTMLSelectElement).value, 10);
        const oldSettings = store.get('settings');
        const settings = { ...oldSettings, auto_lock_minutes: value };
        try {
          await commands.updateSettings(settings);
          store.set('settings', settings);
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
          (target as HTMLSelectElement).value = String(oldSettings.auto_lock_minutes);
        }
        return;
      }

      if (target.id === 'remember-unlock-toggle') {
        const checked = (target as HTMLInputElement).checked;
        const oldSettings = store.get('settings');
        const settings = { ...oldSettings, remember_unlock: checked };
        try {
          await commands.updateSettings(settings);
          store.set('settings', settings);
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
          (target as HTMLInputElement).checked = oldSettings.remember_unlock;
        }
        return;
      }

      // History limit select
      if (target.id === 'history-limit-select') {
        const value = parseInt((target as HTMLSelectElement).value, 10);
        const oldSettings = store.get('settings');
        const settings = { ...oldSettings, clipboard_history_limit: value };
        try {
          await commands.updateSettings(settings);
          store.set('settings', settings);
          if (value < oldSettings.clipboard_history_limit) {
            try {
              const history = await commands.getClipboardHistory();
              store.set('clipboardHistory', history);
            } catch {
              // Non-fatal UI refresh failure after setting was already saved
            }
          }
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
          (target as HTMLSelectElement).value = String(oldSettings.clipboard_history_limit);
        }
        return;
      }

      // Sync filter toggles (Clipper)
      if (
        target.id === 'skip-sensitive-toggle' ||
        target.id === 'sync-clear-toggle' ||
        target.id === 'sync-images-toggle'
      ) {
        const checked = (target as HTMLInputElement).checked;
        const key =
          target.id === 'skip-sensitive-toggle'
            ? 'skip_sensitive_content'
            : target.id === 'sync-clear-toggle'
              ? 'sync_clipboard_clear'
              : 'sync_images';
        const settings = { ...store.get('settings'), [key]: checked };
        try {
          await commands.updateSettings(settings);
          store.set('settings', settings);
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
          (target as HTMLInputElement).checked = !checked;
        }
        return;
      }

      if (target.id === 'send-screenshots-toggle' || target.id === 'screenshots-folder-select') {
        const oldSettings = store.get('settings');
        const settings =
          target.id === 'send-screenshots-toggle'
            ? { ...oldSettings, send_new_screenshots: (target as HTMLInputElement).checked }
            : { ...oldSettings, screenshots_folder: (target as HTMLSelectElement).value };
        if (target.id === 'send-screenshots-toggle') {
          document.getElementById('screenshot-options')?.classList.toggle('hidden', !settings.send_new_screenshots);
        } else {
          const folderDisplay = document.getElementById('screenshots-folder-display');
          if (folderDisplay) {
            folderDisplay.textContent = settings.screenshots_folder || 'Pictures/Screenshots/';
          }
        }
        try {
          await commands.updateSettings(settings);
          store.set('settings', settings);
          // Turning it on may ask for photo access; the folder list follows the grant.
          if (settings.send_new_screenshots) {
            [1500, 5000].forEach((ms) => setTimeout(() => void this.refreshMediaFolders(), ms));
          }
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
          if (target.id === 'send-screenshots-toggle') {
            (target as HTMLInputElement).checked = oldSettings.send_new_screenshots;
            document
              .getElementById('screenshot-options')
              ?.classList.toggle('hidden', !oldSettings.send_new_screenshots);
          } else {
            (target as HTMLSelectElement).value = oldSettings.screenshots_folder;
            const folderDisplay = document.getElementById('screenshots-folder-display');
            if (folderDisplay) {
              folderDisplay.textContent = oldSettings.screenshots_folder || 'Pictures/Screenshots/';
            }
          }
        }
        return;
      }

      if (target.id === 'screenshot-target-select') {
        const select = target as HTMLSelectElement;
        const oldSettings = store.get('settings');
        const settings = { ...oldSettings, screenshot_target: select.value as ScreenshotTarget };
        try {
          await commands.updateSettings(settings);
          store.set('settings', settings);
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
          select.value = oldSettings.screenshot_target || 'clipboard';
        }
        return;
      }

      if (target.id === 'accept-files-toggle') {
        const checked = (target as HTMLInputElement).checked;
        const settings = { ...store.get('settings'), accept_files: checked };
        document.getElementById('received-files-row')?.classList.toggle('hidden', !checked);
        try {
          await commands.updateSettings(settings);
          store.set('settings', settings);
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
          (target as HTMLInputElement).checked = !checked;
          document.getElementById('received-files-row')?.classList.toggle('hidden', checked);
        }
        return;
      }

      if (target.id === 'drop-window-toggle') {
        const checked = (target as HTMLInputElement).checked;
        const oldSettings = store.get('settings');
        const settings = { ...oldSettings, drop_window_enabled: checked };
        document.getElementById('drop-window-position-option')?.classList.toggle('hidden', !checked);
        try {
          await commands.updateSettings(settings);
          store.set('settings', settings);
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
          (target as HTMLInputElement).checked = oldSettings.drop_window_enabled;
          document
            .getElementById('drop-window-position-option')
            ?.classList.toggle('hidden', !oldSettings.drop_window_enabled);
        }
        return;
      }

      if (target.id === 'drop-window-position-select') {
        const select = target as HTMLSelectElement;
        const value = select.value as DropWindowPosition;
        const oldSettings = store.get('settings');
        const settings = { ...oldSettings, drop_window_position: value };
        try {
          await commands.updateSettings(settings);
          store.set('settings', settings);
          if (settings.drop_window_enabled) {
            void commands.showDropWindow(true).catch(() => {});
          }
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
          select.value = oldSettings.drop_window_position || 'edge';
        }
        return;
      }

      if (target.id === 'image-compression-select') {
        const select = target as HTMLSelectElement;
        const oldSettings = store.get('settings');
        const settings = { ...oldSettings, image_compression: select.value as ImageCompression };
        try {
          await commands.updateSettings(settings);
          store.set('settings', settings);
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
          select.value = oldSettings.image_compression;
        }
        return;
      }

      if (target.id === 'ignored-apps-input') {
        const ignoredApps = (e.target as HTMLTextAreaElement).value
          .split(/[\n,]/)
          .map((s) => s.trim())
          .filter((s) => s.length > 0);
        const settings = { ...store.get('settings'), ignored_apps: ignoredApps };
        try {
          await commands.updateSettings(settings);
          store.set('settings', settings);
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
        }
        return;
      }

      // Keep history toggle (direct: checked = keep_history)
      if (target.id === 'keep-history-toggle') {
        const checked = (target as HTMLInputElement).checked;
        const settings = { ...store.get('settings'), keep_history: checked };
        try {
          await commands.updateSettings(settings);
          store.set('settings', settings);
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
          (target as HTMLInputElement).checked = !checked;
        }
        return;
      }

      // Keep history images toggle
      if (target.id === 'keep-history-images-toggle') {
        const checked = (target as HTMLInputElement).checked;
        const settings = { ...store.get('settings'), keep_history_images: checked };
        try {
          await commands.updateSettings(settings);
          store.set('settings', settings);
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
          (target as HTMLInputElement).checked = !checked;
        }
        return;
      }

      // Local network only toggle
      if (target.id === 'lan-only-toggle') {
        const checked = (target as HTMLInputElement).checked;
        const oldSettings = store.get('settings');
        const settings = { ...oldSettings, lan_only: checked };
        try {
          await commands.updateSettings(settings);
          store.set('settings', settings);
        } catch (error) {
          store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
          (target as HTMLInputElement).checked = Boolean(oldSettings.lan_only);
        }
        return;
      }

      // Autostart toggle (desktop only - launch at login)
      if (target.id === 'autostart-toggle') {
        const checked = (target as HTMLInputElement).checked;
        try {
          const { setAutostart } = await import('./api/autostart');
          await setAutostart(checked);
        } catch (error) {
          store.addToast(t('toast.autostartFailed', { error: getErrorMessage(error) }), 'error');
          (target as HTMLInputElement).checked = !checked;
        }
        return;
      }
    });

    // Handle blur events for device name input
    this.root.addEventListener(
      'blur',
      async (e) => {
        const target = e.target as HTMLInputElement;
        if (target.id === 'device-name-input') {
          const value = target.value.trim();
          if (value) {
            const settings = { ...store.get('settings'), device_name: value };
            try {
              await commands.updateSettings(settings);
              store.set('settings', settings);
            } catch (error) {
              store.addToast(t('toast.deviceNameFailed', { error: getErrorMessage(error) }), 'error');
            }
          }
        }
      },
      true,
    ); // Use capture to ensure we get the event

    this.setupBottomSheetSwipe();
  }

  private setupBottomSheetSwipe(): void {
    const mobileQuery = window.matchMedia('(max-width: 540px)');

    let active: {
      mode: 'touch' | 'mouse';
      overlay: HTMLElement;
      content: HTMLElement;
      startX: number;
      startY: number;
      lastY: number;
      locked: boolean;
      samples: Array<{ y: number; t: number }>;
    } | null = null;

    const interactiveSelector = 'input, textarea, select, button, a, label';

    const getTargetElement = (target: EventTarget | null): HTMLElement | null => {
      if (target instanceof HTMLElement) return target;
      if (target instanceof Node) return target.parentElement;
      return null;
    };

    const hasScrolledAncestor = (target: HTMLElement, boundary: HTMLElement): boolean => {
      let node: HTMLElement | null = target;
      while (node) {
        if (node.scrollHeight > node.clientHeight + 1 && node.scrollTop > 0) {
          return true;
        }
        if (node === boundary) break;
        node = node.parentElement;
      }
      return false;
    };

    const beginDrag = (mode: 'touch' | 'mouse', target: HTMLElement | null, x: number, y: number): boolean => {
      if (active || !mobileQuery.matches || !target) return false;
      if (mode === 'mouse' && target.closest(interactiveSelector)) return false;
      const content = target.closest('.modal-content') as HTMLElement | null;
      if (!content) return false;
      const overlay = content.closest('.modal-overlay.modal-open:not(.modal-closing)') as HTMLElement | null;
      if (!overlay) return false;
      if (mode === 'touch' && hasScrolledAncestor(target, content)) return false;

      active = {
        mode,
        overlay,
        content,
        startX: x,
        startY: y,
        lastY: y,
        locked: false,
        samples: [{ y, t: performance.now() }],
      };
      return true;
    };

    const moveDrag = (mode: 'touch' | 'mouse', x: number, y: number, e: Event): void => {
      if (!active || active.mode !== mode) return;
      if (!active.overlay.isConnected || !active.content.isConnected) {
        active = null;
        return;
      }

      const dx = x - active.startX;
      const dy = y - active.startY;

      if (!active.locked) {
        if (dy < -6 || (Math.abs(dx) > 6 && Math.abs(dx) >= Math.abs(dy))) {
          active = null;
          return;
        }
        if (dy > 6 && Math.abs(dy) > Math.abs(dx)) {
          active.locked = true;
          active.overlay.setAttribute('data-swiping', '');
        } else {
          return;
        }
      }

      if (e.cancelable) {
        e.preventDefault();
      }

      active.lastY = y;
      const now = performance.now();
      active.samples.push({ y, t: now });
      while (active.samples.length > 1 && now - active.samples[0].t > 100) {
        active.samples.shift();
      }

      const sheetHeight = active.content.offsetHeight || 300;
      if (dy >= 0) {
        active.content.style.transform = `translateY(${dy}px)`;
        active.overlay.style.opacity = String(Math.max(0.15, 1 - dy / Math.max(240, sheetHeight)));
      } else {
        const damped = Math.max(-18, dy * 0.15);
        active.content.style.transform = `translateY(${damped}px)`;
        active.overlay.style.opacity = '';
      }
    };

    const snapBack = (overlay: HTMLElement, content: HTMLElement): void => {
      void content.offsetHeight;
      content.style.transform = '';
      overlay.style.opacity = '';
    };

    const endDrag = (mode: 'touch' | 'mouse', cancelled = false): void => {
      if (!active || active.mode !== mode) return;
      const current = active;
      active = null;

      const { overlay, content, locked, startY, lastY, samples } = current;
      if (!locked) return;

      overlay.removeAttribute('data-swiping');
      if (!overlay.isConnected || !content.isConnected) return;

      const dy = lastY - startY;
      const now = performance.now();
      while (samples.length > 1 && now - samples[0].t > 120) {
        samples.shift();
      }
      let vy = 0;
      if (samples.length >= 2) {
        const first = samples[0];
        const last = samples[samples.length - 1];
        vy = (last.y - first.y) / Math.max(1, last.t - first.t);
      }

      const sheetHeight = content.offsetHeight || 300;
      const shouldDismiss = !cancelled && (dy > Math.max(80, sheetHeight * 0.28) || (dy > 24 && vy > 0.35));

      if (!shouldDismiss) {
        snapBack(overlay, content);
        return;
      }

      let dismissed = false;
      if (overlay.id === 'file-recipient-picker-modal') {
        if (this.fileRecipientPickerCleanup) {
          this.fileRecipientPickerCleanup();
          dismissed = true;
        }
      } else if (overlay.id === 'unpair-confirm-modal') {
        if (this.unpairConfirmCleanup) {
          this.unpairConfirmCleanup();
          dismissed = true;
        }
      } else if (overlay.id === 'release-notes-modal') {
        if (this.releaseNotesModalCleanup) {
          this.releaseNotesModalCleanup();
          dismissed = true;
        }
      } else if (overlay.id === 'invite-create-modal') {
        if (this.inviteCreateModalCleanup) {
          this.inviteCreateModalCleanup();
          dismissed = true;
        }
      } else if (overlay.id === 'invite-join-modal') {
        if (overlay.dataset.submitting !== 'true' && this.inviteJoinModalCleanup) {
          this.inviteJoinModalCleanup();
          dismissed = true;
        }
      } else if (overlay.id === 'add-device-modal') {
        if (this.addDeviceModalCleanup) {
          this.addDeviceModalCleanup();
          dismissed = true;
        }
      } else if (overlay.id === 'reset-confirmation-modal') {
        this.closeResetConfirmation();
        dismissed = true;
      } else if (overlay.closest('#clear-history-modal')) {
        store.set('showClearHistoryConfirm', false);
        dismissed = true;
      } else if (overlay.closest('#pairing-modal')) {
        const actionBtn =
          overlay.querySelector<HTMLButtonElement>('#btn-cancel-pairing') ??
          overlay.querySelector<HTMLButtonElement>('#btn-reject-pairing');
        if (actionBtn && !actionBtn.disabled) {
          overlay.classList.add('modal-closing');
          overlay.classList.remove('modal-open');
          actionBtn.click();
          dismissed = true;
        }
      }

      if (dismissed) {
        void content.offsetHeight;
        requestAnimationFrame(() => {
          content.style.transform = '';
          overlay.style.opacity = '';
        });
      } else {
        snapBack(overlay, content);
      }
    };

    document.addEventListener(
      'touchstart',
      (e) => {
        if (e.touches.length !== 1) return;
        const touch = e.touches[0];
        beginDrag('touch', getTargetElement(e.target), touch.clientX, touch.clientY);
      },
      { passive: true },
    );

    document.addEventListener(
      'touchmove',
      (e) => {
        if (!active || active.mode !== 'touch') return;
        if (e.touches.length !== 1) {
          endDrag('touch', true);
          return;
        }
        const touch = e.touches[0];
        moveDrag('touch', touch.clientX, touch.clientY, e);
      },
      { passive: false },
    );

    document.addEventListener('touchend', () => endDrag('touch', false), { passive: true });
    document.addEventListener('touchcancel', () => endDrag('touch', true), { passive: true });

    document.addEventListener('mousedown', (e) => {
      if (e.button !== 0) return;
      beginDrag('mouse', getTargetElement(e.target), e.clientX, e.clientY);
    });

    document.addEventListener('mousemove', (e) => {
      if (!active || active.mode !== 'mouse') return;
      moveDrag('mouse', e.clientX, e.clientY, e);
    });

    document.addEventListener('mouseup', () => endDrag('mouse', false));
  }

  private setupEventHandlers(): void {
    eventManager.on('networkStatus', (status) => {
      store.set('networkStatus', status);
    });

    eventManager.on('peerDiscovered', (peer) => {
      store.addDiscoveredPeer(peer);
    });

    eventManager.on('peerLost', (peerId) => {
      store.removeDiscoveredPeer(peerId);
    });

    eventManager.on('peerNameUpdated', (payload) => {
      store.updatePeerName(payload.peerId, payload.deviceName);
    });

    eventManager.on('onlinePeersChanged', (peers) => {
      this.setOnlinePeers(peers);
    });

    eventManager.on('clipboardReceived', (entry) => {
      store.addClipboardEntry(entry);
      store.addToast(t('toast.clipboardReceived', { device: entry.origin_device_name }), 'success');
    });

    eventManager.on('clipboardSent', (entry) => {
      store.addClipboardEntry(entry);
    });

    eventManager.on('fileOffer', (offer) => showFileOffer(offer));
    commands
      .getFileOffers()
      .then((offers) => offers.forEach(showFileOffer))
      .catch(() => {});

    eventManager.on('pickFileRecipients', (payload) => {
      this.showFileRecipientPicker(payload.paths, payload.peers);
    });

    eventManager.on('fileSendError', (msg) => {
      store.addToast(msg === 'No paired devices are online right now' ? t('drop.noOnlineDevices') : msg, 'error', 4000);
    });

    eventManager.on('fileReceived', (payload) => {
      store.addToast(
        t('toast.fileSaved', { name: payload.name ?? t('common.file'), device: payload.from }),
        'success',
        4000,
      );
    });

    eventManager.on('transferProgress', (progress) => {
      store.upsertTransfer(progress);
    });

    eventManager.on('pairingRequest', (payload) => {
      store.set('showPairingModal', true);
      store.set('pairingModalMode', 'respond');
      store.set('activePairingSession', {
        session_id: payload.sessionId,
        peer_id: payload.peerId,
        peer_name: payload.deviceName,
        pin: null,
        state: 'Initiated',
        is_initiator: false,
        created_at: new Date().toISOString(),
      });
    });

    eventManager.on('pairingPin', (payload) => {
      if (this.pairingTimeout) clearTimeout(this.pairingTimeout);
      store.update('activePairingSession', (session) =>
        session
          ? {
              ...session,
              pin: payload.pin,
              peer_name: payload.peerDeviceName,
              state: 'AwaitingPinConfirmation',
            }
          : null,
      );
      store.set('pairingModalMode', 'confirm');
    });

    eventManager.on('pairingComplete', (payload) => {
      if (this.pairingTimeout) clearTimeout(this.pairingTimeout);
      this.inviteCreateModalCleanup?.();
      store.set('showPairingModal', false);
      store.set('activePairingSession', null);
      store.addToast(t('toast.pairedWith', { device: payload.deviceName }), 'success');
      // Remove the newly paired peer from discovered list immediately
      store.removeDiscoveredPeer(payload.peerId);
      // Reload both lists to ensure consistency
      this.loadPairedPeers();
    });

    eventManager.on('pairingFailed', (payload) => {
      if (this.pairingTimeout) clearTimeout(this.pairingTimeout);
      store.addToast(this.formatPairingError(payload.error, 'toast.pairingFailed'), 'error', 5000);
      store.set('showPairingModal', false);
      store.set('activePairingSession', null);
    });

    eventManager.on('networkError', (error) => {
      store.addToast(t('toast.networkError', { error: getErrorMessage(error) }), 'error');
    });

    eventManager.on('clipboardSendFailed', (payload) => {
      store.addToast(t('toast.copyNotSynced', { reason: payload.reason }), 'error');
    });

    // Handle app minimized to tray (desktop only)
    eventManager.on('appMinimizedToTray', () => {
      store.set('isWindowVisible', false);
      store.set('isMinimizedToTray', true);
    });

    // Handle clipboard synced from background (Android only)
    eventManager.on('clipboardSyncedFromBackground', (payload) => {
      store.addToast(t('clipboard.syncedFrom', { device: payload.fromDevice }), 'success');
    });

    // Handle vault status changes - load data when unlocked
    eventManager.on('vaultStatus', async (status) => {
      const previousStatus = store.get('vaultStatus');
      store.set('vaultStatus', status);

      // If transitioning to Unlocked, load app data
      if (status === 'Unlocked' && previousStatus !== 'Unlocked') {
        await this.loadDataAfterUnlock();
      }
    });

    // Handle settings changes from system tray
    eventManager.on('settingsChanged', (payload) => {
      if (payload.auto_sync_enabled !== undefined) {
        const settings = { ...store.get('settings'), auto_sync_enabled: payload.auto_sync_enabled };
        store.set('settings', settings);
      }
    });

    // Handle navigation requests from system tray
    void onNavigate((view) => {
      const targetView: View | null =
        view === 'dashboard' || view === 'peers' || view === 'settings'
          ? view
          : view === 'open_settings' || view === 'update_available'
            ? 'settings'
            : null;
      if (targetView && store.get('vaultStatus') === 'Unlocked') {
        store.set('currentView', targetView);
      }
    }).catch(console.error);

    // Handle Android accessibility service status updates from backend
    void onAccessibilityStatus((status) => {
      store.set('accessibilityStatus', status);
    }).catch(console.error);

    // Handle one-time legacy peer migration notice
    void onLegacyPeersMigrated(({ count }) => {
      if (count > 0) {
        void this.loadPairedPeers();
        store.addToast(t('toast.legacyPeersMigrated'), 'info', 8000);
      }
    }).catch(console.error);
  }

  /**
   * Load app data after vault unlock or setup completion.
   * Called when vaultStatus transitions to 'Unlocked'.
   *
   * Also processes any pending shared content that was received
   * via Android share intent while the vault was locked.
   */
  private async loadDataAfterUnlock(): Promise<void> {
    store.set('isLoading', true);
    try {
      await this.loadInitialData();

      // Process any pending share intent content (Android "share with" feature)
      await this.processPendingShare();

      // Only show "Data loaded" toast if there was no pending share
      // (pendingShare toast is more informative)
      if (!store.get('pendingShare')) {
        store.addToast(t('toast.dataLoaded'), 'success');
      }
    } catch (error) {
      console.error('Failed to load data after unlock:', error);
      store.addToast(t('toast.loadPartialFailed'), 'error');
      store.set('isLoading', false);
    }
  }

  /**
   * Process any pending shared content from Android share intent.
   * This is called after vault unlock to handle content that arrived while locked.
   */
  private async processPendingShare(): Promise<void> {
    const pendingShare = store.get('pendingShare');
    if (!pendingShare) return;

    console.log('Processing pending share after vault unlock');

    try {
      store.addToast(t('share.sharing'), 'info');

      const result = await commands.handleSharedContent(pendingShare);

      // Clear the pending share on success
      store.set('pendingShare', null);

      // Format message from DTO and determine toast type
      const message = commands.formatShareResultMessage(result);
      const toastType = result.success ? 'success' : 'info';
      store.addToast(message, toastType);
    } catch (error) {
      console.error('Failed to process pending share:', error);

      const errorMessage = String(error);

      // Only clear pending share for permanent errors (no peers configured)
      // For transient errors (network issues), keep it for potential retry
      if (errorMessage.includes('NoPeersAvailable')) {
        store.set('pendingShare', null);
        store.addToast(t('share.noPeers'), 'error');
      } else {
        // Keep pendingShare for potential retry, but notify user
        store.addToast(t('share.failedRetry'), 'error');
      }
    }
  }

  private async loadInitialData(): Promise<void> {
    try {
      const [
        deviceInfo,
        settings,
        pairedPeers,
        discoveredPeers,
        onlinePeers,
        clipboardHistory,
        screenLockInfo,
        activeTransfers,
      ] = await Promise.all([
        commands.getDeviceInfo(),
        commands.getSettings(),
        commands.getPairedPeers(),
        commands.getDiscoveredPeers(),
        commands.getOnlinePeers().catch(() => [] as OnlinePeer[]),
        commands.getClipboardHistory(),
        commands.getScreenLockInfo().catch(() => null),
        commands.getActiveTransfers().catch(() => [] as TransferProgress[]),
        this.refreshAccessibilityStatus(),
      ]);

      if (screenLockInfo) {
        store.set('biometricAvailable', screenLockInfo.biometric_available);
      }

      const normalizedSettings = {
        ...store.get('settings'),
        ...settings,
        language: settings.language || 'system',
        theme: settings.theme || 'system',
        screen_lock_mode: screenLockInfo?.mode ?? settings.screen_lock_mode ?? 'off',
        global_shortcut: settings.global_shortcut ?? DEFAULT_GLOBAL_SHORTCUT,
        drop_window_enabled: settings.drop_window_enabled ?? true,
        drop_window_position: settings.drop_window_position || 'edge',
        lan_only: settings.lan_only ?? false,
      };
      store.set('deviceInfo', deviceInfo);
      store.set('settings', normalizedSettings);
      applyTheme(normalizedSettings.theme);
      if (setLanguage(normalizedSettings.language)) {
        this.render();
      }
      store.set('vaultAuthMethod', await commands.getVaultAuthMethod().catch(() => null));
      store.set('pairedPeers', pairedPeers);
      store.set('discoveredPeers', discoveredPeers);
      this.setOnlinePeers(onlinePeers);
      store.set('clipboardHistory', clipboardHistory);
      store.setActiveTransfers(activeTransfers);
      void this.refreshResolvedReceivedFilesDir();
      void this.syncPendingPairingRequest();
    } catch (error) {
      console.error('Failed to load initial data:', error);
      store.addToast(t('toast.loadDataFailed'), 'error');
    } finally {
      store.set('isLoading', false);
    }
  }

  private formatPairingError(
    error: unknown,
    fallbackKey:
      | 'toast.pairingInitFailed'
      | 'toast.acceptPairingFailed'
      | 'toast.rejectPairingFailed'
      | 'toast.confirmPairingFailed'
      | 'toast.pairingFailed',
  ): string {
    const raw = error instanceof Error ? error.message : typeof error === 'string' ? error : '';
    const msg = getErrorMessage(error);
    return raw && msg !== raw ? msg : t(fallbackKey, { error: msg });
  }

  private async syncPendingPairingRequest(): Promise<void> {
    if (store.get('vaultStatus') !== 'Unlocked' || store.get('showPairingModal')) {
      return;
    }
    try {
      const sessions = await commands.getPairingSessions();
      const timeOf = (ts: string) => Date.parse(ts) || 0;
      const incoming = sessions
        .filter((s) => !s.is_initiator && (s.state === 'Initiated' || s.state === 'AwaitingPinConfirmation'))
        .sort((a, b) => timeOf(b.created_at) - timeOf(a.created_at))[0];
      if (!incoming || store.get('vaultStatus') !== 'Unlocked' || store.get('showPairingModal')) {
        return;
      }
      store.set('activePairingSession', incoming);
      store.set('pairingModalMode', incoming.state === 'AwaitingPinConfirmation' ? 'confirm' : 'respond');
      store.set('showPairingModal', true);
    } catch {
      // Non-fatal background sync
    }
  }

  private setOnlinePeers(peers: OnlinePeer[]): void {
    const ids: string[] = [];
    const types: Record<string, PeerConnectionType> = {};
    for (const peer of peers) {
      ids.push(peer.peerId);
      if (peer.connectionType === 'lan' || peer.connectionType === 'p2p' || peer.connectionType === 'relay') {
        types[peer.peerId] = peer.connectionType;
      }
    }
    const prevTypes = store.get('onlinePeerTypes');
    const prevKeys = Object.keys(prevTypes);
    const nextKeys = Object.keys(types);
    const typesChanged = prevKeys.length !== nextKeys.length || nextKeys.some((k) => prevTypes[k] !== types[k]);
    const prevIds = store.get('onlinePeerIds');
    const idsChanged = prevIds.length !== ids.length || ids.some((id, idx) => prevIds[idx] !== id);

    if (typesChanged) {
      store.set('onlinePeerTypes', types);
    }
    if (idsChanged) {
      store.set('onlinePeerIds', ids);
    }
  }

  private async refreshOnlinePeers(): Promise<void> {
    try {
      const peers = await commands.getOnlinePeers();
      this.setOnlinePeers(peers);
    } catch {
      // Non-fatal
    }
  }

  private async loadPairedPeers(): Promise<void> {
    const peers = await commands.getPairedPeers();
    store.set('pairedPeers', peers);
    void this.refreshOnlinePeers();
  }

  private async refreshAccessibilityStatus(): Promise<void> {
    if (!isAndroid()) return;
    try {
      const status = await commands.getAccessibilityStatus();
      const prev = store.get('accessibilityStatus');
      if (
        prev.applicable !== status.applicable ||
        prev.enabled !== status.enabled ||
        prev.sideloaded !== status.sideloaded
      ) {
        store.set('accessibilityStatus', status);
      }
    } catch (error) {
      console.error('Failed to get accessibility status:', error);
    }
  }

  private setupStateSubscriptions(): void {
    store.subscribe('currentView', (view) => {
      if (view === 'peers') {
        void this.refreshOnlinePeers();
      } else if (view === 'settings') {
        void this.refreshScreenLockInfo();
        void this.refreshResolvedReceivedFilesDir();
      }
      this.render();
    });
    store.subscribe('discoveredPeers', () => this.renderPeersList());
    store.subscribe('pairedPeers', () => this.renderPeersList());
    store.subscribe('onlinePeerIds', () => this.renderPeersList());
    store.subscribe('onlinePeerTypes', () => this.renderPeersList());
    store.subscribe('clipboardHistory', () => this.renderClipboardHistory());
    store.subscribe('transfers', () => this.renderActiveTransfers());
    store.subscribe('updateState', () => this.updateUpdateUI());
    store.subscribe('toasts', () => this.renderToasts());
    store.subscribe('showPairingModal', () => this.renderPairingModal());
    store.subscribe('pairingModalMode', () => this.renderPairingModal());
    store.subscribe('activePairingSession', () => this.renderPairingModal());
    store.subscribe('showClearHistoryConfirm', () => this.updateClearHistoryModal());
    store.subscribe('isLoading', () => this.render());
    store.subscribe('vaultStatus', () => this.render());
    store.subscribe('onboardingStep', () => this.render());
    store.subscribe('showResetConfirmation', () => this.render());
    // Targeted settings updates - only update what actually depends on settings
    store.subscribe('settings', () => this.handleSettingsChange());
    store.subscribe('accessibilityStatus', () => {
      const view = store.get('currentView');
      if (store.get('vaultStatus') === 'Unlocked' && (view === 'dashboard' || view === 'settings')) {
        this.render();
      }
    });
  }

  /**
   * Handle settings changes with targeted updates instead of full re-render.
   * Only updates the specific UI elements that depend on settings.
   */
  private handleSettingsChange(): void {
    const view = store.get('currentView');
    const settings = store.get('settings');
    const activeTheme = settings.theme || 'system';

    applyTheme(activeTheme);
    this.syncThemeSwitcherButtons(activeTheme);

    if (setLanguage(settings.language || 'system')) {
      this.render();
      void this.refreshResolvedReceivedFilesDir();
      return;
    }

    void this.refreshResolvedReceivedFilesDir();

    if (view === 'dashboard') {
      // Update the sync toggle card appearance
      const syncToggle = $('#dashboard-sync-toggle');
      if (syncToggle) {
        const syncEnabled = settings.auto_sync_enabled;
        const iconContainer = syncToggle.querySelector('div > div:first-child') as HTMLElement;
        if (iconContainer) {
          iconContainer.className = syncEnabled ? 'icon-container-teal' : 'icon-container-orange';
          // Safe: icon() returns controlled SVG from Lucide library, not user input
          iconContainer.innerHTML = icon(syncEnabled ? 'refreshCw' : 'wifiOff', 18);
        }
        const statusText = syncToggle.querySelector('p.text-xs');
        if (statusText) {
          statusText.textContent = syncEnabled ? t('common.on') : t('common.off');
        }
      }

      // Update visibility toggle button appearance
      const visibilityBtn = $('#btn-toggle-visibility') as HTMLElement;
      if (visibilityBtn) {
        const hideContent = settings.hide_clipboard_content;
        visibilityBtn.className = `flex items-center gap-1 px-2 py-1 rounded-md text-xs font-medium transition-colors ${hideContent ? 'bg-teal-500/15 text-teal-400 border border-teal-500/30' : 'bg-white/5 text-white/50 border border-white/10 hover:bg-white/10 hover:text-white/70'}`;
        // Safe: icon() returns controlled SVG from Lucide library, not user input
        visibilityBtn.innerHTML = `${icon(hideContent ? 'eye' : 'eyeOff', 12)}<span>${hideContent ? t('dashboard.hidden') : t('dashboard.visible')}</span>`;
        visibilityBtn.title = hideContent ? t('dashboard.showContent') : t('dashboard.hideContent');
      }

      // Update clipboard items content visibility (without re-rendering entire list)
      this.updateClipboardContentVisibility();
    } else if (view === 'settings') {
      const screenshotTargetSelect = document.getElementById('screenshot-target-select') as HTMLSelectElement | null;
      if (screenshotTargetSelect) {
        screenshotTargetSelect.value = settings.screenshot_target || 'clipboard';
      }
      const screenshotsFolderDisplay = document.getElementById('screenshots-folder-display');
      if (screenshotsFolderDisplay) {
        screenshotsFolderDisplay.textContent = settings.screenshots_folder || 'Pictures/Screenshots/';
      }
      const screenshotsFolderSelect = document.getElementById('screenshots-folder-select') as HTMLSelectElement | null;
      if (screenshotsFolderSelect && settings.screenshots_folder) {
        screenshotsFolderSelect.value = settings.screenshots_folder;
      }
      document.getElementById('screenshot-options')?.classList.toggle('hidden', !settings.send_new_screenshots);
      document.getElementById('received-files-row')?.classList.toggle('hidden', !settings.accept_files);
      document.getElementById('drop-window-position-option')?.classList.toggle('hidden', !settings.drop_window_enabled);
      const dropWindowPosSelect = document.getElementById('drop-window-position-select') as HTMLSelectElement | null;
      if (dropWindowPosSelect) {
        dropWindowPosSelect.value = settings.drop_window_position || 'edge';
      }
      document.getElementById('keep-history-images-option')?.classList.toggle('hidden', !settings.keep_history);
      const receivedFilesDisplay = document.getElementById('received-files-display');
      if (receivedFilesDisplay) {
        receivedFilesDisplay.textContent = this.formatReceivedFilesDir(settings.received_files_dir ?? '');
      }
      const screenLockSelect = document.getElementById('screen-lock-mode-select') as HTMLSelectElement | null;
      const screenLockPanel = document.getElementById('screen-lock-pin-panel');
      if (screenLockSelect && (!screenLockPanel || screenLockPanel.classList.contains('hidden'))) {
        screenLockSelect.value = settings.screen_lock_mode || 'off';
      }
      const lanOnlyToggle = document.getElementById('lan-only-toggle') as HTMLInputElement | null;
      if (lanOnlyToggle) {
        lanOnlyToggle.checked = Boolean(settings.lan_only);
      }
      this.syncShortcutUI(settings.global_shortcut ?? DEFAULT_GLOBAL_SHORTCUT);
    }
  }

  /**
   * Post-render setup for dynamic DOM state.
   */
  private postRender(): void {
    if (document.getElementById('screenshots-folder-select')) {
      void this.refreshMediaFolders();
    }

    // Initialize autostart toggle state (desktop only)
    const autostartToggle = document.getElementById('autostart-toggle') as HTMLInputElement | null;
    if (autostartToggle) {
      import('./api/autostart')
        .then(({ getAutostart }) => getAutostart())
        .then((enabled) => {
          autostartToggle.checked = enabled;
        })
        .catch(console.error);
    }
  }

  /**
   * Update clipboard item content visibility without full re-render.
   */
  private updateClipboardContentVisibility(): void {
    const hideContent = store.get('settings').hide_clipboard_content;
    if (hideContent) {
      this.lightboxCleanup?.();
    }
    const history = store.get('clipboardHistory');
    const container = $('#clipboard-history-list');

    if (!container) return;

    const items = container.querySelectorAll('.clipboard-item');
    items.forEach((item, index) => {
      const entry = history[index];
      if (!entry) return;

      const isImage = !!entry.content_type;
      const hasThumb = isImage && isSafeImageDataUrl(entry.thumbnail);
      const contentEl = item.querySelector('p.text-sm');
      if (contentEl) {
        if (hideContent) {
          contentEl.textContent = '••••••••••••••••';
        } else if (hasThumb) {
          contentEl.textContent = entry.content;
        } else if (isImage) {
          contentEl.textContent = `🖼 ${entry.content}`;
        } else {
          contentEl.textContent = truncate(entry.content, 120);
        }
        contentEl.classList.toggle('select-none', hideContent);
        contentEl.classList.toggle('font-mono', hideContent);
      }

      const thumbImg = item.querySelector('.clipboard-thumb');
      if (thumbImg) {
        thumbImg.classList.toggle('clipboard-thumb-hidden', hideContent);
      }

      const thumbMask = item.querySelector('.clipboard-thumb-mask');
      if (thumbMask) {
        thumbMask.classList.toggle('hidden', !hideContent);
      }
    });
  }

  private syncThemeSwitcherButtons(activeTheme: AppTheme): void {
    document.querySelectorAll<HTMLButtonElement>('[data-theme-mode]').forEach((btn) => {
      const isActive = btn.getAttribute('data-theme-mode') === activeTheme;
      btn.classList.toggle('active', isActive);
      btn.setAttribute('aria-checked', String(isActive));
    });
  }

  private renderThemeSwitcher(activeTheme: AppTheme): string {
    const options: Array<{ mode: AppTheme; iconName: IconName; label: string }> = [
      { mode: 'system', iconName: isDesktop() ? 'monitor' : 'smartphone', label: t('theme.system') },
      { mode: 'dark', iconName: 'moon', label: t('theme.dark') },
      { mode: 'light', iconName: 'sun', label: t('theme.light') },
    ];
    return `
      <div class="theme-switcher" role="radiogroup">
        ${options
          .map((opt) => {
            const active = activeTheme === opt.mode;
            return `<button type="button" data-theme-mode="${opt.mode}" role="radio" aria-checked="${active}" class="theme-switcher-btn${active ? ' active' : ''}" title="${opt.label}" aria-label="${opt.label}">${icon(opt.iconName, 14)}</button>`;
          })
          .join('')}
      </div>
    `;
  }

  private async dispatchSendFiles(paths: string[], peerIds?: string[]): Promise<void> {
    const count = paths.length;
    store.addToast(
      count === 1 ? t('drop.sendingSingle') : t('drop.sendingMultiple', { count, unit: formatFileGenUnit(count) }),
      'info',
    );
    try {
      const sent = await commands.sendFiles(paths, peerIds);
      store.addToast(
        sent === count
          ? t('drop.sentAll', { count: sent, unit: formatFileUnit(sent) })
          : t('drop.sentPartial', { sent, total: count, unit: formatFileGenUnit(count) }),
        sent === count ? 'success' : 'error',
      );
    } catch (error) {
      const msg = getErrorMessage(error);
      store.addToast(msg === 'No paired devices are online right now' ? t('drop.noOnlineDevices') : msg, 'error', 5000);
    }
  }

  private showFileRecipientPicker(paths: string[], peers: OnlinePeer[]): void {
    this.fileRecipientPickerCleanup?.();
    document.getElementById('file-recipient-picker-modal')?.remove();

    if (peers.length === 0) {
      store.addToast(t('drop.noOnlineDevices'), 'error', 4000);
      return;
    }
    if (paths.length === 0) return;

    const subtitle =
      paths.length === 1
        ? t('drop.chooseDevicesSubtitleSingle', {
            name:
              paths[0]
                .split(/[/\\]/)
                .filter((p) => p.length > 0)
                .pop() || paths[0],
          })
        : t('drop.chooseDevicesSubtitleMultiple', {
            count: paths.length,
            unit: formatFileGenUnit(paths.length),
          });

    const modal = document.createElement('div');
    modal.id = 'file-recipient-picker-modal';
    modal.className = 'fixed inset-0 modal-overlay flex items-center justify-center z-50 p-4';
    modal.setAttribute('role', 'dialog');
    modal.setAttribute('aria-modal', 'true');
    modal.setAttribute('aria-labelledby', 'file-recipient-picker-title');

    modal.innerHTML = `
      <div class="modal-content p-5 max-w-sm w-full">
        <div class="flex items-center gap-3 mb-4">
          <div class="icon-container-teal shrink-0">
            ${icon('upload', 18)}
          </div>
          <div class="min-w-0 flex-1">
            <h3 id="file-recipient-picker-title" class="text-base font-semibold text-white font-display">${escapeHtml(t('drop.chooseDevicesTitle'))}</h3>
            <p class="text-xs text-white/50 truncate" title="${escapeHtml(subtitle)}">${escapeHtml(subtitle)}</p>
          </div>
        </div>
        <div class="space-y-2 max-h-60 overflow-y-auto overscroll-y-contain mb-3">
          ${peers
            .map(
              (peer) => `
            <label class="flex items-center gap-3 p-3 rounded-xl bg-white/5 border border-white/10 cursor-pointer hover:bg-white/10 transition-colors">
              <input type="checkbox" class="checkbox" data-picker-peer value="${escapeHtml(peer.peerId)}" checked />
              <span class="w-2 h-2 rounded-full bg-green-400 shrink-0"></span>
              <span class="text-sm font-medium text-white truncate flex-1">${escapeHtml(peer.deviceName)}</span>
            </label>
          `,
            )
            .join('')}
        </div>
        <p id="file-recipient-picker-hint" class="text-xs text-amber-400 mb-3 hidden">${escapeHtml(t('drop.selectAtLeastOne'))}</p>
        <div class="flex gap-3">
          <button type="button" id="btn-file-picker-cancel" class="btn-secondary flex-1 py-2.5">${escapeHtml(t('common.cancel'))}</button>
          <button type="button" id="btn-file-picker-send" class="btn-primary flex-1 py-2.5 disabled:opacity-45 disabled:cursor-not-allowed disabled:transform-none">${escapeHtml(t('drop.sendToCount', { count: peers.length }))}</button>
        </div>
      </div>
    `;

    const checkboxes = Array.from(modal.querySelectorAll<HTMLInputElement>('input[data-picker-peer]'));
    const cancelBtn = modal.querySelector<HTMLButtonElement>('#btn-file-picker-cancel');
    const sendBtn = modal.querySelector<HTMLButtonElement>('#btn-file-picker-send');
    const hintEl = modal.querySelector<HTMLElement>('#file-recipient-picker-hint');

    const getSelectedPeerIds = (): string[] => checkboxes.filter((cb) => cb.checked).map((cb) => cb.value);

    const syncState = () => {
      const selectedCount = getSelectedPeerIds().length;
      if (sendBtn) {
        sendBtn.textContent = t('drop.sendToCount', { count: selectedCount });
        sendBtn.disabled = selectedCount === 0;
      }
      if (hintEl) {
        hintEl.classList.toggle('hidden', selectedCount > 0);
      }
    };

    let closed = false;
    const close = () => {
      if (closed) return;
      closed = true;
      document.removeEventListener('keydown', onKeyDown);
      modal.classList.add('modal-closing');
      modal.classList.remove('modal-open');
      window.setTimeout(() => modal.remove(), 180);
      if (this.fileRecipientPickerCleanup === close) {
        this.fileRecipientPickerCleanup = null;
      }
    };

    const submit = () => {
      if (closed) return;
      const selectedPeerIds = getSelectedPeerIds();
      if (selectedPeerIds.length === 0) return;
      close();
      void this.dispatchSendFiles(paths, selectedPeerIds);
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        close();
      } else if (e.key === 'Enter') {
        if (document.activeElement === cancelBtn) return;
        if (getSelectedPeerIds().length > 0) {
          e.preventDefault();
          submit();
        }
      }
    };

    this.fileRecipientPickerCleanup = close;
    document.addEventListener('keydown', onKeyDown);

    checkboxes.forEach((cb) => cb.addEventListener('change', syncState));
    cancelBtn?.addEventListener('click', close);
    sendBtn?.addEventListener('click', submit);
    modal.addEventListener('click', (e) => {
      if (e.target === modal) {
        close();
      }
    });

    document.body.appendChild(modal);
    requestAnimationFrame(() => {
      if (!closed) modal.classList.add('modal-open');
    });
    sendBtn?.focus();
  }

  private async copyTextToClipboard(text: string): Promise<boolean> {
    if (navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
      try {
        await navigator.clipboard.writeText(text);
        return true;
      } catch {
        // Fallback below for restricted WebViews
      }
    }
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.setAttribute('readonly', '');
    ta.style.position = 'fixed';
    ta.style.top = '-9999px';
    ta.style.left = '-9999px';
    document.body.appendChild(ta);
    ta.select();
    let ok = false;
    try {
      ok = document.execCommand('copy');
    } catch {
      ok = false;
    }
    ta.remove();
    return ok;
  }

  private showAddDeviceSheet(): void {
    this.addDeviceModalCleanup?.();
    document.getElementById('add-device-modal')?.remove();

    const modal = document.createElement('div');
    modal.id = 'add-device-modal';
    modal.className = 'fixed inset-0 modal-overlay flex items-center justify-center z-50 p-4';
    modal.setAttribute('role', 'dialog');
    modal.setAttribute('aria-modal', 'true');
    modal.setAttribute('aria-labelledby', 'add-device-title');

    modal.innerHTML = `
      <div class="modal-content p-5 max-w-sm w-full">
        <div class="flex items-center justify-between gap-3 mb-4">
          <h3 id="add-device-title" class="text-base font-semibold text-white font-display truncate">${escapeHtml(t('peers.addDeviceTitle'))}</h3>
          <button
            type="button"
            id="btn-add-device-close"
            class="lightbox-close-icon shrink-0"
            title="${escapeHtml(t('clipboard.closePreview'))}"
            aria-label="${escapeHtml(t('clipboard.closePreview'))}"
          >${icon('x', 16)}</button>
        </div>
        <div class="space-y-2.5">
          <button type="button" id="btn-sheet-create-invite" class="card card-interactive w-full p-3 flex items-center gap-3 text-left cursor-pointer">
            <div class="icon-container-teal shrink-0">
              ${icon('qrCode', 16)}
            </div>
            <div class="min-w-0 flex-1">
              <p class="text-sm font-medium text-white truncate">${escapeHtml(t('peers.createCode'))}</p>
              <p class="text-xs text-white/45 truncate">${escapeHtml(t('peers.createCodeHint'))}</p>
            </div>
            ${icon('chevronRight', 15, 'text-white/30 shrink-0')}
          </button>
          <button type="button" id="btn-sheet-enter-invite" class="card card-interactive w-full p-3 flex items-center gap-3 text-left cursor-pointer">
            <div class="icon-container-orange shrink-0">
              ${icon('key', 16)}
            </div>
            <div class="min-w-0 flex-1">
              <p class="text-sm font-medium text-white truncate">${escapeHtml(t('peers.enterCode'))}</p>
              <p class="text-xs text-white/45 truncate">${escapeHtml(t('peers.enterCodeHint'))}</p>
            </div>
            ${icon('chevronRight', 15, 'text-white/30 shrink-0')}
          </button>
        </div>
      </div>
    `;

    let closed = false;
    const close = (immediate = false) => {
      if (closed) return;
      closed = true;
      document.removeEventListener('keydown', onKeyDown);
      if (this.addDeviceModalCleanup === cleanup) {
        this.addDeviceModalCleanup = null;
      }
      if (immediate) {
        modal.remove();
        return;
      }
      modal.classList.add('modal-closing');
      modal.classList.remove('modal-open');
      window.setTimeout(() => modal.remove(), 180);
    };
    const cleanup = () => close(false);

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        close(false);
      }
    };

    this.addDeviceModalCleanup = cleanup;
    document.addEventListener('keydown', onKeyDown);

    modal.addEventListener('click', (e) => {
      if (e.target === modal) {
        close(false);
        return;
      }
      const target = e.target as HTMLElement;
      if (target.closest('#btn-add-device-close')) {
        close(false);
        return;
      }
      if (target.closest('#btn-sheet-create-invite')) {
        close(true);
        void this.showCreateInviteModal();
        return;
      }
      if (target.closest('#btn-sheet-enter-invite')) {
        close(true);
        this.showJoinInviteModal();
      }
    });

    document.body.appendChild(modal);
    requestAnimationFrame(() => {
      if (!closed) modal.classList.add('modal-open');
    });
    modal.querySelector<HTMLButtonElement>('#btn-add-device-close')?.focus();
  }

  private async showCreateInviteModal(): Promise<void> {
    this.inviteCreateModalCleanup?.();
    this.inviteJoinModalCleanup?.();
    document.getElementById('invite-create-modal')?.remove();

    const modal = document.createElement('div');
    modal.id = 'invite-create-modal';
    modal.className = 'fixed inset-0 modal-overlay flex items-center justify-center z-50 p-4';
    modal.setAttribute('role', 'dialog');
    modal.setAttribute('aria-modal', 'true');
    modal.setAttribute('aria-labelledby', 'invite-create-title');

    modal.innerHTML = `
      <div class="modal-content p-5 max-w-sm w-full">
        <div class="flex items-center justify-between gap-3 mb-4">
          <div class="flex items-center gap-3 min-w-0">
            <div class="icon-container-teal shrink-0">
              ${icon('link', 18)}
            </div>
            <div class="min-w-0">
              <h3 id="invite-create-title" class="text-base font-semibold text-white font-display truncate">${escapeHtml(t('invite.title'))}</h3>
              <p class="text-xs text-white/50">${escapeHtml(t('invite.createSubtitle'))}</p>
            </div>
          </div>
          <button
            type="button"
            id="btn-invite-create-close"
            class="lightbox-close-icon shrink-0"
            title="${escapeHtml(t('clipboard.closePreview'))}"
            aria-label="${escapeHtml(t('clipboard.closePreview'))}"
          >${icon('x', 16)}</button>
        </div>
        <div id="invite-create-body" class="py-5 text-center">
          <div class="inline-flex items-center justify-center text-teal-400 mb-2">
            ${icon('loader', 24, 'animate-spin')}
          </div>
          <p class="text-xs text-white/50">${escapeHtml(t('invite.creating'))}</p>
        </div>
      </div>
    `;

    let closed = false;
    let copyResetTimer: number | null = null;

    const close = () => {
      if (closed) return;
      closed = true;
      if (copyResetTimer !== null) {
        window.clearTimeout(copyResetTimer);
        copyResetTimer = null;
      }
      document.removeEventListener('keydown', onKeyDown);
      modal.classList.add('modal-closing');
      modal.classList.remove('modal-open');
      window.setTimeout(() => modal.remove(), 180);
      if (this.inviteCreateModalCleanup === close) {
        this.inviteCreateModalCleanup = null;
      }
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        close();
      }
    };

    this.inviteCreateModalCleanup = close;
    document.addEventListener('keydown', onKeyDown);

    modal.addEventListener('click', (e) => {
      if (e.target === modal) {
        close();
        return;
      }
      const target = e.target as HTMLElement;
      if (target.closest('#btn-invite-create-close') || target.closest('#btn-invite-create-done')) {
        close();
      }
    });

    document.body.appendChild(modal);
    requestAnimationFrame(() => {
      if (!closed) modal.classList.add('modal-open');
    });
    modal.querySelector<HTMLButtonElement>('#btn-invite-create-close')?.focus();

    const bodyEl = modal.querySelector<HTMLElement>('#invite-create-body');
    try {
      const code = await commands.createPairingInvite();
      if (closed || !bodyEl) return;

      bodyEl.className = 'space-y-3';
      bodyEl.innerHTML = `
        <div class="invite-code-box" tabindex="0">${escapeHtml(code)}</div>
        <p class="text-xs text-white/40 text-center">${escapeHtml(t('invite.validHint'))}</p>
        <div class="flex gap-2.5 pt-1">
          <button type="button" id="btn-invite-copy-code" class="btn-primary copy-btn flex-1 py-2.5">
            ${icon('copy', 15)}
            <span>${escapeHtml(t('invite.copyCode'))}</span>
          </button>
          <button type="button" id="btn-invite-create-done" class="btn-secondary py-2.5 px-4">
            ${escapeHtml(t('clipboard.closePreview'))}
          </button>
        </div>
      `;

      const copyBtn = bodyEl.querySelector<HTMLButtonElement>('#btn-invite-copy-code');
      copyBtn?.addEventListener('click', async () => {
        const copied = await this.copyTextToClipboard(code);
        if (!copied) {
          store.addToast(t('error.unexpected'), 'error');
          return;
        }
        store.addToast(t('invite.codeCopied'), 'success');
        copyBtn.innerHTML = `${icon('check', 15)}<span>${escapeHtml(t('invite.codeCopied'))}</span>`;
        copyBtn.classList.add('copied');
        if (copyResetTimer !== null) {
          window.clearTimeout(copyResetTimer);
        }
        copyResetTimer = window.setTimeout(() => {
          if (!closed && copyBtn.isConnected) {
            copyBtn.innerHTML = `${icon('copy', 15)}<span>${escapeHtml(t('invite.copyCode'))}</span>`;
            copyBtn.classList.remove('copied');
          }
        }, 1200);
      });
      copyBtn?.focus();
    } catch (error) {
      if (closed || !bodyEl) return;
      bodyEl.className = 'space-y-4';
      bodyEl.innerHTML = `
        <p class="text-xs text-red-400 text-center leading-relaxed">${escapeHtml(getErrorMessage(error))}</p>
        <button type="button" id="btn-invite-create-done" class="btn-secondary w-full py-2.5">
          ${escapeHtml(t('clipboard.closePreview'))}
        </button>
      `;
    }
  }

  private showJoinInviteModal(): void {
    this.inviteJoinModalCleanup?.();
    this.inviteCreateModalCleanup?.();
    document.getElementById('invite-join-modal')?.remove();

    const modal = document.createElement('div');
    modal.id = 'invite-join-modal';
    modal.className = 'fixed inset-0 modal-overlay flex items-center justify-center z-50 p-4';
    modal.setAttribute('role', 'dialog');
    modal.setAttribute('aria-modal', 'true');
    modal.setAttribute('aria-labelledby', 'invite-join-title');

    modal.innerHTML = `
      <div class="modal-content p-5 max-w-sm w-full">
        <div class="flex items-center gap-3 mb-4">
          <div class="icon-container-teal shrink-0">
            ${icon('key', 18)}
          </div>
          <div class="min-w-0 flex-1">
            <h3 id="invite-join-title" class="text-base font-semibold text-white font-display truncate">${escapeHtml(t('peers.enterCode'))}</h3>
            <p class="text-xs text-white/50">${escapeHtml(t('invite.enterSubtitle'))}</p>
          </div>
        </div>
        <div class="space-y-2 mb-4">
          <input
            type="text"
            id="invite-code-input"
            placeholder="CLP1-..."
            autocomplete="off"
            autocorrect="off"
            autocapitalize="characters"
            spellcheck="false"
            enterkeyhint="go"
            class="input w-full font-mono text-xs"
            style="padding: 0.75rem 0.875rem;"
          />
          <p id="invite-join-error" class="text-xs text-red-400 hidden"></p>
        </div>
        <div class="flex gap-3">
          <button type="button" id="btn-invite-join-cancel" class="btn-secondary flex-1 py-2.5">${escapeHtml(t('common.cancel'))}</button>
          <button type="button" id="btn-invite-join-submit" class="btn-primary flex-1 py-2.5">${escapeHtml(t('invite.connect'))}</button>
        </div>
      </div>
    `;

    const inputEl = modal.querySelector<HTMLInputElement>('#invite-code-input');
    const errorEl = modal.querySelector<HTMLElement>('#invite-join-error');
    const cancelBtn = modal.querySelector<HTMLButtonElement>('#btn-invite-join-cancel');
    const submitBtn = modal.querySelector<HTMLButtonElement>('#btn-invite-join-submit');

    let closed = false;
    let submitting = false;

    const close = (force = false) => {
      if (closed || (submitting && !force)) return;
      closed = true;
      document.removeEventListener('keydown', onKeyDown);
      modal.classList.add('modal-closing');
      modal.classList.remove('modal-open');
      window.setTimeout(() => modal.remove(), 180);
      if (this.inviteJoinModalCleanup === forceClose) {
        this.inviteJoinModalCleanup = null;
      }
    };
    const forceClose = () => close(true);

    const setError = (msg: string) => {
      if (!errorEl) return;
      errorEl.textContent = msg;
      errorEl.classList.toggle('hidden', msg.length === 0);
    };

    const submit = async () => {
      if (closed || submitting) return;
      const code = inputEl?.value.trim() || '';
      if (!code) {
        setError(t('invite.codeRequired'));
        inputEl?.focus();
        return;
      }

      setError('');
      submitting = true;
      modal.dataset.submitting = 'true';
      if (inputEl) inputEl.disabled = true;
      if (cancelBtn) cancelBtn.disabled = true;
      if (submitBtn) {
        submitBtn.disabled = true;
        submitBtn.innerHTML = `${icon('loader', 15, 'animate-spin')}<span>${escapeHtml(t('invite.connecting'))}</span>`;
      }

      try {
        const peer = await commands.joinPairingInvite(code);
        await this.loadPairedPeers();
        store.addToast(
          peer.device_name ? t('toast.pairedWith', { device: peer.device_name }) : t('invite.devicePaired'),
          'success',
        );
        forceClose();
      } catch (error) {
        if (closed) return;
        submitting = false;
        delete modal.dataset.submitting;
        if (inputEl) {
          inputEl.disabled = false;
          inputEl.focus();
        }
        if (cancelBtn) cancelBtn.disabled = false;
        if (submitBtn) {
          submitBtn.disabled = false;
          submitBtn.textContent = t('invite.connect');
        }
        setError(getErrorMessage(error));
      }
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !submitting) {
        e.preventDefault();
        close();
      }
    };

    this.inviteJoinModalCleanup = forceClose;
    document.addEventListener('keydown', onKeyDown);

    inputEl?.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') {
        e.preventDefault();
        void submit();
      }
    });
    cancelBtn?.addEventListener('click', () => close());
    submitBtn?.addEventListener('click', () => void submit());
    modal.addEventListener('click', (e) => {
      if (e.target === modal) {
        close();
      }
    });

    document.body.appendChild(modal);
    requestAnimationFrame(() => {
      if (!closed) modal.classList.add('modal-open');
    });
    inputEl?.focus();
  }

  private showUnpairConfirmation(peer: PairedPeer, isOnline: boolean): void {
    this.unpairConfirmCleanup?.();
    document.getElementById('unpair-confirm-modal')?.remove();

    const modal = document.createElement('div');
    modal.id = 'unpair-confirm-modal';
    modal.className = 'fixed inset-0 modal-overlay flex items-center justify-center z-50 p-4';
    modal.setAttribute('role', 'dialog');
    modal.setAttribute('aria-modal', 'true');
    modal.setAttribute('aria-labelledby', 'unpair-confirm-title');

    const statusText = isOnline ? t('peers.unpairConfirmStatusOnline') : t('peers.unpairConfirmStatusOffline');

    modal.innerHTML = `
      <div class="modal-content p-5 max-w-sm w-full">
        <div class="flex items-center gap-3 mb-3">
          <div class="icon-container-red shrink-0">
            ${icon('unlink', 18)}
          </div>
          <div class="min-w-0 flex-1">
            <h3 id="unpair-confirm-title" class="text-base font-semibold text-white font-display truncate">${t('peers.unpairConfirmTitle', { device: escapeHtml(peer.device_name) })}</h3>
            <p class="inline-flex items-center gap-1.5 text-xs ${isOnline ? 'peer-status-text-online' : 'peer-status-text-offline'} mt-0.5">
              <span class="peer-status-dot ${isOnline ? 'peer-status-dot-online' : 'peer-status-dot-offline'}"></span>
              <span>${escapeHtml(statusText)}</span>
            </p>
          </div>
        </div>
        <p class="text-xs text-white/60 leading-relaxed mb-5">${escapeHtml(t('peers.unpairConfirmMessage'))}</p>
        <div class="flex gap-3">
          <button type="button" id="btn-unpair-cancel" class="btn-secondary flex-1 py-2.5">${escapeHtml(t('common.cancel'))}</button>
          <button type="button" id="btn-unpair-confirm" class="btn-danger-solid flex-1 py-2.5">${escapeHtml(t('peers.unpairConfirmButton'))}</button>
        </div>
      </div>
    `;

    const cancelBtn = modal.querySelector<HTMLButtonElement>('#btn-unpair-cancel');
    const confirmBtn = modal.querySelector<HTMLButtonElement>('#btn-unpair-confirm');

    let closed = false;
    let submitting = false;

    const close = () => {
      if (closed) return;
      closed = true;
      document.removeEventListener('keydown', onKeyDown);
      modal.classList.add('modal-closing');
      modal.classList.remove('modal-open');
      window.setTimeout(() => modal.remove(), 180);
      if (this.unpairConfirmCleanup === close) {
        this.unpairConfirmCleanup = null;
      }
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !submitting) {
        e.preventDefault();
        close();
      }
    };

    this.unpairConfirmCleanup = close;
    document.addEventListener('keydown', onKeyDown);

    cancelBtn?.addEventListener('click', () => {
      if (!submitting) close();
    });

    confirmBtn?.addEventListener('click', async () => {
      if (submitting || closed) return;
      submitting = true;
      if (cancelBtn) cancelBtn.disabled = true;
      if (confirmBtn) confirmBtn.disabled = true;
      try {
        await commands.removePairedPeer(peer.peer_id);
        store.removePairedPeer(peer.peer_id);
        close();
        store.addToast(t('toast.deviceUnpaired'), 'success');
      } catch (error) {
        close();
        store.addToast(t('toast.unpairFailed', { error: getErrorMessage(error) }), 'error');
      }
    });

    modal.addEventListener('click', (e) => {
      if (e.target === modal && !submitting) {
        close();
      }
    });

    document.body.appendChild(modal);
    requestAnimationFrame(() => {
      if (!closed) modal.classList.add('modal-open');
    });
    cancelBtn?.focus();
  }

  /** Files dropped on the window are sent to paired devices and saved there. */
  private async setupFileDrop(): Promise<void> {
    const overlay = document.createElement('div');
    overlay.id = 'file-drop-overlay';
    overlay.className = 'file-drop-overlay';
    overlay.textContent = t('drop.overlay');
    document.body.appendChild(overlay);

    try {
      await getCurrentWebview().onDragDropEvent(async (event) => {
        const payload = event.payload;
        const isEnterOrOver = payload.type === 'enter' || payload.type === 'over';
        if (isEnterOrOver) {
          overlay.textContent = t('drop.overlay');
        }
        overlay.classList.toggle('is-visible', isEnterOrOver);
        if (isEnterOrOver) return;
        if (payload.type !== 'drop' || payload.paths.length === 0) return;
        if (store.get('vaultStatus') !== 'Unlocked') {
          store.addToast(t('drop.unlockToSend'), 'error');
          return;
        }
        try {
          const onlinePeers = await commands.getOnlinePeers();
          if (onlinePeers.length === 0) {
            store.addToast(t('drop.noOnlineDevices'), 'error', 4000);
            return;
          }
          if (onlinePeers.length === 1) {
            await this.dispatchSendFiles(payload.paths, [onlinePeers[0].peerId]);
            return;
          }
          this.showFileRecipientPicker(payload.paths, onlinePeers);
        } catch (error) {
          const msg = getErrorMessage(error);
          store.addToast(
            msg === 'No paired devices are online right now' ? t('drop.noOnlineDevices') : msg,
            'error',
            4000,
          );
        }
      });
    } catch (error) {
      console.error('File drop is not available:', error);
    }
  }

  private async refreshResolvedReceivedFilesDir(): Promise<void> {
    const raw = store.get('settings').received_files_dir ?? '';
    try {
      const resolved = await commands.getResolvedReceivedFilesDir();
      if (resolved === this.resolvedReceivedFilesDir && this.resolvedForRaw === raw) return;
      this.resolvedReceivedFilesDir = resolved;
      this.resolvedForRaw = raw;
      const display = document.getElementById('received-files-display');
      if (display) {
        display.textContent = this.formatReceivedFilesDir(store.get('settings').received_files_dir ?? '');
      }
    } catch {
      // Ignore if command is unavailable
    }
  }

  private formatReceivedFilesDir(raw: string): string {
    const hasResolved =
      this.resolvedReceivedFilesDir.length > 0 && (this.resolvedForRaw === null || this.resolvedForRaw === raw);
    const value = hasResolved ? this.resolvedReceivedFilesDir : raw;
    if (!value) {
      return isDesktop() ? t('settings.defaultFolderDesktop') : t('settings.defaultFolderMobile');
    }
    if (value.startsWith('content://')) {
      try {
        const decoded = decodeURIComponent(value);
        const treeIdx = decoded.indexOf('/tree/');
        if (treeIdx !== -1) {
          const afterTree = decoded.slice(treeIdx + '/tree/'.length).split('?')[0];
          const colonIdx = afterTree.indexOf(':');
          if (colonIdx !== -1) {
            const sub = afterTree.slice(colonIdx + 1);
            if (sub) return sub;
          }
        }
      } catch {
        // Fall back to raw URI if decoding fails
      }
      return value;
    }
    return value;
  }

  /** Photo folders reported by the phone; filled in after the settings view renders. */
  private mediaFolders: string[] = [];

  private mediaFolderOptions(selected: string): string {
    const folders = this.mediaFolders.includes(selected) ? this.mediaFolders : [selected, ...this.mediaFolders];
    return folders
      .map((f) => {
        const label = escapeHtml(f.replace(/\/$/, ''));
        return `<option value="${escapeHtml(f)}" ${f === selected ? 'selected' : ''}>${label}</option>`;
      })
      .join('');
  }

  private async refreshMediaFolders(): Promise<void> {
    try {
      const folders = await commands.getMediaFolders();
      if (folders.length === 0 || folders.join('|') === this.mediaFolders.join('|')) return;
      this.mediaFolders = folders;
      const select = document.getElementById('screenshots-folder-select') as HTMLSelectElement | null;
      if (select) select.innerHTML = this.mediaFolderOptions(store.get('settings').screenshots_folder);
    } catch (error) {
      console.error('Failed to load photo folders', error);
    }
  }

  private render(): void {
    this.stopShortcutRecording(false);
    const state = store.getState();
    if (state.vaultStatus !== 'Unlocked' || state.currentView !== 'dashboard') {
      this.lightboxCleanup?.();
    }
    if (state.vaultStatus !== 'Unlocked') {
      this.fileRecipientPickerCleanup?.();
      this.unpairConfirmCleanup?.();
      this.releaseNotesModalCleanup?.();
      this.inviteCreateModalCleanup?.();
      this.inviteJoinModalCleanup?.();
      this.addDeviceModalCleanup?.();
    }

    // Preserve .modal-open state across full re-renders so open modals don't re-animate
    const pairingWasOpen =
      state.showPairingModal &&
      !!document.querySelector('#pairing-modal .modal-overlay.modal-open:not(.modal-closing)');
    const clearHistoryWasOpen =
      state.showClearHistoryConfirm &&
      !!document.querySelector('#clear-history-modal .modal-overlay.modal-open:not(.modal-closing)');
    const resetWasOpen =
      state.showResetConfirmation &&
      !!document.querySelector('#reset-confirmation-modal.modal-open:not(.modal-closing)');

    if (this.pairingModalCloseTimer !== null) {
      window.clearTimeout(this.pairingModalCloseTimer);
      this.pairingModalCloseTimer = null;
    }
    if (this.clearHistoryModalCloseTimer !== null) {
      window.clearTimeout(this.clearHistoryModalCloseTimer);
      this.clearHistoryModalCloseTimer = null;
    }
    if (this.resetModalCloseTimer !== null) {
      window.clearTimeout(this.resetModalCloseTimer);
      this.resetModalCloseTimer = null;
    }

    // Schedule post-render setup after DOM updates
    queueMicrotask(() => this.postRender());

    if (state.isLoading) {
      this.root.innerHTML = `
        <div class="app-shell flex items-center justify-center">
          <!-- Ambient orbs -->
          <div class="orb orb-teal animate-float" style="width: 300px; height: 300px; top: -10%; left: -5%;"></div>
          <div class="orb orb-orange animate-float-delayed" style="width: 250px; height: 250px; bottom: 0; right: -10%;"></div>

          <div class="text-center relative z-10">
            <div class="inline-block mb-6">
              ${icon('loader', 48, 'text-teal-400')}
            </div>
            <p class="text-white/50 text-sm font-medium tracking-wide">${t('app.loading')}</p>
          </div>
        </div>
      `;
      return;
    }

    // Show onboarding if vault is not set up
    if (state.vaultStatus === 'NotSetup') {
      this.root.innerHTML = this.renderOnboarding();
      return;
    }

    // Show lock screen if vault is locked
    if (state.vaultStatus === 'Locked') {
      const authMethod = store.get('vaultAuthMethod');

      // Legacy desktop SecureStorage users must migrate (force reset)
      // Desktop keychain-only auth is "security theater" - it auto-unlocks without user interaction
      if (authMethod === 'secure_storage' && isDesktop()) {
        this.root.innerHTML = this.renderMigrationRequired();
        return;
      }

      // Normal lock screen for PIN, mobile SecureStorage, or desktop SecureStorageWithPin
      this.root.innerHTML = this.renderLockScreen(resetWasOpen);
      if (state.showResetConfirmation && !resetWasOpen) {
        const resetModal = document.getElementById('reset-confirmation-modal');
        if (resetModal) {
          requestAnimationFrame(() => {
            if (resetModal.isConnected && store.get('showResetConfirmation')) {
              resetModal.classList.add('modal-open');
            }
          });
        }
      }
      return;
    }

    this.root.innerHTML = `
      <div class="app-shell flex flex-col relative">
        <!-- Ambient background orbs -->
        <div class="orb orb-teal animate-float" style="width: 400px; height: 400px; top: -15%; left: -10%;"></div>
        <div class="orb orb-orange animate-float-delayed" style="width: 300px; height: 300px; bottom: 10%; right: -15%;"></div>

        <!-- Header -->
        <header class="app-header relative z-10 px-4 py-1">
          <div class="flex items-center justify-between">
            <button class="flex items-center gap-3 hover:opacity-80 transition-opacity" data-nav="dashboard">
              <img src="${logoDark}" alt="${t('app.logoAlt')}" class="w-12 h-12" />
              <div class="text-left">
                <h1 class="font-display font-semibold text-white text-sm tracking-tight">${t('app.name')}</h1>
                <p class="text-xs text-white/40">${state.settings.device_name}</p>
              </div>
            </button>
            <div class="flex items-center gap-2 shrink-0">
              ${this.renderThemeSwitcher(state.settings.theme || 'system')}
              <!-- Lock Button with teal icon container styling -->
              ${
                !this.hasWindowLock()
                  ? ''
                  : `<button id="btn-lock-vault" class="icon-container-teal hover:scale-105 transition-transform" style="width: 2.25rem; height: 2.25rem;" title="${t('header.lockWindow')}">
                ${icon('lock', 16)}
              </button>`
              }
            </div>
          </div>
        </header>

        <!-- Main Content -->
        <main class="flex-1 overflow-hidden relative z-10">
          ${this.renderCurrentView()}
        </main>

        <!-- Bottom Navigation -->
        <nav class="app-nav relative z-10 pb-safe-bottom">
          <div class="flex justify-around py-2">
            ${this.renderNavItem('dashboard', 'home', t('nav.home'))}
            ${this.renderNavItem('peers', 'users', t('nav.devices'))}
            ${this.renderNavItem('settings', 'settings', t('nav.settings'))}
          </div>
        </nav>

        <!-- Toast Container -->
        <div id="toast-container" class="fixed bottom-20 left-4 right-4 flex flex-col gap-2 z-50">
          ${this.renderToastsContent()}
        </div>

        <!-- Pairing Modal -->
        <div id="pairing-modal" class="${state.showPairingModal ? '' : 'hidden'}">
          ${state.showPairingModal ? this.renderPairingModalContent(pairingWasOpen) : ''}
        </div>

        <!-- Clear History Confirmation Modal -->
        <div id="clear-history-modal" class="${state.showClearHistoryConfirm ? '' : 'hidden'}">
          ${state.showClearHistoryConfirm ? this.renderClearHistoryConfirmModal(clearHistoryWasOpen) : ''}
        </div>
      </div>
    `;

    if (state.showPairingModal && !pairingWasOpen) {
      const pairingOverlay = document.querySelector('#pairing-modal .modal-overlay');
      if (pairingOverlay) {
        requestAnimationFrame(() => {
          if (pairingOverlay.isConnected && store.get('showPairingModal')) {
            pairingOverlay.classList.add('modal-open');
          }
        });
      }
    }
    if (state.showClearHistoryConfirm && !clearHistoryWasOpen) {
      const clearOverlay = document.querySelector('#clear-history-modal .modal-overlay');
      if (clearOverlay) {
        requestAnimationFrame(() => {
          if (clearOverlay.isConnected && store.get('showClearHistoryConfirm')) {
            clearOverlay.classList.add('modal-open');
          }
        });
      }
    }
  }

  private renderNavItem(view: View, iconName: IconName, label: string): string {
    const currentView = store.get('currentView');
    const isActive = currentView === view;
    const hasUpdate = view === 'settings' && !isIOS() && store.get('updateState').availableVersion !== null;

    return `
      <button
        data-nav="${view}"
        class="nav-item ${isActive ? 'nav-item-active' : ''}"
      >
        <div class="relative">
          ${icon(iconName, 20)}
          ${
            view === 'settings'
              ? `<span id="nav-settings-update-badge" class="update-badge ${hasUpdate ? '' : 'hidden'}"></span>`
              : ''
          }
        </div>
        <span>${label}</span>
      </button>
    `;
  }

  private renderCurrentView(): string {
    const view = store.get('currentView');

    switch (view) {
      case 'dashboard':
        return this.renderDashboard();
      case 'peers':
        return this.renderPeersView();
      case 'settings':
        return this.renderSettingsView();
      default:
        return this.renderDashboard();
    }
  }

  private renderDashboard(): string {
    const state = store.getState();
    const historyCount = state.clipboardHistory.length;
    const allItems = state.clipboardHistory;
    const syncEnabled = state.settings.auto_sync_enabled;
    const hideContent = state.settings.hide_clipboard_content;
    const pairedCount = state.pairedPeers.length;

    return `
      <div class="flex flex-col h-full">
        <!-- Sticky Top Section -->
        <div class="flex-shrink-0 p-4 pb-0">
          <!-- Quick Actions -->
          <div class="flex items-stretch gap-3 mb-3">
            <!-- Auto Sync Toggle Card -->
            <button id="dashboard-sync-toggle" class="card px-3.5 py-4 shrink-0 text-left cursor-pointer hover:bg-white/[0.03] transition-colors">
              <div class="flex items-center gap-3">
                <div class="${syncEnabled ? 'icon-container-teal' : 'icon-container-orange'} shrink-0">
                  ${icon(syncEnabled ? 'refreshCw' : 'wifiOff', 18)}
                </div>
                <div class="min-w-0">
                  <p class="text-sm font-medium text-white whitespace-nowrap">${t('dashboard.autoSync')}</p>
                  <p class="text-xs text-white/40 whitespace-nowrap">${syncEnabled ? t('common.on') : t('common.off')}</p>
                </div>
              </div>
            </button>
            <!-- Paired Devices Card -->
            <button class="card px-3.5 py-4 flex-1 min-w-0 text-left hover:bg-white/[0.03] transition-colors" data-nav="peers">
              <div class="flex items-center gap-3">
                <div class="icon-container-purple shrink-0">
                  ${icon('monitor', 18)}
                </div>
                <div class="flex-1 min-w-0">
                  <p class="text-sm font-medium text-white truncate">${t('dashboard.devices')}</p>
                  <p id="paired-count" class="text-xs text-white/40 truncate tabular-nums">${t('dashboard.pairedCount', { count: pairedCount, unit: formatPairedUnit(pairedCount) })}</p>
                </div>
                <div class="text-white/30 shrink-0">
                  ${icon('chevronRight', 16)}
                </div>
              </div>
            </button>
          </div>

          ${
            state.accessibilityStatus.applicable && !state.accessibilityStatus.enabled
              ? `<!-- Accessibility Service Banner -->
          <div class="card-glow-orange p-3.5 mb-3">
            <div class="flex items-start gap-3">
              <div class="icon-container-orange shrink-0">
                ${icon('alertTriangle', 18)}
              </div>
              <div class="flex-1 min-w-0">
                <p class="font-medium text-sm text-white">${t('a11y.bannerTitle')}</p>
                <p class="text-xs text-white/60 mt-1">${t('a11y.bannerDesc')}</p>
                ${
                  state.accessibilityStatus.sideloaded
                    ? `<p class="text-xs text-amber-400 mt-1.5">${t('a11y.bannerRestrictedHint')}</p>`
                    : ''
                }
                <div class="flex flex-wrap items-center gap-2 mt-3">
                  <button
                    type="button"
                    id="btn-open-accessibility"
                    class="btn btn-primary text-xs"
                    style="padding: 0.45rem 0.85rem; font-size: 0.75rem;"
                  >${t('a11y.openSettings')}</button>
                  ${
                    state.accessibilityStatus.sideloaded
                      ? `<button
                    type="button"
                    id="btn-open-app-info"
                    class="btn btn-secondary text-xs"
                    style="padding: 0.45rem 0.85rem; font-size: 0.75rem;"
                  >${t('a11y.openAppInfo')}</button>`
                      : ''
                  }
                </div>
              </div>
            </div>
          </div>`
              : ''
          }

          <!-- Update Available Banner -->
          <div id="dashboard-update-banner" class="${this.isDashboardUpdateBannerVisible(state.updateState) ? 'card-glow-teal p-3.5 mb-3' : 'hidden'}">
            ${this.isDashboardUpdateBannerVisible(state.updateState) ? this.renderDashboardUpdateBannerContent(state.updateState) : ''}
          </div>

          <!-- Active File Transfers -->
          <div id="active-transfers-container" class="${state.transfers.length > 0 ? '' : 'hidden'} mb-3 space-y-2 max-h-52 overflow-y-auto overscroll-y-contain">
            ${this.renderActiveTransfersContent(state.transfers)}
          </div>

          <!-- Clipboard History Header -->
          <div class="flex items-center justify-between mb-3">
            <h2 class="text-sm font-semibold text-white/80 tracking-tight font-display">${t('dashboard.clipboardHistory')} <span id="clipboard-count" class="text-white/30 font-normal tabular-nums">(${historyCount})</span></h2>
            <div class="flex items-center gap-1.5 flex-shrink-0">
              <button id="btn-toggle-visibility" class="flex items-center gap-1 px-2 py-1 rounded-md text-xs font-medium transition-colors ${hideContent ? 'bg-teal-500/15 text-teal-400 border border-teal-500/30' : 'bg-white/5 text-white/50 border border-white/10 hover:bg-white/10 hover:text-white/70'}" title="${hideContent ? t('dashboard.showContent') : t('dashboard.hideContent')}">
                ${icon(hideContent ? 'eye' : 'eyeOff', 12)}
                <span>${hideContent ? t('dashboard.hidden') : t('dashboard.visible')}</span>
              </button>
              <button id="btn-clear-history" class="flex items-center gap-1 px-2 py-1 rounded-md text-xs font-medium bg-red-500/10 text-red-400/80 border border-red-500/20 hover:bg-red-500/20 hover:text-red-400 transition-colors">
                ${icon('trash', 12)}
                <span>${t('common.clear')}</span>
              </button>
            </div>
          </div>
        </div>

        <!-- Scrollable Clipboard History (Full List) -->
        <div class="flex-1 min-h-0 overflow-y-auto overscroll-y-contain px-4 pb-4 pt-1">
          <div id="clipboard-history-list" class="space-y-2">
            ${allItems.length > 0 ? allItems.map((item) => this.renderClipboardItem(item, hideContent)).join('') : this.renderClipboardEmptyState()}
          </div>
        </div>
      </div>
    `;
  }

  private renderPeersView(): string {
    const state = store.getState();
    const pairedPeers = state.pairedPeers;
    const onlineSet = new Set(state.onlinePeerIds);
    const sortedPairedPeers = [...pairedPeers].sort(
      (a, b) => Number(onlineSet.has(b.peer_id)) - Number(onlineSet.has(a.peer_id)),
    );
    const onlineCount = sortedPairedPeers.filter((p) => onlineSet.has(p.peer_id)).length;
    const discoveredPeers = state.discoveredPeers.filter((d) => !pairedPeers.some((p) => p.peer_id === d.peer_id));

    if (pairedPeers.length === 0) {
      return `
        <div class="p-4 h-full overflow-y-auto overscroll-y-contain">
          <!-- Nearby on Wi-Fi -->
          <div>
            <div class="flex items-center gap-2 mb-3">
              <div class="icon-container-teal shrink-0" style="width: 1.5rem; height: 1.5rem; border-radius: 0.5rem;">
                ${icon('wifi', 12)}
              </div>
              <h2 class="text-sm font-semibold text-white/80 tracking-tight font-display">${escapeHtml(t('peers.nearbyWifi'))}</h2>
              <button
                type="button"
                id="btn-refresh-peers"
                class="peers-search-btn ml-auto shrink-0"
                title="${escapeHtml(t('common.refresh'))}"
              >
                ${icon('refreshCw', 13)}
                <span>${escapeHtml(t('peers.search'))}</span>
              </button>
            </div>
            ${
              discoveredPeers.length > 0
                ? `<p class="text-xs text-white/40 mb-2">${escapeHtml(t('peers.keepOpenHint'))}</p>
            <div id="discovered-peers" class="space-y-2">
              ${discoveredPeers.map((peer) => this.renderDiscoveredPeer(peer)).join('')}
            </div>`
                : `<div id="discovered-peers" class="card px-3.5 py-3 flex items-center gap-2.5 text-xs text-white/50">
              ${icon('wifi', 14, 'text-teal-400 shrink-0')}
              <span>${escapeHtml(t('peers.searchingNearby'))}</span>
            </div>`
            }
          </div>

          <!-- Remote Invite Pairing -->
          <div class="peers-remote-divider mt-5 pt-4">
            <p class="text-xs text-white/45 mb-2.5">${escapeHtml(t('peers.remoteHint'))}</p>
            <div class="flex gap-2">
              <button
                type="button"
                id="btn-create-invite"
                class="btn-secondary flex-1"
                style="padding: 0.625rem 0.875rem; font-size: 0.8125rem;"
              >
                ${icon('qrCode', 14)}
                <span>${escapeHtml(t('peers.createCode'))}</span>
              </button>
              <button
                type="button"
                id="btn-enter-invite"
                class="btn-secondary flex-1"
                style="padding: 0.625rem 0.875rem; font-size: 0.8125rem;"
              >
                ${icon('key', 14)}
                <span>${escapeHtml(t('peers.enterCode'))}</span>
              </button>
            </div>
          </div>
        </div>
      `;
    }

    return `
      <div class="p-4 h-full overflow-y-auto overscroll-y-contain">
        <!-- Paired Devices -->
        <div>
          <div class="flex items-center gap-2 mb-3">
            <h2 class="text-sm font-semibold text-white/80 tracking-tight font-display">${escapeHtml(t('peers.pairedDevices'))}</h2>
            <span
              class="peer-status-pill ${onlineCount > 0 ? 'peer-status-pill-online' : 'peer-status-pill-offline'} shrink-0"
              title="${escapeHtml(t('peers.onlineCount', { online: onlineCount, total: pairedPeers.length }))}"
            >
              <span class="peer-status-dot ${onlineCount > 0 ? 'peer-status-dot-online' : 'peer-status-dot-offline'}"></span>
              <span class="tabular-nums">${escapeHtml(t('peers.onlineRatio', { online: onlineCount, total: pairedPeers.length }))}</span>
            </span>
            <button type="button" id="btn-add-device" class="peer-add-btn ml-auto shrink-0">
              ${icon('plus', 13)}
              <span>${escapeHtml(t('peers.add'))}</span>
            </button>
          </div>
          <div id="paired-peers" class="space-y-2">
            ${sortedPairedPeers.map((peer) => this.renderPairedPeer(peer, onlineSet.has(peer.peer_id))).join('')}
          </div>
        </div>

        <!-- Nearby on Wi-Fi -->
        ${
          discoveredPeers.length > 0
            ? `<div class="mt-5">
          <div class="flex items-center gap-2 mb-3">
            <div class="icon-container-orange shrink-0" style="width: 1.5rem; height: 1.5rem; border-radius: 0.5rem;">
              ${icon('wifi', 12)}
            </div>
            <h2 class="text-sm font-semibold text-white/80 tracking-tight font-display">${escapeHtml(t('peers.nearbyWifi'))}</h2>
            <span class="text-xs text-white/30 tabular-nums">${discoveredPeers.length}</span>
            <button
              type="button"
              id="btn-refresh-peers"
              class="peers-search-btn ml-auto shrink-0"
              title="${escapeHtml(t('common.refresh'))}"
            >
              ${icon('refreshCw', 13)}
              <span>${escapeHtml(t('peers.search'))}</span>
            </button>
          </div>
          <p class="text-xs text-white/40 mb-2">${escapeHtml(t('peers.keepOpenHint'))}</p>
          <div id="discovered-peers" class="space-y-2">
            ${discoveredPeers.map((peer) => this.renderDiscoveredPeer(peer)).join('')}
          </div>
        </div>`
            : `<div class="card px-3.5 py-2.5 flex items-center justify-between gap-2 mt-4">
          <div class="flex items-center gap-2 text-xs text-white/50 min-w-0">
            ${icon('wifi', 14, 'shrink-0')}
            <span class="truncate">${escapeHtml(t('peers.noNewDevicesNearby'))}</span>
          </div>
          <button
            type="button"
            id="btn-refresh-peers"
            class="peers-search-btn peers-search-btn-accent shrink-0"
            title="${escapeHtml(t('common.refresh'))}"
          >
            ${icon('refreshCw', 13)}
            <span>${escapeHtml(t('peers.search'))}</span>
          </button>
        </div>`
        }
      </div>
    `;
  }

  private renderSettingsView(): string {
    const settings = store.get('settings');
    const deviceInfo = store.get('deviceInfo');
    const accessibilityStatus = store.get('accessibilityStatus');

    return `
      <div class="p-4 h-full overflow-y-auto overscroll-y-contain">
        <!-- Device Info -->
        <div class="mb-6">
          <div class="flex items-center gap-2 mb-3">
            <div class="icon-container-purple" style="width: 1.5rem; height: 1.5rem; border-radius: 0.5rem;">
              ${icon('monitor', 12)}
            </div>
            <h2 class="text-sm font-semibold text-white/80 tracking-tight font-display">${t('settings.device')}</h2>
          </div>
          <div class="card p-4">
            <div class="flex items-center gap-3">
              <div class="icon-container-teal icon-container-lg">
                ${icon('monitor', 24)}
              </div>
              <div class="flex-1 min-w-0">
                <input
                  id="device-name-input"
                  type="text"
                  value="${escapeHtml(settings.device_name)}"
                  enterkeyhint="done"
                  autocorrect="off"
                  spellcheck="false"
                  maxlength="50"
                  class="input w-full font-semibold text-white font-display"
                  style="padding: 0.5rem 0.75rem;"
                />
                <p class="text-xs text-white/30 mt-1 font-mono tracking-wider">${deviceInfo?.device_id?.slice(0, 16) || t('common.unknown')}...</p>
              </div>
            </div>
          </div>
        </div>

        <!-- Clipboard -->
        <div class="mb-6">
          <div class="flex items-center gap-2 mb-3">
            <div class="icon-container-blue" style="width: 1.5rem; height: 1.5rem; border-radius: 0.5rem;">
              ${icon('clipboard', 12)}
            </div>
            <h2 class="text-sm font-semibold text-white/80 tracking-tight font-display">${t('settings.clipboard')}</h2>
          </div>
          <div class="card overflow-hidden">
            <label class="flex items-center justify-between p-4 gap-3 cursor-pointer hover:bg-white/[0.02] transition-colors">
              <div class="flex-1 min-w-0">
                <span class="text-sm text-white/70 block">${t('settings.syncImages')}</span>
                <span class="text-xs text-white/40">${t('settings.syncImagesHint')}</span>
              </div>
              <input
                type="checkbox"
                id="sync-images-toggle"
                ${settings.sync_images ? 'checked' : ''}
                class="checkbox"
              />
            </label>
            <div class="divider"></div>
            <div class="flex items-center justify-between p-4 gap-3">
              <div class="flex-1 min-w-0">
                <span class="text-sm text-white/70 block">${t('settings.imageCompression')}</span>
                <span class="text-xs text-white/40 block">${t('settings.imageCompressionHint')}</span>
              </div>
              <select id="image-compression-select" class="select select-compact shrink-0">
                <option value="off" ${settings.image_compression === 'off' ? 'selected' : ''}>${t('settings.imageCompression.off')}</option>
                <option value="balanced" ${settings.image_compression === 'balanced' ? 'selected' : ''}>${t('settings.imageCompression.balanced')}</option>
                <option value="strong" ${settings.image_compression === 'strong' ? 'selected' : ''}>${t('settings.imageCompression.strong')}</option>
              </select>
            </div>
            <div class="divider"></div>
            <label class="flex items-center justify-between p-4 gap-3 cursor-pointer hover:bg-white/[0.02] transition-colors">
              <div class="flex-1 min-w-0">
                <span class="text-sm text-white/70 block">${t('settings.syncClear')}</span>
                <span class="text-xs text-white/40">${t('settings.syncClearHint')}</span>
              </div>
              <input
                type="checkbox"
                id="sync-clear-toggle"
                ${settings.sync_clipboard_clear ? 'checked' : ''}
                class="checkbox"
              />
            </label>
            <div class="divider"></div>
            <div class="flex items-center justify-between p-4 gap-3">
              <div class="flex-1 min-w-0">
                <span class="text-sm text-white/70">${t('settings.historyLimit')}</span>
              </div>
              <select id="history-limit-select" class="select select-compact shrink-0">
                <option value="25" ${settings.clipboard_history_limit === 25 ? 'selected' : ''}>25 ${formatItemUnit(25)}</option>
                <option value="50" ${settings.clipboard_history_limit === 50 ? 'selected' : ''}>50 ${formatItemUnit(50)}</option>
                <option value="100" ${settings.clipboard_history_limit === 100 ? 'selected' : ''}>100 ${formatItemUnit(100)}</option>
              </select>
            </div>
            <div class="divider"></div>
            <label class="flex items-center justify-between p-4 gap-3 cursor-pointer hover:bg-white/[0.02] transition-colors">
              <div class="flex-1 min-w-0">
                <span class="text-sm text-white/70 block">${t('settings.keepHistory')}</span>
                <span class="text-xs text-white/40">${t('settings.keepHistoryHint')}</span>
              </div>
              <input
                type="checkbox"
                id="keep-history-toggle"
                ${settings.keep_history ? 'checked' : ''}
                class="checkbox"
              />
            </label>
            <div id="keep-history-images-option" class="${settings.keep_history ? '' : 'hidden'}">
              <div class="divider"></div>
              <label class="flex items-center justify-between p-4 gap-3 cursor-pointer hover:bg-white/[0.02] transition-colors">
                <div class="flex-1 min-w-0">
                  <span class="text-sm text-white/70 block">${t('settings.keepHistoryImages')}</span>
                  <span class="text-xs text-white/40">${t('settings.keepHistoryImagesHint')}</span>
                </div>
                <input
                  type="checkbox"
                  id="keep-history-images-toggle"
                  ${settings.keep_history_images ? 'checked' : ''}
                  class="checkbox"
                />
              </label>
            </div>
          </div>
        </div>

        <!-- Files & Screenshots -->
        <div class="mb-6">
          <div class="flex items-center gap-2 mb-3">
            <div class="icon-container-orange" style="width: 1.5rem; height: 1.5rem; border-radius: 0.5rem;">
              ${icon('download', 12)}
            </div>
            <h2 class="text-sm font-semibold text-white/80 tracking-tight font-display">${isAndroid() ? t('settings.filesAndScreenshots') : t('settings.files')}</h2>
          </div>
          <div class="card overflow-hidden">
            ${
              isAndroid()
                ? `<label class="flex items-center justify-between p-4 gap-3 cursor-pointer hover:bg-white/[0.02] transition-colors">
              <div class="flex-1 min-w-0">
                <span class="text-sm text-white/70 block">${t('settings.sendScreenshots')}</span>
                <span class="text-xs text-white/40">${t('settings.sendScreenshotsHint')}</span>
              </div>
              <input
                type="checkbox"
                id="send-screenshots-toggle"
                ${settings.send_new_screenshots ? 'checked' : ''}
                class="checkbox"
              />
            </label>
            <div id="screenshot-options" class="${settings.send_new_screenshots ? '' : 'hidden'}">
              <div class="divider"></div>
              <div class="flex items-center justify-between p-4 gap-3">
                <div class="flex-1 min-w-0">
                  <span class="text-sm text-white/70 block">${t('settings.screenshotTarget')}</span>
                  <span class="text-xs text-white/40 block">${t('settings.screenshotTargetHint')}</span>
                </div>
                <select id="screenshot-target-select" class="select select-compact shrink-0">
                  <option value="clipboard" ${(settings.screenshot_target || 'clipboard') === 'clipboard' ? 'selected' : ''}>${t('settings.screenshotTarget.clipboard')}</option>
                  <option value="file" ${settings.screenshot_target === 'file' ? 'selected' : ''}>${t('settings.screenshotTarget.file')}</option>
                  <option value="both" ${settings.screenshot_target === 'both' ? 'selected' : ''}>${t('settings.screenshotTarget.both')}</option>
                </select>
              </div>
              <div class="divider"></div>
              <div class="flex items-center justify-between p-4 gap-3">
                <div class="flex-1 min-w-0">
                  <span class="text-sm text-white/70 block">${t('settings.screenshotFolder')}</span>
                  <span id="screenshots-folder-display" class="text-xs text-white/40 block truncate mt-0.5">${escapeHtml(settings.screenshots_folder || 'Pictures/Screenshots/')}</span>
                </div>
                <div class="relative shrink-0">
                  <span class="btn btn-secondary text-xs inline-flex items-center gap-1 pointer-events-none" style="padding: 0.4rem 0.75rem; font-size: 0.75rem;">${t('settings.chooseFolder')}</span>
                  <select id="screenshots-folder-select" class="absolute inset-0 w-full h-full opacity-0 cursor-pointer" aria-label="${t('settings.screenshotFolder')}">${this.mediaFolderOptions(settings.screenshots_folder)}</select>
                </div>
              </div>
            </div>
            <div class="divider"></div>`
                : ''
            }
            <label class="flex items-center justify-between p-4 gap-3 cursor-pointer hover:bg-white/[0.02] transition-colors">
              <div class="flex-1 min-w-0">
                <span class="text-sm text-white/70 block">${t('settings.acceptFiles')}</span>
                <span class="text-xs text-white/40">${isDesktop() ? t('settings.acceptFilesHintDesktop') : t('settings.acceptFilesHint')}</span>
              </div>
              <input
                type="checkbox"
                id="accept-files-toggle"
                ${settings.accept_files ? 'checked' : ''}
                class="checkbox"
              />
            </label>
            <div id="received-files-row" class="${settings.accept_files ? '' : 'hidden'}">
              <div class="divider"></div>
              <div class="flex items-center justify-between p-4 gap-3">
                <div class="flex-1 min-w-0">
                  <span class="text-sm text-white/70 block">${t('settings.receivedFilesDir')}</span>
                  <span id="received-files-display" class="text-xs text-white/40 block truncate mt-0.5">${escapeHtml(this.formatReceivedFilesDir(settings.received_files_dir ?? ''))}</span>
                </div>
                <button type="button" id="btn-pick-received-files-dir" class="btn btn-secondary text-xs shrink-0" style="padding: 0.4rem 0.75rem; font-size: 0.75rem;">${t('settings.chooseFolder')}</button>
              </div>
            </div>
            ${
              isDesktop() || Boolean(deviceInfo?.liveUpdatesSupported)
                ? `<div class="divider"></div>
            <label class="flex items-center justify-between p-4 gap-3 cursor-pointer hover:bg-white/[0.02] transition-colors">
              <div class="flex-1 min-w-0">
                <span class="text-sm text-white/70 block">${isAndroid() ? t('settings.cameraIsland') : t('settings.dropWindow')}</span>
                <span class="text-xs text-white/40">${
                  isAndroid()
                    ? t('settings.cameraIslandHint')
                    : isMac()
                      ? t('settings.dropWindowHintMac')
                      : t('settings.dropWindowHintDesktop')
                }</span>
              </div>
              <input
                type="checkbox"
                id="drop-window-toggle"
                ${settings.drop_window_enabled ? 'checked' : ''}
                class="checkbox"
              />
            </label>
            ${
              isDesktop()
                ? `<div id="drop-window-position-option" class="${settings.drop_window_enabled ? '' : 'hidden'}">
              <div class="divider"></div>
              <div class="flex items-center justify-between p-4 gap-3">
                <div class="flex-1 min-w-0">
                  <span class="text-sm text-white/70 block">${t('settings.dropWindowPosition')}</span>
                </div>
                <select id="drop-window-position-select" class="select select-compact shrink-0">
                  <option value="left" ${(settings.drop_window_position || 'edge') === 'left' ? 'selected' : ''}>${t('settings.dropWindowPos.left')}</option>
                  <option value="edge" ${(settings.drop_window_position || 'edge') === 'edge' ? 'selected' : ''}>${isMac() ? t('settings.dropWindowPos.topNotch') : t('settings.dropWindowPos.bottom')}</option>
                  <option value="right" ${(settings.drop_window_position || 'edge') === 'right' ? 'selected' : ''}>${t('settings.dropWindowPos.right')}</option>
                </select>
              </div>
            </div>`
                : ''
            }`
                : ''
            }
          </div>
        </div>

        <!-- Network -->
        <div class="mb-6">
          <div class="flex items-center gap-2 mb-3">
            <div class="icon-container-teal" style="width: 1.5rem; height: 1.5rem; border-radius: 0.5rem;">
              ${icon('wifi', 12)}
            </div>
            <h2 class="text-sm font-semibold text-white/80 tracking-tight font-display">${t('settings.network')}</h2>
          </div>
          <div class="card overflow-hidden">
            <label class="flex items-center justify-between p-4 gap-3 cursor-pointer hover:bg-white/[0.02] transition-colors">
              <div class="flex-1 min-w-0">
                <span class="text-sm text-white/70 block">${t('settings.lanOnly')}</span>
                <span class="text-xs text-white/40">${t('settings.lanOnlyHint')}</span>
              </div>
              <input
                type="checkbox"
                id="lan-only-toggle"
                ${settings.lan_only ? 'checked' : ''}
                class="checkbox"
              />
            </label>
          </div>
        </div>

        <!-- Security -->
        <div class="mb-6">
          <div class="flex items-center gap-2 mb-3">
            <div class="icon-container-teal" style="width: 1.5rem; height: 1.5rem; border-radius: 0.5rem;">
              ${icon('lock', 12)}
            </div>
            <h2 class="text-sm font-semibold text-white/80 tracking-tight font-display">${t('settings.security')}</h2>
          </div>
          <div class="card overflow-hidden">
            ${
              store.get('vaultAuthMethod') === 'device'
                ? (() => {
                    const currentLockMode: ScreenLockMode = settings.screen_lock_mode || 'off';
                    const biometricAvailable = store.get('biometricAvailable');
                    const biometricLabel = isMac()
                      ? t('settings.screenLock.biometricMac')
                      : isWindows()
                        ? t('security.windowsHello')
                        : t('settings.screenLock.biometricMobile');
                    return `<div class="p-4">
              <div class="flex items-center justify-between gap-3">
                <div class="flex-1 min-w-0">
                  <span class="text-sm text-white/70 block">${t('settings.screenLock')}</span>
                  <span class="text-xs text-white/40 block">${t('settings.screenLockHint')}</span>
                </div>
                <select id="screen-lock-mode-select" class="select select-compact shrink-0">
                  <option value="off" ${currentLockMode === 'off' ? 'selected' : ''}>${t('settings.screenLock.off')}</option>
                  ${
                    biometricAvailable || currentLockMode === 'biometric'
                      ? `<option value="biometric" ${currentLockMode === 'biometric' ? 'selected' : ''}>${biometricLabel}</option>`
                      : ''
                  }
                  <option value="pin" ${currentLockMode === 'pin' ? 'selected' : ''}>${t('settings.screenLock.pin')}</option>
                </select>
              </div>
              <div id="screen-lock-pin-panel" class="hidden mt-3 space-y-2.5">
                <div id="screen-lock-current-pin-wrap" class="hidden">
                  <input
                    id="screen-lock-current-pin"
                    type="password"
                    inputmode="numeric"
                    pattern="[0-9]*"
                    maxlength="8"
                    enterkeyhint="next"
                    autocomplete="current-password"
                    class="input w-full text-center tracking-widest font-mono"
                    placeholder="${t('settings.screenLock.currentPin')}"
                  />
                </div>
                <div id="screen-lock-new-pin-wrap" class="hidden space-y-2">
                  <input
                    id="screen-lock-new-pin"
                    type="password"
                    inputmode="numeric"
                    pattern="[0-9]*"
                    maxlength="8"
                    enterkeyhint="next"
                    autocomplete="new-password"
                    class="input w-full text-center tracking-widest font-mono"
                    placeholder="${t('settings.screenLock.newPin')}"
                  />
                  <input
                    id="screen-lock-confirm-pin"
                    type="password"
                    inputmode="numeric"
                    pattern="[0-9]*"
                    maxlength="8"
                    enterkeyhint="done"
                    autocomplete="new-password"
                    class="input w-full text-center tracking-widest font-mono"
                    placeholder="${t('settings.screenLock.confirmPin')}"
                  />
                </div>
                <p id="screen-lock-error" class="text-xs text-red-400 hidden"></p>
                <div class="flex items-center justify-end gap-2">
                  <button
                    type="button"
                    id="btn-screen-lock-cancel"
                    class="btn-secondary text-xs"
                    style="padding: 0.4rem 0.75rem; font-size: 0.75rem;"
                  >
                    ${t('common.cancel')}
                  </button>
                  <button
                    type="button"
                    id="btn-screen-lock-apply"
                    class="btn-primary text-xs"
                    style="padding: 0.4rem 0.85rem; font-size: 0.75rem;"
                  >
                    ${t('settings.screenLock.save')}
                  </button>
                </div>
              </div>
            </div>
            <div class="divider"></div>`;
                  })()
                : ''
            }
            ${
              !this.hasWindowLock()
                ? ''
                : `<div class="flex items-center justify-between p-4 gap-3">
              <div class="flex-1 min-w-0">
                <span class="text-sm text-white/70 block">${t('settings.lockWindow')}</span>
                <span class="text-xs text-white/40 block">${t('settings.lockWindowHint')}</span>
              </div>
              <select id="auto-lock-select" class="select select-compact shrink-0">
                <option value="0" ${settings.auto_lock_minutes === 0 ? 'selected' : ''}>${t('settings.autoLock.never')}</option>
                <option value="1" ${settings.auto_lock_minutes === 1 ? 'selected' : ''}>1 ${formatMinuteUnit(1)}</option>
                <option value="5" ${settings.auto_lock_minutes === 5 ? 'selected' : ''}>5 ${formatMinuteUnit(5)}</option>
                <option value="15" ${settings.auto_lock_minutes === 15 ? 'selected' : ''}>15 ${formatMinuteUnit(15)}</option>
                <option value="30" ${settings.auto_lock_minutes === 30 ? 'selected' : ''}>30 ${formatMinuteUnit(30)}</option>
                <option value="60" ${settings.auto_lock_minutes === 60 ? 'selected' : ''}>${t('settings.autoLock.oneHour')}</option>
              </select>
            </div>
            <div class="divider"></div>
            <label class="flex items-center justify-between p-4 gap-3 cursor-pointer hover:bg-white/[0.02] transition-colors">
              <div class="flex-1 min-w-0">
                <span class="text-sm text-white/70 block">${t('settings.unlockAtStartup')}</span>
                <span class="text-xs text-white/40">${t('settings.unlockAtStartupHint', { storage: isAndroid() ? t('security.androidKeystore') : t('security.systemKeychain') })}</span>
              </div>
              <input
                type="checkbox"
                id="remember-unlock-toggle"
                ${settings.remember_unlock ? 'checked' : ''}
                class="checkbox"
              />
            </label>
            <div class="divider"></div>`
            }
            <label class="flex items-center justify-between p-4 gap-3 cursor-pointer hover:bg-white/[0.02] transition-colors">
              <div class="flex-1 min-w-0">
                <span class="text-sm text-white/70 block">${t('settings.skipPasswords')}</span>
                <span class="text-xs text-white/40">${t('settings.skipPasswordsHint')}</span>
              </div>
              <input
                type="checkbox"
                id="skip-sensitive-toggle"
                ${settings.skip_sensitive_content ? 'checked' : ''}
                class="checkbox"
              />
            </label>
            ${
              isDesktop()
                ? `<div class="divider"></div>
            <div class="p-4">
              <span class="text-sm text-white/70 block">${t('settings.ignoredApps')}</span>
              <span class="text-xs text-white/40 block mb-2">${isWindows() ? t('settings.ignoredAppsHintWindows') : t('settings.ignoredAppsHint')}</span>
              <textarea id="ignored-apps-input" rows="4" class="input w-full font-mono text-xs">${escapeHtml(
                (settings.ignored_apps ?? []).join('\n'),
              )}</textarea>
            </div>`
                : ''
            }
          </div>
        </div>

        <!-- System -->
        <div class="mb-6">
          <div class="flex items-center gap-2 mb-3">
            <div class="icon-container-purple" style="width: 1.5rem; height: 1.5rem; border-radius: 0.5rem;">
              ${icon('settings', 12)}
            </div>
            <h2 class="text-sm font-semibold text-white/80 tracking-tight font-display">${t('settings.system')}</h2>
          </div>
          <div class="card overflow-hidden">
            <div class="flex items-center justify-between p-4 gap-3">
              <div class="flex-1 min-w-0">
                <span class="text-sm text-white/70 block">${t('settings.language')}</span>
                <span class="text-xs text-white/40 block">${t('settings.languageHint')}</span>
              </div>
              <select id="language-select" class="select select-compact shrink-0">
                <option value="system" ${(settings.language || 'system') === 'system' ? 'selected' : ''}>${t('settings.language.system')}</option>
                <option value="en" ${settings.language === 'en' ? 'selected' : ''}>${t('settings.language.en')}</option>
                <option value="ru" ${settings.language === 'ru' ? 'selected' : ''}>${t('settings.language.ru')}</option>
              </select>
            </div>
            ${
              isAndroid()
                ? `<div class="divider"></div>
            <div class="flex items-center justify-between p-4 gap-3">
              <div class="flex-1 min-w-0">
                <span class="text-sm text-white/70 block">${t('settings.accessibility')}</span>
                <span class="text-xs block ${accessibilityStatus.enabled ? 'text-teal-400' : 'text-orange-400'}">${accessibilityStatus.enabled ? t('settings.accessibilityEnabled') : t('settings.accessibilityDisabled')}</span>
              </div>
              <button
                type="button"
                id="btn-open-accessibility"
                class="btn btn-secondary text-xs shrink-0"
                style="padding: 0.4rem 0.75rem; font-size: 0.75rem;"
              >${t('settings.accessibilityConfigure')}</button>
            </div>`
                : ''
            }
            ${
              isDesktop()
                ? `<div class="divider"></div>
            <label class="flex items-center justify-between p-4 gap-3 cursor-pointer hover:bg-white/[0.02] transition-colors">
              <div class="flex-1 min-w-0">
                <span class="text-sm text-white/70 block">${t('settings.launchAtLogin')}</span>
                <span class="text-xs text-white/40">${t('settings.launchAtLoginHint')}</span>
              </div>
              <input
                type="checkbox"
                id="autostart-toggle"
                class="checkbox"
              />
            </label>
            <div class="divider"></div>
            <div class="flex items-center justify-between p-4 gap-3">
              <div class="flex-1 min-w-0">
                <span class="text-sm text-white/70 block">${t('settings.globalShortcut')}</span>
                <span class="text-xs text-white/40 block">${t('settings.globalShortcutHint')}</span>
                <div id="shortcut-display" class="flex items-center gap-1 flex-wrap text-xs text-white/40 mt-2">
                  ${this.renderShortcutKeycaps(settings.global_shortcut ?? DEFAULT_GLOBAL_SHORTCUT)}
                </div>
              </div>
              <div class="flex items-center gap-1.5 shrink-0">
                <button
                  type="button"
                  id="btn-reset-shortcut"
                  class="btn btn-ghost text-xs shrink-0 ${(settings.global_shortcut ?? DEFAULT_GLOBAL_SHORTCUT) === DEFAULT_GLOBAL_SHORTCUT ? 'hidden' : ''}"
                  style="padding: 0.4rem 0.65rem; font-size: 0.75rem;"
                >${t('settings.shortcutReset')}</button>
                <button
                  type="button"
                  id="btn-record-shortcut"
                  class="btn btn-secondary text-xs shrink-0"
                  style="padding: 0.4rem 0.75rem; font-size: 0.75rem;"
                >${t('settings.shortcutChange')}</button>
              </div>
            </div>`
                : ''
            }
          </div>
        </div>

        <!-- About -->
        <div>
          <div class="flex items-center gap-2 mb-3">
            <div class="icon-container-orange" style="width: 1.5rem; height: 1.5rem; border-radius: 0.5rem;">
              ${icon('clipboard', 12)}
            </div>
            <h2 class="text-sm font-semibold text-white/80 tracking-tight font-display">${t('settings.about')}</h2>
          </div>
          <div class="card p-4">
            <div class="flex items-center gap-3">
              <div class="w-10 h-10 rounded-xl flex items-center justify-center glow-teal" style="background: linear-gradient(135deg, #14b8a6 0%, #0d9488 100%);">
                ${icon('clipboard', 20, 'text-white')}
              </div>
              <div>
                <p class="text-sm font-semibold text-white">${t('app.name')} <span class="text-white/40 font-normal">v${escapeHtml(store.get('appVersion') || '?')}</span></p>
                <p class="text-xs text-white/40">${t('settings.aboutTagline')}</p>
              </div>
            </div>
            ${
              isIOS()
                ? ''
                : `<div id="settings-update-section" class="mt-3 pt-3 border-t border-white/10">
              ${this.renderSettingsUpdateSection(store.get('updateState'))}
            </div>`
            }
          </div>
        </div>
      </div>
    `;
  }

  /**
   * Renders the lock screen for returning users.
   * Shows PIN input or secure storage unlock button based on auth method.
   */
  private renderLockScreen(resetModalAlreadyOpen = false): string {
    const settings = store.get('settings');
    const showResetConfirmation = store.get('showResetConfirmation');
    const deviceName = settings.device_name || t('lock.yourDevice');
    const authMethod = store.get('vaultAuthMethod');
    const screenLockMode = settings.screen_lock_mode || 'off';

    // Determine whether to show PIN input or secure storage / biometric unlock
    const usePinUnlock =
      screenLockMode === 'pin' ||
      (screenLockMode === 'off' && (authMethod === 'pin' || authMethod === 'secure_storage_with_pin'));
    const useSecureStorage = !usePinUnlock;
    const methodLabel = this.getLockScreenMethodLabel();

    // Render the appropriate unlock content based on auth method
    const unlockContent = useSecureStorage
      ? `
          <!-- Secure Storage Unlock -->
          <div class="w-full max-w-xs mb-6 text-center">
            <p class="text-sm text-white/60 mb-4">${
              authMethod === 'device' && screenLockMode !== 'biometric'
                ? t('lock.deviceKeyUnavailable')
                : t('lock.tapToUnlock', { method: escapeHtml(methodLabel) })
            }</p>
            <p id="lock-error" class="text-red-400 text-xs text-center hidden"></p>
          </div>

          <!-- Unlock Button -->
          <button id="btn-unlock-secure" class="btn-primary w-full max-w-xs mb-4">
            ${icon('shield', 18)}
            <span>${t('lock.unlockWith', { method: escapeHtml(methodLabel) })}</span>
          </button>
        `
      : `
          <!-- PIN Input -->
          <div class="w-full max-w-xs mb-6">
            <label class="block text-sm text-white/60 mb-2 text-center">${t('lock.enterPin')}</label>
            <div class="relative">
              <input
                type="password"
                id="lock-pin-input"
                inputmode="numeric"
                pattern="[0-9]*"
                maxlength="8"
                enterkeyhint="go"
                placeholder="••••"
                autocomplete="off"
                class="input w-full px-4 py-3 rounded-xl text-center text-xl tracking-[0.5em] font-mono"
                style="font-size: 1.25rem;"
              />
            </div>
            <p id="lock-error" class="text-red-400 text-xs text-center mt-2 hidden"></p>
          </div>

          <!-- Unlock Button -->
          <button id="btn-unlock" class="btn-primary w-full max-w-xs mb-4">
            ${icon('unlock', 18)}
            <span>${t('lock.unlock')}</span>
          </button>
        `;

    return `
      <div class="app-shell flex flex-col relative">
        <!-- Ambient background orbs -->
        <div class="orb orb-teal animate-float" style="width: 400px; height: 400px; top: -15%; left: -10%;"></div>
        <div class="orb orb-orange animate-float-delayed" style="width: 300px; height: 300px; bottom: 10%; right: -15%;"></div>

        <!-- Lock Screen Content -->
        <div class="flex-1 flex flex-col items-center justify-center relative z-10 p-6 pt-safe-top pb-safe-bottom">
          <!-- Logo and Device Name -->
          <div class="text-center mb-8">
            <div class="w-20 h-20 rounded-2xl mx-auto mb-4 flex items-center justify-center glow-teal" style="background: linear-gradient(135deg, rgba(20, 184, 166, 0.2) 0%, rgba(13, 148, 136, 0.1) 100%); border: 1px solid rgba(20, 184, 166, 0.3);">
              ${icon('lock', 36, 'text-teal-400')}
            </div>
            <h1 class="text-xl font-semibold text-white mb-1 font-display">${t('lock.welcomeBack')}</h1>
            <p class="text-white/50 text-sm">${escapeHtml(deviceName)}</p>
          </div>

          ${unlockContent}

          <!-- Forgot PIN / Can't Unlock Link -->
          <button id="btn-forgot-pin" class="text-white/40 hover:text-white/60 text-sm transition-colors">
            ${useSecureStorage ? t('lock.cantUnlock') : t('lock.forgotPin')}
          </button>
        </div>

        <!-- Toast Container -->
        <div id="toast-container" class="fixed bottom-20 left-4 right-4 flex flex-col gap-2 z-50">
          ${this.renderToastsContent()}
        </div>

        <!-- Reset Confirmation Modal -->
        ${showResetConfirmation ? this.renderResetConfirmation(resetModalAlreadyOpen) : ''}
      </div>
    `;
  }

  /**
   * Renders the migration screen for legacy desktop SecureStorage users.
   * These users must reset their vault to upgrade to SecureStorageWithPin.
   */
  private renderMigrationRequired(): string {
    return `
      <div class="app-shell flex flex-col relative">
        <!-- Ambient background orbs -->
        <div class="orb orb-orange animate-float" style="width: 400px; height: 400px; top: -15%; left: -10%;"></div>
        <div class="orb orb-teal animate-float-delayed" style="width: 300px; height: 300px; bottom: 10%; right: -15%;"></div>

        <!-- Migration Content -->
        <div class="flex-1 flex flex-col items-center justify-center relative z-10 p-6 pt-safe-top pb-safe-bottom">
          <!-- Warning Icon -->
          <div class="w-20 h-20 rounded-2xl mx-auto mb-6 flex items-center justify-center" style="background: linear-gradient(135deg, rgba(251, 191, 36, 0.2) 0%, rgba(245, 158, 11, 0.1) 100%); border: 1px solid rgba(251, 191, 36, 0.3);">
            ${icon('alertTriangle', 36, 'text-amber-400')}
          </div>

          <h1 class="text-xl font-semibold text-white mb-2 font-display text-center">${t('migration.title')}</h1>
          <p class="text-white/50 text-sm text-center mb-6 max-w-xs">
            ${t('migration.description')}
          </p>

          <!-- What You'll Need To Do -->
          <div class="card p-4 mb-6 w-full max-w-xs">
            <p class="text-xs text-white/40 uppercase tracking-wide mb-3">${t('migration.stepsLabel')}</p>
            <ul class="space-y-2 text-sm text-white/70">
              <li class="flex items-center gap-2">
                ${icon('key', 14, 'text-teal-400')}
                <span>${t('migration.stepPin')}</span>
              </li>
              <li class="flex items-center gap-2">
                ${icon('users', 14, 'text-teal-400')}
                <span>${t('migration.stepRepair')}</span>
              </li>
            </ul>
          </div>

          <!-- Reset Button -->
          <button id="btn-migration-reset" class="btn-primary w-full max-w-xs">
            ${icon('refreshCw', 18)}
            <span>${t('migration.resetAndUpgrade')}</span>
          </button>

          <p class="text-white/30 text-xs text-center mt-4 max-w-xs">
            ${t('migration.footer')}
          </p>
        </div>

        <!-- Toast Container -->
        <div id="toast-container" class="fixed bottom-20 left-4 right-4 flex flex-col gap-2 z-50">
          ${this.renderToastsContent()}
        </div>
      </div>
    `;
  }

  /**
   * Renders the onboarding wizard for first-time setup.
   * Flow: Device Name → Auth Choice (if available) → PIN Setup (if chosen)
   */
  private renderOnboarding(): string {
    const step = store.get('onboardingStep') || 'device-name';
    const secretStorageStatus = store.get('secretStorageStatus');

    // Determine number of steps based on platform and secure storage availability
    // Desktop: always 2 steps (device-name -> pin-setup), no auth choice
    // Mobile with biometrics: 3 steps (device-name -> auth-choice -> optional pin-setup)
    // Mobile without biometrics: 2 steps (device-name -> pin-setup)
    const hasSecureStorage = secretStorageStatus?.available ?? false;
    const showAuthChoice = !isDesktop() && hasSecureStorage;
    const totalSteps = showAuthChoice ? 3 : 2;

    // Step number mapping
    let stepNumber: number;
    if (step === 'device-name') stepNumber = 1;
    else if (step === 'auth-choice') stepNumber = 2;
    else stepNumber = showAuthChoice ? 3 : 2; // pin-setup

    const progressIndicator = `
      <div class="flex items-center justify-center gap-2 mb-8">
        <div class="flex items-center gap-1">
          ${Array.from({ length: totalSteps }, (_, i) => i + 1)
            .map(
              (n) => `
            <div class="w-2 h-2 rounded-full transition-[width,background-color] duration-200 ${n === stepNumber ? 'bg-teal-400 w-6' : n < stepNumber ? 'bg-teal-400/50' : 'bg-white/20'}"></div>
          `,
            )
            .join('')}
        </div>
        <span class="text-xs text-white/40 ml-2">${t('onboarding.stepOf', { step: stepNumber, total: totalSteps })}</span>
      </div>
    `;

    let stepContent = '';

    if (step === 'device-name') {
      const savedDeviceName = store.get('onboardingDeviceName') || t('onboarding.defaultDeviceName');
      stepContent = `
        <div class="text-center mb-6">
          <div class="w-16 h-16 rounded-2xl mx-auto mb-4 flex items-center justify-center glow-teal" style="background: linear-gradient(135deg, rgba(20, 184, 166, 0.2) 0%, rgba(13, 148, 136, 0.1) 100%); border: 1px solid rgba(20, 184, 166, 0.3);">
            ${icon('monitor', 28, 'text-teal-400')}
          </div>
          <h2 class="text-xl font-semibold text-white mb-2 font-display">${t('onboarding.nameTitle')}</h2>
          <p class="text-white/50 text-sm">${t('onboarding.nameSubtitle')}</p>
        </div>

        <div class="mb-6">
          <label class="block text-sm text-white/60 mb-2">${t('onboarding.deviceNameLabel')}</label>
          <input
            type="text"
            id="onboarding-device-name"
            value="${escapeHtml(savedDeviceName)}"
            maxlength="50"
            enterkeyhint="next"
            autocorrect="off"
            spellcheck="false"
            placeholder="${t('onboarding.deviceNamePlaceholder')}"
            class="input w-full px-4 py-3 rounded-xl text-white"
            style="font-size: 1rem;"
          />
          <p id="onboarding-step1-error" class="text-red-400 text-xs mt-2 hidden"></p>
        </div>

        <button id="btn-onboarding-step1-continue" class="btn-primary w-full">
          ${icon('arrowRight', 18)}
          <span>${t('common.continue')}</span>
        </button>
      `;
    } else if (step === 'auth-choice') {
      const methodLabel = this.getSecureStorageLabel(secretStorageStatus?.method ?? null);
      stepContent = `
        <div class="text-center mb-6">
          <div class="w-16 h-16 rounded-2xl mx-auto mb-4 flex items-center justify-center glow-teal" style="background: linear-gradient(135deg, rgba(20, 184, 166, 0.2) 0%, rgba(13, 148, 136, 0.1) 100%); border: 1px solid rgba(20, 184, 166, 0.3);">
            ${icon('shield', 28, 'text-teal-400')}
          </div>
          <h2 class="text-xl font-semibold text-white mb-2 font-display">${t('onboarding.authTitle')}</h2>
          <p class="text-white/50 text-sm">${t('onboarding.authSubtitle')}</p>
        </div>

        <div class="space-y-3 mb-6">
          <!-- Recommended: Secure Storage -->
          <button id="btn-auth-secure-storage" class="w-full p-4 rounded-xl text-left transition-[transform,background-color,border-color] active:scale-[0.97]" style="background: rgba(20, 184, 166, 0.1); border: 1px solid rgba(20, 184, 166, 0.3);">
            <div class="flex items-start gap-3">
              <div class="w-10 h-10 rounded-lg flex items-center justify-center flex-shrink-0" style="background: rgba(20, 184, 166, 0.2);">
                ${icon('shield', 20, 'text-teal-400')}
              </div>
              <div class="flex-1">
                <div class="flex items-center gap-2 mb-1">
                  <span class="font-medium text-white">${escapeHtml(methodLabel)}</span>
                  <span class="text-[10px] px-1.5 py-0.5 rounded-full bg-teal-400/20 text-teal-400">${t('onboarding.recommended')}</span>
                </div>
                <p class="text-white/50 text-xs">${t('onboarding.authSecureDesc')}</p>
              </div>
            </div>
          </button>

          <!-- Alternative: PIN -->
          <button id="btn-auth-pin" class="w-full p-4 rounded-xl text-left transition-[transform,background-color,border-color] active:scale-[0.97] bg-white/5 border border-white/10">
            <div class="flex items-start gap-3">
              <div class="w-10 h-10 rounded-lg flex items-center justify-center flex-shrink-0 bg-white/10">
                ${icon('key', 20, 'text-white/60')}
              </div>
              <div class="flex-1">
                <span class="font-medium text-white block mb-1">${t('onboarding.authPinTitle')}</span>
                <p class="text-white/50 text-xs">${t('onboarding.authPinDesc')}</p>
              </div>
            </div>
          </button>
        </div>

        <p id="onboarding-auth-error" class="text-red-400 text-xs text-center mb-4 hidden"></p>

        <button id="btn-onboarding-auth-back" class="btn-secondary w-full">
          ${icon('arrowLeft', 18)}
          <span>${t('common.back')}</span>
        </button>
      `;
    } else if (step === 'pin-setup') {
      stepContent = `
        <div class="text-center mb-6">
          <div class="w-16 h-16 rounded-2xl mx-auto mb-4 flex items-center justify-center" style="background: linear-gradient(135deg, rgba(20, 184, 166, 0.2) 0%, rgba(13, 148, 136, 0.1) 100%); border: 1px solid rgba(20, 184, 166, 0.3);">
            ${icon('key', 28, 'text-teal-400')}
          </div>
          <h2 class="text-xl font-semibold text-white mb-2 font-display">${t('onboarding.pinTitle')}</h2>
          <p class="text-white/50 text-sm">${t('onboarding.pinSubtitle')}</p>
        </div>

        <div class="space-y-4 mb-6">
          <div>
            <label class="block text-sm text-white/60 mb-2">${t('onboarding.enterPin')}</label>
            <input
              type="password"
              id="onboarding-pin"
              inputmode="numeric"
              pattern="[0-9]*"
              maxlength="8"
              enterkeyhint="next"
              placeholder="••••"
              autocomplete="new-password"
              class="input w-full px-4 py-3 rounded-xl text-center text-xl tracking-[0.5em] font-mono"
              style="font-size: 1.25rem;"
            />
          </div>
          <div>
            <label class="block text-sm text-white/60 mb-2">${t('onboarding.confirmPin')}</label>
            <input
              type="password"
              id="onboarding-pin-confirm"
              inputmode="numeric"
              pattern="[0-9]*"
              maxlength="8"
              enterkeyhint="done"
              placeholder="••••"
              autocomplete="new-password"
              class="input w-full px-4 py-3 rounded-xl text-center text-xl tracking-[0.5em] font-mono"
              style="font-size: 1.25rem;"
            />
          </div>
          <p id="onboarding-step3-error" class="text-red-400 text-xs text-center hidden"></p>
        </div>

        <div class="space-y-3">
          <button id="btn-onboarding-complete" class="btn-primary w-full">
            ${icon('check', 18)}
            <span>${t('onboarding.completeSetup')}</span>
          </button>
          <button id="btn-onboarding-step2-back" class="btn-secondary w-full">
            ${icon('arrowLeft', 18)}
            <span>${t('common.back')}</span>
          </button>
        </div>
      `;
    }

    return `
      <div class="app-shell flex flex-col relative">
        <!-- Ambient background orbs -->
        <div class="orb orb-teal animate-float" style="width: 400px; height: 400px; top: -15%; left: -10%;"></div>
        <div class="orb orb-orange animate-float-delayed" style="width: 300px; height: 300px; bottom: 10%; right: -15%;"></div>

        <!-- Onboarding Content -->
        <div class="flex-1 flex flex-col items-center justify-center relative z-10 p-6 pt-safe-top pb-safe-bottom">
          <div class="w-full max-w-sm">
            <!-- Logo -->
            <div class="text-center mb-6">
              <img src="${logoDark}" alt="${t('app.logoAlt')}" class="w-16 h-16 mx-auto mb-2" />
              <h1 class="text-lg font-semibold text-white tracking-tight font-display">${t('onboarding.welcome')}</h1>
            </div>

            ${progressIndicator}
            ${stepContent}
          </div>
        </div>

        <!-- Toast Container -->
        <div id="toast-container" class="fixed bottom-20 left-4 right-4 flex flex-col gap-2 z-50">
          ${this.renderToastsContent()}
        </div>
      </div>
    `;
  }

  /**
   * Renders the reset confirmation modal.
   * Requires user to type "RESET" to confirm destructive action.
   */
  private closeResetConfirmation(): void {
    const modal = document.getElementById('reset-confirmation-modal');
    if (!modal) {
      store.set('showResetConfirmation', false);
      return;
    }
    if (modal.classList.contains('modal-closing')) return;
    modal.classList.add('modal-closing');
    modal.classList.remove('modal-open');
    if (this.resetModalCloseTimer !== null) {
      window.clearTimeout(this.resetModalCloseTimer);
    }
    this.resetModalCloseTimer = window.setTimeout(() => {
      this.resetModalCloseTimer = null;
      if (store.get('showResetConfirmation')) {
        store.set('showResetConfirmation', false);
      }
    }, 180);
  }

  private renderResetConfirmation(alreadyOpen = false): string {
    return `
      <div id="reset-confirmation-modal" class="fixed inset-0 modal-overlay${alreadyOpen ? ' modal-open' : ''} flex items-center justify-center z-50 p-4" role="dialog" aria-modal="true" aria-labelledby="reset-confirmation-title">
        <div class="modal-content p-6 max-w-sm w-full">
          <div class="text-center">
            <!-- Warning Icon -->
            <div class="w-16 h-16 rounded-2xl mx-auto mb-4 flex items-center justify-center" style="background: linear-gradient(135deg, rgba(239, 68, 68, 0.2) 0%, rgba(185, 28, 28, 0.1) 100%); border: 1px solid rgba(239, 68, 68, 0.3);">
              ${icon('alertTriangle', 28, 'text-red-400')}
            </div>

            <h2 id="reset-confirmation-title" class="text-xl font-semibold text-white mb-2 font-display">${t('reset.title')}</h2>
            <p class="text-white/50 text-sm mb-4">${t('reset.description')}</p>

            <!-- Warning List -->
            <div class="text-left mb-6 p-3 rounded-xl" style="background: rgba(239, 68, 68, 0.1); border: 1px solid rgba(239, 68, 68, 0.2);">
              <ul class="text-sm text-red-300/80 space-y-1">
                <li class="flex items-center gap-2">
                  ${icon('x', 14, 'text-red-400')}
                  <span>${t('reset.itemUnpaired')}</span>
                </li>
                <li class="flex items-center gap-2">
                  ${icon('x', 14, 'text-red-400')}
                  <span>${t('reset.itemHistory')}</span>
                </li>
                <li class="flex items-center gap-2">
                  ${icon('x', 14, 'text-red-400')}
                  <span>${t('reset.itemKeys')}</span>
                </li>
              </ul>
            </div>

            <!-- Confirmation Input -->
            <div class="mb-6">
              <label class="block text-sm text-white/60 mb-2">${t('reset.typeToConfirm', { token: '<span class="font-mono font-bold text-red-400">RESET</span>' })}</label>
              <input
                type="text"
                id="reset-confirmation-input"
                placeholder="${t('reset.placeholder')}"
                autocomplete="off"
                autocapitalize="characters"
                autocorrect="off"
                spellcheck="false"
                enterkeyhint="done"
                class="input w-full px-4 py-3 rounded-xl text-center text-white font-mono uppercase"
                style="font-size: 1rem;"
              />
              <p id="reset-error" class="text-red-400 text-xs text-center mt-2 hidden"></p>
            </div>

            <!-- Buttons -->
            <div class="space-y-3">
              <button id="btn-reset-confirm" class="btn-danger w-full">
                ${icon('trash', 18)}
                <span>${t('reset.confirm')}</span>
              </button>
              <button id="btn-reset-cancel" class="btn-secondary w-full">
                ${icon('arrowLeft', 18)}
                <span>${t('common.cancel')}</span>
              </button>
            </div>
          </div>
        </div>
      </div>
    `;
  }

  /**
   * Renders the clear history confirmation modal.
   */
  private renderClearHistoryConfirmModal(alreadyOpen = false): string {
    const count = store.get('clipboardHistory').length;
    return `
      <div class="fixed inset-0 modal-overlay${alreadyOpen ? ' modal-open' : ''} flex items-center justify-center z-50 p-4" role="dialog" aria-modal="true" aria-labelledby="clear-history-modal-title">
        <div class="modal-content p-5 max-w-xs w-full">
          <div class="text-center">
            <!-- Warning Icon -->
            <div class="w-12 h-12 rounded-xl mx-auto mb-3 flex items-center justify-center bg-red-500/15 border border-red-500/25">
              ${icon('trash', 22, 'text-red-400')}
            </div>

            <h2 id="clear-history-modal-title" class="text-lg font-semibold text-white mb-1 font-display">${t('clearHistory.title')}</h2>
            <p class="text-white/50 text-sm mb-5">
              ${t('clearHistory.body', { count, unit: formatItemUnit(count) })}
            </p>

            <!-- Buttons -->
            <div class="flex gap-3">
              <button id="btn-cancel-clear-history" class="btn-secondary flex-1 py-2.5">
                ${t('common.cancel')}
              </button>
              <button id="btn-confirm-clear-history" class="flex-1 py-2.5 rounded-full font-medium text-sm bg-red-500/20 text-red-400 border border-red-500/30 hover:bg-red-500/30 transition-colors">
                ${t('clearHistory.confirm')}
              </button>
            </div>
          </div>
        </div>
      </div>
    `;
  }

  private async refreshActiveTransfers(): Promise<void> {
    try {
      const transfers = await commands.getActiveTransfers();
      store.setActiveTransfers(transfers);
    } catch {
      // Ignore if command is unavailable
    }
  }

  private formatBytes(bytes: number): string {
    const ruLocale = getLocale() === 'ru';
    const units = ruLocale ? ['Б', 'КБ', 'МБ', 'ГБ'] : ['B', 'KB', 'MB', 'GB'];
    if (!Number.isFinite(bytes) || bytes <= 0) {
      return `0 ${units[0]}`;
    }
    let value = bytes;
    let unitIdx = 0;
    while (value >= 1024 && unitIdx < units.length - 1) {
      value /= 1024;
      unitIdx++;
    }
    const decimals = unitIdx === 0 ? 0 : value >= 100 ? 0 : 1;
    return `${value.toFixed(decimals)} ${units[unitIdx]}`;
  }

  private getTransferDisplayMeta(tr: TransferProgress) {
    const pct = tr.total > 0 ? Math.min(100, Math.max(0, Math.round((tr.bytes / tr.total) * 100))) : 0;
    const fillScale = (tr.status === 'done' ? 100 : pct) / 100;
    const fillStateClass =
      tr.status === 'waiting'
        ? 'is-waiting'
        : tr.status === 'done'
          ? 'is-done'
          : tr.status === 'failed'
            ? 'is-failed'
            : '';
    const statusText =
      tr.status === 'waiting'
        ? t('transfer.waiting')
        : tr.status === 'done'
          ? t('transfer.done')
          : tr.status === 'failed'
            ? t('transfer.failed')
            : `${this.formatBytes(tr.bytes)} / ${this.formatBytes(tr.total)} · ${pct}%`;
    const statusTextColor =
      tr.status === 'done'
        ? 'text-teal-400'
        : tr.status === 'failed'
          ? 'text-red-400'
          : tr.status === 'waiting'
            ? 'text-orange-400'
            : 'text-white/60';
    const canCancel = tr.status === 'active' || tr.status === 'waiting';
    return { fillScale, fillStateClass, statusText, statusTextColor, canCancel };
  }

  private renderActiveTransfers(): void {
    if (store.get('currentView') !== 'dashboard') return;
    const container = document.getElementById('active-transfers-container');
    if (!container) return;
    const transfers = store.get('transfers');
    container.classList.toggle('hidden', transfers.length === 0);

    const existingCards = Array.from(container.querySelectorAll<HTMLElement>('[data-transfer-id]'));
    const sameList =
      existingCards.length === transfers.length &&
      transfers.every(
        (tr, idx) =>
          existingCards[idx].getAttribute('data-transfer-id') === tr.id &&
          existingCards[idx].getAttribute('data-transfer-device') === tr.device,
      );

    if (!sameList) {
      container.innerHTML = this.renderActiveTransfersContent(transfers);
      return;
    }

    let needsFullRender = false;
    transfers.forEach((tr, idx) => {
      const card = existingCards[idx];
      const { fillScale, fillStateClass, statusText, statusTextColor, canCancel } = this.getTransferDisplayMeta(tr);
      const fillEl = card.querySelector<HTMLElement>('.transfer-progress-fill');
      const statusEl = card.querySelector<HTMLElement>('[data-transfer-status]');
      const cancelBtn = card.querySelector<HTMLElement>('[data-cancel-transfer]');

      if (!fillEl || !statusEl || (canCancel && !cancelBtn)) {
        needsFullRender = true;
        return;
      }

      fillEl.className = fillStateClass ? `transfer-progress-fill ${fillStateClass}` : 'transfer-progress-fill';
      fillEl.style.transform = `scaleX(${fillScale})`;
      statusEl.className = `font-mono tabular-nums shrink-0 ${statusTextColor}`;
      statusEl.textContent = statusText;
      if (!canCancel && cancelBtn) {
        cancelBtn.remove();
      }
    });

    if (needsFullRender) {
      container.innerHTML = this.renderActiveTransfersContent(transfers);
    }
  }

  private renderActiveTransfersContent(transfers: TransferProgress[]): string {
    return transfers.map((tr) => this.renderTransferItem(tr)).join('');
  }

  private renderTransferItem(tr: TransferProgress): string {
    const isSend = tr.direction === 'send';
    const safeName = escapeHtml(tr.name);
    const safeDevice = escapeHtml(tr.device);
    const directionText = isSend
      ? t('transfer.sendingTo', { device: safeDevice })
      : t('transfer.receivingFrom', { device: safeDevice });
    const { fillScale, fillStateClass, statusText, statusTextColor, canCancel } = this.getTransferDisplayMeta(tr);

    return `
      <div class="card p-3" data-transfer-id="${escapeHtml(tr.id)}" data-transfer-device="${safeDevice}">
        <div class="flex items-center gap-2.5 mb-2">
          <div class="${isSend ? 'icon-container-teal' : 'icon-container-orange'} shrink-0" style="width: 2rem; height: 2rem; border-radius: 0.625rem;">
            ${icon(isSend ? 'upload' : 'download', 15)}
          </div>
          <div class="flex-1 min-w-0">
            <p class="text-sm font-medium text-white truncate">${safeName}</p>
            <div class="flex items-center justify-between gap-2 text-xs text-white/50 mt-0.5">
              <span class="truncate">${directionText}</span>
              <span data-transfer-status class="font-mono tabular-nums shrink-0 ${statusTextColor}">${escapeHtml(statusText)}</span>
            </div>
          </div>
          ${
            canCancel
              ? `<button
            type="button"
            data-cancel-transfer="${escapeHtml(tr.id)}"
            class="p-1.5 rounded-lg text-white/40 hover:text-red-400 hover:bg-red-500/10 transition-colors shrink-0"
            title="${t('transfer.cancel')}"
            aria-label="${t('transfer.cancel')}"
          >
            ${icon('x', 14)}
          </button>`
              : ''
          }
        </div>
        <div class="transfer-progress-track">
          <div class="transfer-progress-fill${fillStateClass ? ` ${fillStateClass}` : ''}" style="transform: scaleX(${fillScale})"></div>
        </div>
      </div>
    `;
  }

  private async openImagePreviewModal(item: ClipboardEntry): Promise<void> {
    this.lightboxCleanup?.();
    document.getElementById('image-preview-lightbox')?.remove();

    const triggerEl = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const overlay = document.createElement('div');
    overlay.id = 'image-preview-lightbox';
    overlay.className = 'lightbox-overlay';
    overlay.setAttribute('role', 'dialog');
    overlay.setAttribute('aria-modal', 'true');
    overlay.setAttribute('aria-label', t('clipboard.imagePreviewTitle'));

    const initialSrc = isSafeImageDataUrl(item.thumbnail) ? item.thumbnail : '';
    const deviceBadgeClass = item.is_local ? 'bg-teal-500/10 text-teal-400' : 'bg-orange-500/10 text-orange-400';
    const deviceIcon = item.is_local ? icon('monitor', 10) : icon('download', 10);
    const deviceLabel = item.is_local ? t('clipboard.local') : escapeHtml(item.origin_device_name);

    overlay.innerHTML = `
      <div class="lightbox-card">
        <div class="lightbox-header">
          <div class="lightbox-header-info">
            <span class="lightbox-title">${escapeHtml(item.content)}</span>
            <span class="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-xs font-medium ${deviceBadgeClass}">
              ${deviceIcon}
              ${deviceLabel}
            </span>
          </div>
          <button
            type="button"
            data-lightbox-close
            class="lightbox-close-icon"
            title="${t('clipboard.closePreview')}"
            aria-label="${t('clipboard.closePreview')}"
          >
            ${icon('x', 18)}
          </button>
        </div>
        <div class="lightbox-stage">
          <img id="lightbox-image" class="lightbox-img${initialSrc ? '' : ' hidden'}" alt="${escapeHtml(item.content)}" />
          <p id="lightbox-note" class="lightbox-note hidden"></p>
        </div>
        <div class="lightbox-footer">
          <button type="button" data-lightbox-copy class="btn-primary">
            ${icon('copy', 16)}
            <span>${t('clipboard.copyImage')}</span>
          </button>
          <button type="button" data-lightbox-close class="btn-secondary">
            ${t('clipboard.closePreview')}
          </button>
        </div>
      </div>
    `;

    const imgEl = overlay.querySelector<HTMLImageElement>('#lightbox-image');
    if (imgEl && initialSrc) {
      imgEl.src = initialSrc;
    }
    const noteEl = overlay.querySelector<HTMLElement>('#lightbox-note');
    const copyBtn = overlay.querySelector<HTMLButtonElement>('[data-lightbox-copy]');

    let closed = false;
    let copyResetTimer: number | null = null;

    const close = () => {
      if (closed) return;
      closed = true;
      if (copyResetTimer !== null) {
        window.clearTimeout(copyResetTimer);
        copyResetTimer = null;
      }
      document.removeEventListener('keydown', onKeyDown);
      overlay.classList.add('lightbox-closing');
      overlay.classList.remove('lightbox-open');
      window.setTimeout(() => overlay.remove(), 160);
      if (this.lightboxCleanup === close) {
        this.lightboxCleanup = null;
      }
      if (triggerEl && triggerEl.isConnected) {
        triggerEl.focus();
      }
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        close();
      }
    };

    this.lightboxCleanup = close;
    document.addEventListener('keydown', onKeyDown);

    overlay.addEventListener('click', (e) => {
      if (e.target === overlay) {
        close();
      }
    });

    overlay.querySelectorAll('[data-lightbox-close]').forEach((btn) => {
      btn.addEventListener('click', close);
    });

    copyBtn?.addEventListener('click', async () => {
      if (copyBtn.disabled) return;
      try {
        await commands.copyHistoryEntry(item.id);
      } catch (error) {
        store.addToast(getErrorMessage(error), 'error');
        return;
      }

      copyBtn.innerHTML = `${icon('check', 16)}<span>${t('clipboard.copyImage')}</span>`;
      copyBtn.classList.add('copied');

      if (copyResetTimer !== null) {
        window.clearTimeout(copyResetTimer);
      }
      copyResetTimer = window.setTimeout(() => {
        if (!closed) {
          copyBtn.innerHTML = `${icon('copy', 16)}<span>${t('clipboard.copyImage')}</span>`;
          copyBtn.classList.remove('copied');
        }
      }, 800);
    });

    document.body.appendChild(overlay);
    requestAnimationFrame(() => {
      if (!closed) overlay.classList.add('lightbox-open');
    });
    overlay.querySelector<HTMLButtonElement>('[data-lightbox-close]')?.focus();

    try {
      const res = await commands.getHistoryImage(item.id);
      if (closed) return;

      if (res && isSafeImageDataUrl(res.data_url) && imgEl) {
        imgEl.src = res.data_url;
        imgEl.classList.remove('hidden');
      }

      if (!res || !res.is_full_res) {
        if (noteEl) {
          noteEl.textContent = t('clipboard.previewOnlyNote');
          noteEl.classList.remove('hidden');
        }
        if (copyBtn) {
          copyBtn.disabled = true;
        }
      }
    } catch (error) {
      if (closed) return;
      if (noteEl) {
        noteEl.textContent = t('clipboard.previewOnlyNote');
        noteEl.classList.remove('hidden');
      }
      if (copyBtn) {
        copyBtn.disabled = true;
      }
      console.error('Failed to load history image preview:', error);
    }
  }

  private renderClipboardItem(item: ClipboardEntry, hideContent = false): string {
    const isLocal = item.is_local;
    // Escape HTML to prevent XSS attacks from malicious clipboard content
    const isImage = !!item.content_type;
    const hasThumb = isImage && isSafeImageDataUrl(item.thumbnail);
    const safeContent = hideContent
      ? '••••••••••••••••'
      : hasThumb
        ? escapeHtml(item.content)
        : isImage
          ? `🖼 ${escapeHtml(item.content)}`
          : escapeHtml(truncate(item.content, 120));
    const itemClass = isLocal ? 'clipboard-item-local' : 'clipboard-item-remote';
    const thumbHtml = hasThumb
      ? `<button type="button" data-preview-image="${item.id}" class="clipboard-thumb-btn" title="${t('clipboard.previewImage')}" aria-label="${t('clipboard.previewImage')}"><img src="${item.thumbnail}" alt="" class="clipboard-thumb ${hideContent ? 'clipboard-thumb-hidden' : ''}" /><span class="clipboard-thumb-mask ${hideContent ? '' : 'hidden'}">${icon('eyeOff', 16)}</span></button>`
      : '';
    return `
      <div class="card p-3 group cursor-pointer clipboard-item ${itemClass}" data-id="${item.id}">
        <div class="flex items-start justify-between gap-3">
          ${thumbHtml}
          <div class="flex-1 min-w-0">
            <p class="text-sm text-white/90 break-words line-clamp-2 leading-relaxed ${hideContent ? 'select-none font-mono' : ''}">${safeContent}</p>
            <div class="flex items-center gap-2 mt-2">
              <span class="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-xs font-medium ${isLocal ? 'bg-teal-500/10 text-teal-400' : 'bg-orange-500/10 text-orange-400'}">
                ${isLocal ? icon('monitor', 10) : icon('download', 10)}
                ${isLocal ? t('clipboard.local') : escapeHtml(item.origin_device_name)}
              </span>
              <span class="text-xs text-white/30 font-mono tabular-nums">${formatTime(item.timestamp)}</span>
            </div>
          </div>
          <button
            data-copy="${item.id}"
            class="copy-btn p-2 rounded-lg text-white/30 hover:text-teal-400 hover:bg-teal-500/10 transition-colors flex-shrink-0"
            title="${t('clipboard.copyTooltip')}"
          >
            ${icon('copy', 16)}
          </button>
        </div>
      </div>
    `;
  }

  private renderTransportBadge(connectionType?: PeerConnectionType): string {
    if (!connectionType) return '';
    const label = t(`peers.transport.${connectionType}`);
    const title = t(`peers.transport.${connectionType}Title`);
    return `<span class="peer-transport-badge peer-transport-badge--${connectionType}" title="${escapeHtml(title)}">${escapeHtml(label)}</span>`;
  }

  private renderPairedPeer(peer: PairedPeer, isOnline: boolean): string {
    const safeName = escapeHtml(peer.device_name);
    const connectionType = isOnline ? store.get('onlinePeerTypes')[peer.peer_id] : undefined;

    return `
      <div class="card p-3 flex items-center justify-between gap-2 ${isOnline ? 'peer-card-online' : 'peer-card-offline'}">
        <div class="flex items-center gap-3 min-w-0">
          <div class="relative shrink-0 ${isOnline ? 'icon-container-green' : 'icon-container-muted'}">
            ${icon('monitor', 18)}${isOnline ? '<span class="peer-avatar-dot" aria-hidden="true"></span>' : ''}
          </div>
          <div class="min-w-0">
            <p class="text-sm font-medium truncate ${isOnline ? 'text-white' : 'text-white/60'}">${safeName}</p>
            ${
              isOnline
                ? `<div class="flex items-center flex-wrap gap-1.5 mt-0.5"><p class="inline-flex items-center gap-1.5 text-xs font-medium peer-status-text-online"><span class="peer-status-dot peer-status-dot-online"></span><span>${t('peers.statusOnline')}</span></p>${this.renderTransportBadge(connectionType)}</div>`
                : `<p class="inline-flex items-center gap-1.5 text-xs peer-status-text-offline mt-0.5"><span class="peer-status-dot peer-status-dot-offline"></span><span>${t('peers.statusOffline')}</span></p>`
            }
          </div>
        </div>
        <button
          type="button"
          data-unpair="${escapeHtml(peer.peer_id)}"
          class="p-2 rounded-lg shrink-0 text-white/30 hover:text-red-400 hover:bg-red-500/10 transition-colors"
          title="${t('peers.unpairTooltip')}"
          aria-label="${t('peers.unpairTooltip')}"
        >
          ${icon('unlink', 16)}
        </button>
      </div>
    `;
  }

  private renderDiscoveredPeer(peer: DiscoveredPeer): string {
    const safeName = peer.device_name ? escapeHtml(peer.device_name) : t('peers.unknownDevice');
    return `
      <div class="card p-3 flex items-center justify-between gap-2">
        <div class="flex items-center gap-3 min-w-0">
          <div class="icon-container-orange shrink-0">
            ${icon('smartphone', 18)}
          </div>
          <div class="min-w-0">
            <p class="text-sm font-medium text-white truncate">${safeName}</p>
            <p class="text-xs text-white/40 tabular-nums">${t('peers.discoveredTime', { time: formatTime(peer.discovered_at) })}</p>
          </div>
        </div>
        <button
          data-pair="${peer.peer_id}"
          class="btn-primary text-xs px-4 py-1.5 shrink-0"
        >
          ${t('common.pair')}
        </button>
      </div>
    `;
  }

  private formatShortcutParts(shortcut: string): string[] {
    if (!shortcut.trim()) return [];
    const mac = isMac();
    return shortcut
      .split('+')
      .map((part) => part.trim())
      .filter((part) => part.length > 0)
      .map((part) => {
        const lower = part.toLowerCase();
        if (lower === 'commandorcontrol' || lower === 'cmdorctrl') return mac ? '⌘' : 'Ctrl';
        if (lower === 'super' || lower === 'command' || lower === 'cmd') return '⌘';
        if (lower === 'control' || lower === 'ctrl') return 'Ctrl';
        if (lower === 'alt' || lower === 'option') return mac ? '⌥' : 'Alt';
        if (lower === 'shift') return mac ? '⇧' : 'Shift';
        if (lower in KEY_DISPLAY_LABELS) return KEY_DISPLAY_LABELS[lower];
        const keyMatch = /^key([a-z])$/i.exec(part);
        if (keyMatch) return keyMatch[1].toUpperCase();
        const digitMatch = /^digit([0-9])$/i.exec(part);
        if (digitMatch) return digitMatch[1];
        return part.toUpperCase();
      });
  }

  private renderShortcutKeycaps(shortcut: string): string {
    if (!shortcut.trim()) {
      return `<span class="text-xs text-white/40">${t('settings.shortcutDisabled')}</span>`;
    }
    const parts = this.formatShortcutParts(shortcut);
    if (parts.length === 0) {
      return `<span class="text-xs text-white/40">${t('settings.shortcutDisabled')}</span>`;
    }
    return parts.map((part) => `<kbd class="shortcut-kbd">${escapeHtml(part)}</kbd>`).join('+');
  }

  private keyboardEventToShortcut(e: KeyboardEvent): string | null {
    if (MODIFIER_CODES.has(e.code)) {
      return null;
    }

    const modifiers: string[] = [];
    if (isMac()) {
      if (e.metaKey) modifiers.push('CommandOrControl');
      if (e.ctrlKey) modifiers.push('Control');
    } else {
      if (e.ctrlKey) modifiers.push('CommandOrControl');
      if (e.metaKey) modifiers.push('Super');
    }
    if (e.altKey) modifiers.push('Alt');
    if (e.shiftKey) modifiers.push('Shift');

    if (modifiers.length === 0) {
      return null;
    }

    let key: string | null = null;
    const keyMatch = /^Key([A-Z])$/.exec(e.code);
    if (keyMatch) {
      key = keyMatch[1];
    } else {
      const digitMatch = /^Digit([0-9])$/.exec(e.code);
      if (digitMatch) {
        key = digitMatch[1];
      } else if (/^F([1-9]|1[0-2])$/.test(e.code)) {
        key = e.code;
      } else if (e.code in CODE_TO_KEY) {
        key = CODE_TO_KEY[e.code];
      }
    }

    if (!key) {
      return null;
    }

    return [...modifiers, key].join('+');
  }

  private startShortcutRecording(): void {
    this.stopShortcutRecording(false);

    const display = document.getElementById('shortcut-display');
    if (display) {
      display.innerHTML = `<span class="text-xs text-teal-400 animate-pulse">${t('settings.shortcutRecording')}</span>`;
    }
    const recordBtn = document.getElementById('btn-record-shortcut');
    if (recordBtn) {
      recordBtn.textContent = t('common.cancel');
    }

    const onKeyDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();

      if (e.code === 'Escape' || e.key === 'Escape') {
        this.stopShortcutRecording();
        return;
      }

      if ((e.key === 'Backspace' || e.key === 'Delete') && !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey) {
        this.stopShortcutRecording(false);
        void this.saveGlobalShortcut('');
        return;
      }

      if (MODIFIER_CODES.has(e.code)) {
        return;
      }

      if (!e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey) {
        store.addToast(t('settings.shortcutNeedModifier'), 'info');
        return;
      }

      const combo = this.keyboardEventToShortcut(e);
      if (!combo) {
        return;
      }

      this.stopShortcutRecording(false);
      void this.saveGlobalShortcut(combo);
    };

    window.addEventListener('keydown', onKeyDown, true);
    this.shortcutRecordingCleanup = () => {
      window.removeEventListener('keydown', onKeyDown, true);
    };
  }

  private stopShortcutRecording(restoreDisplay = true): void {
    if (this.shortcutRecordingCleanup) {
      this.shortcutRecordingCleanup();
      this.shortcutRecordingCleanup = null;
    }
    if (restoreDisplay) {
      const current = store.get('settings').global_shortcut ?? DEFAULT_GLOBAL_SHORTCUT;
      this.syncShortcutUI(current);
    }
    const recordBtn = document.getElementById('btn-record-shortcut');
    if (recordBtn) {
      recordBtn.textContent = t('settings.shortcutChange');
    }
  }

  private syncShortcutUI(shortcut: string): void {
    const display = document.getElementById('shortcut-display');
    if (display && !this.shortcutRecordingCleanup) {
      display.innerHTML = this.renderShortcutKeycaps(shortcut);
    }
    const resetBtn = document.getElementById('btn-reset-shortcut');
    if (resetBtn) {
      resetBtn.classList.toggle('hidden', shortcut === DEFAULT_GLOBAL_SHORTCUT);
    }
  }

  private async saveGlobalShortcut(shortcut: string): Promise<void> {
    const oldSettings = store.get('settings');
    const previousShortcut = oldSettings.global_shortcut ?? DEFAULT_GLOBAL_SHORTCUT;
    this.syncShortcutUI(shortcut);
    const settings = { ...oldSettings, global_shortcut: shortcut };
    try {
      await commands.updateSettings(settings);
      store.set('settings', settings);
    } catch (error) {
      this.syncShortcutUI(previousShortcut);
      store.addToast(t('toast.updateSettingsFailed', { error: getErrorMessage(error) }), 'error');
    }
  }

  private renderClipboardEmptyState(): string {
    const parts = this.formatShortcutParts(store.get('settings').global_shortcut ?? DEFAULT_GLOBAL_SHORTCUT);
    const shortcutHint =
      isDesktop() && parts.length > 0
        ? `<p class="text-white/25 text-[11px] mt-3">
          ${parts.map((part) => `<kbd class="shortcut-kbd">${escapeHtml(part)}</kbd>`).join('\n          <span class="text-white/20">+</span>\n          ')}
          <span class="ml-1.5">${t('dashboard.shortcutHint')}</span>
        </p>`
        : '';

    return `
      <div class="empty-state text-center py-12">
        <div class="empty-state-icon">
          ${icon('clipboard', 28, 'text-white/25')}
        </div>
        <p class="text-white/60 text-sm font-semibold tracking-tight">${t('dashboard.emptyTitle')}</p>
        <p class="text-white/35 text-xs mt-1.5">${t('dashboard.emptySubtitle')}</p>
        ${shortcutHint}
      </div>
    `;
  }

  private renderToastsContent(): string {
    const toasts = store.get('toasts');
    return toasts.map((toast) => this.renderToast(toast, true)).join('');
  }

  private renderToasts(): void {
    const container = $('#toast-container');
    if (!container) return;

    const toasts = store.get('toasts');
    const activeIds = new Set(toasts.map((toast) => toast.id));
    const existingIds = new Set<string>();

    container.querySelectorAll<HTMLElement>('[data-toast-id]').forEach((el) => {
      const id = el.getAttribute('data-toast-id');
      if (!id) return;
      if (!activeIds.has(id)) {
        if (!el.classList.contains('toast-leaving')) {
          el.classList.add('toast-leaving');
          el.classList.remove('toast-visible');
          window.setTimeout(() => el.remove(), 160);
        }
        return;
      }
      if (!el.classList.contains('toast-leaving')) {
        existingIds.add(id);
      }
    });

    for (const toast of toasts) {
      if (existingIds.has(toast.id)) continue;
      const wrapper = document.createElement('div');
      wrapper.innerHTML = this.renderToast(toast, false);
      const toastEl = wrapper.firstElementChild as HTMLElement | null;
      if (!toastEl) continue;
      container.appendChild(toastEl);
      requestAnimationFrame(() => {
        if (toastEl.isConnected && !toastEl.classList.contains('toast-leaving')) {
          toastEl.classList.add('toast-visible');
        }
      });
    }
  }

  private renderToast(toast: Toast, visible = false): string {
    const toastClass =
      toast.type === 'success' ? 'toast-success' : toast.type === 'error' ? 'toast-error' : 'toast-info';

    return `
      <div class="toast ${toastClass}${visible ? ' toast-visible' : ''}" data-toast-id="${escapeHtml(toast.id)}">
        <div class="flex items-center gap-2">
          ${toast.type === 'success' ? icon('check', 16) : toast.type === 'error' ? icon('x', 16) : icon('clipboard', 16)}
          <span class="text-sm font-medium">${toast.message}</span>
        </div>
        <button type="button" data-dismiss-toast="${escapeHtml(toast.id)}" class="p-1 hover:opacity-60 transition-opacity" aria-label="${escapeHtml(t('clipboard.closePreview'))}">
          ${icon('x', 14)}
        </button>
      </div>
    `;
  }

  private renderPairingModalContent(alreadyOpen = false): string {
    const session = store.get('activePairingSession');
    const mode = store.get('pairingModalMode');

    if (!session) return '';

    // Escape peer name to prevent XSS from malicious device names
    const safePeerName = session.peer_name ? escapeHtml(session.peer_name) : null;

    let content = '';

    if (mode === 'respond') {
      content = `
        <div class="text-center">
          <div class="icon-container-teal icon-container-lg mx-auto mb-4" style="width: 4rem; height: 4rem;">
            ${icon('link', 28)}
          </div>
          <h3 id="pairing-modal-title" class="text-lg font-semibold text-white mb-2 tracking-tight font-display">${t('pairing.requestTitle')}</h3>
          <p class="text-white/50 mb-6">${t('pairing.wantsToPair', { device: safePeerName || t('pairing.aDevice') })}</p>
          <div class="flex gap-3">
            <button id="btn-reject-pairing" class="btn-secondary flex-1">
              ${t('common.reject')}
            </button>
            <button id="btn-accept-pairing" class="btn-primary flex-1">
              ${t('common.accept')}
            </button>
          </div>
        </div>
      `;
    } else if (mode === 'confirm' && session.pin) {
      const isInitiator = session.is_initiator;
      const pinDigits = session.pin
        .split('')
        .map((d) => `<span class="pin-digit">${d}</span>`)
        .join('');

      const buttonArea = isInitiator
        ? `
          <div class="flex gap-3">
            <button id="btn-cancel-pairing" class="btn-secondary flex-1">
              ${t('common.cancel')}
            </button>
            <button id="btn-confirm-pin" class="btn-primary flex-1">
              ${t('common.confirm')}
            </button>
          </div>
        `
        : `
          <p class="text-white/40 text-sm mb-4">${t('pairing.waitingConfirm')}</p>
          <button id="btn-cancel-pairing" class="btn-secondary">
            ${t('common.cancel')}
          </button>
        `;

      content = `
        <div class="text-center">
          <div class="icon-container-green icon-container-lg mx-auto mb-4" style="width: 4rem; height: 4rem;">
            ${icon('check', 28)}
          </div>
          <h3 id="pairing-modal-title" class="text-lg font-semibold text-white mb-2 tracking-tight font-display">${t('pairing.confirmPinTitle')}</h3>
          <p class="text-white/50 mb-6">${t('pairing.verifyPinHint')}</p>
          <div class="pin-display mx-auto mb-6">
            ${pinDigits}
          </div>
          ${buttonArea}
        </div>
      `;
    } else if (mode === 'initiate') {
      content = `
        <div class="text-center">
          <div class="mx-auto mb-4">
            ${icon('loader', 48, 'text-teal-400 animate-spin')}
          </div>
          <h3 id="pairing-modal-title" class="text-lg font-semibold text-white mb-2 tracking-tight font-display">${t('pairing.inProgressTitle')}</h3>
          <p class="text-white/50 mb-4">${t('pairing.waitingForDevice', { device: safePeerName || t('pairing.deviceFallback') })}</p>
          <p class="text-xs text-white/30 mb-6">${t('pairing.keepOpenModalHint')}</p>
          <button id="btn-cancel-pairing" class="btn-secondary">
            ${t('common.cancel')}
          </button>
        </div>
      `;
    }

    return `
      <div class="fixed inset-0 modal-overlay${alreadyOpen ? ' modal-open' : ''} flex items-center justify-center z-50" role="dialog" aria-modal="true" aria-labelledby="pairing-modal-title">
        <div class="modal-content p-6 m-4 max-w-sm w-full">
          ${content}
        </div>
      </div>
    `;
  }

  private renderPairingModal(): void {
    if (this.modalRenderPending) return;
    this.modalRenderPending = true;

    queueMicrotask(() => {
      this.modalRenderPending = false;
      const modal = $('#pairing-modal');
      if (!modal) return;

      const show = store.get('showPairingModal');
      if (show) {
        if (this.pairingModalCloseTimer !== null) {
          window.clearTimeout(this.pairingModalCloseTimer);
          this.pairingModalCloseTimer = null;
        }
        const wasOpen =
          !modal.classList.contains('hidden') && !!modal.querySelector('.modal-overlay.modal-open:not(.modal-closing)');
        modal.className = '';
        modal.innerHTML = this.renderPairingModalContent(wasOpen);
        if (!wasOpen) {
          const overlay = modal.querySelector('.modal-overlay');
          if (overlay) {
            requestAnimationFrame(() => {
              if (overlay.isConnected && store.get('showPairingModal')) {
                overlay.classList.add('modal-open');
              }
            });
          }
        }
        return;
      }

      const overlay = modal.querySelector('.modal-overlay');
      if (overlay && !modal.classList.contains('hidden')) {
        if (overlay.classList.contains('modal-closing') && this.pairingModalCloseTimer !== null) return;
        overlay.classList.add('modal-closing');
        overlay.classList.remove('modal-open');
        if (this.pairingModalCloseTimer !== null) {
          window.clearTimeout(this.pairingModalCloseTimer);
        }
        this.pairingModalCloseTimer = window.setTimeout(() => {
          this.pairingModalCloseTimer = null;
          if (!store.get('showPairingModal')) {
            modal.className = 'hidden';
            modal.innerHTML = '';
          }
        }, 180);
      } else {
        modal.className = 'hidden';
        modal.innerHTML = '';
      }
    });
  }

  private updateClearHistoryModal(): void {
    const modal = $('#clear-history-modal');
    if (!modal) return;

    const show = store.get('showClearHistoryConfirm');
    if (show) {
      if (this.clearHistoryModalCloseTimer !== null) {
        window.clearTimeout(this.clearHistoryModalCloseTimer);
        this.clearHistoryModalCloseTimer = null;
      }
      const wasOpen =
        !modal.classList.contains('hidden') && !!modal.querySelector('.modal-overlay.modal-open:not(.modal-closing)');
      modal.className = '';
      modal.innerHTML = this.renderClearHistoryConfirmModal(wasOpen);
      if (!wasOpen) {
        const overlay = modal.querySelector('.modal-overlay');
        if (overlay) {
          requestAnimationFrame(() => {
            if (overlay.isConnected && store.get('showClearHistoryConfirm')) {
              overlay.classList.add('modal-open');
            }
          });
        }
      }
      return;
    }

    const overlay = modal.querySelector('.modal-overlay');
    if (overlay && !modal.classList.contains('hidden')) {
      if (overlay.classList.contains('modal-closing')) return;
      overlay.classList.add('modal-closing');
      overlay.classList.remove('modal-open');
      if (this.clearHistoryModalCloseTimer !== null) {
        window.clearTimeout(this.clearHistoryModalCloseTimer);
      }
      this.clearHistoryModalCloseTimer = window.setTimeout(() => {
        this.clearHistoryModalCloseTimer = null;
        if (!store.get('showClearHistoryConfirm')) {
          modal.className = 'hidden';
          modal.innerHTML = '';
        }
      }, 180);
    } else {
      modal.className = 'hidden';
      modal.innerHTML = '';
    }
  }

  private renderPeersList(): void {
    const view = store.get('currentView');
    if (view === 'peers') {
      const content = $('main');
      if (content) {
        content.innerHTML = this.renderPeersView();
      }
    } else if (view === 'dashboard') {
      // Update the paired count on dashboard
      const countEl = $('#paired-count');
      if (countEl) {
        const count = store.get('pairedPeers').length;
        countEl.textContent = t('dashboard.pairedCount', { count, unit: formatPairedUnit(count) });
      }
    }
  }

  private renderClipboardHistory(): void {
    const view = store.get('currentView');
    if (view === 'dashboard') {
      const history = store.get('clipboardHistory');
      const hideContent = store.get('settings').hide_clipboard_content;

      // Update the clipboard count in header
      const countEl = $('#clipboard-count');
      if (countEl) {
        countEl.textContent = `(${history.length})`;
      }

      // Update the full clipboard history list
      const container = $('#clipboard-history-list');
      if (container) {
        const reduceMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
        const prevItems = Array.from(container.querySelectorAll<HTMLElement>('.clipboard-item[data-id]'));
        const prevFirstId = prevItems.length > 0 ? prevItems[0].getAttribute('data-id') : null;
        const prevTops = new Map<string, number>();

        if (!reduceMotion) {
          for (const el of prevItems) {
            const id = el.getAttribute('data-id');
            if (id) {
              prevTops.set(id, el.getBoundingClientRect().top);
            }
          }
        }

        const copiedBtn = container.querySelector<HTMLElement>('[data-copy].copied');
        const copiedItemId = copiedBtn ? copiedBtn.getAttribute('data-copy') : null;
        if (copiedBtn) {
          const existingTimer = this.copyResetTimers.get(copiedBtn);
          if (existingTimer !== undefined) {
            window.clearTimeout(existingTimer);
            this.copyResetTimers.delete(copiedBtn);
          }
        }

        container.innerHTML =
          history.length > 0
            ? history.map((item) => this.renderClipboardItem(item, hideContent)).join('')
            : this.renderClipboardEmptyState();

        const pending = this.pendingCopyPromote;
        let promoted: { oldId: string; contentHash: string; oldTop: number | null; at: number } | null = null;
        if (pending && Date.now() - pending.at < 2000 && history.length > 0) {
          const top = history[0];
          if (top.id === pending.oldId || top.content_hash === pending.contentHash) {
            promoted = pending;
            this.pendingCopyPromote = null;
          }
        } else if (pending && Date.now() - pending.at >= 2000) {
          this.pendingCopyPromote = null;
        }

        const nextItems = Array.from(container.querySelectorAll<HTMLElement>('.clipboard-item[data-id]'));
        const newFirstId = nextItems.length > 0 ? nextItems[0].getAttribute('data-id') : null;
        const scrollEl = container.parentElement;

        if (promoted && nextItems.length > 0) {
          const topCopyBtn = nextItems[0].querySelector<HTMLElement>('[data-copy]');
          if (topCopyBtn) {
            const existingTimer = this.copyResetTimers.get(topCopyBtn);
            if (existingTimer !== undefined) {
              window.clearTimeout(existingTimer);
            }
            topCopyBtn.innerHTML = icon('check', 16);
            topCopyBtn.classList.add('copied');
            const timer = window.setTimeout(() => {
              this.copyResetTimers.delete(topCopyBtn);
              topCopyBtn.innerHTML = icon('copy', 16);
              topCopyBtn.classList.remove('copied');
            }, 800);
            this.copyResetTimers.set(topCopyBtn, timer);
          }
          if (scrollEl && scrollEl.scrollTop > 0) {
            scrollEl.scrollTo({ top: 0, behavior: reduceMotion ? 'auto' : 'smooth' });
          }
        } else if (copiedItemId) {
          const nextCopiedBtn = Array.from(container.querySelectorAll<HTMLElement>('[data-copy]')).find(
            (btn) => btn.getAttribute('data-copy') === copiedItemId,
          );
          if (nextCopiedBtn) {
            const existingTimer = this.copyResetTimers.get(nextCopiedBtn);
            if (existingTimer !== undefined) {
              window.clearTimeout(existingTimer);
            }
            nextCopiedBtn.innerHTML = icon('check', 16);
            nextCopiedBtn.classList.add('copied');
            const timer = window.setTimeout(() => {
              this.copyResetTimers.delete(nextCopiedBtn);
              nextCopiedBtn.innerHTML = icon('copy', 16);
              nextCopiedBtn.classList.remove('copied');
            }, 800);
            this.copyResetTimers.set(nextCopiedBtn, timer);
          }
        }

        if (!reduceMotion && (prevTops.size > 0 || promoted?.oldTop !== null)) {
          const moved: HTMLElement[] = [];

          for (let idx = 0; idx < nextItems.length; idx++) {
            const el = nextItems[idx];
            const id = el.getAttribute('data-id');
            if (!id) continue;
            const isPromotedTop = idx === 0 && (Boolean(promoted) || (id === newFirstId && newFirstId !== prevFirstId));
            const oldTop = prevTops.get(id) ?? (isPromotedTop ? (promoted?.oldTop ?? undefined) : undefined);
            if (oldTop === undefined) continue;
            const deltaY = oldTop - el.getBoundingClientRect().top;
            if (isPromotedTop && deltaY > 1) {
              const effectiveDeltaY = scrollEl
                ? Math.min(deltaY, Math.max(240, scrollEl.clientHeight))
                : Math.min(deltaY, 1600);
              el.style.transition = 'none';
              el.style.transform = `translateY(${effectiveDeltaY}px)`;
              el.classList.add('is-promoting');
              moved.push(el);
            } else if (Math.abs(deltaY) > 1 && Math.abs(deltaY) < 1600) {
              el.style.transition = 'none';
              el.style.transform = `translateY(${deltaY}px)`;
              moved.push(el);
            }
          }

          if (moved.length > 0) {
            void container.offsetHeight;
            for (const el of moved) {
              el.style.transition = 'transform 280ms var(--ease-out)';
              el.style.transform = '';
            }
            window.setTimeout(() => {
              for (const el of moved) {
                if (el.isConnected) {
                  el.style.transition = '';
                  el.classList.remove('is-promoting');
                }
              }
            }, 300);
          }
        }
      }
    }
  }

  private clearAutoLockTimer(): void {
    if (this.autoLockTimer) {
      clearTimeout(this.autoLockTimer);
      this.autoLockTimer = null;
    }
  }

  /**
   * Lock immediately when wall-clock elapsed time since last activity exceeds auto_lock_minutes.
   */
  private checkIdleAutoLock(): boolean {
    const settings = store.get('settings');
    const vaultStatus = store.get('vaultStatus');

    if (this.hasWindowLock() && settings.auto_lock_minutes > 0 && vaultStatus === 'Unlocked') {
      const timeoutMs = settings.auto_lock_minutes * 60 * 1000;
      if (Date.now() - this.lastActivityAt >= timeoutMs) {
        this.clearAutoLockTimer();
        if (!this.autoLockInFlight) {
          this.autoLockInFlight = true;
          void (async () => {
            try {
              await commands.lockVault();
              store.addToast(t('toast.windowAutoLocked'), 'info');
            } catch (error) {
              console.error('Failed to auto-lock vault:', error);
            } finally {
              this.autoLockInFlight = false;
            }
          })();
        }
        return true;
      }
    }

    return false;
  }

  /**
   * Reset the auto-lock timer based on current settings.
   * Called on user activity and when settings change.
   */
  private resetAutoLockTimer(markActivity = true): void {
    this.clearAutoLockTimer();

    if (markActivity) {
      this.lastActivityAt = Date.now();
    }

    const settings = store.get('settings');
    const vaultStatus = store.get('vaultStatus');

    // Only set timer if window lock is enabled, auto-lock is enabled, and vault is unlocked
    if (this.hasWindowLock() && settings.auto_lock_minutes > 0 && vaultStatus === 'Unlocked') {
      const timeoutMs = settings.auto_lock_minutes * 60 * 1000;
      const remainingMs = Math.max(0, timeoutMs - (Date.now() - this.lastActivityAt));
      this.autoLockTimer = setTimeout(() => {
        void this.checkIdleAutoLock();
      }, remainingMs);
    }
  }

  /**
   * Setup activity tracking to reset the auto-lock timer.
   * Listens for user interactions, focus/visibility resume, and vault/settings changes.
   */
  private setupActivityTracking(): void {
    const activityEvents = ['mousedown', 'keydown', 'touchstart', 'scroll'];
    activityEvents.forEach((eventType) => {
      document.addEventListener(
        eventType,
        () => {
          if (!this.checkIdleAutoLock()) {
            this.resetAutoLockTimer(true);
          }
        },
        { passive: true },
      );
    });

    document.addEventListener('visibilitychange', () => {
      if (document.visibilityState === 'visible') {
        if (!this.checkIdleAutoLock()) {
          this.resetAutoLockTimer(false);
        }
        void this.refreshAccessibilityStatus();
        if (store.get('vaultStatus') === 'Unlocked') {
          void this.refreshActiveTransfers();
          void this.syncPendingPairingRequest();
        }
      }
    });

    window.addEventListener('focus', () => {
      if (!this.checkIdleAutoLock()) {
        this.resetAutoLockTimer(false);
      }
    });

    // Also reset timer when vault is unlocked or settings change
    store.subscribe('vaultStatus', () => {
      if (store.get('vaultStatus') === 'Unlocked') {
        this.resetAutoLockTimer(true);
      } else {
        this.clearAutoLockTimer();
      }
    });
    store.subscribe('settings', () => {
      if (!this.checkIdleAutoLock()) {
        this.resetAutoLockTimer(false);
      }
    });

    if (store.get('vaultStatus') === 'Unlocked') {
      this.resetAutoLockTimer(true);
    }
  }

  private scheduleStartupUpdateCheck(): void {
    if (isIOS()) return;
    setTimeout(() => {
      let shouldCheck = true;
      try {
        const raw = localStorage.getItem(UPDATE_CHECK_STORAGE_KEY);
        if (raw !== null) {
          const lastCheck = Number(raw);
          const elapsed = Date.now() - lastCheck;
          if (Number.isFinite(lastCheck) && lastCheck > 0 && elapsed >= 0 && elapsed < UPDATE_CHECK_INTERVAL_MS) {
            shouldCheck = false;
          }
        }
      } catch {
        // Ignore localStorage access errors
      }
      if (shouldCheck) {
        void this.runUpdateCheck(true);
      }
    }, 4000);
  }

  private async runUpdateCheck(silent: boolean): Promise<void> {
    if (isIOS()) return;
    const current = store.get('updateState');
    if (current.status === 'checking' || current.status === 'downloading' || current.status === 'installing') {
      return;
    }

    const previousState = current;
    store.update('updateState', (s) => ({
      ...s,
      status: 'checking',
      error: null,
    }));

    try {
      const info = await commands.checkForUpdate();
      try {
        localStorage.setItem(UPDATE_CHECK_STORAGE_KEY, String(Date.now()));
      } catch {
        // Ignore localStorage write errors
      }

      if (info) {
        store.update('updateState', (s) => ({
          ...s,
          status: 'available',
          availableVersion: info.version,
          notes: info.notes,
          pubDate: info.pubDate,
          downloadedBytes: 0,
          totalBytes: null,
          error: null,
          dismissedVersion: silent ? s.dismissedVersion : null,
        }));
      } else {
        store.update('updateState', (s) => ({
          ...s,
          status: silent ? 'idle' : 'upToDate',
          availableVersion: null,
          notes: null,
          pubDate: null,
          downloadedBytes: 0,
          totalBytes: null,
          error: null,
        }));
      }
    } catch (error) {
      if (silent) {
        store.set('updateState', previousState);
        return;
      }
      const errMsg = getErrorMessage(error);
      store.update('updateState', (s) => ({
        ...s,
        status: 'error',
        error: errMsg,
      }));
      store.addToast(t('update.checkFailed', { error: escapeHtml(errMsg) }), 'error');
    }
  }

  private async runInstallUpdate(): Promise<void> {
    if (isIOS()) return;
    const current = store.get('updateState');
    if (current.status === 'downloading' || current.status === 'installing') {
      return;
    }

    this.updatePhase = 'downloading';
    store.update('updateState', (s) => ({
      ...s,
      status: 'downloading',
      downloadedBytes: 0,
      totalBytes: null,
      error: null,
    }));

    const unlisten = onUpdateProgress((payload) => {
      this.updatePhase = payload.phase;
      const nextStatus = payload.phase === 'downloading' ? 'downloading' : 'installing';
      store.update('updateState', (s) => ({
        ...s,
        status: nextStatus,
        downloadedBytes: payload.downloadedBytes,
        totalBytes: payload.totalBytes,
      }));
    });

    try {
      const result = await commands.installUpdate();
      if (result.needsInstallPermission) {
        this.updatePhase = null;
        store.update('updateState', (s) => ({
          ...s,
          status: 'permissionRequired',
          error: result.message,
        }));
      } else if (isAndroid() && result.started) {
        this.updatePhase = null;
        store.update('updateState', (s) => ({
          ...s,
          status: 'available',
          error: null,
        }));
      } else if (!result.started) {
        this.updatePhase = null;
        store.update('updateState', (s) => ({
          ...s,
          status: 'available',
          error: result.message,
        }));
        if (result.message) {
          store.addToast(t('update.installFailed', { error: escapeHtml(result.message) }), 'error');
        }
      }
    } catch (error) {
      this.updatePhase = null;
      const errMsg = getErrorMessage(error);
      store.update('updateState', (s) => ({
        ...s,
        status: 'available',
        error: errMsg,
      }));
      store.addToast(t('update.installFailed', { error: escapeHtml(errMsg) }), 'error');
    } finally {
      unlisten();
    }
  }

  private isDashboardUpdateBannerVisible(updateState: UpdateState): boolean {
    if (isIOS()) return false;
    const { status, dismissedVersion, availableVersion } = updateState;
    if (
      status !== 'available' &&
      status !== 'downloading' &&
      status !== 'installing' &&
      status !== 'permissionRequired'
    ) {
      return false;
    }
    return (
      dismissedVersion !== availableVersion ||
      status === 'downloading' ||
      status === 'installing' ||
      status === 'permissionRequired'
    );
  }

  private releaseCategoryLabel(category: ReleaseNoteCategory): string {
    return t(`update.category.${category}`);
  }

  private renderReleaseNotesHighlights(items: ReleaseNoteItem[], maxCount: number, className = ''): string {
    const visible = items.slice(0, maxCount);
    if (visible.length === 0) return '';
    return `
      <ul class="release-notes-highlights${className ? ` ${className}` : ''}">
        ${visible
          .map(
            (item) => `
          <li class="release-notes-highlight-item">
            <span class="release-cat-dot release-cat-dot--${item.category}" aria-hidden="true"></span>
            <span class="truncate">${escapeHtml(item.title)}</span>
          </li>`,
          )
          .join('')}
      </ul>
    `;
  }

  private renderUpdateProgress(updateState: UpdateState): string {
    const { status, downloadedBytes, totalBytes } = updateState;
    let progressText: string;
    let fillClass = '';
    let fillStyle = '';

    if (status === 'downloading') {
      if (totalBytes !== null && totalBytes > 0) {
        const percent = Math.min(100, Math.max(0, Math.round((downloadedBytes / totalBytes) * 100)));
        progressText = t('update.downloading', { percent });
        fillStyle = `transform: scaleX(${percent / 100})`;
      } else {
        progressText = t('update.downloadingUnknown', { size: this.formatBytes(downloadedBytes) });
        fillClass = 'is-indeterminate';
      }
    } else {
      progressText = this.updatePhase === 'verifying' ? t('update.verifying') : t('update.installing');
      if (this.updatePhase === 'verifying') {
        fillClass = 'is-indeterminate';
      } else {
        fillClass = 'is-done';
        fillStyle = 'transform: scaleX(1)';
      }
    }

    return `
      <div class="mt-2.5">
        <div class="flex items-center justify-between text-xs text-white/60 mb-1.5">
          <span class="tabular-nums">${escapeHtml(progressText)}</span>
        </div>
        <div class="transfer-progress-track">
          <div class="transfer-progress-fill ${fillClass}" style="${fillStyle}"></div>
        </div>
      </div>
    `;
  }

  private renderDashboardUpdateBannerContent(updateState: UpdateState): string {
    const { status, availableVersion, notes } = updateState;
    const safeVersion = escapeHtml((availableVersion ?? '').trim().replace(/^v/i, ''));
    const isBusy = status === 'downloading' || status === 'installing';
    const isPerm = status === 'permissionRequired';
    const parsed = parseReleaseNotes(notes, availableVersion);
    const hasNotes = parsed.flatItems.length > 0;
    const highlightsHtml =
      !isBusy && !isPerm && hasNotes ? this.renderReleaseNotesHighlights(parsed.flatItems, 2, 'mt-2') : '';

    return `
      <div class="flex items-start gap-3">
        <div class="icon-container-teal shrink-0">
          ${icon('download', 18)}
        </div>
        <div class="flex-1 min-w-0">
          <div class="flex items-start justify-between gap-2">
            <p class="font-medium text-sm text-white">${t('update.availableTitle', { version: safeVersion })}</p>
            ${
              isBusy
                ? ''
                : `<button
              type="button"
              id="btn-dismiss-update"
              class="p-1 -mt-1 -mr-1 rounded-lg text-white/40 hover:text-white/70 hover:bg-white/10 transition-colors shrink-0"
              title="${t('update.dismiss')}"
              aria-label="${t('update.dismiss')}"
            >${icon('x', 14)}</button>`
            }
          </div>
          ${highlightsHtml}
          ${isPerm ? `<p class="text-xs text-amber-400 mt-1.5">${t('update.permissionHint')}</p>` : ''}
          ${isBusy ? this.renderUpdateProgress(updateState) : ''}
          ${
            isBusy
              ? ''
              : `<div class="flex flex-wrap items-center gap-2 mt-3">
            <button
              type="button"
              id="btn-install-update"
              class="btn btn-primary text-xs"
              style="padding: 0.45rem 0.85rem; font-size: 0.75rem;"
            >${isPerm ? t('update.retryInstallButton') : t('update.installButton')}</button>
            ${
              hasNotes
                ? `<button
              type="button"
              id="btn-open-release-notes"
              class="btn btn-secondary text-xs"
              style="padding: 0.45rem 0.85rem; font-size: 0.75rem;"
            >${escapeHtml(t('update.whatsNewButton'))}</button>`
                : ''
            }
          </div>`
          }
        </div>
      </div>
    `;
  }

  private renderSettingsUpdateSection(updateState: UpdateState): string {
    const { status, availableVersion, notes, pubDate, error } = updateState;
    const safeVersion = escapeHtml((availableVersion ?? '').trim().replace(/^v/i, ''));

    if (status === 'checking') {
      return `
        <div class="flex items-center justify-between gap-3">
          <span class="text-xs text-white/50">${t('update.checking')}</span>
          <button
            type="button"
            id="btn-check-update"
            disabled
            class="btn btn-secondary text-xs shrink-0 opacity-70 cursor-not-allowed"
            style="padding: 0.4rem 0.75rem; font-size: 0.75rem;"
          >
            ${icon('loader', 13, 'animate-spin')}
            <span>${t('update.checking')}</span>
          </button>
        </div>
      `;
    }

    if (status === 'downloading' || status === 'installing') {
      return `
        <div>
          <p class="text-xs font-medium text-white">${t('update.availableTitle', { version: safeVersion })}</p>
          ${this.renderUpdateProgress(updateState)}
        </div>
      `;
    }

    if (status === 'available' || status === 'permissionRequired') {
      const isPerm = status === 'permissionRequired';
      const parsed = parseReleaseNotes(notes, availableVersion);
      const formattedDate = formatReleaseDate(pubDate, getLocale());
      const totalCount = parsed.flatItems.length;
      return `
        <div>
          <div class="flex items-center justify-between gap-3">
            <div class="flex items-center gap-2 min-w-0">
              <span class="w-2 h-2 rounded-full bg-teal-400 shrink-0" aria-hidden="true"></span>
              <p class="text-xs font-semibold text-teal-400 truncate">${t('update.availableTitle', { version: safeVersion })}</p>
            </div>
            <button
              type="button"
              id="btn-install-update"
              class="btn btn-primary text-xs shrink-0"
              style="padding: 0.4rem 0.85rem; font-size: 0.75rem;"
            >
              ${icon('download', 13)}
              <span>${isPerm ? t('update.retryInstallButton') : t('update.installButton')}</span>
            </button>
          </div>
          ${!isPerm && totalCount > 0 ? this.renderReleaseNotesHighlights(parsed.flatItems, 3, 'mt-2.5') : ''}
          ${
            !isPerm && (totalCount > 0 || formattedDate)
              ? `<div class="mt-2 flex items-center justify-between gap-2">
            ${
              totalCount > 0
                ? `<button type="button" id="btn-open-release-notes" class="release-notes-link">${escapeHtml(t('update.whatsNewAll', { count: totalCount }))}</button>`
                : '<span></span>'
            }
            ${formattedDate ? `<span class="text-[11px] text-white/40 shrink-0">${escapeHtml(formattedDate)}</span>` : ''}
          </div>`
              : ''
          }
          ${isPerm ? `<p class="text-xs text-amber-400 mt-2">${t('update.permissionHint')}</p>` : ''}
          ${!isPerm && error ? `<p class="text-xs text-red-400 mt-2">${escapeHtml(error)}</p>` : ''}
        </div>
      `;
    }

    return `
      <div class="flex items-center justify-between gap-3">
        <div class="flex-1 min-w-0">
          ${
            status === 'upToDate'
              ? `<p class="text-xs text-teal-400">${t('update.upToDate')}</p>`
              : status === 'error' && error
                ? `<p class="text-xs text-red-400 truncate">${t('update.checkFailed', { error: escapeHtml(error) })}</p>`
                : ''
          }
        </div>
        <button
          type="button"
          id="btn-check-update"
          class="btn btn-secondary text-xs shrink-0"
          style="padding: 0.4rem 0.75rem; font-size: 0.75rem;"
        >
          ${icon('refreshCw', 13)}
          <span>${t('update.checkButton')}</span>
        </button>
      </div>
    `;
  }

  private renderReleaseNotesModalFooter(updateState: UpdateState): string {
    const { status, error } = updateState;
    const isBusy = status === 'downloading' || status === 'installing';
    const isPerm = status === 'permissionRequired';

    if (isBusy) {
      return this.renderUpdateProgress(updateState);
    }

    return `
      ${isPerm ? `<p class="text-xs text-amber-400 mb-2.5">${t('update.permissionHint')}</p>` : ''}
      ${!isPerm && error ? `<p class="text-xs text-red-400 mb-2.5">${escapeHtml(error)}</p>` : ''}
      <div class="flex items-center justify-between gap-2 flex-wrap">
        <button type="button" id="btn-release-notes-github" class="btn-ghost release-notes-github-btn">
          <span>${escapeHtml(t('update.openGitHub'))}</span>
          ${icon('externalLink', 12)}
        </button>
        <div class="flex items-center gap-2 ml-auto">
          <button type="button" id="btn-release-notes-later" class="btn-secondary" style="padding: 0.45rem 0.9rem; font-size: 0.75rem;">
            ${escapeHtml(t('update.later'))}
          </button>
          <button type="button" id="btn-release-notes-install" class="btn-primary" style="padding: 0.45rem 0.95rem; font-size: 0.75rem;">
            ${icon('download', 13)}
            <span>${isPerm ? t('update.retryInstallButton') : t('update.installButton')}</span>
          </button>
        </div>
      </div>
    `;
  }

  private showReleaseNotesModal(): void {
    const updateState = store.get('updateState');
    if (!updateState.availableVersion) return;

    this.releaseNotesModalCleanup?.();
    document.getElementById('release-notes-modal')?.remove();

    const parsed = parseReleaseNotes(updateState.notes, updateState.availableVersion);
    const formattedDate = formatReleaseDate(updateState.pubDate, getLocale());
    const totalCount = parsed.flatItems.length;
    const safeVersion = escapeHtml(updateState.availableVersion.trim().replace(/^v/i, ''));

    const subtitleParts: string[] = [];
    if (formattedDate) subtitleParts.push(formattedDate);
    if (totalCount > 0) subtitleParts.push(`${totalCount} ${formatChangeUnit(totalCount)}`);
    const subtitleHtml =
      subtitleParts.length > 0
        ? `<p class="text-xs text-white/50 mt-0.5">${escapeHtml(subtitleParts.join(' · '))}</p>`
        : '';

    const sectionsHtml = parsed.sections
      .map(
        (sec) => `
        <section class="release-notes-section">
          <div class="release-notes-section-head">
            <span class="release-cat-badge release-cat-badge--${sec.category}">
              <span class="release-cat-dot release-cat-dot--${sec.category}" aria-hidden="true"></span>
              <span>${escapeHtml(this.releaseCategoryLabel(sec.category))}</span>
              <span class="release-cat-count tabular-nums">(${sec.items.length})</span>
            </span>
          </div>
          <div class="release-notes-items">
            ${sec.items
              .map(
                (item) => `
              <div class="release-notes-item-card">
                <p class="release-notes-item-title">${escapeHtml(item.title)}</p>
                ${item.description ? `<p class="release-notes-item-desc">${formatInlineMarkdown(item.description)}</p>` : ''}
              </div>`,
              )
              .join('')}
          </div>
        </section>`,
      )
      .join('');

    const modal = document.createElement('div');
    modal.id = 'release-notes-modal';
    modal.className = 'fixed inset-0 modal-overlay flex items-center justify-center z-50 p-4';
    modal.setAttribute('role', 'dialog');
    modal.setAttribute('aria-modal', 'true');
    modal.setAttribute('aria-labelledby', 'release-notes-modal-title');

    modal.innerHTML = `
      <div class="modal-content release-notes-modal w-full max-w-lg overflow-hidden flex flex-col">
        <div class="release-notes-modal-header">
          <div class="flex items-center gap-3 min-w-0">
            <div class="icon-container-teal shrink-0">
              ${icon('sparkles', 17)}
            </div>
            <div class="min-w-0">
              <h3 id="release-notes-modal-title" class="text-base font-semibold text-white font-display truncate">${t('update.whatsNewModalTitle', { version: safeVersion })}</h3>
              ${subtitleHtml}
            </div>
          </div>
          <button
            type="button"
            id="btn-release-notes-close"
            class="lightbox-close-icon"
            title="${escapeHtml(t('clipboard.closePreview'))}"
            aria-label="${escapeHtml(t('clipboard.closePreview'))}"
          >${icon('x', 16)}</button>
        </div>
        <div class="release-notes-modal-body">
          ${sectionsHtml}
        </div>
        <div id="release-notes-modal-footer" class="release-notes-modal-footer">
          ${this.renderReleaseNotesModalFooter(updateState)}
        </div>
      </div>
    `;

    let closed = false;
    const close = () => {
      if (closed) return;
      closed = true;
      document.removeEventListener('keydown', onKeyDown);
      modal.classList.add('modal-closing');
      modal.classList.remove('modal-open');
      window.setTimeout(() => modal.remove(), 180);
      if (this.releaseNotesModalCleanup === close) {
        this.releaseNotesModalCleanup = null;
      }
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        close();
      }
    };

    this.releaseNotesModalCleanup = close;
    document.addEventListener('keydown', onKeyDown);

    modal.addEventListener('click', (e) => {
      if (closed) return;
      if (e.target === modal) {
        close();
        return;
      }
      const target = e.target as HTMLElement;
      if (target.closest('#btn-release-notes-close') || target.closest('#btn-release-notes-later')) {
        close();
        return;
      }
      if (target.closest('#btn-release-notes-github')) {
        void openUrl(buildGitHubReleaseUrl(store.get('updateState').availableVersion)).catch((err) =>
          console.warn('Failed to open release URL:', err),
        );
        return;
      }
      if (target.closest('#btn-release-notes-install')) {
        void this.runInstallUpdate();
      }
    });

    document.body.appendChild(modal);
    requestAnimationFrame(() => {
      if (!closed) modal.classList.add('modal-open');
    });
    modal.querySelector<HTMLButtonElement>('#btn-release-notes-close')?.focus();
  }

  private updateUpdateUI(): void {
    if (store.get('vaultStatus') !== 'Unlocked') return;
    const updateState = store.get('updateState');

    const badge = document.getElementById('nav-settings-update-badge');
    if (badge) {
      const hasUpdate = !isIOS() && updateState.availableVersion !== null;
      badge.classList.toggle('hidden', !hasUpdate);
    }

    const view = store.get('currentView');
    if (view === 'dashboard') {
      const banner = document.getElementById('dashboard-update-banner');
      if (banner) {
        const visible = this.isDashboardUpdateBannerVisible(updateState);
        banner.className = visible ? 'card-glow-teal p-3.5 mb-3' : 'hidden';
        banner.innerHTML = visible ? this.renderDashboardUpdateBannerContent(updateState) : '';
      }
    } else if (view === 'settings') {
      const section = document.getElementById('settings-update-section');
      if (section && !isIOS()) {
        section.innerHTML = this.renderSettingsUpdateSection(updateState);
      }
    }

    const modal = document.getElementById('release-notes-modal');
    if (modal && !modal.classList.contains('modal-closing')) {
      const { status, availableVersion } = updateState;
      if (!availableVersion || status === 'upToDate' || status === 'idle') {
        this.releaseNotesModalCleanup?.();
      } else {
        const footer = document.getElementById('release-notes-modal-footer');
        if (footer) {
          footer.innerHTML = this.renderReleaseNotesModalFooter(updateState);
        }
      }
    }
  }
}

export async function initApp(rootElement: HTMLElement): Promise<void> {
  const app = new App(rootElement);
  await app.init();
}

/** A banner asking whether to accept a large incoming file (outside the render cycle). */
function showFileOffer(offer: FileOfferPayload): void {
  const elementId = `file-offer-${offer.id}`;
  if (document.getElementById(elementId)) return;
  const mb = (offer.size / (1024 * 1024)).toFixed(offer.size >= 10 * 1024 * 1024 * 1024 ? 0 : 1);
  const banner = document.createElement('div');
  banner.id = elementId;
  banner.className =
    'fixed left-4 right-4 z-[100] rounded-xl border border-white/10 bg-neutral-900/95 p-4 shadow-2xl backdrop-blur';
  banner.style.top = 'calc(1rem + env(safe-area-inset-top, 0px))';
  const text = document.createElement('p');
  text.className = 'text-sm text-white/80 mb-3';
  text.textContent = t('fileOffer.prompt', { device: offer.from_device, name: offer.name, mb });
  const buttons = document.createElement('div');
  buttons.className = 'flex gap-2 justify-end';
  const button = (label: string, accept: boolean, primary: boolean) => {
    const b = document.createElement('button');
    b.textContent = label;
    b.className = primary
      ? 'px-4 py-2 rounded-lg bg-teal-500 text-black text-sm font-medium'
      : 'px-4 py-2 rounded-lg bg-white/10 text-white/80 text-sm';
    b.onclick = async () => {
      banner.remove();
      try {
        await commands.respondFileOffer(offer.id, accept);
      } catch (e) {
        store.addToast(getErrorMessage(e), 'error');
      }
    };
    return b;
  };
  buttons.append(button(t('common.decline'), false, false), button(t('common.accept'), true, true));
  banner.append(text, buttons);
  document.body.appendChild(banner);
}
