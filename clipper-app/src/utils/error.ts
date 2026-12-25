// Error handling utilities

import { t } from '../i18n';

/**
 * Maps canonical backend error tokens and raw Rust/QUIC error strings
 * to localized, human-readable messages.
 */
export function localizeError(raw: string): string {
  if (raw === 'No paired devices are online right now') {
    return raw;
  }

  const cleaned = raw.trim().replace(/^(?:(?:pairing|network) error:\s*|invalid input:\s*)+/i, '');
  const lower = cleaned.toLowerCase();

  if (lower.includes('pair_unreachable')) return t('error.pairUnreachable');
  if (lower.includes('pair_timeout')) return t('error.pairTimeout');
  if (lower.includes('pair_connection_lost')) return t('error.pairConnectionLost');
  if (lower.includes('pair_rejected')) return t('error.pairRejected');
  if (lower.includes('pair_cancelled')) return t('error.pairCancelled');
  if (lower.includes('pair_session_expired')) return t('error.pairSessionExpired');
  if (lower.includes('pair_already_paired')) return t('error.pairAlreadyPaired');

  if (lower.includes('invite_invalid_prefix') || lower.includes('invite_corrupted')) {
    return t('error.inviteInvalidFormat');
  }
  if (lower.includes('invite_expired')) return t('error.inviteExpired');
  if (lower.includes('invite_self')) return t('error.inviteSelf');
  if (lower.includes('invite_unreachable')) return t('error.inviteUnreachable');
  if (lower.includes('invite_timeout')) return t('error.inviteTimeout');
  if (lower.includes('network_not_running')) return t('error.networkNotRunning');

  if (lower.includes('already paired')) return t('error.pairAlreadyPaired');
  if (lower.includes('invalid invite code') || lower.includes('invite code is corrupted')) {
    return t('error.inviteInvalidFormat');
  }
  if (lower.includes('invite code is invalid or expired')) return t('error.inviteExpired');
  if (lower.includes('its own invite code')) return t('error.inviteSelf');
  if (lower.includes('failed to connect to host')) return t('error.inviteUnreachable');
  if (lower.includes('host device did not respond') || lower.includes('waiting for host response')) {
    return t('error.inviteTimeout');
  }
  if (lower.includes('network is not running') || lower.includes('channel send') || lower.includes('channel receive')) {
    return t('error.networkNotRunning');
  }
  if (lower.includes('session not found') || lower.includes('session already processed')) {
    return t('error.pairSessionExpired');
  }
  if (lower.includes('invalid pin')) return t('error.invalidPin');
  if (lower.includes('vault is locked')) return t('error.vaultLocked');
  if (lower.includes('pairing cancelled')) return t('error.pairCancelled');
  if (lower.includes('authentication cancelled')) return t('lock.authCancelled');
  if (lower.includes('rejected')) return t('error.pairRejected');
  if (lower.includes('timed out') || lower.includes('timeout')) return t('error.timeout');
  if (
    lower.includes('protocol compliance') ||
    lower.includes('authentication failed') ||
    lower.includes('failed to reach device') ||
    lower.includes('connection failed') ||
    lower.includes('no address')
  ) {
    return t('error.pairUnreachable');
  }
  if (
    lower.includes('unexpected end of file') ||
    lower.includes('failed to fill whole buffer') ||
    lower.includes('broken pipe') ||
    lower.includes('connection lost') ||
    lower.includes('locally closed') ||
    lower.includes('connection reset') ||
    lower.includes('pairing response failed')
  ) {
    return t('error.pairConnectionLost');
  }

  return raw;
}

/**
 * Extracts a user-friendly error message from various error types.
 * Handles Error objects, strings, and unknown error types.
 */
export function getErrorMessage(error: unknown): string {
  if (error instanceof Error) {
    return localizeError(error.message);
  }
  if (typeof error === 'string') {
    return localizeError(error);
  }
  if (error && typeof error === 'object' && 'message' in error) {
    return localizeError(String((error as { message: unknown }).message));
  }
  return t('error.unexpected');
}

/**
 * Type guard to check if an error is an AbortError (e.g., from cancelled operations)
 */
export function isAbortError(error: unknown): boolean {
  return error instanceof Error && error.name === 'AbortError';
}

/**
 * Type guard to check if an error is a network-related error
 */
export function isNetworkError(error: unknown): boolean {
  if (error instanceof Error) {
    const message = error.message.toLowerCase();
    return (
      message.includes('network') ||
      message.includes('fetch') ||
      message.includes('connection') ||
      message.includes('timeout')
    );
  }
  return false;
}
