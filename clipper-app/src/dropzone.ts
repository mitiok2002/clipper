import { listen } from '@tauri-apps/api/event';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import * as commands from './api/commands';
import type {
  AppTheme,
  DropWindowPosition,
  DropzoneReceivedFilePayload,
  DropzoneStatePayload,
  TransferProgress,
} from './api/types';
import { getLocale, setLanguage, t } from './i18n';
import { applyTheme, getStoredTheme, initThemeListener } from './theme';
import { escapeHtml } from './utils/dom';
import { getErrorMessage } from './utils/error';

type DropPhase = 'idle' | 'sending' | 'done' | 'error' | 'received';
type ResolvedPos = 'top' | 'bottom' | 'left' | 'right';

const RECEIVED_DISPLAY_MS = 7000;

const rootEl = document.getElementById('dropzone-root');

let currentThemeMode: AppTheme = getStoredTheme();
let state: DropzoneStatePayload | null = null;
let phase: DropPhase = 'idle';
let dragOver = false;
let errorMessage: string | null = null;
let hideTimer: ReturnType<typeof setTimeout> | null = null;
let sendInFlight = false;
let lastSentCount = 0;
let receivedFile: DropzoneReceivedFilePayload | null = null;
let receivedRemainingMs = RECEIVED_DISPLAY_MS;
let receivedCountdownStartedAt: number | null = null;
let isHoveringReceived = false;
let revealRafId = 0;
const transfers = new Map<string, TransferProgress>();

function animateShellReveal(): void {
  const shell = rootEl?.querySelector<HTMLElement>('.island-shell');
  if (!shell) return;
  if (revealRafId) {
    cancelAnimationFrame(revealRafId);
    revealRafId = 0;
  }
  shell.classList.remove('is-visible');
  void shell.offsetWidth;
  revealRafId = requestAnimationFrame(() => {
    revealRafId = 0;
    if (shell.isConnected) shell.classList.add('is-visible');
  });
}

function resolvePos(position: DropWindowPosition, platform: DropzoneStatePayload['platform']): ResolvedPos {
  if (position === 'edge') {
    return platform === 'macos' ? 'top' : 'bottom';
  }
  return position;
}

function getResolvedPos(): ResolvedPos {
  if (phase === 'received' && receivedFile) {
    return receivedFile.platform === 'macos' ? 'top' : 'bottom';
  }
  if (!state) return 'top';
  return resolvePos(state.position, state.platform);
}

function formatFileSize(bytes: number): string {
  const units = getLocale() === 'ru' ? ['Б', 'КБ', 'МБ', 'ГБ'] : ['B', 'KB', 'MB', 'GB'];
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

function transferKey(progress: Pick<TransferProgress, 'id' | 'device'>): string {
  return `${progress.id}:${progress.device}`;
}

function hasActiveOutgoing(): boolean {
  for (const item of transfers.values()) {
    if (item.status === 'active' || item.status === 'waiting') {
      return true;
    }
  }
  return false;
}

function computeAggregatePct(): number {
  const items = Array.from(transfers.values());
  if (items.length === 0) return 0;
  if (items.every((item) => item.status === 'done')) return 100;

  let sentBytes = 0;
  let totalBytes = 0;
  for (const item of items) {
    if (item.total > 0) {
      totalBytes += item.total;
      sentBytes += item.status === 'done' ? item.total : Math.min(item.bytes, item.total);
    }
  }
  if (totalBytes <= 0) return 0;
  return Math.max(0, Math.min(100, Math.round((sentBytes / totalBytes) * 100)));
}

function clearHideTimer(): void {
  if (hideTimer !== null) {
    clearTimeout(hideTimer);
    hideTimer = null;
  }
}

function scheduleHide(delayMs: number): void {
  clearHideTimer();
  hideTimer = setTimeout(() => {
    hideTimer = null;
    void commands.hideDropWindow().catch(() => {});
  }, delayMs);
}

function clearReceivedState(): void {
  receivedFile = null;
  receivedRemainingMs = RECEIVED_DISPLAY_MS;
  receivedCountdownStartedAt = null;
  isHoveringReceived = false;
}

function startReceivedCountdown(): void {
  clearHideTimer();
  if (receivedRemainingMs <= 0) {
    clearReceivedState();
    if (phase === 'received') {
      phase = 'idle';
    }
    void commands.hideDropWindow().catch(() => {});
    return;
  }
  receivedCountdownStartedAt = Date.now();
  hideTimer = setTimeout(() => {
    hideTimer = null;
    clearReceivedState();
    if (phase === 'received') {
      phase = 'idle';
    }
    void commands.hideDropWindow().catch(() => {});
  }, receivedRemainingMs);
}

function pauseReceivedCountdown(): void {
  if (phase !== 'received' || isHoveringReceived) return;
  isHoveringReceived = true;
  if (receivedCountdownStartedAt !== null) {
    const elapsed = Date.now() - receivedCountdownStartedAt;
    receivedRemainingMs = Math.max(0, receivedRemainingMs - elapsed);
    receivedCountdownStartedAt = null;
  }
  clearHideTimer();
  rootEl?.querySelector('.received-timer-fill')?.classList.add('is-paused');
}

function resumeReceivedCountdown(): void {
  if (phase !== 'received' || !isHoveringReceived) return;
  isHoveringReceived = false;
  rootEl?.querySelector('.received-timer-fill')?.classList.remove('is-paused');
  startReceivedCountdown();
}

function closeDropzone(): void {
  clearHideTimer();
  clearReceivedState();
  if (phase === 'received') {
    phase = 'idle';
  }
  void commands.setDropWindowBusy(false).catch(() => {});
  void commands.hideDropWindow().catch(() => {});
}

function cancelActiveOutgoing(): void {
  const ids = new Set<string>();
  for (const item of transfers.values()) {
    if (item.status === 'active' || item.status === 'waiting') {
      ids.add(item.id);
    }
  }
  for (const id of ids) {
    void commands.cancelTransfer(id).catch(() => {});
  }
}

function getPeerLabel(forHover = false): string {
  if (!state) return '';
  if (!state.vaultUnlocked) return t('dropzone.locked');
  if (state.pairedCount === 0) return t('dropzone.noDevices');
  if (state.connectedPeers.length === 1) {
    return forHover ? t('dropzone.toDevice', { device: state.connectedPeers[0] }) : state.connectedPeers[0];
  }
  if (state.connectedPeers.length > 1) {
    return t('dropzone.toDevices', { count: state.connectedPeers.length });
  }
  if (state.preview) return t('dropzone.preview');
  if (state.manual) return t('dropzone.clickToPick');
  return t('dropzone.noOnlineShort');
}

function uploadSvg(size: number, color: string, strokeWidth: number): string {
  return `<svg class="island-icon" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="${color}" stroke-width="${strokeWidth}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" y1="3" x2="12" y2="15"/></svg>`;
}

function spinnerSvg(size: number): string {
  return `<svg class="island-spinner" width="${size}" height="${size}" viewBox="0 0 16 16" fill="none" aria-hidden="true"><circle cx="8" cy="8" r="6" stroke="rgba(255,255,255,0.22)" stroke-width="2" /><path d="M8 2 A6 6 0 0 1 14 8" stroke="#2dd4bf" stroke-width="2" stroke-linecap="round" /></svg>`;
}

function checkSvg(size: number, strokeWidth: number): string {
  return `<svg class="island-icon" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="#2dd4bf" stroke-width="${strokeWidth}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="20 6 9 17 4 12"/></svg>`;
}

function alertSvg(size: number): string {
  return `<svg class="island-icon" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="#f87171" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z"/><path d="M12 9v4"/><path d="M12 17h.01"/></svg>`;
}

function earPairHtml(pos: ResolvedPos): [string, string] {
  const mk = (d: string) =>
    `<svg class="island-ear" viewBox="0 0 10 10" fill="none" aria-hidden="true"><path d="${d}" fill="#000000" /></svg>`;
  switch (pos) {
    case 'top':
      return [mk('M0 0 H10 V10 C10 4.477 5.523 0 0 0 Z'), mk('M10 0 H0 V10 C0 4.477 4.477 0 10 0 Z')];
    case 'bottom':
      return [mk('M0 10 H10 V0 C10 5.523 5.523 10 0 10 Z'), mk('M10 10 H0 V0 C0 5.523 4.477 10 10 10 Z')];
    case 'left':
      return [mk('M0 0 V10 H10 C4.477 10 0 5.523 0 0 Z'), mk('M0 10 V0 H10 C4.477 0 0 4.477 0 10 Z')];
    case 'right':
      return [mk('M10 0 V10 H0 C5.523 10 10 5.523 10 0 Z'), mk('M10 10 V0 H0 C5.523 0 10 4.477 10 10 Z')];
  }
}

function renderNotchContent(): string {
  if (phase === 'received' && receivedFile) {
    const title = t('dropzone.receivedTitle', { name: receivedFile.name });
    const subtitle = `${formatFileSize(receivedFile.size)} · ← ${receivedFile.from}`;
    const revealLabel =
      receivedFile.platform === 'macos' ? t('dropzone.showInFinder') : t('dropzone.showInFolder');

    return `
      <div class="received-header">
        <div class="received-check" aria-hidden="true">
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="#10b981" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round">
            <polyline points="20 6 9 17 4 12"/>
          </svg>
        </div>
        <div class="received-meta">
          <div class="received-title" title="${escapeHtml(title)}">${escapeHtml(title)}</div>
          <div class="received-sub" title="${escapeHtml(subtitle)}">${escapeHtml(subtitle)}</div>
        </div>
        <button
          type="button"
          class="notch-close"
          data-close
          title="${escapeHtml(t('common.cancel'))}"
          aria-label="${escapeHtml(t('common.cancel'))}"
        >×</button>
      </div>
      <div class="received-actions">
        <button type="button" class="received-btn-primary" data-reveal-received>${escapeHtml(revealLabel)}</button>
        <button type="button" class="received-btn-secondary" data-open-received>${escapeHtml(t('dropzone.openFile'))}</button>
      </div>
      <div class="received-timer-track">
        <div class="received-timer-fill${isHoveringReceived ? ' is-paused' : ''}"></div>
      </div>
    `;
  }

  if (phase === 'sending') {
    const pct = computeAggregatePct();
    return `
      <div class="notch-row notch-row-sending">
        <div class="notch-left">
          ${spinnerSvg(13)}
          <span class="notch-title">${escapeHtml(t('dropzone.sending'))}</span>
        </div>
        <div class="notch-right">
          <span class="notch-pct">${pct}%</span>
          <button
            type="button"
            class="notch-close"
            data-cancel-all
            title="${escapeHtml(t('transfer.cancel'))}"
            aria-label="${escapeHtml(t('transfer.cancel'))}"
          >×</button>
        </div>
      </div>
      <div class="notch-track">
        <div class="notch-fill" style="transform: scaleX(${pct / 100});"></div>
      </div>
    `;
  }

  let leadingSvg = uploadSvg(14, '#2dd4bf', 2.1);
  let title = t('dropzone.title');
  let peerLabel = getPeerLabel(false);

  if (phase === 'error') {
    leadingSvg = alertSvg(14);
    title = errorMessage ?? t('transfer.failed');
  } else if (phase === 'done') {
    leadingSvg = checkSvg(14, 2.4);
    title = t('dropzone.sent');
  } else if (dragOver) {
    leadingSvg = uploadSvg(14, '#5eead4', 2.3);
    title = t('dropzone.release');
    peerLabel = getPeerLabel(true);
  }

  return `
    <div class="notch-row">
      <div class="notch-left">
        ${leadingSvg}
        <span class="notch-title" title="${escapeHtml(title)}">${escapeHtml(title)}</span>
      </div>
      <div class="notch-right">
        ${peerLabel ? `<span class="notch-peer" title="${escapeHtml(peerLabel)}">${escapeHtml(peerLabel)}</span>` : ''}
        <button
          type="button"
          class="notch-close"
          data-close
          title="${escapeHtml(t('common.cancel'))}"
          aria-label="${escapeHtml(t('common.cancel'))}"
        >×</button>
      </div>
    </div>
  `;
}

function renderSideContent(): string {
  if (phase === 'sending') {
    const pct = computeAggregatePct();
    return `
      ${spinnerSvg(14)}
      <div class="side-vtrack">
        <div class="side-vfill" style="transform: scaleY(${pct / 100});"></div>
      </div>
      <div class="side-sending-bottom">
        <span class="side-pct">${pct}%</span>
        <button
          type="button"
          class="tiny-close"
          data-cancel-all
          title="${escapeHtml(t('transfer.cancel'))}"
          aria-label="${escapeHtml(t('transfer.cancel'))}"
        >×</button>
      </div>
    `;
  }

  if (phase === 'error') {
    const label = t('transfer.failed');
    return `
      ${alertSvg(16)}
      <span class="side-vertical-cue is-error" title="${escapeHtml(errorMessage ?? label)}">${escapeHtml(label)}</span>
      <button
        type="button"
        class="tiny-close"
        data-close
        title="${escapeHtml(t('common.cancel'))}"
        aria-label="${escapeHtml(t('common.cancel'))}"
      >×</button>
    `;
  }

  if (phase === 'done') {
    const peerLabel = getPeerLabel(false);
    return `
      <div class="side-done-badge">
        ${checkSvg(15, 2.5)}
      </div>
      <span class="side-vertical-cue is-highlight">${escapeHtml(t('dropzone.sent'))}</span>
      <span class="side-peer" title="${escapeHtml(peerLabel)}">${escapeHtml(peerLabel)}</span>
    `;
  }

  if (dragOver) {
    const peerLabel = getPeerLabel(false);
    return `
      ${uploadSvg(17, '#5eead4', 2.3)}
      <span class="side-vertical-cue is-highlight">${escapeHtml(t('dropzone.shortDrop'))}</span>
      <span class="side-peer" title="${escapeHtml(peerLabel)}">${escapeHtml(peerLabel)}</span>
    `;
  }

  return `
    ${uploadSvg(16, '#2dd4bf', 2.1)}
    <span class="side-vertical-cue">${escapeHtml(t('dropzone.shortFiles'))}</span>
    <button
      type="button"
      class="tiny-close"
      data-close
      title="${escapeHtml(t('common.cancel'))}"
      aria-label="${escapeHtml(t('common.cancel'))}"
    >×</button>
  `;
}

function bindShelfHover(shelf: HTMLElement | null): void {
  if (!shelf || shelf.dataset.hoverBound) return;
  shelf.dataset.hoverBound = '1';
  shelf.addEventListener('mouseenter', () => {
    pauseReceivedCountdown();
  });
  shelf.addEventListener('mouseleave', () => {
    resumeReceivedCountdown();
  });
}

function render(): void {
  if (!rootEl) return;

  const pos = getResolvedPos();
  const isSide = pos === 'left' || pos === 'right';
  const isClickable = Boolean(state?.manual && phase === 'idle');
  const bodyClasses = [
    isSide ? 'side-body' : 'notch-body',
    phase === 'sending' ? 'is-sending' : '',
    phase === 'received' ? 'is-received' : '',
    dragOver ? 'is-drag-over' : '',
    phase === 'done' ? 'is-done' : '',
    phase === 'error' ? 'is-error' : '',
    isClickable ? 'is-clickable' : '',
  ]
    .filter(Boolean)
    .join(' ');
  const bodyHtml = isSide ? renderSideContent() : renderNotchContent();

  const existingShell = rootEl.querySelector<HTMLElement>('.island-shell');
  const existingBody = existingShell?.querySelector<HTMLElement>('.island-body');
  if (existingShell && existingBody && existingShell.dataset.pos === pos) {
    existingBody.className = `island-body ${bodyClasses}`;
    if (existingBody.dataset.phase === 'sending' && phase === 'sending') {
      const pct = computeAggregatePct();
      if (isSide) {
        const fill = existingBody.querySelector<HTMLElement>('.side-vfill');
        if (fill) fill.style.transform = `scaleY(${pct / 100})`;
        const pctEl = existingBody.querySelector<HTMLElement>('.side-pct');
        if (pctEl) pctEl.textContent = `${pct}%`;
      } else {
        const fill = existingBody.querySelector<HTMLElement>('.notch-fill');
        if (fill) fill.style.transform = `scaleX(${pct / 100})`;
        const pctEl = existingBody.querySelector<HTMLElement>('.notch-pct');
        if (pctEl) pctEl.textContent = `${pct}%`;
        const titleEl = existingBody.querySelector<HTMLElement>('.notch-title');
        if (titleEl) titleEl.textContent = t('dropzone.sending');
      }
      existingBody.dataset.phase = phase;
      bindShelfHover(existingBody);
      return;
    }
    existingBody.dataset.phase = phase;
    existingBody.innerHTML = bodyHtml;
    bindShelfHover(existingBody);
    return;
  }

  const [earBefore, earAfter] = earPairHtml(pos);
  rootEl.innerHTML = `
    <div class="island-shell is-visible" data-pos="${pos}">
      ${earBefore}
      <div class="island-body ${bodyClasses}" id="drop-shelf" data-phase="${phase}">${bodyHtml}</div>
      ${earAfter}
    </div>
  `;
  bindShelfHover(rootEl.querySelector<HTMLElement>('#drop-shelf'));
}

function settleTransfersIfFinished(): void {
  if (phase !== 'sending' || sendInFlight || hasActiveOutgoing()) {
    return;
  }
  const items = Array.from(transfers.values());
  const anyDone = items.some((item) => item.status === 'done');
  const anyFailed = items.some((item) => item.status === 'failed');

  if (items.length === 0) {
    phase = lastSentCount > 0 ? 'done' : 'idle';
    void commands.setDropWindowBusy(false).catch(() => {});
    scheduleHide(lastSentCount > 0 ? 1800 : 600);
  } else if (anyFailed && !anyDone) {
    phase = 'error';
    errorMessage = t('transfer.failed');
    void commands.setDropWindowBusy(false).catch(() => {});
    scheduleHide(2400);
  } else {
    phase = 'done';
    void commands.setDropWindowBusy(false).catch(() => {});
    scheduleHide(1800);
  }
}

async function handleDropPaths(paths: string[]): Promise<void> {
  if (paths.length === 0) return;

  if (state && !state.vaultUnlocked) {
    phase = 'error';
    errorMessage = t('dropzone.locked');
    render();
    scheduleHide(1600);
    return;
  }

  clearHideTimer();
  transfers.clear();
  errorMessage = null;
  lastSentCount = 0;

  try {
    await commands.setDropWindowBusy(true);
    const onlinePeers = await commands.getOnlinePeers();
    if (onlinePeers.length === 0) {
      sendInFlight = false;
      phase = 'error';
      errorMessage = state?.pairedCount === 0 ? t('dropzone.noDevices') : t('dropzone.noOnlineDevices');
      void commands.setDropWindowBusy(false).catch(() => {});
      render();
      scheduleHide(2400);
      return;
    }
    if (onlinePeers.length >= 2) {
      sendInFlight = false;
      phase = 'idle';
      void commands.setDropWindowBusy(false).catch(() => {});
      await commands.openFileRecipientPicker(paths);
      render();
      return;
    }

    phase = 'sending';
    sendInFlight = true;
    render();
    lastSentCount = await commands.sendFiles(paths, [onlinePeers[0].peerId]);
    sendInFlight = false;
    const active = await commands.getActiveTransfers().catch(() => [] as TransferProgress[]);
    for (const item of active) {
      if (item.direction === 'send' && item.status !== 'cancelled') {
        const key = transferKey(item);
        if (!transfers.has(key)) {
          transfers.set(key, item);
        }
      }
    }
    settleTransfersIfFinished();
    render();
  } catch (err) {
    sendInFlight = false;
    phase = 'error';
    const rawMsg = getErrorMessage(err);
    errorMessage =
      rawMsg === 'No paired devices are online right now'
        ? state?.pairedCount === 0
          ? t('dropzone.noDevices')
          : t('dropzone.noOnlineDevices')
        : rawMsg;
    void commands.setDropWindowBusy(false).catch(() => {});
    render();
    scheduleHide(2400);
  }
}

async function init(): Promise<void> {
  applyTheme(currentThemeMode);
  initThemeListener(() => currentThemeMode);
  document.documentElement.dataset.pos = 'top';
  render();

  rootEl?.addEventListener('click', (e) => {
    const target = e.target as HTMLElement;
    if (target.closest('[data-close]')) {
      closeDropzone();
      return;
    }

    if (target.closest('[data-open-received]')) {
      if (!receivedFile) return;
      const filePath = receivedFile.path;
      clearHideTimer();
      clearReceivedState();
      void commands
        .openReceivedFile(filePath)
        .then(() => {
          closeDropzone();
        })
        .catch((err) => {
          phase = 'error';
          errorMessage = getErrorMessage(err);
          render();
          scheduleHide(2400);
        });
      return;
    }

    if (target.closest('[data-reveal-received]')) {
      if (!receivedFile) return;
      const filePath = receivedFile.path;
      clearHideTimer();
      clearReceivedState();
      void commands
        .revealReceivedFile(filePath)
        .then(() => {
          closeDropzone();
        })
        .catch((err) => {
          phase = 'error';
          errorMessage = getErrorMessage(err);
          render();
          scheduleHide(2400);
        });
      return;
    }

    if (target.closest('[data-cancel-all]')) {
      cancelActiveOutgoing();
      return;
    }

    if (state?.manual && phase === 'idle') {
      void commands.pickAndSendFiles().catch((err) => {
        phase = 'error';
        errorMessage = getErrorMessage(err);
        render();
        scheduleHide(2400);
      });
    }
  });

  window.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      closeDropzone();
    }
  });

  await listen<DropzoneStatePayload>('dropzone-state', (event) => {
    const payload = event.payload;
    state = payload;
    currentThemeMode = payload.theme || 'system';
    applyTheme(currentThemeMode);
    setLanguage(payload.language || 'system');
    document.documentElement.dataset.pos = resolvePos(payload.position, payload.platform);

    dragOver = false;
    clearHideTimer();
    clearReceivedState();

    if (
      phase === 'received' ||
      phase === 'done' ||
      phase === 'error' ||
      (phase === 'sending' && !sendInFlight && !hasActiveOutgoing())
    ) {
      phase = 'idle';
      errorMessage = null;
      lastSentCount = 0;
      transfers.clear();
    }

    if (payload.preview && phase === 'idle') {
      scheduleHide(1800);
    }

    render();
    if (phase !== 'sending') {
      animateShellReveal();
    }
  });

  await listen<DropzoneReceivedFilePayload>('dropzone-file-received', (event) => {
    const payload = event.payload;
    clearHideTimer();
    receivedFile = payload;
    phase = 'received';
    dragOver = false;
    errorMessage = null;
    receivedRemainingMs = RECEIVED_DISPLAY_MS;
    receivedCountdownStartedAt = null;
    isHoveringReceived = false;

    currentThemeMode = payload.theme || 'system';
    applyTheme(currentThemeMode);
    setLanguage(payload.language || 'system');
    document.documentElement.dataset.pos = payload.platform === 'macos' ? 'top' : 'bottom';

    render();
    animateShellReveal();
    startReceivedCountdown();
  });

  await listen<TransferProgress>('transfer-progress', (event) => {
    const progress = event.payload;
    if (progress.direction !== 'send') return;

    if ((progress.status === 'active' || progress.status === 'waiting') && phase !== 'sending') {
      clearReceivedState();
      phase = 'sending';
      errorMessage = null;
      clearHideTimer();
      void commands.setDropWindowBusy(true).catch(() => {});
    }

    const key = transferKey(progress);
    if (progress.status === 'cancelled') {
      transfers.delete(key);
    } else {
      transfers.set(key, progress);
    }

    settleTransfersIfFinished();
    if (phase !== 'received') {
      render();
    }
  });

  await getCurrentWebview().onDragDropEvent((event) => {
    const payload = event.payload;
    if (payload.type === 'enter' || payload.type === 'over') {
      clearHideTimer();
      if (phase === 'received') {
        clearReceivedState();
        phase = 'idle';
      }
      if (!dragOver) {
        dragOver = true;
        render();
      }
      return;
    }

    if (payload.type === 'leave') {
      if (dragOver) {
        dragOver = false;
        render();
      }
      return;
    }

    if (payload.type === 'drop') {
      dragOver = false;
      if (payload.paths.length > 0) {
        void handleDropPaths(payload.paths);
      } else {
        render();
      }
    }
  });
}

void init();
