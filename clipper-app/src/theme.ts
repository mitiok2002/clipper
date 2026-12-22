import type { AppTheme } from './api/types';

const THEME_STORAGE_KEY = 'clipper-theme';
const COLOR_SCHEME_QUERY = '(prefers-color-scheme: dark)';

let mediaListenerInitialized = false;

/**
 * Resolve an AppTheme preference ('system' | 'light' | 'dark') to a concrete 'light' | 'dark' theme.
 */
export function resolveTheme(mode: AppTheme): 'light' | 'dark' {
  if (mode === 'light' || mode === 'dark') {
    return mode;
  }
  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    return window.matchMedia(COLOR_SCHEME_QUERY).matches ? 'dark' : 'light';
  }
  return 'dark';
}

/**
 * Read the last persisted theme preference from localStorage (defaults to 'system').
 */
export function getStoredTheme(): AppTheme {
  try {
    const raw = localStorage.getItem(THEME_STORAGE_KEY);
    if (raw === 'system' || raw === 'light' || raw === 'dark') {
      return raw;
    }
  } catch {
    // Ignore storage access errors (e.g., restricted webview environments)
  }
  return 'system';
}

/**
 * Apply the given theme mode to the document root and persist the mode in localStorage.
 */
export function applyTheme(mode: AppTheme): void {
  const resolved = resolveTheme(mode);
  document.documentElement.dataset.theme = resolved;

  const meta = document.querySelector('meta[name="color-scheme"]');
  if (meta) {
    meta.setAttribute('content', resolved);
  }

  const themeColor = resolved === 'light' ? '#f4f5f7' : '#111113';
  const themeColorMetas = document.querySelectorAll('meta[name="theme-color"]');
  if (themeColorMetas.length > 0) {
    themeColorMetas.forEach((el) => el.setAttribute('content', themeColor));
  } else {
    const themeColorMeta = document.createElement('meta');
    themeColorMeta.setAttribute('name', 'theme-color');
    themeColorMeta.setAttribute('content', themeColor);
    document.head.appendChild(themeColorMeta);
  }

  try {
    localStorage.setItem(THEME_STORAGE_KEY, mode);
  } catch {
    // Ignore storage write errors
  }
}

/**
 * Listen for OS color-scheme changes and reapply when the current mode is 'system'.
 */
export function initThemeListener(getMode: () => AppTheme): void {
  if (mediaListenerInitialized) return;
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;

  mediaListenerInitialized = true;
  const media = window.matchMedia(COLOR_SCHEME_QUERY);
  const handleChange = () => {
    if (getMode() === 'system') {
      applyTheme('system');
    }
  };

  if (typeof media.addEventListener === 'function') {
    media.addEventListener('change', handleChange);
  } else if (typeof media.addListener === 'function') {
    media.addListener(handleChange);
  }
}
